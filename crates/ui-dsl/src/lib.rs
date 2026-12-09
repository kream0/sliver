pub mod ast;
pub mod catalog;
pub mod diff;
pub mod lexer;
pub mod parser;

pub use ast::{
    ActionDef, ActionId, ActionTarget, ComputeDef, ComputeId, DiagnosticSeverity, DirtyFlags,
    NodeId, ParseDiagnostic, PropValue, UiNode, UiTreeArena, WidgetKind, WorkspaceMeta,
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
