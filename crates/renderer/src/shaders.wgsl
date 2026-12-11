struct ViewportUniform {
    screen_size: vec2<f32>,
    _pad: vec2<f32>,
};

@group(0) @binding(0)
var<uniform> viewport: ViewportUniform;

@group(0) @binding(1)
var glyph_tex: texture_2d<f32>;

@group(0) @binding(2)
var glyph_sampler: sampler;

struct InstanceInput {
    // mode 0 & 1: (x, y, w, h) in pixels
    // mode 2 (vector line): (x0, y0, x1, y1) in pixels
    // mode 3 (triangle): (ax, ay, bx, by); border_color = (cx, cy, outline edge mask, 0)
    @location(0) rect: vec4<f32>,
    @location(1) color_top: vec4<f32>,
    @location(2) color_bottom: vec4<f32>,
    @location(3) border_color: vec4<f32>,
    // uv_rect: (u0, v0, u1, v1) in [0..1]
    @location(4) uv_rect: vec4<f32>,
    // params: (corner_radius_or_thickness, border_width, mode, glow)
    @location(5) params: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) pixel_pos: vec2<f32>,
    @location(1) rect: vec4<f32>,
    @location(2) color_top: vec4<f32>,
    @location(3) color_bottom: vec4<f32>,
    @location(4) border_color: vec4<f32>,
    @location(5) uv: vec2<f32>,
    @location(6) params: vec4<f32>,
};

@vertex
fn vs_main(
    @builtin(vertex_index) vertex_idx: u32,
    inst: InstanceInput,
) -> VertexOutput {
    var quad = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 1.0),
    );
    let corner = quad[vertex_idx];
    let mode = i32(inst.params.z + 0.5);

    var box_min: vec2<f32>;
    var box_size: vec2<f32>;

    if (mode == 2) {
        // Analytic vector segment bounding box expanded by stroke thickness + 2px AA
        let p0 = inst.rect.xy;
        let p1 = inst.rect.zw;
        let pad = inst.params.x + 2.5;
        box_min = min(p0, p1) - vec2<f32>(pad, pad);
        let box_max = max(p0, p1) + vec2<f32>(pad, pad);
        box_size = max(box_max - box_min, vec2<f32>(1.0, 1.0));
    } else if (mode == 3) {
        let a = inst.rect.xy;
        let b = inst.rect.zw;
        let c = inst.border_color.xy;
        box_min = min(min(a, b), c) - vec2<f32>(1.5, 1.5);
        let box_max = max(max(a, b), c) + vec2<f32>(1.5, 1.5);
        box_size = max(box_max - box_min, vec2<f32>(1.0, 1.0));
    } else {
        let aa_pad = select(0.0, 1.5, mode == 0);
        box_min = inst.rect.xy - vec2<f32>(aa_pad, aa_pad);
        box_size = inst.rect.zw + vec2<f32>(aa_pad * 2.0, aa_pad * 2.0);
    }

    let px = box_min + corner * box_size;
    let ndc = vec2<f32>(
        (px.x / viewport.screen_size.x) * 2.0 - 1.0,
        1.0 - (px.y / viewport.screen_size.y) * 2.0,
    );

    var out: VertexOutput;
    out.clip_pos = vec4<f32>(ndc, 0.0, 1.0);
    out.pixel_pos = px;
    out.rect = inst.rect;
    out.color_top = inst.color_top;
    out.color_bottom = inst.color_bottom;
    out.border_color = inst.border_color;
    out.uv = mix(inst.uv_rect.xy, inst.uv_rect.zw, corner);
    out.params = inst.params;
    return out;
}

fn sdf_rounded_box(p: vec2<f32>, half_size: vec2<f32>, r: f32) -> f32 {
    let clamped_r = min(r, min(half_size.x, half_size.y));
    let q = abs(p) - half_size + vec2<f32>(clamped_r, clamped_r);
    return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - clamped_r;
}

fn sdf_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let denom = max(dot(ba, ba), 0.0001);
    let h = clamp(dot(pa, ba) / denom, 0.0, 1.0);
    return length(pa - ba * h);
}

// Coverage of one triangle edge, `s` = winding: outline edges fade over one pixel, inner cuts
// are hard so neighbouring triangles meet without a seam.
fn tri_edge(p: vec2<f32>, p0: vec2<f32>, p1: vec2<f32>, s: f32, soft: bool) -> f32 {
    let e = p1 - p0;
    let d = s * (e.x * (p.y - p0.y) - e.y * (p.x - p0.x)) / max(length(e), 0.0001);
    if (soft) {
        return clamp(d + 0.5, 0.0, 1.0);
    }
    return select(0.0, 1.0, d >= 0.0);
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let mode = i32(in.params.z + 0.5);

    // Mode 3: one triangle of a filled polygon
    if (mode == 3) {
        let a = in.rect.xy;
        let b = in.rect.zw;
        let c = in.border_color.xy;
        let mask = u32(in.border_color.z + 0.5);
        let s = select(-1.0, 1.0, (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x) > 0.0);
        let cov = min(
            min(tri_edge(in.pixel_pos, a, b, s, (mask & 1u) != 0u), tri_edge(in.pixel_pos, b, c, s, (mask & 2u) != 0u)),
            tri_edge(in.pixel_pos, c, a, s, (mask & 4u) != 0u),
        );
        if (cov <= 0.001) {
            discard;
        }
        return vec4<f32>(in.color_top.rgb, in.color_top.a * cov);
    }

    // Mode 1: Subpixel-antialiased GPU Glyph Atlas sample
    if (mode == 1) {
        let cov = textureSample(glyph_tex, glyph_sampler, in.uv).r;
        // Light text on the dark theme looks thin and soft without hinting: its edge pixels get
        // more coverage, as macOS font smoothing does. Dark text keeps a lighter boost.
        let c = clamp(cov, 0.0, 1.0);
        let lum = dot(in.color_top.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        let k = mix(0.2, 0.9, lum);
        let boosted = c * (k + 1.0) / (c * k + 1.0);
        return vec4<f32>(in.color_top.rgb, in.color_top.a * boosted);
    }

    // Mode 2: Analytic anti-aliased vector line / capsule segment
    if (mode == 2) {
        let half_w = max(in.params.x * 0.5, 0.65);
        let d = sdf_segment(in.pixel_pos, in.rect.xy, in.rect.zw) - half_w;
        let alpha = 1.0 - smoothstep(-0.7, 0.85, d);
        return vec4<f32>(in.color_top.rgb, in.color_top.a * alpha);
    }

    // Mode 0: Analytic SDF Rounded Surface with vertical gradient & crisp hairline border
    let half_size = in.rect.zw * 0.5;
    let center = in.rect.xy + half_size;
    let rel = in.pixel_pos - center;
    let dist = sdf_rounded_box(rel, half_size, in.params.x);

    let outer_alpha = 1.0 - smoothstep(-0.65, 0.65, dist);
    if (outer_alpha <= 0.001) {
        discard;
    }

    let grad_t = clamp((in.pixel_pos.y - in.rect.y) / max(in.rect.w, 1.0), 0.0, 1.0);
    let fill = mix(in.color_top, in.color_bottom, grad_t);

    let bw = in.params.y;
    if (bw > 0.05) {
        let inner_dist = dist + bw;
        let border_mix = smoothstep(-0.65, 0.65, inner_dist);
        let rgb = mix(fill.rgb, in.border_color.rgb, border_mix * in.border_color.a);
        let a = mix(fill.a, max(fill.a, in.border_color.a), border_mix);
        return vec4<f32>(rgb, a * outer_alpha);
    }

    return vec4<f32>(fill.rgb, fill.a * outer_alpha);
}
