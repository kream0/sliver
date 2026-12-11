//! Helpers called from actions and timers, `visible:` after a state change, and the data-source
//! cases the window meets: a refused request reported without values, and a secret for a source
//! whose URL a `@compute` builds.

use serde_json::{Map, Value, json};
use sliver_host_core::{SetupFieldKind, UiEvent};
use sliver_os_shell::SliverRuntime;
use sliver_os_shell::sources::SourceManager;
use sliver_renderer::DirtyLayoutEngine;
use std::time::Instant;

fn values(pairs: Value) -> Map<String, Value> {
    pairs.as_object().cloned().unwrap_or_default()
}

#[tokio::test]
async fn actions_and_timers_call_helper_computes() {
    let mut rt = SliverRuntime::boot_in_memory().expect("boot");
    rt.load_openui_document(
        r#"@state { n: 2, rate: 1.5, out: "" }
@compute fmt = (x) => (x * $rate).toFixed(1) + " u"
@action show = $out = $fmt($n)
@every 1000 = $out = $fmt($n * 2)
root = Stack(children: [Text(text: $out), Button(label: "Show", action: show)])
"#,
    );
    rt.dispatch_event(UiEvent::ActionInvoked { action_name: "show".into(), args: json!({}) })
        .await
        .expect("action runs");
    assert_eq!(rt.host.state.get("out"), Some(&json!("3.0 u")));
    assert!(rt.run_transient_action("__every_1000", &json!({})).expect("timer runs"));
    assert_eq!(rt.host.state.get("out"), Some(&json!("6.0 u")));
}

#[tokio::test]
async fn actions_call_other_actions_and_late_actions_resolve() {
    let mut rt = SliverRuntime::boot_in_memory().expect("boot");
    rt.load_openui_document(
        r#"@state { phase: "focus", rounds: 0, picked: "", budgets: { food: 1, rent: 2 } }
list = List(items: ["a", "b"], on_select: pick)
root = Stack(children: [list, Button(label: "Skip", action: skip), Chart(kind: "bar", series: [1, 2], labels: Object.keys($budgets))])
@action next() = $phase = $phase == "focus" ? "break" : "focus", $rounds = $rounds + 1
@action skip() = next()
@action pick(item) = $picked = item
"#,
    );
    assert!(rt.workspace_problems().is_empty(), "{:?}", rt.workspace_problems());
    rt.dispatch_event(UiEvent::ActionInvoked { action_name: "skip".into(), args: json!({}) })
        .await
        .expect("skip runs next");
    assert_eq!(rt.host.state.get("phase"), Some(&json!("break")));
    assert_eq!(rt.host.state.get("rounds"), Some(&json!(1)));
    let list = *rt.host.arena().symbols.get("list").expect("list");
    // `on_select` may be stored by name or by position.
    let node = rt.host.arena().nodes.get(list).expect("list node");
    let pick = sliver_ui_dsl::PropValue::ActionRef("pick".into());
    assert!(node.args.contains(&pick) || node.named_props.values().any(|v| *v == pick), "{node:?}");
}

#[test]
fn visible_follows_the_state_after_the_first_layout() {
    let mut rt = SliverRuntime::boot_in_memory().expect("boot");
    rt.load_openui_document(
        r#"@state { show: true, a: "x" }
banner = Badge(label: "Shown", visible: $show)
other = Badge(label: "Error", visible: ($a == "error"))
root = Stack(children: [banner, other, Text(text: "Always")])
"#,
    );
    let banner = *rt.host.arena().symbols.get("banner").expect("banner");
    let other = *rt.host.arena().symbols.get("other").expect("other");
    let mut layout = DirtyLayoutEngine::new();
    let height = |layout: &DirtyLayoutEngine, id| layout.rect_of(id).map_or(0.0, |b| b.height);

    layout.resolve_layout(rt.host.arena(), &rt.host.state, 1200, 800);
    assert!(height(&layout, banner) > 1.0, "banner shown at first");
    assert!(height(&layout, other) < 1.0, "other hidden at first");

    rt.set_host_values(values(json!({ "show": false, "a": "error" })));
    rt.sandbox.evaluate_all_computes(&mut rt.host);
    layout.resolve_layout(rt.host.arena(), &rt.host.state, 1200, 800);
    assert!(height(&layout, banner) < 1.0, "banner hidden after the state change");
    assert!(height(&layout, other) > 1.0, "other shown after the state change");
}

#[test]
fn a_refused_request_is_reported_without_values() {
    let mut rt = SliverRuntime::boot_in_memory().expect("boot");
    rt.load_openui_document(
        r#"@input city = { label: "City" }
@source geo = { url: "https://api.example.com/search?name={$city}" }
@source other = { url: "https://api.example.com/x" }
root = Text(text: $geo_status)
"#,
    );
    rt.set_host_values(values(json!({
        "city": "Carouge",
        "geo_status": "error",
        "geo_error": "HTTP 400 Bad Request: {\"reason\":\"no place named Carouge near 46.18\"}",
        "other_status": "error",
        "other_error": "HTTP 401 Unauthorized",
    })));
    let problems = rt.source_problems();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("`@source geo`") && problems[0].contains("HTTP 400"));
    for leak in ["Carouge", "46.18", "reason", "Bad Request"] {
        assert!(!problems[0].contains(leak), "{leak} leaked: {}", problems[0]);
    }
}

#[test]
fn a_secret_for_a_computed_url_goes_to_its_host_only() {
    let mut rt = SliverRuntime::boot_in_memory().expect("boot");
    rt.load_openui_document(
        r#"@state { owner: "" }
@input token = { label: "Token", secret: true }
@compute full_url = $owner ? "https://api.example.com/users/" + $owner : ""
@source repos = { url: $full_url, headers: { "Authorization": "Bearer {secret:token}" } }
root = Text(text: $repos_status)
"#,
    );
    let mut m = SourceManager::default();
    let fields = |rt: &SliverRuntime| -> Vec<(String, SetupFieldKind)> {
        rt.host.chrome.setup.fields.iter().map(|f| (f.key.clone(), f.kind)).collect()
    };

    // No URL yet: nothing to read, the computed key is not asked, the secret's host is unknown.
    let (starts, _) = m.tick(&mut rt, Instant::now());
    assert!(starts.is_empty());
    assert!(!fields(&rt).iter().any(|(k, _)| k == "full_url"), "{:?}", fields(&rt));
    assert!(!fields(&rt).iter().any(|(k, _)| k == "token"), "no host known yet: {:?}", fields(&rt));

    // The URL exists: the panel asks for the token, for that host.
    rt.set_host_values(values(json!({ "owner": "octo" })));
    rt.sandbox.evaluate_all_computes(&mut rt.host);
    let (starts, _) = m.tick(&mut rt, Instant::now());
    assert!(starts.is_empty());
    assert_eq!(fields(&rt), vec![("token".to_string(), SetupFieldKind::Secret)]);
    assert_eq!(m.secret_host("token"), Some("api.example.com"));

    // A secret given for another host is never used for this one.
    rt.host.source_secrets.set("token", "evil.example.net", "t0ken-value".to_string());
    let (starts, _) = m.tick(&mut rt, Instant::now());
    assert!(starts.is_empty(), "the secret was given for another host");
}

#[tokio::test]
async fn lines_without_a_name_are_not_problems_and_errors_hide_values() {
    let mut rt = SliverRuntime::boot_in_memory().expect("boot");
    rt.load_openui_document(
        r#"@state { rows: [{ cat: "Rent", amount: 900 }], picked: "" }
@compute total = $rows.reduce((s, r) => s + r.amount, 0)
)
</final_url>
@compute check = (() => { if ($rows.length) throw new Error("Unknown category " + $rows[0].cat + " 900"); return 0; })()
root = Stack(children: [Text(text: $total), Text(text: $check)])
"#,
    );
    let problems = rt.workspace_problems();
    assert!(
        problems.iter().all(|p| !p.contains("Unrecognized")),
        "a line with no name is not a problem: {problems:?}"
    );
    // The local report keeps the message; the text for the AI drops it.
    assert!(problems.iter().any(|p| p.contains("Rent")), "{problems:?}");
    let for_ai = rt.data_problems();
    assert!(for_ai.iter().any(|p| p.contains("`@compute check` fails")), "{for_ai:?}");
    assert!(for_ai.iter().all(|p| !p.contains("Rent") && !p.contains("900")), "{for_ai:?}");
}

#[tokio::test]
async fn reads_of_a_picked_field_are_healed_and_a_secret_url_is_a_problem() {
    let mut rt = SliverRuntime::boot_in_memory().expect("boot");
    rt.load_openui_document(
        r#"@input gh = { label: "Token", secret: true, host: "api.example.com" }
@source geo = { url: "https://geo.example.com/search?name=Paris", pick: "results" }
@source prs = { url: "https://api.example.com/search?q=author:{secret:gh}" }
@compute lat = $geo && $geo.results ? $geo.results[0].latitude : ""
@compute n = $geo?.results_count
root = Stack(children: [Text(text: $lat), Text(text: $n)])
"#,
    );
    let arena = rt.host.arena();
    let lat = &arena.computes[arena.compute_by_target["lat"]];
    assert_eq!(lat.expression, "$geo && $geo ? $geo[0].latitude : \"\"");
    let n = &arena.computes[arena.compute_by_target["n"]];
    assert_eq!(n.expression, "$geo?.results_count", "a longer field name stays");
    let problems = rt.workspace_problems();
    assert!(problems.iter().any(|p| p.contains("`@source prs` puts a secret in its URL")), "{problems:?}");
}

#[tokio::test]
async fn a_source_waiting_for_a_value_that_stays_empty_after_its_data_loaded_is_stuck() {
    let mut rt = SliverRuntime::boot_in_memory().expect("boot");
    rt.load_openui_document(
        r#"@state { unit: "" }
@source geo = { url: "https://geo.example.com/search?name=Paris" }
@compute lat = $geo && $geo.data ? $geo.data[0].lat : ""
@compute fc_url = $lat !== "" ? "https://fc.example.com/?lat=" + $lat : ""
@compute unit_url = $unit !== "" ? "https://fc.example.com/?u=" + $unit : ""
@source fc = { url: $fc_url }
@source other = { url: $unit_url }
root = Stack(children: [Text(text: $lat)])
"#,
    );
    let arena = &mut rt.host.parser.arena;
    for (k, v) in [
        ("geo", json!({ "items": [] })),
        ("geo_status", json!("ok")),
        ("fc_status", json!("waiting")),
        ("fc_error", json!("Waiting for fc_url")),
        ("other_status", json!("waiting")),
        ("other_error", json!("Waiting for unit_url")),
    ] {
        rt.host.state.set(k, v, arena, false);
    }
    // `unit_url` waits for a value the user has not chosen: not stuck.
    assert_eq!(rt.stuck_sources(), vec![("fc".to_string(), "fc_url".to_string())]);
    assert!(rt.data_problems().iter().any(|p| p.contains("`@source fc` never starts")));
}
