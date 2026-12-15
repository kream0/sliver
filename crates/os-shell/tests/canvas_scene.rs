//! A 3D wireframe drawn on a `Canvas2D` through the real runtime: a multi-line `@compute` builds
//! the canvas commands, a drag action rotates the scene without an undo step, and the `@every`
//! timer is registered as a script action. The 3D example of the system prompt is a `Shader`.

use serde_json::{Value, json};
use sliver_os_shell::{DeploymentMode, HeadlessGpuSurfaceHost, SliverRuntime};
use sliver_ui_dsl::frozen_system_prompt_prefix;

const CUBE_LINES: &str = r##"@meta { title: "Cube viewer" }
@state { yaw: 0.6, pitch: 0.4, zoom: 1, spin: false }
@compute scene = (() => {
const cy = Math.cos($yaw), sy = Math.sin($yaw), cp = Math.cos($pitch), sp = Math.sin($pitch);
const proj = ([x, y, z]) => { const x1 = x * cy + z * sy, z1 = z * cy - x * sy; const y2 = y * cp + z1 * sp, z2 = z1 * cp - y * sp; const s = 400 * $zoom / (4 + z2); return [400 + x1 * s, 230 - y2 * s, z2]; };
const v = [[-1,-1,-1],[1,-1,-1],[1,1,-1],[-1,1,-1],[-1,-1,1],[1,-1,1],[1,1,1],[-1,1,1]].map(proj);
const edges = [[0,1],[1,2],[2,3],[3,0],[4,5],[5,6],[6,7],[7,4],[0,4],[1,5],[2,6],[3,7]];
return edges.map(([a, b]) => ({ type: "line", x1: v[a][0], y1: v[a][1], x2: v[b][0], y2: v[b][1], lineWidth: 2, stroke: v[a][2] + v[b][2] > 0 ? "#33507a" : "#5cc8ff" }));
})()
@action orbit(e) = $yaw = $yaw + e.dx * 0.01, $pitch = Math.max(-1.5, Math.min(1.5, $pitch + e.dy * 0.01))
@action zoom_by(e) = $zoom = Math.max(0.3, Math.min(4, $zoom * (1 + e.delta * 0.002)))
@action reset() = $yaw = 0.6, $pitch = 0.4, $zoom = 1
@every 33 = if ($spin) $yaw = $yaw + 0.02
root = Stack(children: [toolbar, Canvas2D(commands: $scene, height: 460, view: [800, 460], on_drag: @orbit, on_wheel: @zoom_by)], gap: 12)
toolbar = Stack(children: [Toggle(binding: $spin, label: "Auto-rotate"), Slider(binding: $zoom, min: 0.3, max: 4, label: "Zoom"), Button("Reset view", @reset, "ghost")], dir: "row", gap: 12)\n
"##;

fn cube_example() -> String {
    CUBE_LINES.to_string()
}

fn first_line(rt: &SliverRuntime) -> Value {
    rt.host.state.get("scene").and_then(|s| s.get(0)).cloned().unwrap_or(Value::Null)
}

#[test]
fn canvas_wireframe_draws_and_rotates() {
    let mut rt = SliverRuntime::boot_in_memory().expect("boot runtime");
    rt.load_openui_document(&cube_example());

    let scene = rt.host.state.get("scene").cloned().expect("scene compute ran");
    let lines = scene.as_array().expect("scene is a list");
    assert_eq!(lines.len(), 12, "a cube has 12 edges");
    assert_eq!(lines[0]["type"], json!("line"));
    for k in ["x1", "y1", "x2", "y2"] {
        let v = lines[0][k].as_f64().expect("numeric coordinate");
        assert!(v.is_finite() && (0.0..=800.0).contains(&v), "{k} = {v} inside the view box");
    }

    let before = first_line(&rt);
    let yaw0 = rt.host.state.get("yaw").and_then(Value::as_f64).unwrap();
    assert!(rt
        .run_transient_action("orbit", &json!({ "x": 400, "y": 230, "dx": 30, "dy": -10 }))
        .expect("orbit runs"));
    let yaw1 = rt.host.state.get("yaw").and_then(Value::as_f64).unwrap();
    assert!((yaw1 - yaw0 - 0.3).abs() < 1e-9, "dx 30 turns the yaw by 0.3 rad");
    assert_ne!(first_line(&rt), before, "the scene follows the drag");
    // A drag is not an undo step.
    assert!(rt.host.state.undo(&mut rt.host.parser.arena).is_none());

    // The wheel zooms in for a positive delta.
    rt.run_transient_action("zoom_by", &json!({ "delta": 100 })).expect("zoom_by runs");
    let zoom = rt.host.state.get("zoom").and_then(Value::as_f64).unwrap();
    assert!((zoom - 1.2).abs() < 1e-9, "zoom = {zoom}");

    // The timer is a script action; it only turns the scene while `spin` is on.
    assert_eq!(rt.host.arena().timers.get("__every_33"), Some(&33));
    rt.run_transient_action("__every_33", &json!({ "dt": 0.033 })).expect("timer runs");
    assert_eq!(rt.host.state.get("yaw").and_then(Value::as_f64), Some(yaw1));
    rt.host.state.set("spin", json!(true), &mut rt.host.parser.arena, false);
    rt.run_transient_action("__every_33", &json!({ "dt": 0.033 })).expect("timer runs");
    let yaw2 = rt.host.state.get("yaw").and_then(Value::as_f64).unwrap();
    assert!((yaw2 - yaw1 - 0.02).abs() < 1e-9);
}

#[test]
fn prompt_3d_example_is_a_shader_without_problems() {
    let prompt = frozen_system_prompt_prefix();
    let body = prompt
        .split("## Example: 3D object rotated with the mouse\n")
        .nth(1)
        .expect("the prompt has the 3D example");
    let example = body.split("\n\n").next().unwrap();
    let mut rt = SliverRuntime::boot_in_memory().expect("boot runtime");
    rt.load_openui_document(example);
    assert!(rt.host.arena().shaders.contains_key("scene"));
    assert!(rt.host.arena().nodes.values().any(|n| n.kind == sliver_ui_dsl::WidgetKind::Shader));
    assert_eq!(rt.workspace_problems(), Vec::<String>::new());
}

fn pixel_problems(doc: &str) -> Vec<String> {
    let mut rt = SliverRuntime::boot_in_memory().expect("boot runtime");
    rt.load_openui_document(doc);
    rt.host.chrome.shader_time = 2.0;
    let mut gpu = HeadlessGpuSurfaceHost::new(1280, 720, DeploymentMode::HeadlessGpuAppliance).expect("gpu");
    rt.shader_probe_problems(&mut gpu.renderer, 1280, 720)
}

const LIVE_SHADER: &str = r#"@state { cpu: 40 }
@shader a = """
void mainImage(out vec4 c, in vec2 p) {
    vec2 uv = p / iResolution.xy;
    float r = length(uv - 0.5 - iDrag / iResolution.xy) - cpu() / 300.0;
    c = vec4(vec3(smoothstep(0.01, 0.0, r)), 1.0);
}
"""
"#;

#[test]
fn shader_pixels_follow_the_data_and_the_mouse() {
    let doc = format!("{LIVE_SHADER}root = Stack(children: [Shader(name: \"a\", inputs: {{cpu: $cpu}}, height: 300)])\n");
    assert_eq!(pixel_problems(&doc), Vec::<String>::new());
}

#[test]
fn a_shader_that_ignores_its_data_and_the_mouse_is_reported_even_below_the_fold() {
    let deaf = LIVE_SHADER.replace("- cpu() / 300.0", "- 0.1 + cpu() * 0.0").replace("iDrag / iResolution.xy", "iDrag * 0.0");
    let texts = (0..40).map(|i| format!("Text(\"Line {i}\")")).collect::<Vec<_>>().join(", ");
    let doc = format!("{deaf}root = Stack(children: [{texts}, Shader(name: \"a\", inputs: {{cpu: $cpu}}, height: 300)])\n");
    let problems = pixel_problems(&doc);
    assert!(problems.iter().any(|p| p.contains("pixels do not change when their values change")), "{problems:?}");
    assert!(problems.iter().any(|p| p.contains("a drag or the wheel does not change")), "{problems:?}");
}

#[test]
fn a_camera_inside_a_repeated_grid_shows_no_object() {
    let doc = r#"@shader g = """
float map(vec3 p) { vec3 q = (fract(p * 8.0) - 0.5) / 8.0; return slBox(q, vec3(0.03)); }
void mainImage(out vec4 c, in vec2 p) {
    vec3 ro;
    vec3 rd;
    slOrbitCamera(p, vec3(0.0), 5.0, ro, rd);
    float t = 0.0;
    vec3 col = mix(vec3(0.1, 0.1, 0.3), vec3(0.5, 0.4, 0.7), p.x / iResolution.x);
    for (int i = 0; i < 64; i++) { float d = map(ro + rd * t); if (d < 0.001) { break; } t += d; }
    c = vec4(col + 0.0 * t, 1.0);
}
"""
root = Stack(children: [Shader(name: "g", height: 400)])
"#;
    let problems = pixel_problems(doc);
    assert!(problems.iter().any(|p| p.contains("shows no object")), "{problems:?}");
}


#[test]
fn the_idle_bar_shows_the_question_and_the_follow_ups_that_fit() {
    let mut rt = SliverRuntime::boot_in_memory().expect("boot runtime");
    rt.load_openui_document("@meta { title: \"3D Car Game\", ask: \"Open road is in — add traffic to dodge or add ramps and jumps?\", next: [\"Add traffic to dodge\", \"Add a night mode with headlights\", \"Add ramps and jumps\", \"Add a lap timer\"] }\nroot = Stack(children: [Text(\"x\")])\n");
    let meta = rt.host.arena().meta.clone();
    assert_eq!(meta.next.len(), 4);
    rt.host.chrome.suggestions = meta.next;
    rt.host.chrome.ask = meta.ask.unwrap_or_default();
    rt.host.chrome.target_label = "Edit · 3D Car Game · v1".into();
    let (w, h) = (1111u32, 700u32);
    let mut gpu = HeadlessGpuSurfaceHost::new(w, h, DeploymentMode::HeadlessGpuAppliance).expect("gpu");
    let bar = sliver_renderer::layout::host_command_bar_rect(w as f32);
    let s = sliver_renderer::field::bar_suggestions(&rt.host.chrome, &mut gpu.renderer.atlas, bar).expect("suggestions");
    assert!(s.chips.len() >= 3, "{}", s.chips.len());
    assert!(s.label.starts_with("Open road"), "{}", s.label);
    let last = s.chips.last().unwrap().0;
    assert!(last.x + last.width <= bar.x + bar.width);
    rt.host.chrome.command_focused = true;
    assert!(sliver_renderer::field::bar_suggestions(&rt.host.chrome, &mut gpu.renderer.atlas, bar).is_none());
    rt.host.chrome.command_focused = false;
    // an alert keeps the bar for itself
    rt.host.chrome.status_alert = 2;
    assert!(sliver_renderer::field::bar_suggestions(&rt.host.chrome, &mut gpu.renderer.atlas, bar).is_none());
    rt.host.chrome.status_alert = 0;
    if let Some(out) = std::env::var_os("SLIVER_TEST_PNG") {
        gpu.export_png(&mut rt.host, &out).expect("png");
        rt.host.chrome.stream_active = true;
        rt.host.chrome.stream_round = "Full version (round 1 of 4)".into();
        rt.host.chrome.stream_secs = 23.0;
        rt.host.chrome.stream_thought = "The draft has the road and the car. I will add wheels, headlights and soft shadows, then make the blocks look like trucks".into();
        let mut thinking = std::path::PathBuf::from(&out);
        thinking.set_extension("thinking.png");
        gpu.export_png(&mut rt.host, &thinking).expect("png");
    }
}

#[test]
fn a_meta_line_without_follow_ups_clears_the_old_ones() {
    let mut rt = SliverRuntime::boot_in_memory().expect("boot runtime");
    rt.load_openui_document("@meta { title: \"A\", ask: \"Which one?\", next: [\"Do b\"] }\nroot = Stack(children: [Text(\"x\")])\n");
    assert_eq!(rt.host.arena().meta.next, vec!["Do b".to_string()]);
    rt.host.ingest_stream_chunk("@meta { title: \"B\" }\n");
    rt.host.finalize_stream();
    let meta = &rt.host.arena().meta;
    assert_eq!(meta.title.as_deref(), Some("B"));
    assert!(meta.next.is_empty() && meta.ask.is_none());
}

#[test]
fn a_shader_box_waits_for_its_code_while_the_answer_streams() {
    let mut rt = SliverRuntime::boot_in_memory().expect("boot runtime");
    rt.load_openui_document("root = Stack(children: [Shader(name: \"road\", height: 300)])\n");
    rt.host.chrome.stream_active = true;
    rt.host.chrome.stream_secs = 2.0;
    let mut gpu = HeadlessGpuSurfaceHost::new(900, 500, DeploymentMode::HeadlessGpuAppliance).expect("gpu");
    let dir = std::env::var_os("SLIVER_TEST_PNG").map_or_else(std::env::temp_dir, |p| std::path::PathBuf::from(p).with_file_name(""));
    let out = dir.join("sliver-shader-waiting.png");
    gpu.export_png(&mut rt.host, &out).expect("png");
    assert!(std::fs::metadata(&out).is_ok_and(|m| m.len() > 0));
}
