//! Actions of a model-generated workspace through the real runtime path:
//! `dispatch_event` -> `@action` in QuickJS -> state patch -> dirty `@compute` (synthetic ones included).
//! The source is an excerpt of a DeepSeek output: named arguments, `$key` in JS, an inline
//! expression in a widget argument and an action parameter.

use serde_json::json;
use sliver_host_core::UiEvent;
use sliver_os_shell::SliverRuntime;
use sliver_ui_dsl::PropValue;

const TEAM_TRACKER: &str = r#"@meta { title: "Team Task Tracker" }
@state { tasks: [{ id: "T-101", title: "Auth token refresh", progress: 65 }, { id: "T-102", title: "Billing webhook retries", progress: 20 }, { id: "T-103", title: "Dashboard GPU grid", progress: 85 }, { id: "T-104", title: "Onboarding email flow", progress: 0 }, { id: "T-105", title: "Search relevance tuning", progress: 40 }, { id: "T-106", title: "Mobile nav polish", progress: 100 }, { id: "T-107", title: "Audit log export", progress: 10 }, { id: "T-108", title: "Rate limit headers", progress: 55 }, { id: "T-109", title: "SSO error states", progress: 90 }, { id: "T-110", title: "Changelog generator", progress: 100 }], selected: "T-102", draft: 60 }
@compute avg_progress = Math.round($tasks.reduce((a, t) => a + t.progress, 0) / $tasks.length)
@compute sel = $tasks.find(t => t.id === $selected) || $tasks[0]
@compute sel_title = $sel.title
@action pick(item) = $selected = ("" + item).startsWith("T-") ? item.split(" ")[0] : $selected
@action saveProgress() = $tasks = $tasks.map(t => t.id === $selected ? { ...t, progress: $draft } : t)
root = Stack(children: [kpi_done, Title($sel_title, 3)], dir: "col", gap: 16)
kpi_done = Stat(label: "Sprint done", value: $avg_progress + "%", delta: "avg " + $avg_progress + "%")
"#;

fn delta_text(rt: &SliverRuntime) -> String {
    let arena = rt.host.arena();
    let node = &arena.nodes[arena.symbols["kpi_done"]];
    let PropValue::StatePointer(ptr) = &node.args[2] else {
        panic!("delta is not bound to a compute: {:?}", node.args[2]);
    };
    rt.host.state.get(ptr).cloned().unwrap_or_default().as_str().unwrap_or_default().to_string()
}

#[tokio::test]
async fn generated_workspace_actions_update_state_and_inline_expressions() {
    let mut rt = SliverRuntime::boot_in_memory().expect("boot runtime");
    rt.load_openui_document(TEAM_TRACKER);

    // (65+20+85+0+40+100+10+55+90+100) / 10 = 56.5 -> 57
    assert_eq!(rt.host.state.get("avg_progress"), Some(&json!(57)));
    assert_eq!(delta_text(&rt), "avg 57%");
    assert_eq!(rt.host.state.get("sel_title"), Some(&json!("Billing webhook retries")));

    // T-102 goes from 20 to the draft value 60: 605 / 10 = 60.5 -> 61
    rt.dispatch_event(UiEvent::ActionInvoked {
        action_name: "saveProgress".to_string(),
        args: json!({}),
    })
    .await
    .expect("saveProgress");
    assert_eq!(rt.host.state.get("avg_progress"), Some(&json!(61)));
    assert_eq!(delta_text(&rt), "avg 61%");

    // A List click sends the clicked item to the action parameter.
    rt.dispatch_event(UiEvent::ActionInvoked {
        action_name: "pick".to_string(),
        args: json!("T-105  ·  Search relevance tuning   —   Ana · doing · 40%"),
    })
    .await
    .expect("pick");
    assert_eq!(rt.host.state.get("selected"), Some(&json!("T-105")));
    assert_eq!(rt.host.state.get("sel_title"), Some(&json!("Search relevance tuning")));

    let keys: Vec<&String> = rt.host.state.as_map().keys().collect();
    for bad in ["$tasks", "$selected", "item"] {
        assert!(!keys.iter().any(|k| k.as_str() == bad), "state got key {bad}: {keys:?}");
    }
}
