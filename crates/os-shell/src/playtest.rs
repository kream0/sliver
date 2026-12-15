//! Plays a workspace on a copy: timers on a simulated clock, each button, each key the code reads.
//! The report names the state keys that changed, never their values.

use std::collections::BTreeSet;

use anyhow::Result;
use serde_json::{Map, Value, json};
use sliver_ui_dsl::{PropValue, WidgetKind};

use crate::SliverRuntime;

const START_MS: f64 = 1_800_000_000_000.0;
const KEYS: [&str; 13] = [
    "ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Space", "Enter", "Shift", "w", "a", "s", "d", "p", "r",
];

#[derive(Debug, Default, Clone)]
pub struct PlayReport {
    pub facts: Vec<String>,
    pub failures: Vec<String>,
    /// the workspace reads `$keys`
    pub game: bool,
    /// `@source` or `@input`: the copy has none of their values
    pub offline: bool,
}

struct Button {
    label: String,
    action: String,
    node: sliver_ui_dsl::NodeId,
}

/// `disabled:` holds now: the window ignores a click on it, so the play does too.
fn disabled_now(rt: &SliverRuntime, b: &Button) -> bool {
    rt.host
        .arena()
        .nodes
        .get(b.node)
        .is_some_and(|n| sliver_renderer::interact::widget_disabled(n, &rt.host.state))
}

pub fn playtest(source: &str) -> Result<(PlayReport, SliverRuntime)> {
    let mut rt = SliverRuntime::boot_in_memory()?;
    rt.load_openui_document(source);
    rt.ensure_host_keys();
    rt.sim_clock_ms = Some(START_MS);
    let before_play: BTreeSet<String> = rt.workspace_problems().into_iter().collect();

    let timers: Vec<(String, u64)> = rt.host.arena().timers.iter().map(|(k, v)| (k.clone(), *v)).collect();
    // buttons that empty or stop first and start last, so the end state shows the play
    let mut buttons = buttons_in_order(&rt);
    buttons.sort_by_key(|b| if is_stop(&b.label) { 0 } else if is_start(&b.label) { 2 } else { 1 });
    let reads_keys = source.contains("$keys");
    let keys: Vec<&str> = if reads_keys { KEYS.iter().copied().filter(|k| mentions_key(source, k)).collect() } else { Vec::new() };
    let mut report = PlayReport { game: reads_keys, ..Default::default() };
    let mut errors = BTreeSet::new();

    if timers.is_empty() {
        report.facts.push("No `@every` timer: nothing changes over time.".to_string());
        if reads_keys || buttons.iter().any(|b| is_start(&b.label)) {
            report.failures.push(
                "nothing moves over time: a game or a simulation needs one `@every 33` loop that reads `$keys`, moves \
                 things, checks collisions and updates the score"
                    .to_string(),
            );
        }
    } else {
        let list: Vec<String> = timers.iter().map(|(_, ms)| format!("`@every {ms}`")).collect();
        report.facts.push(format!("Timers: {}.", list.join(", ")));
    }

    let snap = snapshot(&rt);
    run_for(&mut rt, 1000, &timers, &mut errors);
    report.facts.push(format!("Idle for 1 s: {}.", describe(&changed(&snap, &snapshot(&rt)))));

    for b in buttons.iter().take(8) {
        if disabled_now(&rt, b) {
            report.facts.push(format!("Button \"{}\" (`@{}`) is disabled now: not clicked.", b.label, b.action));
            continue;
        }
        let snap = snapshot(&rt);
        match rt.run_transient_action(&b.action, &json!({})) {
            Ok(true) => {}
            Ok(false) => {
                report.facts.push(format!("Button \"{}\" calls `@{}`, which is not a script action.", b.label, b.action));
                continue;
            }
            Err(e) => {
                errors.insert(format!("`@{}` fails: {}", b.action, crate::scrub_error(&format!("{e:#}"))));
                continue;
            }
        }
        let click = changed(&snap, &snapshot(&rt));
        let snap2 = snapshot(&rt);
        run_for(&mut rt, 500, &timers, &mut errors);
        let after = changed(&snap2, &snapshot(&rt));
        let mut line = format!("Button \"{}\" (`@{}`): {}", b.label, b.action, describe(&click));
        if !timers.is_empty() {
            line.push_str(&format!("; in the next 0.5 s: {}", describe(&after)));
        }
        line.push('.');
        report.facts.push(line);
    }

    if !keys.is_empty() {
        if let Some(start) = buttons.iter().find(|b| is_start(&b.label) && !disabled_now(&rt, b)) {
            let _ = rt.run_transient_action(&start.action, &json!({}));
        }
        let mut any = false;
        for key in &keys {
            run_for(&mut rt, 100, &timers, &mut errors);
            // the same 0.5 s twice from the same state, without and with the key
            let (start, clock) = (snapshot(&rt), rt.sim_clock_ms);
            run_for(&mut rt, 500, &timers, &mut errors);
            let without = snapshot(&rt);
            restore(&mut rt, &start, clock);
            set_keys(&mut rt, Some(key));
            if timers.is_empty() {
                // a key read only by an action or a compute
                rt.sandbox.evaluate_all_computes(&mut rt.host);
            }
            run_for(&mut rt, 500, &timers, &mut errors);
            set_keys(&mut rt, None);
            let moved = changed(&without, &snapshot(&rt));
            any |= !moved.is_empty();
            report.facts.push(format!("Key {key} held 0.5 s: {}.", describe(&moved)));
        }
        if !any {
            report.failures.push(
                "holding the keys the code reads changes no state: the `@every` loop must read `$keys` (the host fills \
                 it while the keys are down) and move the player"
                    .to_string(),
            );
        }
    } else if reads_keys {
        report.facts.push("The code reads `$keys`, but names no key this test knows (ArrowLeft, Space, w…).".to_string());
    }

    run_for(&mut rt, 2000, &timers, &mut errors);
    for p in rt.workspace_problems() {
        if !before_play.contains(&p) {
            errors.insert(format!("after 3 s of play: {p}"));
        }
    }
    report.failures.extend(errors);
    // the copy has no source data and no typed values: its failures prove nothing
    let arena = rt.host.arena();
    report.offline = !arena.sources.is_empty() || !arena.inputs.is_empty();
    if report.offline {
        let moved: Vec<String> = report.failures.drain(..).map(|f| format!("Not counted (no source data in the copy): {f}")).collect();
        report.facts.extend(moved);
    }
    Ok((report, rt))
}

fn is_start(label: &str) -> bool {
    let l = label.to_lowercase();
    let words: Vec<&str> = l.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    l.contains("new game")
        || words.iter().any(|w| ["start", "play", "begin", "restart", "launch", "démarrer", "jouer", "commencer", "rejouer"].contains(w))
}

fn is_stop(label: &str) -> bool {
    let l = label.to_lowercase();
    l.split(|c: char| !c.is_alphanumeric())
        .any(|w| ["clear", "reset", "stop", "pause", "delete", "remove", "empty", "effacer", "vider", "arrêter"].contains(&w))
}

fn mentions_key(source: &str, key: &str) -> bool {
    if key.len() > 1 {
        return source.contains(key);
    }
    [format!("keys.{key}"), format!("keys[\"{key}\"]"), format!("keys['{key}']")]
        .iter()
        .any(|k| source.contains(k.as_str()))
}

fn buttons_in_order(rt: &SliverRuntime) -> Vec<Button> {
    let arena = rt.host.arena();
    let mut out = Vec::new();
    let mut stack: Vec<_> = arena.root.into_iter().collect();
    let mut seen = BTreeSet::new();
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Some(node) = arena.nodes.get(id) else { continue };
        if node.kind == WidgetKind::Button {
            let label = node.args.first().and_then(PropValue::as_str).unwrap_or("").to_string();
            let action = node.args.iter().chain(node.named_props.values()).find_map(|p| match p {
                PropValue::ActionRef(a) => Some(a.trim_start_matches('@').to_string()),
                _ => None,
            });
            if let Some(action) = action {
                out.push(Button { label, action, node: id });
            }
        }
        stack.extend(node.children.iter().rev().copied());
    }
    out
}

fn set_keys(rt: &mut SliverRuntime, key: Option<&str>) {
    let mut held = Map::new();
    if let Some(k) = key {
        held.insert(k.to_string(), Value::Bool(true));
    }
    let mut m = Map::new();
    m.insert("keys".to_string(), Value::Object(held));
    rt.set_host_values(m);
}

fn restore(rt: &mut SliverRuntime, state: &Map<String, Value>, clock: Option<f64>) {
    rt.set_host_values(state.clone());
    rt.sim_clock_ms = clock;
}

fn snapshot(rt: &SliverRuntime) -> Map<String, Value> {
    rt.host.state.as_map().clone()
}

fn changed(before: &Map<String, Value>, after: &Map<String, Value>) -> Vec<String> {
    after
        .iter()
        .filter(|(k, v)| k.as_str() != "keys" && !before.get(k.as_str()).is_some_and(|b| same(b, v)))
        .map(|(k, _)| k.clone())
        .collect()
}

/// `0` and `0.0` are the same number
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same(p, q)),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, p)| y.get(k).is_some_and(|q| same(p, q)))
        }
        _ => a == b,
    }
}

fn describe(keys: &[String]) -> String {
    if keys.is_empty() {
        return "no state changes".to_string();
    }
    let names: Vec<String> = keys.iter().take(8).map(|k| format!("`{k}`")).collect();
    let more = if keys.len() > 8 { format!(" and {} more", keys.len() - 8) } else { String::new() };
    format!("{}{more} change", names.join(", "))
}

fn run_for(rt: &mut SliverRuntime, total_ms: u64, timers: &[(String, u64)], errors: &mut BTreeSet<String>) {
    let Some(step) = timers.iter().map(|t| t.1.max(16)).min() else { return };
    let steps = (total_ms / step).clamp(1, 120);
    for k in 1..=steps {
        let now = rt.sim_clock_ms.unwrap_or(START_MS) + step as f64;
        rt.sim_clock_ms = Some(now);
        let t = k * step;
        for (name, ms) in timers {
            if t % ms.max(&16) < step {
                if let Err(e) = rt.run_transient_action(name, &json!({})) {
                    errors.insert(format!("`@every {ms}` fails: {}", crate::scrub_error(&format!("{e:#}"))));
                }
            }
        }
    }
}
