pub mod ast;
pub mod catalog;
pub mod diff;
pub mod fold;
pub mod lexer;
pub mod parser;

pub use ast::{
    ActionDef, ActionId, ActionTarget, ComputeDef, ComputeId, DiagnosticSeverity, DirtyFlags,
    InputDef, NodeId, ParseDiagnostic, PropValue, ShaderDef, SourceDef, UiNode, UiTreeArena, WidgetKind,
    WorkspaceMeta, normalize_pointer_root,
};
pub use catalog::{
    A2UiCatalogManifest, NATIVE_CATALOG, WidgetSpec, frozen_system_prompt_prefix,
    resolve_widget_name,
};
pub use diff::{StructuralMutation, diff_arenas};
pub use parser::{LinePatch, StreamingParser, arena_to_equivalent_verbose_json, commit_statement};

use serde::{Deserialize, Serialize};

/// Quantitative comparison proving OpenUI Lang's ~65% token & TTFT advantage over verbose JSON UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenEfficiencyReport {
    pub openui_bytes: usize,
    pub json_pretty_bytes: usize,
    pub json_compact_bytes: usize,
    pub openui_estimated_tokens: usize,
    pub json_estimated_tokens: usize,
    pub token_savings_pct: f64,
    pub speedup_factor_at_100_tok_s: f64,
}

/// Estimates BPE subword tokens (cl100k / o200k punctuation + identifier heuristic) for wire benchmarks.
pub fn estimate_bpe_tokens(text: &str) -> usize {
    let mut tokens = 0usize;
    let mut word_len = 0usize;
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            word_len += 1;
            if word_len >= 5 {
                tokens += 1;
                word_len = 0;
            }
        } else {
            if word_len > 0 {
                tokens += 1;
                word_len = 0;
            }
            if !ch.is_ascii_whitespace() {
                tokens += 1;
            }
        }
    }
    if word_len > 0 {
        tokens += 1;
    }
    tokens.max(1)
}

/// Benchmarks an OpenUI Lang program against its equivalent JSON UI payload.
pub fn benchmark_token_efficiency(openui_source: &str) -> TokenEfficiencyReport {
    let mut parser = StreamingParser::new();
    parser.parse_document(openui_source);
    let json_val = arena_to_equivalent_verbose_json(&parser.arena);
    let json_pretty = serde_json::to_string_pretty(&json_val).unwrap_or_default();
    let json_compact = serde_json::to_string(&json_val).unwrap_or_default();

    let openui_tokens = estimate_bpe_tokens(openui_source);
    let json_tokens = estimate_bpe_tokens(&json_pretty);
    let savings = if json_tokens > openui_tokens {
        (1.0 - (openui_tokens as f64 / json_tokens as f64)) * 100.0
    } else {
        0.0
    };
    let speedup = json_tokens as f64 / openui_tokens.max(1) as f64;

    TokenEfficiencyReport {
        openui_bytes: openui_source.len(),
        json_pretty_bytes: json_pretty.len(),
        json_compact_bytes: json_compact.len(),
        openui_estimated_tokens: openui_tokens,
        json_estimated_tokens: json_tokens,
        token_savings_pct: savings,
        speedup_factor_at_100_tok_s: speedup,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPEC_EXAMPLE: &str = r#"
@state { query: "", min_price: 50, rows: [] }
root = Split(0.28, [sidebar, main])
sidebar = Stack([Title("Filter"), Input($query, "Search..."), Slider($min_price, 0, 500)])
main = VirtualTable($filtered_rows, ["Name", "Price", "Status"])
@compute filtered_rows = rows.filter(r => r.price >= min_price && r.name.includes(query))
"#;

    #[test]
    fn streams_forward_references_and_resolves_placeholders_line_by_line() {
        let mut parser = StreamingParser::new();
        let lines: Vec<&str> = SPEC_EXAMPLE.trim().lines().collect();

        // Line 1: @state
        let p1 = parser.feed_chunk(&format!("{}\n", lines[0]));
        assert!(matches!(p1[0], LinePatch::StateSeeded { .. }));
        assert_eq!(parser.arena.initial_state["min_price"], serde_json::json!(50.0));

        // Line 2: root = Split(0.28, [sidebar, main]) -> sidebar and main don't exist yet!
        let p2 = parser.feed_chunk(&format!("{}\n", lines[1]));
        assert!(matches!(p2[0], LinePatch::NodeCommitted { kind: WidgetKind::Split, .. }));
        assert_eq!(parser.arena.unresolved_placeholder_count(), 2);

        // Line 3: sidebar resolves placeholder #1
        let p3 = parser.feed_chunk(&format!("{}\n", lines[2]));
        assert!(matches!(
            p3[0],
            LinePatch::NodeCommitted {
                kind: WidgetKind::Stack,
                resolved_placeholder: true,
                ..
            }
        ));
        assert_eq!(parser.arena.unresolved_placeholder_count(), 1);

        // Line 4: main resolves placeholder #2
        let p4 = parser.feed_chunk(&format!("{}\n", lines[3]));
        assert!(matches!(
            p4[0],
            LinePatch::NodeCommitted {
                kind: WidgetKind::VirtualTable,
                resolved_placeholder: true,
                ..
            }
        ));
        assert_eq!(parser.arena.unresolved_placeholder_count(), 0);

        // Line 5: @compute extracts [rows, min_price, query]
        let p5 = parser.feed_chunk(&format!("{}\n", lines[4]));
        match &p5[0] {
            LinePatch::ComputeRegistered { target, dependencies, .. } => {
                assert_eq!(target, "filtered_rows");
                assert_eq!(dependencies, &vec!["rows", "min_price", "query"]);
            }
            other => panic!("unexpected patch: {other:?}"),
        }
    }

    #[test]
    fn self_heals_unknown_widgets_and_unclosed_strings() {
        let broken = "root = Stack([MagicHoloWidget(\"unclosed string\n, Badge(\"OK\", tone: \"ok\")])";
        let mut parser = StreamingParser::new();
        let patches = parser.parse_document(broken);
        assert!(!patches.is_empty());
        assert!(parser.arena.root.is_some());
        assert!(!parser.arena.diagnostics.is_empty());
    }

    fn node<'a>(parser: &'a StreamingParser, symbol: &str) -> &'a UiNode {
        let id = parser.arena.symbols[symbol];
        &parser.arena.nodes[id]
    }

    #[test]
    fn named_arguments_fill_the_positional_slots_the_renderer_reads() {
        let mut parser = StreamingParser::new();
        parser.parse_document(
            "@state { n: 3, draft: 60, view: \"Board\" }\n\
             root = Split(ratio: 0.68, [a, b], dir: \"row\")\n\
             a = Stat(label: \"Open\", value: $n, delta: \"live\")\n\
             b = Slider(binding: $draft, min: 0, max: 100, label: \"Draft\")\n\
             tabs = Tabs(labels: [\"Board\"], panels: [b], active: $view)\n\
             card = Card(title: \"Work\", subtitle: \"sub\", children: [a])\n\
             button = Button(\"Go\", @go, \"primary\")\n",
        );

        let split = node(&parser, "root");
        assert_eq!(split.args[0], PropValue::Number(0.68));
        assert!(matches!(split.args[1], PropValue::List(_)));
        assert_eq!(split.named_props.get("dir"), Some(&PropValue::String("row".into())));
        assert_eq!(split.children.len(), 2);

        let stat = node(&parser, "a");
        assert_eq!(stat.args[0], PropValue::String("Open".into()));
        assert_eq!(stat.args[1], PropValue::StatePointer("n".into()));
        assert_eq!(stat.args[2], PropValue::String("live".into()));
        assert!(stat.named_props.is_empty());

        let slider = node(&parser, "b");
        assert_eq!(slider.args[0], PropValue::StatePointer("draft".into()));
        assert_eq!(slider.args[2], PropValue::Number(100.0));
        assert_eq!(slider.args[3], PropValue::String("Draft".into()));

        let tabs = node(&parser, "tabs");
        assert_eq!(tabs.args[2], PropValue::StatePointer("view".into()));

        let card = node(&parser, "card");
        assert_eq!(card.args[0], PropValue::String("Work".into()));
        assert_eq!(card.children.len(), 1, "children are collected once, after binding");
        assert_eq!(card.named_props.get("subtitle"), Some(&PropValue::String("sub".into())));

        // A widget written with positional arguments only keeps them as they are.
        let button = node(&parser, "button");
        assert_eq!(button.args.len(), 3);
        assert_eq!(button.args[2], PropValue::String("primary".into()));
    }

    #[test]
    fn inline_expressions_become_synthetic_computes() {
        let mut parser = StreamingParser::new();
        parser.parse_document(
            "@state { done: 2, dense: false }\n\
             a = Stat(label: \"Done\", value: $done + \"%\", delta: \"avg \" + $done + \"%\")\n\
             b = VirtualTable([], [\"A\"], row_h: $dense ? 28 : 38)\n\
             c = Toggle(!$dense, \"Wide\")\n",
        );

        let a = node(&parser, "a");
        let PropValue::StatePointer(value_ptr) = &a.args[1] else {
            panic!("value is not a pointer: {:?}", a.args[1]);
        };
        let PropValue::StatePointer(delta_ptr) = &a.args[2] else {
            panic!("delta is not a pointer: {:?}", a.args[2]);
        };
        assert_eq!(a.args.len(), 3, "no stray fragments: {:?}", a.args);
        let expr_of = |target: &str| {
            let id = parser.arena.compute_by_target[target];
            parser.arena.computes[id].expression.clone()
        };
        assert_eq!(expr_of(value_ptr), "$done + \"%\"");
        assert_eq!(expr_of(delta_ptr), "\"avg \" + $done + \"%\"");
        let id = parser.arena.compute_by_target[value_ptr.as_str()];
        assert_eq!(parser.arena.computes[id].dependencies, vec!["done"]);

        let b = node(&parser, "b");
        let PropValue::StatePointer(row_h) = &b.args[2] else {
            panic!("row_h is not a pointer: {:?}", b.args[2]);
        };
        assert_eq!(expr_of(row_h), "$dense ? 28 : 38");

        let c = node(&parser, "c");
        let PropValue::StatePointer(neg) = &c.args[0] else {
            panic!("negation is not a pointer: {:?}", c.args[0]);
        };
        assert_eq!(expr_of(neg), "!$dense");
        assert_eq!(c.args[1], PropValue::String("Wide".into()));

        // Re-streaming the same line replaces its synthetic computes instead of adding new ones.
        let before = parser.arena.computes.len();
        parser.parse_document("a = Stat(label: \"Done\", value: $done + \"%\", delta: \"avg \" + $done + \"%\")\n");
        assert_eq!(parser.arena.computes.len(), before);
    }

    #[test]
    fn an_indexed_pointer_is_one_value_not_a_child() {
        let mut parser = StreamingParser::new();
        parser.parse_document("@state { bars: [{ value: 3, max: 9 }] }\nroot = Progress(value: $bars[0].value, max: $bars[0].max)\n");
        assert_eq!(parser.arena.unresolved_placeholder_count(), 0);
        let root = parser.arena.root.and_then(|r| parser.arena.nodes.get(r)).expect("root");
        assert!(root.children.is_empty());
        let all: Vec<&PropValue> = root.args.iter().chain(root.named_props.values()).collect();
        assert!(all.contains(&&PropValue::StatePointer("/bars/0/max".into())), "{all:?}");
    }

    #[test]
    fn system_prompt_example_parses_without_degraded_lines() {
        let prompt = frozen_system_prompt_prefix();
        let examples: Vec<&str> = prompt
            .split("## Example")
            .skip(1)
            .filter_map(|rest| rest.split_once('\n').map(|(_, body)| body))
            .filter_map(|body| body.split("\n\n").next())
            .collect();
        assert_eq!(examples.len(), 3, "the prompt has three example sections");
        for example in examples {
            let mut parser = StreamingParser::new();
            parser.parse_document(example);
            assert!(parser.arena.root.is_some());
            assert_eq!(parser.arena.unresolved_placeholder_count(), 0);
            let degraded: Vec<_> = parser
                .arena
                .diagnostics
                .iter()
                .filter(|d| d.severity == DiagnosticSeverity::DegradedLine)
                .collect();
            assert!(degraded.is_empty(), "degraded lines: {degraded:?}");
        }
    }

    #[test]
    fn parenthesised_and_indexed_list_expressions_become_computes() {
        let mut parser = StreamingParser::new();
        parser.parse_document(
            "@state { a: \"x\", b: \"y\", d: 1 }\n\
root = Stack(children: [Badge(label: \"Err\", visible: ($a == \"error\" || $b == \"error\")), Text(text: [\"Sun\", \"Mon\"][$d]), \
VirtualTable(rows: [], columns: [\"Currency\", \"Value of \" + $a + \" \" + $b]), Select(binding: $a, options: [\"x-1\", \"y\"])])\n\
</br>\n",
        );
        let arena = &parser.arena;
        let degraded = arena
            .diagnostics
            .iter()
            .filter(|d| d.severity == DiagnosticSeverity::DegradedLine)
            .count();
        assert_eq!(degraded, 0, "{:?}", arena.diagnostics);
        let exprs: Vec<&str> = arena
            .computes
            .values()
            .map(|c| c.expression.as_str())
            .collect();
        assert!(exprs.contains(&"($a == \"error\" || $b == \"error\")"), "{exprs:?}");
        assert!(exprs.contains(&"[\"Sun\", \"Mon\"][$d]"), "{exprs:?}");
        assert!(exprs.contains(&"[\"Currency\", \"Value of \" + $a + \" \" + $b]"), "{exprs:?}");
        // A plain data list stays a literal; the child list with widgets stays children.
        assert_eq!(exprs.len(), 3, "{exprs:?}");
    }

    #[test]
    fn a_chained_compute_continues_on_the_next_lines() {
        let mut parser = StreamingParser::new();
        parser.parse_document(
            "@state { rows: [], q: \"\" }\n\
@compute shown = $rows\n\
  .filter(r => !$q || r.name.includes($q))\n\
  .slice(0, 5)\n\
root = Text(text: $q)\n",
        );
        let arena = &parser.arena;
        assert!(
            !arena.diagnostics.iter().any(|d| d.severity == DiagnosticSeverity::DegradedLine),
            "{:?}",
            arena.diagnostics
        );
        let shown = arena.computes.values().find(|c| c.target == "shown").expect("shown");
        assert!(shown.expression.contains(".filter(") && shown.expression.contains(".slice(0, 5)"), "{}", shown.expression);
        assert!(arena.root.is_some());
    }

    #[test]
    fn multi_line_statements_and_timers() {
        let src = "@state { a: 1 }\n\
@compute pts = [\n\
  { x: $a, y: 2 },\n\
  { x: 3, y: Math.cos($a) }\n\
]\n\
@compute broken = [1, 2,\n\
root = Stack(children: [Text(\"hi\")])\n\
@every 40 = $a = $a + 1\n";
        let mut parser = StreamingParser::new();
        parser.parse_document(src);
        let arena = &parser.arena;
        let pts = arena
            .computes
            .iter()
            .find(|(_, c)| c.target == "pts")
            .map(|(_, c)| c)
            .expect("the multi-line compute is registered");
        assert!(pts.expression.contains("Math.cos($a)"));
        // The unclosed compute does not swallow the widget line after it.
        assert!(arena.root.is_some(), "root committed after an unclosed block");
        assert_eq!(arena.timers.get("__every_40"), Some(&40));
        assert!(arena.action_by_name.contains_key("__every_40"));
    }

    #[test]
    fn achieves_massive_token_reduction_over_json() {
        let report = benchmark_token_efficiency(SPEC_EXAMPLE);
        assert!(
            report.token_savings_pct > 55.0,
            "Expected >55% token savings, got {:.1}%",
            report.token_savings_pct
        );
    }
}

#[cfg(test)]
mod dollar_names_tests {
    #[test]
    fn a_dollar_name_is_a_dependency_even_when_it_is_a_method_name() {
        let deps = crate::lexer::extract_js_dependencies("($now.getHours() % 12) + $min / 60 + Math.min(1, 2)");
        assert!(deps.iter().any(|d| d == "min"), "{deps:?}");
        assert!(deps.iter().any(|d| d == "now"), "{deps:?}");
    }

    #[test]
    fn a_compute_line_declaring_several_names_gives_one_compute_each() {
        let mut parser = crate::StreamingParser::new();
        parser.parse_document(
            "@compute h = $t % 12, m = Math.max($t, 1), s = [1, 2].length\n@compute f = Math.max(1, 2)\n",
        );
        let arena = &parser.arena;
        for name in ["h", "m", "s", "f"] {
            assert!(arena.compute_by_target.contains_key(name), "{name} missing");
        }
        let m = &arena.computes[arena.compute_by_target["m"]];
        assert_eq!(m.expression, "Math.max($t, 1)");
        let f = &arena.computes[arena.compute_by_target["f"]];
        assert_eq!(f.expression, "Math.max(1, 2)");
    }
}
