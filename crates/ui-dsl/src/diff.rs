use crate::ast::{UiTreeArena, WidgetKind};
use serde::{Deserialize, Serialize};

/// Fine-grained structural mutation between two `UiTreeArena` snapshots.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum StructuralMutation {
    SymbolAdded {
        symbol: String,
        kind: WidgetKind,
    },
    SymbolRemoved {
        symbol: String,
    },
    WidgetKindChanged {
        symbol: String,
        from: WidgetKind,
        to: WidgetKind,
    },
    WidgetPropsUpdated {
        symbol: String,
        child_count_delta: isize,
    },
    StateKeysAdded(Vec<String>),
    ComputeUpdated(String),
}

/// Computes minimal structural mutations between two arena versions for incremental hot-patching.
pub fn diff_arenas(before: &UiTreeArena, after: &UiTreeArena) -> Vec<StructuralMutation> {
    let mut out = Vec::new();

    for (sym, &after_id) in &after.symbols {
        let Some(after_node) = after.nodes.get(after_id) else {
            continue;
        };
        match before.symbols.get(sym).and_then(|&id| before.nodes.get(id)) {
            None => out.push(StructuralMutation::SymbolAdded {
                symbol: sym.clone(),
                kind: after_node.kind,
            }),
            Some(before_node) => {
                if before_node.kind != after_node.kind {
                    out.push(StructuralMutation::WidgetKindChanged {
                        symbol: sym.clone(),
                        from: before_node.kind,
                        to: after_node.kind,
                    });
                } else if before_node.args != after_node.args
                    || before_node.named_props != after_node.named_props
                {
                    out.push(StructuralMutation::WidgetPropsUpdated {
                        symbol: sym.clone(),
                        child_count_delta: after_node.children.len() as isize
                            - before_node.children.len() as isize,
                    });
                }
            }
        }
    }

    for sym in before.symbols.keys() {
        if !after.symbols.contains_key(sym) {
            out.push(StructuralMutation::SymbolRemoved {
                symbol: sym.clone(),
            });
        }
    }

    let new_state_keys: Vec<String> = after
        .initial_state
        .keys()
        .filter(|k| !before.initial_state.contains_key(*k))
        .cloned()
        .collect();
    if !new_state_keys.is_empty() {
        out.push(StructuralMutation::StateKeysAdded(new_state_keys));
    }

    for (target, &cid) in &after.compute_by_target {
        let Some(after_c) = after.computes.get(cid) else {
            continue;
        };
        let changed = before
            .compute_by_target
            .get(target)
            .and_then(|&bid| before.computes.get(bid))
            .map(|bc| bc.expression != after_c.expression)
            .unwrap_or(true);
        if changed {
            out.push(StructuralMutation::ComputeUpdated(target.clone()));
        }
    }

    out
}
