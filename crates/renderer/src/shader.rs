//! `Shader` widgets: GLSL written by the model (Shadertoy's `mainImage`), wrapped in a prelude
//! that declares the frame uniforms and the workspace inputs, checked with naga before the GPU
//! sees it, and drawn in the widget's box.

use crate::layout::LayoutBox;
use crate::scene::{GpuInstance, emit_text};
use crate::text::{FontFamily, GlyphAtlas};
use bytemuck::{Pod, Zeroable};
use serde_json::Value;
use sliver_host_core::{ReactiveStateStore, TrustedHostChromeState};
use sliver_ui_dsl::{PropValue, ShaderDef, UiNode};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

pub const MAX_VALUES: usize = 16;
pub const MAX_SERIES: usize = 8;
pub const MAX_SERIES_FLOATS: usize = 16_384;

/// The uniform block of the prelude (std140): 192 bytes.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Default)]
pub struct ShaderUniform {
    /// Box size and top-left corner, in pixels of the target.
    pub resolution: [f32; 2],
    pub origin: [f32; 2],
    pub time: f32,
    pub frame: f32,
    /// 1 when the target encodes sRGB: the prelude undoes it, so colors look as on Shadertoy.
    pub srgb: f32,
    pub radius: f32,
    /// x, y in pixels from the bottom left of the box, pressed (0 or 1).
    pub mouse: [f32; 4],
    /// Drag x, drag y (summed pixels), zoom (starts at 1).
    pub view: [f32; 4],
    pub values: [[f32; 4]; 4],
    /// (offset, length) of each series in the data buffer, two per vec4.
    pub series: [[u32; 4]; 4],
}

/// The names a shader reads: scalars (`cpu()`) and series (`cores(i)`, `cores_len()`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct ShaderInterface {
    pub values: Vec<String>,
    pub series: Vec<String>,
}

const PRELUDE_HEAD: &str = r"#version 450
layout(set = 0, binding = 0) uniform SliverFrame {
    vec2 sliverResolution;
    vec2 sliverOrigin;
    float sliverTime;
    float sliverFrameIndex;
    float sliverSrgb;
    float sliverRadius;
    vec4 sliverMouse;
    vec4 sliverView;
    vec4 sliverValues[4];
    uvec4 sliverSeries[4];
};
layout(set = 0, binding = 1) readonly buffer SliverData { float sliverData[]; };
layout(location = 0) out vec4 sliverOut;
#define iResolution vec3(sliverResolution, 1.0)
#define iTime sliverTime
#define iFrame sliverFrameIndex
#define iMouse sliverMouse
#define iDrag sliverView.xy
#define iZoom sliverView.z
";

const PRELUDE_LIBRARY: &str = r"float slSphere(vec3 p, float r) { return length(p) - r; }
float slBox(vec3 p, vec3 halfSize) { vec3 q = abs(p) - halfSize; return length(max(q, 0.0)) + min(max(q.x, max(q.y, q.z)), 0.0); }
float slRoundBox(vec3 p, vec3 halfSize, float r) { return slBox(p, halfSize - vec3(r)) - r; }
float slTorus(vec3 p, float ring, float tube) { vec2 q = vec2(length(p.xz) - ring, p.y); return length(q) - tube; }
float slCylinder(vec3 p, float halfHeight, float r) { vec2 d = abs(vec2(length(p.xz), p.y)) - vec2(r, halfHeight); return min(max(d.x, d.y), 0.0) + length(max(d, 0.0)); }
float slCapsule(vec3 p, vec3 a, vec3 b, float r) { vec3 pa = p - a; vec3 ba = b - a; float h = clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0); return length(pa - ba * h) - r; }
float slOctahedron(vec3 p, float s) { p = abs(p); return (p.x + p.y + p.z - s) * 0.57735027; }
float slUnitPyramid(vec3 p, float h) {
    float m2 = h * h + 0.25;
    p.xz = abs(p.xz);
    if (p.z > p.x) { p.xz = p.zx; }
    p.xz -= vec2(0.5);
    vec3 q = vec3(p.z, h * p.y - 0.5 * p.x, h * p.x + 0.5 * p.y);
    float s = max(-q.x, 0.0);
    float t = clamp((q.y - 0.5 * p.z) / (m2 + 0.25), 0.0, 1.0);
    float a = m2 * (q.x + s) * (q.x + s) + q.y * q.y;
    float b = m2 * (q.x + 0.5 * t) * (q.x + 0.5 * t) + (q.y - m2 * t) * (q.y - m2 * t);
    float d2 = min(q.y, -q.x * m2 - q.y * 0.5) > 0.0 ? 0.0 : min(a, b);
    return sqrt((d2 + q.z * q.z) / m2) * sign(max(q.z, -p.y));
}
float slPyramid(vec3 p, float halfBase, float height) { float s = 2.0 * halfBase; return slUnitPyramid(p / s, height / s) * s; }
float slCone(vec3 p, float r, float height) {
    vec2 q = vec2(length(p.xz), p.y - 0.5 * height);
    float h = 0.5 * height;
    vec2 k1 = vec2(0.0, h);
    vec2 k2 = vec2(-r, 2.0 * h);
    vec2 ca = vec2(q.x - min(q.x, q.y < 0.0 ? r : 0.0), abs(q.y) - h);
    vec2 cb = q - k1 + k2 * clamp(dot(k1 - q, k2) / dot(k2, k2), 0.0, 1.0);
    float sg = (cb.x < 0.0 && ca.y < 0.0) ? -1.0 : 1.0;
    return sg * sqrt(min(dot(ca, ca), dot(cb, cb)));
}
float slSmoothUnion(float a, float b, float k) { float h = clamp(0.5 + 0.5 * (b - a) / k, 0.0, 1.0); return mix(b, a, h) - k * h * (1.0 - h); }
mat2 slRot(float a) { float c = cos(a); float s = sin(a); return mat2(c, s, -s, c); }
float slHash(vec3 p) { p = fract(p * 0.3183099 + vec3(0.1, 0.2, 0.3)); p *= 17.0; return fract(p.x * p.y * p.z * (p.x + p.y + p.z)); }
float slNoise(vec3 p) {
    vec3 i = floor(p);
    vec3 f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(mix(slHash(i), slHash(i + vec3(1.0, 0.0, 0.0)), f.x), mix(slHash(i + vec3(0.0, 1.0, 0.0)), slHash(i + vec3(1.0, 1.0, 0.0)), f.x), f.y),
               mix(mix(slHash(i + vec3(0.0, 0.0, 1.0)), slHash(i + vec3(1.0, 0.0, 1.0)), f.x), mix(slHash(i + vec3(0.0, 1.0, 1.0)), slHash(i + vec3(1.0)), f.x), f.y), f.z);
}
float slFbm(vec3 p) { float v = 0.0; float a = 0.5; for (int i = 0; i < 5; i++) { v += a * slNoise(p); p = p * 2.02 + vec3(1.7, 9.2, 3.1); a *= 0.5; } return v; }
void slOrbitCamera(vec2 fragCoord, vec3 target, float dist, out vec3 ro, out vec3 rd) {
    float yaw = 0.6 + iDrag.x * 0.01;
    float pitch = clamp(0.4 + iDrag.y * 0.01, -1.4, 1.4);
    ro = target + vec3(cos(pitch) * sin(yaw), sin(pitch), cos(pitch) * cos(yaw)) * (dist / iZoom);
    vec3 fw = normalize(target - ro);
    vec3 rt = normalize(cross(fw, vec3(0.0, 1.0, 0.0)));
    vec3 up = cross(rt, fw);
    vec2 uv = (fragCoord - 0.5 * iResolution.xy) / iResolution.y;
    rd = normalize(uv.x * rt + uv.y * up + 1.6 * fw);
}
vec3 slSky(vec3 rd, vec3 sun) {
    float h = clamp(rd.y, -0.2, 1.0);
    vec3 sky = mix(vec3(0.62, 0.70, 0.80), vec3(0.16, 0.34, 0.70), pow(max(h, 0.0), 0.6));
    sky = mix(sky, vec3(0.30, 0.28, 0.26), clamp(-h * 5.0, 0.0, 1.0));
    float s = max(dot(rd, sun), 0.0);
    return sky + vec3(1.0, 0.75, 0.45) * (pow(s, 8.0) * 0.25 + pow(s, 600.0) * 8.0);
}
vec3 slTonemap(vec3 c) {
    c = max(c, vec3(0.0));
    c = (c * (2.51 * c + 0.03)) / (c * (2.43 * c + 0.59) + 0.14);
    return pow(clamp(c, 0.0, 1.0), vec3(0.4545));
}
";

const PRELUDE_MAIN: &str = r"
void main() {
    vec2 fragCoord = vec2(gl_FragCoord.x - sliverOrigin.x, sliverOrigin.y + sliverResolution.y - gl_FragCoord.y);
    vec4 color = vec4(0.0, 0.0, 0.0, 1.0);
    mainImage(color, fragCoord);
    vec3 rgb = clamp(color.rgb, 0.0, 1.0);
    if (sliverSrgb > 0.5) {
        rgb = pow(rgb, vec3(2.2));
    }
    vec2 halfSize = sliverResolution * 0.5;
    vec2 q = abs(fragCoord - halfSize) - halfSize + vec2(sliverRadius);
    float corner = length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - sliverRadius;
    sliverOut = vec4(rgb, clamp(0.5 - corner, 0.0, 1.0));
}
";

/// A name the prelude can declare: a GLSL identifier that is not a keyword or builtin we use.
pub fn valid_name(name: &str) -> bool {
    const RESERVED: [&str; 14] = [
        "main", "mainImage", "iTime", "iResolution", "iMouse", "iFrame", "iDrag", "iZoom", "int", "float", "vec2", "vec3", "vec4", "mix",
    ];
    name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !name.starts_with("gl_")
        && !name.starts_with("sliver")
        && !RESERVED.contains(&name)
}

fn prelude(iface: &ShaderInterface) -> String {
    let mut p = format!("{PRELUDE_HEAD}{PRELUDE_LIBRARY}");
    for (i, name) in iface.values.iter().enumerate().take(MAX_VALUES) {
        p.push_str(&format!("float {name}() {{ return sliverValues[{}][{}]; }}\n", i / 4, i % 4));
    }
    for (i, name) in iface.series.iter().enumerate().take(MAX_SERIES) {
        let (slot, lane) = (i / 2, (i % 2) * 2);
        p.push_str(&format!(
            "int {name}_len() {{ return int(sliverSeries[{slot}][{}]); }}\n\
             float {name}(int i) {{ int n = {name}_len(); if (n <= 0) return 0.0; \
             return sliverData[int(sliverSeries[{slot}][{lane}]) + clamp(i, 0, n - 1)]; }}\n",
            lane + 1
        ));
    }
    p
}

/// The full GLSL source and the number of prelude lines before the model's code.
pub fn wrap(code: &str, iface: &ShaderInterface) -> (String, usize) {
    let head = prelude(iface);
    let lines = head.lines().count();
    (format!("{head}{code}\n{PRELUDE_MAIN}"), lines)
}

pub type Compiled = Result<Arc<naga::Module>, String>;

fn gpu_failures() -> &'static Mutex<HashMap<u64, String>> {
    static FAILURES: std::sync::OnceLock<Mutex<HashMap<u64, String>>> = std::sync::OnceLock::new();
    FAILURES.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn record_gpu_failure(key: u64, error: &str) {
    if let Ok(mut f) = gpu_failures().lock() {
        f.insert(key, error.chars().take(300).collect());
    }
}

pub fn gpu_failure(key: u64) -> Option<String> {
    gpu_failures().lock().ok().and_then(|f| f.get(&key).cloned())
}

fn cache() -> &'static Mutex<HashMap<u64, Compiled>> {
    static CACHE: std::sync::OnceLock<Mutex<HashMap<u64, Compiled>>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn source_key(code: &str, iface: &ShaderInterface) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    code.hash(&mut h);
    iface.hash(&mut h);
    h.finish()
}

/// Parses and validates the shader once per source; errors name lines of the model's code.
pub fn compile(code: &str, iface: &ShaderInterface) -> Compiled {
    let key = source_key(code, iface);
    if let Some(hit) = cache().lock().ok().and_then(|c| c.get(&key).cloned()) {
        return hit;
    }
    let result = compile_uncached(code, iface);
    if let Ok(mut c) = cache().lock() {
        if c.len() > 64 {
            c.clear();
        }
        c.insert(key, result.clone());
    }
    result
}

fn compile_uncached(code: &str, iface: &ShaderInterface) -> Compiled {
    if !code.contains("mainImage") {
        return Err("the shader has no `void mainImage(out vec4 fragColor, in vec2 fragCoord)`".to_string());
    }
    let (src, offset) = wrap(code, iface);
    let at = |span: naga::Span| -> String {
        let loc = span.location(&src);
        if loc.line_number as usize > offset {
            format!("line {}: ", loc.line_number as usize - offset)
        } else {
            String::new()
        }
    };
    let mut frontend = naga::front::glsl::Frontend::default();
    let module = frontend
        .parse(&naga::front::glsl::Options::from(naga::ShaderStage::Fragment), &src)
        .map_err(|e| {
            e.errors
                .iter()
                .take(3)
                .map(|err| format!("{}{}", at(err.meta), err.kind))
                .collect::<Vec<_>>()
                .join("; ")
        })?;
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
        .validate(&module)
        .map_err(|e| {
            let place = e.spans().map(|(span, _)| at(*span)).filter(|p| !p.is_empty()).last().unwrap_or_default();
            let inner = e.into_inner();
            let mut text = format!("{place}{inner}");
            let mut cause = std::error::Error::source(&inner);
            while let Some(c) = cause {
                text.push_str(": ");
                text.push_str(&c.to_string());
                cause = c.source();
            }
            text.truncate(400);
            text
        })?;
    Ok(Arc::new(module))
}

/// One shader to draw this frame, before guest instance `at`. Pixel fields are logical: the
/// renderer scales them to the target.
#[derive(Debug, Clone)]
pub struct ShaderDraw {
    pub name: String,
    pub inputs: usize,
    pub series: usize,
    pub reads_pointer: bool,
    pub ray_scene: bool,
    pub at: usize,
    pub key: u64,
    pub module: Arc<naga::Module>,
    pub rect: LayoutBox,
    pub uniform: ShaderUniform,
    pub data: Vec<f32>,
}

pub fn shader_name(node: &UiNode, state: &ReactiveStateStore) -> String {
    node.named_or_arg("name", 0).map(|p| state.resolve_text(p)).unwrap_or_default()
}

fn map_names(node: &UiNode, key: &str, max: usize) -> Vec<String> {
    match node.named_props.get(key) {
        Some(PropValue::Map(m)) => m.keys().filter(|k| valid_name(k)).take(max).cloned().collect(),
        _ => Vec::new(),
    }
}

/// The scalars (`inputs`) and series (`series`) a widget gives its shader, in a stable order.
pub fn interface_of(node: &UiNode) -> ShaderInterface {
    ShaderInterface { values: map_names(node, "inputs", MAX_VALUES), series: map_names(node, "series", MAX_SERIES) }
}

pub fn invalid_names(node: &UiNode) -> Vec<String> {
    ["inputs", "series"]
        .iter()
        .filter_map(|key| match node.named_props.get(*key) {
            Some(PropValue::Map(m)) => Some(m.keys().filter(|k| !valid_name(k)).cloned().collect::<Vec<_>>()),
            _ => None,
        })
        .flatten()
        .collect()
}

fn number(v: &Value) -> f32 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0) as f32,
        Value::Bool(b) => f32::from(u8::from(*b)),
        Value::String(s) => s.trim().trim_end_matches('%').parse().unwrap_or(0.0),
        _ => 0.0,
    }
    .clamp(-1.0e30, 1.0e30)
}

fn input(node: &UiNode, state: &ReactiveStateStore, key: &str, name: &str) -> Value {
    match node.named_props.get(key) {
        Some(PropValue::Map(m)) => m.get(name).map(|p| state.resolve_prop(p)).unwrap_or(Value::Null),
        _ => Value::Null,
    }
}

/// Draws the frame of a `Shader` widget and returns the shader to draw in it, or writes in the
/// box why there is none.
pub fn emit_shader_widget(
    node: &UiNode,
    shaders: &BTreeMap<String, ShaderDef>,
    chrome: &TrustedHostChromeState,
    state: &ReactiveStateStore,
    b: LayoutBox,
    atlas: &mut GlyphAtlas,
    out: &mut Vec<GpuInstance>,
    colors: ([f32; 4], [f32; 4], [f32; 4], [f32; 4]),
) -> Option<ShaderDraw> {
    let (fill_top, fill_bottom, border, note) = colors;
    out.push(GpuInstance::sdf_rect(b.x, b.y, b.width, b.height, 10.0, fill_top, fill_bottom, 1.0, border));
    let name = shader_name(node, state);
    let iface = interface_of(node);
    let compiled = match shaders.get(&name) {
        Some(def) => compile(&def.code, &iface).map(|m| (m, source_key(&def.code, &iface))),
        None => Err(format!("no `@shader {name}`")),
    };
    let code = shaders.get(&name).map_or("", |d| d.code.as_str());
    let reads_pointer = ["iMouse", "iDrag", "iZoom", "slOrbitCamera"].iter().any(|k| code.contains(k));
    let ray_scene = code.contains("slOrbitCamera") || (has_word(code, "ro") && has_word(code, "rd"));
    let (module, key) = match compiled {
        Ok(ok) => ok,
        // `root` streams before the `@shader` block: the box waits for it, it is not an error yet
        Err(_) if chrome.stream_active && !shaders.contains_key(&name) => {
            let msg = "Writing the scene…";
            let w = atlas.measure_width(msg, 14.0, FontFamily::SansRegular);
            let y = b.y + (b.height * 0.5 - 10.0).max(12.0);
            emit_text(out, atlas, msg, b.x + ((b.width - w) * 0.5).max(14.0), y, 14.0, b.width - 28.0, FontFamily::SansRegular, note);
            let seg = (b.width * 0.25).max(60.0);
            let x = b.x + (chrome.stream_secs * 0.35).fract() * (b.width + seg) - seg;
            let (x0, x1) = (x.max(b.x + 10.0), (x + seg).min(b.x + b.width - 10.0));
            if x1 > x0 {
                out.push(GpuInstance::sdf_rect(x0, y + 26.0, x1 - x0, 2.0, 1.0, note, note, 0.0, note));
            }
            return None;
        }
        Err(e) => {
            let text: String = format!("Shader: {e}").chars().take(160).collect();
            emit_text(out, atlas, &text, b.x + 14.0, b.y + 12.0, 12.5, b.width - 28.0, FontFamily::Mono, note);
            return None;
        }
    };

    let mut uniform = ShaderUniform::default();
    for (i, n) in iface.values.iter().enumerate() {
        uniform.values[i / 4][i % 4] = number(&input(node, state, "inputs", n));
    }
    let mut data = Vec::new();
    for (i, n) in iface.series.iter().enumerate() {
        let values: Vec<f32> = match input(node, state, "series", n) {
            Value::Array(items) => items.iter().map(number).collect(),
            other if !other.is_null() => vec![number(&other)],
            _ => Vec::new(),
        };
        let room = MAX_SERIES_FLOATS.saturating_sub(data.len());
        let take = values.len().min(room).min(4096);
        // Keep the newest values of a long series.
        let start = values.len() - take;
        let (slot, lane) = (i / 2, (i % 2) * 2);
        uniform.series[slot][lane] = data.len() as u32;
        uniform.series[slot][lane + 1] = take as u32;
        data.extend_from_slice(&values[start..]);
    }

    let rect = LayoutBox { x: b.x + 1.0, y: b.y + 1.0, width: (b.width - 2.0).max(1.0), height: (b.height - 2.0).max(1.0) };
    let pointer = chrome.shader_pointer.get(&name).copied().unwrap_or_default();
    uniform.resolution = [rect.width, rect.height];
    uniform.origin = [rect.x, rect.y];
    uniform.time = chrome.shader_time;
    uniform.frame = (chrome.shader_time * 60.0).floor();
    uniform.radius = 9.0;
    uniform.mouse = [pointer.x, pointer.y, f32::from(u8::from(pointer.pressed)), 0.0];
    uniform.view = [pointer.drag_x, pointer.drag_y, pointer.zoom, 0.0];

    let draw = ShaderDraw {
        name,
        inputs: iface.values.len(),
        series: iface.series.len(),
        reads_pointer,
        ray_scene,
        at: out.len(),
        key,
        module,
        rect,
        uniform,
        data,
    };
    if let Some(PropValue::StatePointer(_)) | Some(PropValue::List(_)) = node.named_props.get("overlay") {
        let commands = node.named_props.get("overlay").map(|p| state.resolve_prop(p)).unwrap_or(Value::Null);
        let view = node.named_props.get("view").map(|p| state.resolve_prop(p));
        crate::canvas::emit_overlay(&commands, rect, view.as_ref(), atlas, out);
    }
    Some(draw)
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShaderProbe {
    pub name: String,
    pub flat: bool,
    pub no_shape: bool,
    pub ignores_data: bool,
    pub ignores_pointer: bool,
    /// GPU time of one frame of this shader for a million pixels
    pub ms_per_mpx: f32,
}

pub fn with_other_data(d: &ShaderDraw) -> ShaderDraw {
    let mut o = d.clone();
    for i in 0..d.inputs {
        let v = &mut o.uniform.values[i / 4][i % 4];
        *v = *v * 1.7 + 25.0;
    }
    let mut data = Vec::new();
    for i in 0..d.series {
        let (slot, lane) = (i / 2, (i % 2) * 2);
        let (start, len) = (d.uniform.series[slot][lane] as usize, d.uniform.series[slot][lane + 1] as usize);
        let values: Vec<f32> = if len == 0 {
            (0..16).map(|k| 20.0 + 4.0 * k as f32).collect()
        } else {
            d.data[start..start + len].iter().map(|v| v * 1.7 + 25.0).collect()
        };
        o.uniform.series[slot][lane] = data.len() as u32;
        o.uniform.series[slot][lane + 1] = values.len() as u32;
        data.extend(values);
    }
    o.data = data;
    o
}

pub fn with_other_pointer(d: &ShaderDraw) -> ShaderDraw {
    let mut o = d.clone();
    o.uniform.view = [d.uniform.view[0] + 160.0, d.uniform.view[1] + 90.0, d.uniform.view[2] * 1.6, 0.0];
    o.uniform.mouse = [d.rect.width * 0.3, d.rect.height * 0.65, 1.0, 0.0];
    o
}

fn has_word(code: &str, word: &str) -> bool {
    let ident = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    code.match_indices(word)
        .any(|(i, _)| !ident(code[..i].chars().next_back()) && !ident(code[i + word.len()..].chars().next()))
}

pub fn edge_count(rgba: &[u8], width: u32, height: u32, rect: LayoutBox, top: f32) -> u32 {
    let x0 = (rect.x + 12.0).max(0.0) as u32;
    let y0 = (rect.y + 12.0).max(top) as u32;
    let x1 = ((rect.x + rect.width - 15.0).max(0.0) as u32).min(width.saturating_sub(3));
    let y1 = ((rect.y + rect.height - 15.0).max(0.0) as u32).min(height.saturating_sub(3));
    let at = |x: u32, y: u32| ((y * width + x) * 4) as usize;
    let mut edges = 0;
    for y in (y0..y1).step_by(3) {
        for x in (x0..x1).step_by(3) {
            let (i, r, d) = (at(x, y), at(x + 3, y), at(x, y + 3));
            if (0..3).any(|c| rgba[i + c].abs_diff(rgba[r + c]) > 24 || rgba[i + c].abs_diff(rgba[d + c]) > 24) {
                edges += 1;
            }
        }
    }
    edges
}

pub fn changed_share(a: &[u8], b: &[u8], width: u32, height: u32, rect: LayoutBox, top: f32) -> f32 {
    let x0 = (rect.x + 12.0).max(0.0) as u32;
    let y0 = (rect.y + 12.0).max(top) as u32;
    let x1 = ((rect.x + rect.width - 12.0).max(0.0) as u32).min(width);
    let y1 = ((rect.y + rect.height - 12.0).max(0.0) as u32).min(height);
    let (mut seen, mut changed) = (0u32, 0u32);
    for y in (y0..y1).step_by(3) {
        for x in (x0..x1).step_by(3) {
            let i = ((y * width + x) * 4) as usize;
            seen += 1;
            if (0..3).any(|c| a[i + c].abs_diff(b[i + c]) > 10) {
                changed += 1;
            }
        }
    }
    if seen == 0 { 1.0 } else { changed as f32 / seen as f32 }
}

/// True when the pixels of `rect` (inset from its rounded corners) hold one color: the shader
/// ignores its inputs, returns a constant or draws nothing visible.
pub fn is_flat(rgba: &[u8], width: u32, height: u32, rect: LayoutBox, top: f32) -> bool {
    let x0 = (rect.x + 12.0).max(0.0) as u32;
    let y0 = (rect.y + 12.0).max(top) as u32;
    let x1 = ((rect.x + rect.width - 12.0).max(0.0) as u32).min(width);
    let y1 = ((rect.y + rect.height - 12.0).max(0.0) as u32).min(height);
    if x1 <= x0 + 8 || y1 <= y0 + 8 {
        return false;
    }
    let (mut lo, mut hi) = ([255u8; 3], [0u8; 3]);
    for y in (y0..y1).step_by(3) {
        for x in (x0..x1).step_by(3) {
            let i = ((y * width + x) * 4) as usize;
            for c in 0..3 {
                lo[c] = lo[c].min(rgba[i + c]);
                hi[c] = hi[c].max(rgba[i + c]);
            }
        }
    }
    (0..3).all(|c| hi[c].saturating_sub(lo[c]) < 6)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn iface() -> ShaderInterface {
        ShaderInterface { values: vec!["cpu".into()], series: vec!["cores".into()] }
    }

    #[test]
    fn a_shadertoy_image_compiles_with_its_inputs() {
        let code = "void mainImage(out vec4 fragColor, in vec2 fragCoord) {\n\
            vec2 uv = fragCoord / iResolution.xy;\n\
            float c = 0.0;\n\
            for (int i = 0; i < cores_len(); i++) { c += cores(i); }\n\
            fragColor = vec4(uv, cpu() / 100.0 + 0.1 * sin(iTime) + c * 0.0, 1.0);\n}";
        assert!(compile(code, &iface()).is_ok(), "{:?}", compile(code, &iface()).err());
    }

    #[test]
    fn the_catalog_example_compiles() {
        let prompt = sliver_ui_dsl::frozen_system_prompt_prefix();
        let start = prompt.find("@shader scene = \"\"\"\n").expect("example shader") + "@shader scene = \"\"\"\n".len();
        let code = &prompt[start..start + prompt[start..].find("\"\"\"").unwrap()];
        assert!(compile(code, &ShaderInterface::default()).is_ok(), "{:?}", compile(code, &ShaderInterface::default()).err());
    }

    #[test]
    fn every_helper_compiles_from_the_models_code() {
        let code = "float map(vec3 p) {\n\
            float d = slPyramid(p, 1.0, 1.4) + slCone(p, 0.5, 1.2) + slTorus(p, 0.5, 0.1) + slCylinder(p, 0.4, 0.3);\n\
            d += slCapsule(p, vec3(0.0), vec3(1.0), 0.2) + slOctahedron(p, 0.5) + slRoundBox(p, vec3(0.3), 0.05);\n\
            p.xz = slRot(0.5) * p.xz;\n\
            return slSmoothUnion(d, slSphere(p, 0.5 + slFbm(p) + slNoise(p)), 0.2) + slBox(p, vec3(0.3));\n\
        }\n\
        void mainImage(out vec4 fragColor, in vec2 fragCoord) {\n\
            vec3 ro;\n\
            vec3 rd;\n\
            slOrbitCamera(fragCoord, vec3(0.0), 5.0, ro, rd);\n\
            fragColor = vec4(vec3(map(ro + rd)), 1.0);\n\
        }";
        assert!(compile(code, &ShaderInterface::default()).is_ok(), "{:?}", compile(code, &ShaderInterface::default()).err());
    }

    #[test]
    fn an_error_names_the_line_of_the_models_code() {
        let code = "void mainImage(out vec4 fragColor, in vec2 fragCoord) {\n    fragColor = vec4(undefined_thing, 1.0);\n}";
        let err = compile(code, &iface()).unwrap_err();
        assert!(err.starts_with("line 2:"), "{err}");
    }
}
