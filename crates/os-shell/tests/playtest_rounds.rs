use sliver_os_shell::build::{BuildLoop, BuildReport, Step, report};
use sliver_os_shell::playtest::playtest;
use sliver_os_shell::{DeploymentMode, HeadlessGpuSurfaceHost, SliverRuntime};

fn catalog_game() -> String {
    let prompt = sliver_ui_dsl::frozen_system_prompt_prefix();
    let start = prompt.find("## Example: a game played with the keys\n").expect("game example");
    let body = &prompt[start..];
    let body = &body[body.find('\n').unwrap() + 1..];
    let end = body.find("\n## ").unwrap_or(body.len());
    body[..end].trim().to_string()
}

#[test]
fn the_catalog_game_plays_with_the_keys_and_shows_its_objects() {
    let src = catalog_game();
    let (play, mut rt) = playtest(&src).expect("playtest");
    assert!(play.failures.is_empty(), "{:?}", play.failures);
    let left = play.facts.iter().find(|f| f.starts_with("Key ArrowLeft")).expect("ArrowLeft tested");
    assert!(left.contains("`x`"), "{left}");
    assert!(rt.workspace_problems().is_empty(), "{:?}", rt.workspace_problems());
    let mut gpu = HeadlessGpuSurfaceHost::new(1280, 720, DeploymentMode::HeadlessGpuAppliance).expect("gpu");
    let pixels = rt.shader_probe(&mut gpu.renderer, 1280, 720).expect("probe ran");
    assert!(pixels.is_empty(), "{pixels:?}");
}

const DEAD_GAME: &str = r#"@meta { title: "Car" }
@state { lane: 0, running: false }
@action start() = $running = true
@action steer(dx) = $lane = $lane + dx
root = Stack(children: [Button("Start", @start), Button("Left", @steer), Text($lane)])
"#;

#[test]
fn a_game_without_a_loop_and_with_a_button_argument_is_reported() {
    let (play, rt) = playtest(DEAD_GAME).expect("playtest");
    assert!(play.failures.iter().any(|f| f.contains("nothing moves over time")), "{:?}", play.failures);
    assert!(
        rt.workspace_problems().iter().any(|p| p.contains("`@steer`, which takes `dx`")),
        "{:?}",
        rt.workspace_problems()
    );
}

#[test]
fn a_game_whose_keys_change_nothing_is_reported() {
    let src = r#"@state { x: 0, t: 0 }
@every 33 = { $t = $t + 1; const k = $keys || {}; if (k.ArrowLeft && false) $x = $x - 1 }
root = Stack(children: [Text($t), Text($x)])
"#;
    let (play, _) = playtest(src).expect("playtest");
    assert!(play.failures.iter().any(|f| f.contains("holding the keys")), "{:?}", play.failures);
}

#[test]
fn rounds_stop_when_clean_and_done_when_unchanged_or_at_the_cap() {
    let clean = BuildReport { pixels_known: true, ..Default::default() };
    let dirty = BuildReport { problems: vec!["x".into()], pixels_known: true, ..Default::default() };
    let goals = vec!["a goal".to_string()];

    // no goals and clean: one call
    let mut lp = BuildLoop::new("a clock");
    assert!(matches!(lp.after("v1", &[], &clean, false), Step::Finish { revert: None }));

    // no goals with a problem: one repair, then stop
    let mut lp = BuildLoop::new("a clock");
    assert!(matches!(lp.after("v1", &[], &dirty, false), Step::Round(_)));
    assert!(matches!(lp.after("v2", &[], &dirty, false), Step::Finish { .. }));

    // goals: rounds go on while the source changes, stop on `@done` when clean
    let mut lp = BuildLoop::new("a game");
    assert!(matches!(lp.after("v1", &goals, &clean, false), Step::Round(_)));
    assert!(matches!(lp.after("v2", &goals, &clean, false), Step::Round(_)));
    assert!(matches!(lp.after("v3", &goals, &clean, true), Step::Finish { revert: None }));

    // no change ends the rounds; a worse last round gives the best one back
    let mut lp = BuildLoop::new("a game");
    assert!(matches!(lp.after("v1", &goals, &clean, false), Step::Round(_)));
    match lp.after("v2", &goals, &dirty, false) {
        Step::Round(p) => assert!(p.contains("Fix first") && p.contains("Build round 2 of 4"), "{p}"),
        Step::Finish { .. } => panic!("expected a round"),
    }
    match lp.after("v2", &goals, &dirty, false) {
        Step::Finish { revert } => assert_eq!(revert.as_deref(), Some("v1")),
        Step::Round(_) => panic!("expected the end"),
    }

    // the cap
    let mut lp = BuildLoop::new("a game");
    let mut rounds = 0;
    for v in 0..10 {
        match lp.after(&format!("v{v}"), &goals, &clean, false) {
            Step::Round(_) => rounds += 1,
            Step::Finish { .. } => break,
        }
    }
    assert_eq!(rounds, sliver_os_shell::build::MAX_ROUNDS);
}

#[test]
fn the_report_plays_the_canonical_source() {
    let mut rt = SliverRuntime::boot_in_memory().expect("boot");
    rt.load_openui_document(DEAD_GAME);
    let r = report(&rt, Some(Vec::new()));
    assert!(r.score() >= 2, "{:?} {:?}", r.problems, r.play.failures);
}
