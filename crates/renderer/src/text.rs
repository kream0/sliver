use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use std::collections::HashMap;

/// 2048 and not 1024: on a HiDPI display the glyphs are rasterized at 2x, so each takes 4x the room.
pub const ATLAS_SIZE: u32 = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FontFamily {
    SansRegular,
    SansSemiBold,
    Mono,
}

#[derive(Debug, Clone, Copy)]
pub struct GlyphEntry {
    pub uv_min: [f32; 2],
    pub uv_max: [f32; 2],
    pub width_px: f32,
    pub height_px: f32,
    pub bearing_x: f32,
    pub bearing_y: f32,
    pub advance_x: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct PositionedGlyphQuad {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub uv_min: [f32; 2],
    pub uv_max: [f32; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct GlyphCacheKey {
    family: FontFamily,
    ch: char,
    size_tenths: u16,
}

/// Font handles that measure text without touching the atlas. The layout engine uses them to give
/// the items of a row their width.
#[derive(Clone, Default)]
pub struct TextMetrics {
    sans_regular: Option<FontArc>,
    sans_bold: Option<FontArc>,
    mono: Option<FontArc>,
}

impl TextMetrics {
    /// Single-line width in logical pixels, with the advances the atlas uses.
    pub fn width(&self, text: &str, px_size: f32, family: FontFamily) -> f32 {
        let font = match family {
            FontFamily::SansRegular => self.sans_regular.as_ref(),
            FontFamily::SansSemiBold => self.sans_bold.as_ref(),
            FontFamily::Mono => self.mono.as_ref(),
        };
        let line = text.split('\n').next().unwrap_or_default();
        match font {
            Some(font) => {
                let scaled = font.as_scaled(PxScale::from(px_size));
                line.chars().map(|ch| scaled.h_advance(scaled.glyph_id(ch))).sum()
            }
            None => line.chars().count() as f32 * px_size * 0.6,
        }
    }
}

/// Dynamic 2048x2048 R8Unorm GPU Glyph Atlas with OpenType/TrueType shaping (`Inter` + `JetBrains Mono`)
/// plus a zero-dependency built-in pixel fallback so bare-metal fontless initramfs boots never fail.
pub struct GlyphAtlas {
    sans_regular: Option<FontArc>,
    sans_bold: Option<FontArc>,
    mono: Option<FontArc>,
    pub pixels: Vec<u8>,
    cache: HashMap<GlyphCacheKey, GlyphEntry>,
    cursor_x: u32,
    cursor_y: u32,
    row_height: u32,
    pub dirty: bool,
    /// Physical pixels per logical pixel. Glyphs are rasterized at `px_size * raster_scale`;
    /// their metrics stay in logical pixels, so the layout does not change and the text stays sharp.
    raster_scale: f32,
    /// A glyph found no room: the next frame starts from an empty atlas.
    overflowed: bool,
}

impl Default for GlyphAtlas {
    fn default() -> Self {
        Self::new()
    }
}

impl GlyphAtlas {
    pub fn new() -> Self {
        let sans_regular = load_first_available_font(400.0, &[
            "/usr/share/fonts/opentype/inter/Inter-Regular.otf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/System/Library/Fonts/SFNS.ttf",
            "C:\\Windows\\Fonts\\segoeui.ttf",
        ]);
        let sans_bold = load_first_available_font(590.0, &[
            "/usr/share/fonts/opentype/inter/Inter-SemiBold.otf",
            "/usr/share/fonts/opentype/inter/Inter-Bold.otf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
            "/System/Library/Fonts/SFNS.ttf",
            "C:\\Windows\\Fonts\\segoeuib.ttf",
        ])
        .or_else(|| sans_regular.clone());
        let mono = load_first_available_font(400.0, &[
            "/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Regular.ttf",
            "/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Medium.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
            "/System/Library/Fonts/Menlo.ttc",
            "C:\\Windows\\Fonts\\consola.ttf",
        ])
        .or_else(|| sans_regular.clone());

        Self {
            sans_regular,
            sans_bold,
            mono,
            pixels: vec![0u8; (ATLAS_SIZE * ATLAS_SIZE) as usize],
            cache: HashMap::with_capacity(512),
            cursor_x: 2,
            cursor_y: 2,
            row_height: 0,
            dirty: true,
            raster_scale: 1.0,
            overflowed: false,
        }
    }

    /// Sets the display scale factor (2.0 on a Retina display). A new value empties the atlas,
    /// because every cached glyph was rasterized at the old scale.
    pub fn set_raster_scale(&mut self, scale: f32) {
        let scale = if scale.is_finite() { scale.clamp(1.0, 4.0) } else { 1.0 };
        if (scale - self.raster_scale).abs() < 0.01 {
            return;
        }
        self.raster_scale = scale;
        self.reset();
    }

    fn reset(&mut self) {
        self.cache.clear();
        self.pixels.fill(0);
        self.cursor_x = 2;
        self.cursor_y = 2;
        self.row_height = 0;
        self.dirty = true;
        self.overflowed = false;
    }

    /// Called before each frame: a full atlas is emptied, so glyphs that found no room last
    /// frame get one now.
    pub fn begin_frame(&mut self) {
        if self.overflowed {
            self.reset();
        }
    }

    pub fn has_system_fonts(&self) -> bool {
        self.sans_regular.is_some()
    }

    /// Shapes and lays out a single-line text run clipped to `max_width`, returning GPU glyph quads.
    pub fn layout_line(
        &mut self,
        text: &str,
        x: f32,
        y: f32,
        px_size: f32,
        max_width: f32,
        family: FontFamily,
    ) -> Vec<PositionedGlyphQuad> {
        let mut pen_x = x;
        let baseline_y = y + px_size * 0.82;
        let limit_x = x + max_width.max(4.0);
        let mut out = Vec::with_capacity(text.len());
        // Snap each glyph to a physical pixel, not a logical one, so a 2x display keeps its sharpness.
        let s = self.raster_scale;
        let snap = |v: f32| (v * s).round() / s;

        for ch in text.chars() {
            if ch == '\n' || ch == '\r' {
                break;
            }
            let entry = self.get_or_rasterize(family, ch, px_size);
            if pen_x + entry.advance_x > limit_x {
                break;
            }
            if entry.width_px > 0.0 && entry.height_px > 0.0 {
                out.push(PositionedGlyphQuad {
                    x: snap(pen_x + entry.bearing_x),
                    y: snap(baseline_y + entry.bearing_y),
                    w: entry.width_px,
                    h: entry.height_px,
                    uv_min: entry.uv_min,
                    uv_max: entry.uv_max,
                });
            }
            pen_x += entry.advance_x;
        }
        out
    }

    /// Font handles for measuring text outside the atlas (`TextMetrics`).
    pub fn metrics(&self) -> TextMetrics {
        TextMetrics {
            sans_regular: self.sans_regular.clone(),
            sans_bold: self.sans_bold.clone(),
            mono: self.mono.clone(),
        }
    }

    /// Measures single-line width in pixels without emitting quads.
    pub fn measure_width(&mut self, text: &str, px_size: f32, family: FontFamily) -> f32 {
        let mut w = 0.0f32;
        for ch in text.chars() {
            if ch == '\n' {
                break;
            }
            w += self.get_or_rasterize(family, ch, px_size).advance_x;
        }
        w
    }

    fn get_or_rasterize(&mut self, family: FontFamily, ch: char, px_size: f32) -> GlyphEntry {
        let size_tenths = (px_size.clamp(4.0, 400.0) * 10.0).round() as u16;
        let key = GlyphCacheKey {
            family,
            ch,
            size_tenths,
        };
        if let Some(&cached) = self.cache.get(&key) {
            return cached;
        }

        let font_opt = match family {
            FontFamily::SansRegular => self.sans_regular.clone(),
            FontFamily::SansSemiBold => self.sans_bold.clone(),
            FontFamily::Mono => self.mono.clone(),
        };

        // Rasterize at the physical size, then bring the metrics back to logical pixels:
        // the quad keeps its logical size and samples a bitmap `raster_scale` times denser.
        let s = self.raster_scale;
        let physical = if let Some(font) = font_opt {
            self.rasterize_with_ab_glyph(&font, ch, px_size * s)
        } else {
            self.rasterize_fallback_block(ch, px_size * s)
        };
        let entry = GlyphEntry {
            width_px: physical.width_px / s,
            height_px: physical.height_px / s,
            bearing_x: physical.bearing_x / s,
            bearing_y: physical.bearing_y / s,
            advance_x: physical.advance_x / s,
            ..physical
        };

        // A glyph without room in the atlas is not cached: it comes back after `begin_frame`.
        if entry.width_px == 0.0 && entry.advance_x > 0.0 && self.overflowed {
            return entry;
        }
        self.cache.insert(key, entry);
        entry
    }

    fn rasterize_with_ab_glyph(&mut self, font: &FontArc, ch: char, px_size: f32) -> GlyphEntry {
        let scale = PxScale::from(px_size);
        let scaled = font.as_scaled(scale);
        let glyph_id = scaled.glyph_id(ch);
        let advance_x = scaled.h_advance(glyph_id);
        let glyph = glyph_id.with_scale_and_position(scale, ab_glyph::point(0.0, 0.0));

        let Some(outlined) = font.outline_glyph(glyph) else {
            return GlyphEntry {
                uv_min: [0.0, 0.0],
                uv_max: [0.0, 0.0],
                width_px: 0.0,
                height_px: 0.0,
                bearing_x: 0.0,
                bearing_y: 0.0,
                advance_x,
            };
        };

        let bounds = outlined.px_bounds();
        let w = (bounds.width().ceil() as u32).max(1);
        let h = (bounds.height().ceil() as u32).max(1);

        let Some((ax, ay)) = self.alloc_rect(w, h) else {
            return GlyphEntry {
                uv_min: [0.0, 0.0],
                uv_max: [0.0, 0.0],
                width_px: 0.0,
                height_px: 0.0,
                bearing_x: 0.0,
                bearing_y: 0.0,
                advance_x,
            };
        };

        let pixels = &mut self.pixels;
        outlined.draw(|gx, gy, cov| {
            let px = ax + gx;
            let py = ay + gy;
            if px < ATLAS_SIZE && py < ATLAS_SIZE {
                pixels[(py * ATLAS_SIZE + px) as usize] = (cov.clamp(0.0, 1.0) * 255.0) as u8;
            }
        });
        self.dirty = true;

        let inv = 1.0 / (ATLAS_SIZE as f32);
        GlyphEntry {
            uv_min: [ax as f32 * inv, ay as f32 * inv],
            uv_max: [(ax + w) as f32 * inv, (ay + h) as f32 * inv],
            width_px: w as f32,
            height_px: h as f32,
            bearing_x: bounds.min.x,
            bearing_y: bounds.min.y,
            advance_x,
        }
    }

    fn rasterize_fallback_block(&mut self, ch: char, px_size: f32) -> GlyphEntry {
        let advance_x = px_size * 0.58;
        if ch.is_whitespace() {
            return GlyphEntry {
                uv_min: [0.0, 0.0],
                uv_max: [0.0, 0.0],
                width_px: 0.0,
                height_px: 0.0,
                bearing_x: 0.0,
                bearing_y: 0.0,
                advance_x,
            };
        }
        let w = (px_size * 0.46).round().max(4.0) as u32;
        let h = (px_size * 0.68).round().max(6.0) as u32;
        let Some((ax, ay)) = self.alloc_rect(w, h) else {
            return GlyphEntry {
                uv_min: [0.0, 0.0],
                uv_max: [0.0, 0.0],
                width_px: 0.0,
                height_px: 0.0,
                bearing_x: 0.0,
                bearing_y: 0.0,
                advance_x,
            };
        };

        for gy in 0..h {
            for gx in 0..w {
                let edge = gx == 0 || gx + 1 == w || gy == 0 || gy + 1 == h || gy == h / 2;
                let val = if edge { 220 } else { 70 };
                self.pixels[((ay + gy) * ATLAS_SIZE + (ax + gx)) as usize] = val;
            }
        }
        self.dirty = true;
        let inv = 1.0 / (ATLAS_SIZE as f32);
        GlyphEntry {
            uv_min: [ax as f32 * inv, ay as f32 * inv],
            uv_max: [(ax + w) as f32 * inv, (ay + h) as f32 * inv],
            width_px: w as f32,
            height_px: h as f32,
            bearing_x: 1.0,
            bearing_y: -(h as f32),
            advance_x,
        }
    }

    fn alloc_rect(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        let padded_w = w + 2;
        let padded_h = h + 2;
        if self.cursor_x + padded_w >= ATLAS_SIZE {
            self.cursor_x = 2;
            self.cursor_y += self.row_height + 2;
            self.row_height = 0;
        }
        if self.cursor_y + padded_h >= ATLAS_SIZE {
            self.overflowed = true;
            return None;
        }
        let pos = (self.cursor_x, self.cursor_y);
        self.cursor_x += padded_w;
        self.row_height = self.row_height.max(padded_h);
        Some(pos)
    }
}

/// The first font found, at `weight`. A variable font (SF on macOS) gets the weight and its
/// smallest optical size: its default instance is the tight "Display" design, made for large titles.
fn load_first_available_font(weight: f32, paths: &[&str]) -> Option<FontArc> {
    use ab_glyph::{FontVec, VariableFont};
    for path in paths {
        if let Ok(bytes) = std::fs::read(path) {
            if let Ok(mut font) = FontVec::try_from_vec(bytes) {
                if let Some(opsz) = font.variations().iter().find(|a| &a.tag == b"opsz") {
                    let min = opsz.min_value;
                    font.set_variation(b"opsz", min);
                }
                font.set_variation(b"wght", weight);
                return Some(FontArc::new(font));
            }
        }
    }
    None
}
