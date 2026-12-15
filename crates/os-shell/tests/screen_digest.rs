//! The text description of the screen the model gets with each edit.

use serde_json::json;
use sliver_os_shell::SliverRuntime;

const SHOP: &str = r#"@meta { title: "Shop" }
@state query = ""
@source orders = { url: "https://api.example.com/orders" }
@compute total = ($orders || []).reduce((a, o) => a + o.amount_wrong, 0)
@compute rows = ($orders || []).map(o => ({ name: o.customer }))
root = Stack(children: [head, kpis, table, narrow])
head = Stack(children: [Title("Orders"), Input(binding: $query, placeholder: "Search")], dir: "row")
kpis = Grid(children: [Stat("Revenue", $total), Stat("Orders", $count)], cols: 2)
table = VirtualTable($rows, columns: ["Customer"])
narrow = Grid(children: [Card(title: "A", children: [Text("A sentence that is much too long for one eighth of the window")]), Card(title: "B", children: []), Card(title: "C", children: []), Card(title: "D", children: []), Card(title: "E", children: []), Card(title: "F", children: []), Card(title: "G", children: []), Card(title: "H", children: [])], cols: 8)
"#;

fn set(rt: &mut SliverRuntime, k: &str, v: serde_json::Value) {
    rt.host.state.set(k, v, &mut rt.host.parser.arena, false);
}

#[test]
fn the_screen_digest_masks_values_and_finds_what_is_cut_or_empty() {
    let mut rt = SliverRuntime::boot_in_memory().unwrap();
    rt.load_openui_document(SHOP);
    set(&mut rt, "query", json!("Zebulon Martin"));
    set(&mut rt, "count", json!(1234));
    set(&mut rt, "orders", json!([{ "customer": "Zebulon Martin", "amount": 42.5 }]));
    set(&mut rt, "orders_status", json!("ok"));
    rt.sandbox.evaluate_all_computes(&mut rt.host);

    let d = rt.screen_digest(1440, 900);
    let text = d.text();
    assert!(text.contains("Sources: `orders` ok."), "{text}");
    assert!(text.contains("Input") && text.contains("filled (14 chars)"), "{text}");
    assert!(text.contains("\"Orders\" = \"9999\""), "{text}");
    assert!(text.contains("columns [Customer], 1 rows"), "{text}");
    // the typed text and the fetched name never reach the description
    assert!(!text.contains("Zebulon") && !text.contains("1234") && !text.contains("42.5"), "{text}");

    assert!(d.layout.iter().any(|p| p.contains("is cut: its text needs")), "{:?}", d.layout);
    assert!(
        d.data.iter().any(|p| p.contains("Stat \"Revenue\"") && p.contains("although the sources are loaded")),
        "{:?}",
        d.data
    );
    // `$count` comes from the state, not from a source read wrong
    assert!(!d.data.iter().any(|p| p.contains("\"Orders\"")), "{:?}", d.data);
}

#[test]
fn the_digest_waits_for_the_data_before_it_calls_a_value_empty() {
    let mut rt = SliverRuntime::boot_in_memory().unwrap();
    rt.load_openui_document(SHOP);
    let d = rt.screen_digest(1440, 900);
    assert!(d.text().contains("`orders` not read") || d.text().contains("`orders` waiting"), "{}", d.text());
    assert!(d.data.is_empty(), "{:?}", d.data);
}

const TABS: &str = r#"@meta { title: "Monitor" }
@state picked = ""
@source gpu = { system: "gpu" }
@compute gpu0 = ($gpu || []).length ? $gpu[0] : null
@compute util = $gpu0 ? $gpu0.util + "%" : "—"
@compute picked_name = $picked ? $picked.toUpperCase() : "—"
root = Tabs(["Live", "GPU"], [live, gpuView], active: 0)
live = Stack(children: [Text($gpu_error), Stat("Picked", $picked_name)])
gpuView = Stack(children: [Stat("GPU util", $util)])
"#;

#[test]
fn a_closed_tab_is_checked_and_values_the_user_has_not_set_are_not_bugs() {
    let mut rt = SliverRuntime::boot_in_memory().unwrap();
    rt.load_openui_document(TABS);
    set(&mut rt, "gpu", json!({ "model": "M", "util": 12 }));
    set(&mut rt, "gpu_status", json!("ok"));
    set(&mut rt, "gpu_error", json!(""));
    rt.sandbox.evaluate_all_computes(&mut rt.host);

    let d = rt.screen_digest(1440, 900);
    assert!(
        d.data.iter().any(|p| p.contains("Stat \"GPU util\"") && p.contains("closed tab \"GPU\"")),
        "{:?}",
        d.data
    );
    assert_eq!(d.data.len(), 1, "{:?}", d.data);
}
