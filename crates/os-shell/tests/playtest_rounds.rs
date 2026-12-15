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
    let clean = BuildReport { pixels_known: true, moves: true, ..Default::default() };
    let dirty = BuildReport { problems: vec!["x".into()], pixels_known: true, moves: true, ..Default::default() };
    let goals = vec!["a goal".to_string()];

    // no goals and clean: one call
    let mut lp = BuildLoop::new("a clock", false);
    assert!(matches!(lp.after("v1", &[], &clean, false), Step::Finish { revert: None }));

    // no goals with a problem: one repair, then stop
    let mut lp = BuildLoop::new("a clock", false);
    assert!(matches!(lp.after("v1", &[], &dirty, false), Step::Round(_)));
    assert!(matches!(lp.after("v2", &[], &dirty, false), Step::Finish { .. }));

    // goals: rounds go on while the source changes, stop on `@done` when clean
    let mut lp = BuildLoop::new("a game", false);
    assert!(matches!(lp.after("v1", &goals, &clean, false), Step::Round(_)));
    assert!(matches!(lp.after("v2", &goals, &clean, false), Step::Round(_)));
    assert!(matches!(lp.after("v3", &goals, &clean, true), Step::Finish { revert: None }));

    // no change ends the rounds; a worse last round gives the best one back
    let mut lp = BuildLoop::new("a game", false);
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
    let mut lp = BuildLoop::new("a game", false);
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
fn a_deep_request_starts_with_a_fast_draft_then_the_full_version() {
    use sliver_ai_bridge::TierChoice;
    let clean = BuildReport { pixels_known: true, moves: true, ..Default::default() };
    let goals = vec!["the arrow keys steer".to_string()];

    let mut lp = BuildLoop::new("a 3d car game", true);
    assert_eq!(lp.first_tier(), TierChoice::Fast);
    assert!(lp.in_draft() && lp.first_prompt().contains("quick draft"));
    // a clean draft still gets the full version, on the deep tier
    match lp.after("draft", &[], &clean, false) {
        Step::Round(p) => assert!(p.contains("quick draft") && p.contains("real version"), "{p}"),
        Step::Finish { .. } => panic!("expected the full version"),
    }
    assert_eq!(lp.next_tier, TierChoice::Deep);
    assert!(lp.label().starts_with("Full version"));
    // with goals, the rounds go on on the deep tier
    assert!(matches!(lp.after("full", &goals, &clean, false), Step::Round(_)));
    assert_eq!(lp.next_tier, TierChoice::Deep);

    // without goals, a clean full version ends the request
    let mut lp = BuildLoop::new("an analytics dashboard", true);
    assert!(matches!(lp.after("draft", &[], &clean, false), Step::Round(_)));
    assert!(matches!(lp.after("full", &[], &clean, false), Step::Finish { revert: None }));

    // a request the router keeps on the fast tier streams once, as before
    let lp = BuildLoop::new("make the button red", false);
    assert_eq!(lp.first_tier(), TierChoice::Auto);
    assert_eq!(lp.first_prompt(), "make the button red");
}

#[test]
fn the_report_plays_the_canonical_source() {
    let mut rt = SliverRuntime::boot_in_memory().expect("boot");
    rt.load_openui_document(DEAD_GAME);
    let r = report(&rt, (1440, 900), Some(Vec::new()), |_| None);
    assert!(r.score() >= 2, "{:?} {:?}", r.problems, r.play.failures);
}

#[test]
fn a_query_button_without_a_timer_is_not_a_game() {
    let src = r#"@state { q: "", rows: [] }
@action run_query() = $rows = [1, 2]
@action categories() = $q = "c"
root = Stack(children: [Button("Run query", @run_query), Button("Categories", @categories), Text($q)])
"#;
    let (play, _) = playtest(src).expect("playtest");
    assert!(play.failures.is_empty(), "{:?}", play.failures);
    assert!(!play.game);
}

#[test]
fn play_failures_without_keys_get_one_repair_not_four_rounds() {
    let mut r = BuildReport { pixels_known: true, ..Default::default() };
    r.play.failures.push("a timer fails".into());
    let mut lp = BuildLoop::new("a dashboard", false);
    assert!(matches!(lp.after("v1", &[], &r, false), Step::Round(_)));
    assert!(matches!(lp.after("v2", &[], &r, false), Step::Finish { .. }));
}

#[test]
fn a_done_line_sets_the_flag_and_leaves_the_workspace_unchanged() {
    let mut parser = sliver_ui_dsl::StreamingParser::new();
    parser.parse_document(DEAD_GAME);
    let before = parser.arena.canonical_source();
    assert!(!parser.arena.done_said);
    parser.parse_document("@done\n");
    assert!(parser.arena.done_said);
    assert_eq!(parser.arena.canonical_source(), before);
}

#[test]
fn a_workspace_streamed_line_by_line_gets_its_keys() {
    let mut rt = SliverRuntime::boot_in_memory().expect("boot");
    for line in catalog_game().lines() {
        rt.host.ingest_stream_chunk(&format!("{line}\n"));
    }
    rt.host.finalize_stream();
    rt.ensure_host_keys();
    assert!(rt.host.state.get("keys").is_some());
    assert!(rt.run_transient_action(&rt.host.arena().timers.keys().next().unwrap().clone(), &serde_json::json!({})).is_ok());
}

#[test]
fn widgets_that_contain_each_other_do_not_hang() {
    let mut rt = SliverRuntime::boot_in_memory().expect("boot");
    rt.load_openui_document("root = Stack(children: [a])\na = Stack(children: [b])\nb = Stack(children: [a])\nc = Stack(children: [c])\n");
    let _ = rt.workspace_problems();
}

#[test]
fn a_workspace_with_a_source_gets_no_blind_rounds() {
    let mut r = BuildReport { pixels_known: true, ..Default::default() };
    r.play.offline = true;
    let goals = vec!["a goal".to_string()];
    let mut lp = BuildLoop::new("weather", false);
    assert!(matches!(lp.after("v1", &goals, &r, false), Step::Finish { revert: None }));
}

#[test]
fn a_disabled_button_is_not_clicked_by_the_play() {
    const GAME: &str = r#"@meta { title: "Counter" }
@state { running: true, n: 0 }
root = Stack(children: [Button("Start", @start, "primary", disabled: $running), Button("Add", @add), Text($n)])
@action start() = { $n = 100; $running = true }
@action add() = $n = $n + 1
"#;
    let (report, _) = sliver_os_shell::playtest::playtest(GAME).expect("play");
    assert!(report.facts.iter().any(|f| f.contains("\"Start\"") && f.contains("disabled now")), "{:?}", report.facts);
}

#[test]
fn goals_on_a_workspace_that_does_not_move_get_one_repair_at_most() {
    let mut lp = BuildLoop::new("pomodoro timer", false);
    let goals = vec!["the timer counts down".to_string()];
    let still = BuildReport { pixels_known: true, ..Default::default() };
    assert!(matches!(lp.after("a", &goals, &still, false), Step::Finish { .. }));
    let mut lp = BuildLoop::new("pomodoro timer", false);
    let dirty = BuildReport { problems: vec!["x".into()], pixels_known: true, ..Default::default() };
    assert!(matches!(lp.after("a", &goals, &dirty, false), Step::Round(_)));
    assert!(matches!(lp.after("b", &goals, &dirty, false), Step::Finish { .. }));
}
