//! The 3D example of the system prompt through the real runtime: a multi-line `@compute` builds
//! the canvas commands, a drag action rotates the scene without an undo step, and the `@every`
//! timer is registered as a script action.

use serde_json::{Value, json};
use sliver_os_shell::SliverRuntime;
use sliver_ui_dsl::frozen_system_prompt_prefix;

fn cube_example() -> String {
    let prompt = frozen_system_prompt_prefix();
    let body = prompt
        .split("## Example: 3D object rotated with the mouse\n")
        .nth(1)
        .expect("the prompt has the 3D example");
    body.split("\n\n").next().unwrap().to_string()
}

fn first_line(rt: &SliverRuntime) -> Value {
    rt.host.state.get("scene").and_then(|s| s.get(0)).cloned().unwrap_or(Value::Null)
}

#[test]
fn prompt_3d_example_draws_and_rotates() {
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
