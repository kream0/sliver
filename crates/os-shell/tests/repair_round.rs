//! The repair round: the host lists the problems of a generated workspace (names and error kinds,
//! no state values), and corrected lines appended the way an evolve stream appends them replace
//! the broken definitions.

use serde_json::json;
use sliver_os_shell::{SliverRuntime, repair_prompt};

const BROKEN: &str = r#"@meta { title: "Broken" }
@state { items: [{ name: "a secret-looking value 0123456789", qty: 2 }] }
@source feed = { url: "https://api.example.com/x" }
@compute total = $feed.items.length
@compute names = $items.map(i => i.name)
root = Stack(children: [Stat(label: "Total", value: $total), panel, Text(text: $missing_key)])
"#;

#[tokio::test]
async fn problems_are_listed_without_values_and_fixed_lines_replace_old_ones() {
    let mut rt = SliverRuntime::boot_in_memory().expect("boot");
    rt.load_openui_document(BROKEN);
    let problems = rt.workspace_problems();
    let text = problems.join("\n");
    assert!(text.contains("`panel` is used as a child but never defined"), "{text}");
    assert!(text.contains("`@compute total` fails"), "{text}");
    assert!(text.contains("`$missing_key` is read by a widget"), "{text}");
    assert!(!text.contains("0123456789"), "state values stay out of the problems: {text}");
    let prompt = repair_prompt(&problems);
    assert!(prompt.contains("Problems:"));

    // What a repair answer looks like: the same names, corrected.
    rt.host.ingest_stream_chunk(
        "@compute total = ($feed && $feed.items ? $feed.items.length : 0)\n\
@state { missing_key: \"\" }\n\
panel = Card(title: \"Items\", children: [Text(text: \"none\")])\n",
    );
    rt.host.finalize_stream();
    rt.sandbox.evaluate_all_computes(&mut rt.host);
    assert_eq!(rt.host.state.get("total"), Some(&json!(0)));
    assert!(rt.workspace_problems().is_empty(), "{:?}", rt.workspace_problems());
}
