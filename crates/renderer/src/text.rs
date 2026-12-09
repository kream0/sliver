use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use std::collections::HashMap;

pub const ATLAS_SIZE: u32 = 1024;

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

/// Dynamic 1024x1024 R8Unorm GPU Glyph Atlas with OpenType/TrueType shaping (`Inter` + `JetBrains Mono`)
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
}

impl Default for GlyphAtlas {
    fn default() -> Self {
        Self::new()
    }
}

impl GlyphAtlas {
    pub fn new() -> Self {
        let sans_regular = load_first_available_font(&[
            "/usr/share/fonts/opentype/inter/Inter-Regular.otf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/System/Library/Fonts/SFNS.ttf",
            "C:\\Windows\\Fonts\\segoeui.ttf",
        ]);
        let sans_bold = load_first_available_font(&[
            "/usr/share/fonts/opentype/inter/Inter-SemiBold.otf",
            "/usr/share/fonts/opentype/inter/Inter-Bold.otf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
            "/System/Library/Fonts/SFNS.ttf",
            "C:\\Windows\\Fonts\\segoeuib.ttf",
        ])
        .or_else(|| sans_regular.clone());
        let mono = load_first_available_font(&[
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
                    x: (pen_x + entry.bearing_x).round(),
                    y: (baseline_y + entry.bearing_y).round(),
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
        let size_tenths = (px_size.clamp(8.0, 64.0) * 10.0).round() as u16;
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

        let entry = if let Some(font) = font_opt {
            self.rasterize_with_ab_glyph(&font, ch, px_size)
        } else {
            self.rasterize_fallback_block(ch, px_size)
        };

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
            return None;
        }
        let pos = (self.cursor_x, self.cursor_y);
        self.cursor_x += padded_w;
        self.row_height = self.row_height.max(padded_h);
        Some(pos)
    }
}

fn load_first_available_font(paths: &[&str]) -> Option<FontArc> {
    for path in paths {
        if let Ok(bytes) = std::fs::read(path) {
            if let Ok(font) = FontArc::try_from_vec(bytes) {
                return Some(font);
            }
        }
    }
    None
}
