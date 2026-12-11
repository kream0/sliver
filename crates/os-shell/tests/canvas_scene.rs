//! A 3D wireframe drawn on a `Canvas2D` through the real runtime: a multi-line `@compute` builds
//! the canvas commands, a drag action rotates the scene without an undo step, and the `@every`
//! timer is registered as a script action. The 3D example of the system prompt is a `Shader`.

use serde_json::{Value, json};
use sliver_os_shell::SliverRuntime;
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
