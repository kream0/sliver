//! `Canvas2D`: a vector drawing surface programmed by the workspace.
//!
//! `Canvas2D(commands: $scene, height: 420, view: [800, 420], on_drag: @rotate)` draws the
//! commands of `$scene` (lines, polylines, circles, ellipses, arcs, rects, text) in a view box
//! scaled to fit the widget. The window maps pointer positions back into the same view box with
//! [`CanvasView`], so a drag reports `{x, y, dx, dy}` in the units the commands use.

use crate::layout::LayoutBox;
use crate::scene::{GpuInstance, emit_text};
use crate::text::{FontFamily, GlyphAtlas};
use serde_json::{Map, Value};
use sliver_host_core::ReactiveStateStore;
use sliver_ui_dsl::{PropValue, UiNode};

/// Upper bound on drawn commands, so a runaway `@compute` cannot flood the GPU buffer.
const MAX_COMMANDS: usize = 6_000;
/// Triangles of filled shapes per canvas.
const MAX_TRIANGLES: usize = 40_000;
const INNER_PAD: f32 = 8.0;
const CAPTION_H: f32 = 22.0;

const DEFAULT_STROKE: [f32; 4] = [0.34, 0.80, 0.98, 1.0];
const DEFAULT_TEXT: [f32; 4] = [0.88, 0.91, 0.96, 1.0];

/// Maps a canvas view box onto the canvas box on screen (logical pixels), keeping the aspect ratio
/// and centering the view. Without `view`, one unit is one pixel from the top-left of the drawing area.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CanvasView {
    pub scale: f32,
    pub origin_x: f32,
    pub origin_y: f32,
    /// Drawing area on screen: the canvas box minus its padding and caption line.
    pub area: LayoutBox,
}

impl CanvasView {
    pub fn for_node(node: &UiNode, state: &ReactiveStateStore, b: LayoutBox) -> Self {
        let has_caption = node
            .named_props
            .get("caption")
            .is_some_and(|p| !state.resolve_text(p).is_empty());
        let top = INNER_PAD + if has_caption { CAPTION_H } else { 0.0 };
        let area = LayoutBox {
            x: b.x + INNER_PAD,
            y: b.y + top,
            width: (b.width - INNER_PAD * 2.0).max(1.0),
            height: (b.height - top - INNER_PAD).max(1.0),
        };
        let view = node
            .named_props
            .get("view")
            .or_else(|| node.named_props.get("viewBox"))
            .map(|p| state.resolve_prop(p));
        Self::fit(area, view.as_ref().and_then(view_box))
    }

    /// `view` is `(min_x, min_y, width, height)` in canvas units.
    pub fn fit(area: LayoutBox, view: Option<(f32, f32, f32, f32)>) -> Self {
        match view {
            Some((vx, vy, vw, vh)) if vw > 0.0 && vh > 0.0 => {
                let scale = (area.width / vw).min(area.height / vh);
                let origin_x = area.x + (area.width - vw * scale) * 0.5 - vx * scale;
                let origin_y = area.y + (area.height - vh * scale) * 0.5 - vy * scale;
                Self {
                    scale,
                    origin_x,
                    origin_y,
                    area,
                }
            }
            _ => Self {
                scale: 1.0,
                origin_x: area.x,
                origin_y: area.y,
                area,
            },
        }
    }

    pub fn to_screen(&self, x: f32, y: f32) -> (f32, f32) {
        (self.origin_x + x * self.scale, self.origin_y + y * self.scale)
    }

    pub fn to_view(&self, sx: f32, sy: f32) -> (f32, f32) {
        let s = self.scale.max(1e-6);
        ((sx - self.origin_x) / s, (sy - self.origin_y) / s)
    }
}

/// `[w, h]`, `[x, y, w, h]` or `{width, height}` -> `(x, y, w, h)`.
fn view_box(v: &Value) -> Option<(f32, f32, f32, f32)> {
    match v {
        Value::Array(a) => {
            let n: Vec<f32> = a.iter().filter_map(num).collect();
            match n.as_slice() {
                [w, h] => Some((0.0, 0.0, *w, *h)),
                [x, y, w, h] => Some((*x, *y, *w, *h)),
                _ => None,
            }
        }
        Value::Object(o) => {
            let w = get_num(o, &["width", "w"])?;
            let h = get_num(o, &["height", "h"])?;
            Some((get_num(o, &["x"]).unwrap_or(0.0), get_num(o, &["y"]).unwrap_or(0.0), w, h))
        }
        _ => None,
    }
}

/// Draws a `Canvas2D` widget: frame, optional caption, then its commands clipped to the drawing area.
pub fn emit_canvas_widget(
    node: &UiNode,
    state: &ReactiveStateStore,
    b: LayoutBox,
    atlas: &mut GlyphAtlas,
    out: &mut Vec<GpuInstance>,
    frame_fill: ([f32; 4], [f32; 4]),
    frame_border: [f32; 4],
    caption_color: [f32; 4],
) {
    out.push(GpuInstance::sdf_rect(
        b.x,
        b.y,
        b.width,
        b.height,
        10.0,
        frame_fill.0,
        frame_fill.1,
        1.0,
        frame_border,
    ));
    let caption = node
        .named_props
        .get("caption")
        .map(|p| state.resolve_text(p))
        .unwrap_or_default();
    if !caption.is_empty() {
        emit_text(
            out,
            atlas,
            &caption,
            b.x + 14.0,
            b.y + 10.0,
            12.5,
            b.width - 28.0,
            FontFamily::Mono,
            caption_color,
        );
    }

    let view = CanvasView::for_node(node, state, b);
    let commands = node
        .args
        .first()
        .map(|p| state.resolve_prop(p))
        .unwrap_or(Value::Null);
    let mut painter = Painter {
        view,
        clip: view.area,
        atlas,
        out,
        budget: MAX_COMMANDS,
        triangles: MAX_TRIANGLES,
    };
    painter.draw(&commands);
}

/// Canvas commands drawn over a `Shader` widget, in `view` units fitted to `area`.
pub fn emit_overlay(commands: &Value, area: LayoutBox, view: Option<&Value>, atlas: &mut GlyphAtlas, out: &mut Vec<GpuInstance>) {
    let view = CanvasView::fit(area, view.and_then(view_box));
    let mut painter = Painter {
        view,
        clip: area,
        atlas,
        out,
        budget: MAX_COMMANDS,
        triangles: MAX_TRIANGLES,
    };
    painter.draw(commands);
}

struct Painter<'a> {
    view: CanvasView,
    clip: LayoutBox,
    atlas: &'a mut GlyphAtlas,
    out: &'a mut Vec<GpuInstance>,
    budget: usize,
    triangles: usize,
}

impl Painter<'_> {
    fn draw(&mut self, commands: &Value) {
        let Some(items) = commands.as_array() else {
            return;
        };
        // A plain list of numbers is a series: plot it across the area (older workspaces do this).
        if !items.is_empty() && items.iter().all(|v| num(v).is_some()) {
            self.plot_series(items);
            return;
        }
        for item in items {
            if self.budget == 0 {
                return;
            }
            match item {
                Value::Object(cmd) => {
                    self.budget -= 1;
                    self.command(cmd);
                }
                // Groups: `[[...], [...]]` from a compute that concatenates shapes.
                Value::Array(_) => self.draw(item),
                _ => {}
            }
        }
    }

    fn plot_series(&mut self, items: &[Value]) {
        let ys: Vec<f32> = items.iter().filter_map(num).collect();
        if ys.len() < 2 {
            return;
        }
        let (lo, hi) = ys
            .iter()
            .fold((f32::MAX, f32::MIN), |(lo, hi), &v| (lo.min(v), hi.max(v)));
        let span = (hi - lo).max(1e-6);
        let a = self.view.area;
        let step = a.width / (ys.len() - 1) as f32;
        let pts: Vec<(f32, f32)> = ys
            .iter()
            .enumerate()
            .map(|(i, &v)| (a.x + i as f32 * step, a.y + a.height - (v - lo) / span * a.height))
            .collect();
        for w in pts.windows(2) {
            self.screen_line(w[0], w[1], 2.0, DEFAULT_STROKE);
        }
    }

    fn command(&mut self, cmd: &Map<String, Value>) {
        let kind = ["type", "kind", "op", "shape", "cmd"]
            .iter()
            .find_map(|k| cmd.get(*k).and_then(Value::as_str))
            .unwrap_or("")
            .to_ascii_lowercase();
        let opacity = get_num(cmd, &["opacity", "alpha"]).unwrap_or(1.0).clamp(0.0, 1.0);
        let stroke = color_of(cmd, &["stroke", "color", "strokeStyle", "stroke_color"]).map(|c| fade(c, opacity));
        let fill = color_of(cmd, &["fill", "fillStyle", "fill_color", "background"]).map(|c| fade(c, opacity));
        // `width` is a size for rect and ellipse, a stroke width for the other shapes.
        let sized = matches!(kind.as_str(), "rect" | "rectangle" | "box" | "ellipse" | "oval" | "text" | "label");
        let width = get_num(cmd, &["lineWidth", "line_width", "strokeWidth", "stroke_width", "thickness"])
            .or_else(|| if sized { None } else { get_num(cmd, &["width"]) })
            .unwrap_or(1.5);
        let s = self.view.scale;
        // Stroke widths are screen pixels whatever the view box (a `[-1, -1, 2, 2]` view would
        // otherwise turn `lineWidth: 2` into a 300 px band).
        let line_w = width.clamp(0.6, 24.0);

        match kind.as_str() {
            "line" | "segment" => {
                let (a, b) = match (point_of(cmd, "from"), point_of(cmd, "to")) {
                    (Some(a), Some(b)) => (a, b),
                    _ => {
                        let (Some(x1), Some(y1), Some(x2), Some(y2)) = (
                            get_num(cmd, &["x1", "x0"]),
                            get_num(cmd, &["y1", "y0"]),
                            get_num(cmd, &["x2"]),
                            get_num(cmd, &["y2"]),
                        ) else {
                            return;
                        };
                        ((x1, y1), (x2, y2))
                    }
                };
                let color = stroke.or(fill).unwrap_or(DEFAULT_STROKE);
                self.view_line(a, b, line_w, color);
            }
            "polyline" | "path" | "lines" | "polygon" | "poly" | "shape" => {
                let pts = points_of(cmd);
                if pts.len() < 2 {
                    return;
                }
                let closed = kind == "polygon"
                    || kind == "poly"
                    || cmd.get("closed").and_then(Value::as_bool).unwrap_or(false);
                // As in the HTML canvas, `fill` fills the shape (closing it), `stroke` draws its outline.
                if let Some(fill) = fill {
                    self.view_fill(&pts, fill);
                }
                if stroke.is_some() || fill.is_none() {
                    self.view_path(&pts, closed, line_w, stroke.unwrap_or(DEFAULT_STROKE));
                }
            }
            "circle" | "dot" | "point" | "disc" => {
                let (Some(cx), Some(cy)) = (get_num(cmd, &["x", "cx"]), get_num(cmd, &["y", "cy"])) else {
                    return;
                };
                let default_r = if kind == "circle" { 10.0 } else { 3.0 };
                let r = get_num(cmd, &["r", "radius", "size"]).unwrap_or(default_r).abs();
                // A dot with no colour at all is filled, a circle is outlined.
                let fill = fill.or_else(|| (kind != "circle" && stroke.is_none()).then_some(DEFAULT_STROKE));
                let stroke = stroke.or_else(|| fill.is_none().then_some(DEFAULT_STROKE));
                self.circle((cx, cy), r, fill, stroke, line_w);
            }
            "ellipse" | "oval" => {
                let (Some(cx), Some(cy)) = (get_num(cmd, &["x", "cx"]), get_num(cmd, &["y", "cy"])) else {
                    return;
                };
                let rx = get_num(cmd, &["rx", "radiusX", "r"]).unwrap_or(10.0).abs();
                let ry = get_num(cmd, &["ry", "radiusY", "r"]).unwrap_or(rx).abs();
                let rot = angle(get_num(cmd, &["rotation", "angle"]).unwrap_or(0.0));
                if (rx - ry).abs() < 0.01 && fill.is_some() {
                    self.circle((cx, cy), rx, fill, stroke, line_w);
                    return;
                }
                let pts: Vec<(f32, f32)> = (0..64)
                    .map(|i| {
                        let t = i as f32 / 64.0 * std::f32::consts::TAU;
                        let (ex, ey) = (rx * t.cos(), ry * t.sin());
                        (cx + ex * rot.cos() - ey * rot.sin(), cy + ex * rot.sin() + ey * rot.cos())
                    })
                    .collect();
                if let Some(fill) = fill {
                    self.view_fill(&pts, fill);
                }
                if stroke.is_some() || fill.is_none() {
                    self.view_path(&pts, true, line_w, stroke.unwrap_or(DEFAULT_STROKE));
                }
            }
            "arc" => {
                let (Some(cx), Some(cy)) = (get_num(cmd, &["x", "cx"]), get_num(cmd, &["y", "cy"])) else {
                    return;
                };
                let r = get_num(cmd, &["r", "radius"]).unwrap_or(10.0).abs();
                let a0 = angle(get_num(cmd, &["start", "startAngle", "from"]).unwrap_or(0.0));
                let a1 = angle(get_num(cmd, &["end", "endAngle", "to"]).unwrap_or(std::f32::consts::TAU));
                let n = ((a1 - a0).abs() / std::f32::consts::TAU * 64.0).ceil().clamp(2.0, 128.0) as usize;
                let pts: Vec<(f32, f32)> = (0..=n)
                    .map(|i| {
                        let t = a0 + (a1 - a0) * i as f32 / n as f32;
                        (cx + r * t.cos(), cy + r * t.sin())
                    })
                    .collect();
                // A filled arc is a pie slice.
                if let Some(fill) = fill {
                    let mut wedge = vec![(cx, cy)];
                    wedge.extend_from_slice(&pts);
                    self.view_fill(&wedge, fill);
                }
                if stroke.is_some() || fill.is_none() {
                    self.view_path(&pts, false, line_w, stroke.unwrap_or(DEFAULT_STROKE));
                }
            }
            "rect" | "rectangle" | "box" => {
                let (Some(x), Some(y)) = (get_num(cmd, &["x"]), get_num(cmd, &["y"])) else {
                    return;
                };
                let w = get_num(cmd, &["w", "width"]).unwrap_or(10.0);
                let h = get_num(cmd, &["h", "height"]).unwrap_or(10.0);
                let radius = get_num(cmd, &["r", "radius", "rx"]).unwrap_or(0.0) * s;
                let (sx, sy) = self.view.to_screen(x.min(x + w), y.min(y + h));
                let (sw, sh) = (w.abs() * s, h.abs() * s);
                let fill = fill.or_else(|| stroke.is_none().then_some(DEFAULT_STROKE));
                self.screen_rect(sx, sy, sw, sh, radius, fill, stroke, line_w);
            }
            "text" | "label" => {
                let (Some(x), Some(y)) = (get_num(cmd, &["x"]), get_num(cmd, &["y"])) else {
                    return;
                };
                let text = ["text", "value", "label", "content"]
                    .iter()
                    .find_map(|k| cmd.get(*k))
                    .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string))
                    .unwrap_or_default();
                let raw = get_num(cmd, &["size", "fontSize", "font_size"]).unwrap_or(13.0);
                // In view units when that gives a readable size, else in pixels (`size: 14` in a 2-unit view).
                let size = if (7.0..=64.0).contains(&(raw * s)) {
                    raw * s
                } else if (7.0..=64.0).contains(&raw) {
                    raw
                } else {
                    (raw * s).clamp(7.0, 64.0)
                };
                let color = fill.or(stroke).unwrap_or(DEFAULT_TEXT);
                let (sx, sy) = self.view.to_screen(x, y);
                let family = if cmd.get("font").and_then(Value::as_str).is_some_and(|f| f.contains("mono")) {
                    FontFamily::Mono
                } else {
                    FontFamily::SansRegular
                };
                let w = self.atlas.measure_width(&text, size, family);
                let left = match cmd.get("align").or_else(|| cmd.get("textAlign")).and_then(Value::as_str) {
                    Some("center" | "middle") => sx - w * 0.5,
                    Some("right" | "end") => sx - w,
                    _ => sx,
                };
                // `y` is the baseline, as in the HTML canvas.
                let top = sy - size * 0.8;
                let c = self.clip;
                if top < c.y || top + size > c.y + c.height + 2.0 || left > c.x + c.width || left + w < c.x {
                    return;
                }
                let room = c.x + c.width - left.max(c.x);
                emit_text(self.out, self.atlas, &text, left.max(c.x), top, size, room, family, color);
            }
            _ => {}
        }
    }

    fn view_line(&mut self, a: (f32, f32), b: (f32, f32), w: f32, color: [f32; 4]) {
        let a = self.view.to_screen(a.0, a.1);
        let b = self.view.to_screen(b.0, b.1);
        self.screen_line(a, b, w, color);
    }

    fn view_path(&mut self, pts: &[(f32, f32)], closed: bool, w: f32, color: [f32; 4]) {
        let screen: Vec<(f32, f32)> = pts.iter().map(|p| self.view.to_screen(p.0, p.1)).collect();
        for seg in screen.windows(2) {
            self.screen_line(seg[0], seg[1], w, color);
        }
        if closed && screen.len() > 2 {
            self.screen_line(screen[screen.len() - 1], screen[0], w, color);
        }
    }

    fn view_fill(&mut self, pts: &[(f32, f32)], color: [f32; 4]) {
        if color[3] <= 0.001 || pts.len() < 3 {
            return;
        }
        let screen: Vec<(f32, f32)> = pts.iter().map(|p| self.view.to_screen(p.0, p.1)).collect();
        if screen.iter().any(|p| !p.0.is_finite() || !p.1.is_finite()) {
            return;
        }
        let clipped = crate::polyfill::clip_polygon(&screen, self.clip);
        for ([a, b, c], outline) in crate::polyfill::triangulate(&clipped) {
            if self.triangles == 0 {
                return;
            }
            self.triangles -= 1;
            self.out.push(GpuInstance::triangle(a, b, c, outline, color));
        }
    }

    fn screen_line(&mut self, a: (f32, f32), b: (f32, f32), w: f32, color: [f32; 4]) {
        if color[3] <= 0.001 {
            return;
        }
        if let Some((a, b)) = clip_segment(a, b, self.clip) {
            self.out.push(GpuInstance::vector_line(a.0, a.1, b.0, b.1, w, color));
        }
    }

    fn circle(&mut self, c: (f32, f32), r: f32, fill: Option<[f32; 4]>, stroke: Option<[f32; 4]>, w: f32) {
        let (sx, sy) = self.view.to_screen(c.0, c.1);
        let sr = (r * self.view.scale).max(0.5);
        self.screen_rect(sx - sr, sy - sr, sr * 2.0, sr * 2.0, sr, fill, stroke, w);
    }

    #[allow(clippy::too_many_arguments)]
    fn screen_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        fill: Option<[f32; 4]>,
        stroke: Option<[f32; 4]>,
        line_w: f32,
    ) {
        let c = self.clip;
        if x > c.x + c.width || y > c.y + c.height || x + w < c.x || y + h < c.y || w < 0.1 || h < 0.1 {
            return;
        }
        let fill = fill.unwrap_or([0.0; 4]);
        let (border_w, border) = match stroke {
            Some(s) => (line_w.min(w.min(h) * 0.5), s),
            None => (0.0, [0.0; 4]),
        };
        self.out.push(GpuInstance::sdf_rect(x, y, w, h, radius, fill, fill, border_w, border));
    }
}

/// Liang–Barsky clip of a segment to a box; `None` when it lies outside.
fn clip_segment(a: (f32, f32), b: (f32, f32), c: LayoutBox) -> Option<((f32, f32), (f32, f32))> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let mut t0 = 0.0f32;
    let mut t1 = 1.0f32;
    for (p, q) in [
        (-dx, a.0 - c.x),
        (dx, c.x + c.width - a.0),
        (-dy, a.1 - c.y),
        (dy, c.y + c.height - a.1),
    ] {
        if p.abs() < 1e-9 {
            if q < 0.0 {
                return None;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
            if t0 > t1 {
                return None;
            }
        }
    }
    Some((
        (a.0 + t0 * dx, a.1 + t0 * dy),
        (a.0 + t1 * dx, a.1 + t1 * dy),
    ))
}

/// Angles above one full turn are taken as degrees.
fn angle(v: f32) -> f32 {
    if v.abs() > std::f32::consts::TAU * 1.01 {
        v.to_radians()
    } else {
        v
    }
}

fn fade(mut c: [f32; 4], opacity: f32) -> [f32; 4] {
    c[3] *= opacity;
    c
}

fn num(v: &Value) -> Option<f32> {
    match v {
        Value::Number(n) => n.as_f64().map(|f| f as f32).filter(|f| f.is_finite()),
        Value::String(s) => s.trim().parse::<f32>().ok().filter(|f| f.is_finite()),
        _ => None,
    }
}

fn get_num(o: &Map<String, Value>, keys: &[&str]) -> Option<f32> {
    keys.iter().find_map(|k| o.get(*k).and_then(num))
}

fn point(v: &Value) -> Option<(f32, f32)> {
    match v {
        Value::Array(a) if a.len() >= 2 => Some((num(&a[0])?, num(&a[1])?)),
        Value::Object(o) => Some((get_num(o, &["x"])?, get_num(o, &["y"])?)),
        _ => None,
    }
}

fn point_of(o: &Map<String, Value>, key: &str) -> Option<(f32, f32)> {
    o.get(key).and_then(point)
}

/// `points: [[x, y], ...]`, `[{x, y}, ...]` or a flat `[x, y, x, y, ...]`.
fn points_of(o: &Map<String, Value>) -> Vec<(f32, f32)> {
    let Some(Value::Array(a)) = ["points", "pts", "path", "coords"].iter().find_map(|k| o.get(*k)) else {
        return Vec::new();
    };
    if a.iter().all(|v| num(v).is_some()) {
        return a
            .chunks_exact(2)
            .filter_map(|c| Some((num(&c[0])?, num(&c[1])?)))
            .collect();
    }
    a.iter().filter_map(point).collect()
}

fn color_of(o: &Map<String, Value>, keys: &[&str]) -> Option<[f32; 4]> {
    keys.iter()
        .find_map(|k| o.get(*k).and_then(Value::as_str))
        .and_then(parse_css_color)
}

/// CSS colours: `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb()`, `rgba()`, `hsl()`, `hsla()` and
/// common names. Returns `None` for `none` and unknown values.
pub fn parse_css_color(raw: &str) -> Option<[f32; 4]> {
    let s = raw.trim().to_ascii_lowercase();
    if let Some(hex) = s.strip_prefix('#') {
        let h = |i: usize, n: usize| u8::from_str_radix(&hex[i..i + n], 16).ok();
        let (r, g, b, a) = match hex.len() {
            3 | 4 => (
                h(0, 1)? * 17,
                h(1, 1)? * 17,
                h(2, 1)? * 17,
                if hex.len() == 4 { h(3, 1)? * 17 } else { 255 },
            ),
            6 | 8 => (
                h(0, 2)?,
                h(2, 2)?,
                h(4, 2)?,
                if hex.len() == 8 { h(6, 2)? } else { 255 },
            ),
            _ => return None,
        };
        return Some([r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, a as f32 / 255.0]);
    }
    if let Some((func, rest)) = s.split_once('(') {
        let args: Vec<&str> = rest
            .trim_end_matches(')')
            .split(|c: char| c == ',' || c == '/' || c.is_whitespace())
            .filter(|a| !a.is_empty())
            .collect();
        let part = |i: usize, max: f32| -> Option<f32> {
            let a = args.get(i)?;
            Some(match a.strip_suffix('%') {
                Some(p) => p.parse::<f32>().ok()? / 100.0,
                None => a.parse::<f32>().ok()? / max,
            })
        };
        let alpha = if args.len() > 3 { part(3, 1.0)?.clamp(0.0, 1.0) } else { 1.0 };
        return match func.trim() {
            "rgb" | "rgba" => Some([part(0, 255.0)?, part(1, 255.0)?, part(2, 255.0)?, alpha]),
            "hsl" | "hsla" => {
                let hue = args.first()?.trim_end_matches("deg").parse::<f32>().ok()?;
                let sat = part(1, 100.0)?;
                let light = part(2, 100.0)?;
                let [r, g, b] = hsl_to_rgb(hue, sat, light);
                Some([r, g, b, alpha])
            }
            _ => None,
        };
    }
    let named = match s.as_str() {
        "white" => [1.0, 1.0, 1.0],
        "black" => [0.0, 0.0, 0.0],
        "red" => [0.94, 0.27, 0.27],
        "green" => [0.13, 0.77, 0.37],
        "blue" => [0.23, 0.51, 0.96],
        "yellow" => [0.98, 0.80, 0.08],
        "orange" => [0.98, 0.45, 0.09],
        "purple" | "violet" => [0.66, 0.33, 0.97],
        "pink" => [0.93, 0.28, 0.60],
        "cyan" | "aqua" => [0.13, 0.83, 0.93],
        "magenta" | "fuchsia" => [0.85, 0.27, 0.94],
        "teal" => [0.08, 0.72, 0.65],
        "gray" | "grey" => [0.58, 0.64, 0.72],
        "lightgray" | "lightgrey" | "silver" => [0.80, 0.84, 0.88],
        "darkgray" | "darkgrey" => [0.28, 0.33, 0.41],
        "gold" => [0.92, 0.70, 0.03],
        "lime" => [0.52, 0.80, 0.09],
        "navy" => [0.12, 0.23, 0.54],
        "brown" => [0.57, 0.25, 0.05],
        "none" | "transparent" => return Some([0.0; 4]),
        _ => return None,
    };
    Some([named[0], named[1], named[2], 1.0])
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [f32; 3] {
    let h = h.rem_euclid(360.0) / 360.0;
    if s <= 0.0 {
        return [l, l, l];
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let f = |mut t: f32| {
        t = t.rem_euclid(1.0);
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [f(h + 1.0 / 3.0), f(h), f(h - 1.0 / 3.0)]
}

/// Names of the pointer handlers a `Canvas2D` declares (`on_drag`, `on_click`, `on_wheel`).
pub fn canvas_handler(node: &UiNode, event: &str) -> Option<String> {
    let keys: &[&str] = match event {
        "drag" => &["on_drag", "onDrag", "on_move", "onMove"],
        "click" => &["on_click", "onClick", "on_press", "onPress", "on_tap"],
        "wheel" => &["on_wheel", "onWheel", "on_scroll", "onScroll", "on_zoom"],
        _ => &[],
    };
    keys.iter().find_map(|k| match node.named_props.get(*k) {
        Some(PropValue::ActionRef(a)) => Some(a.clone()),
        Some(PropValue::String(a)) => Some(a.trim_start_matches('@').to_string()),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area() -> LayoutBox {
        LayoutBox {
            x: 100.0,
            y: 50.0,
            width: 400.0,
            height: 200.0,
        }
    }

    #[test]
    fn view_box_fits_centered_and_maps_both_ways() {
        // An 800x200 view in a 400x200 area: scale 0.5, vertically centered.
        let v = CanvasView::fit(area(), Some((0.0, 0.0, 800.0, 200.0)));
        assert!((v.scale - 0.5).abs() < 1e-6);
        assert_eq!(v.to_screen(0.0, 0.0), (100.0, 100.0));
        assert_eq!(v.to_screen(800.0, 200.0), (500.0, 200.0));
        let (x, y) = v.to_view(300.0, 150.0);
        assert!((x - 400.0).abs() < 1e-4 && (y - 100.0).abs() < 1e-4);

        // Without a view box one unit is one pixel from the area's top-left corner.
        let identity = CanvasView::fit(area(), None);
        assert_eq!(identity.to_screen(10.0, 20.0), (110.0, 70.0));
    }

    #[test]
    fn css_colors_parse() {
        assert_eq!(parse_css_color("#fff"), Some([1.0, 1.0, 1.0, 1.0]));
        let c = parse_css_color("rgba(80, 120, 255, 0.5)").unwrap();
        assert!((c[0] - 80.0 / 255.0).abs() < 1e-6 && (c[3] - 0.5).abs() < 1e-6);
        let h = parse_css_color("hsl(120, 100%, 50%)").unwrap();
        assert!(h[1] > 0.99 && h[0] < 0.01 && h[2] < 0.01);
        assert_eq!(parse_css_color("none"), Some([0.0; 4]));
        assert_eq!(parse_css_color("nonsense"), None);
    }

    #[test]
    fn segments_are_clipped_to_the_area() {
        let c = area();
        let (a, b) = clip_segment((0.0, 100.0), (600.0, 100.0), c).unwrap();
        assert_eq!(a, (100.0, 100.0));
        assert_eq!(b, (500.0, 100.0));
        assert!(clip_segment((0.0, 0.0), (50.0, 10.0), c).is_none());
    }
}
