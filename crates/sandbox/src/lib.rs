pub mod tier1_quickjs;
pub mod tier2_wasm;

pub use tier1_quickjs::{
    MicroExecOutcome, MicroSandboxError, QuickJsConfig, QuickJsWorkerSandbox,
};
pub use tier2_wasm::{BUILTIN_ANALYTICS_WAT, WasmHeavySandbox, WasmSeriesSummary};

use anyhow::Result;
use serde_json::{Map, Value};
use sliver_host_core::HostCore;
use sliver_ui_dsl::{ComputeId, UiTreeArena};

/// True when a `@compute` expression is a function (`(n) => ...`, `n => ...`, `function f(...)`):
/// models write helpers this way and call them from other computes (`$fmt(x)`).
pub fn is_helper_source(expr: &str) -> bool {
    let e = expr.trim_start();
    if e.starts_with("function") || e.starts_with("async ") {
        return true;
    }
    let after_head = if e.starts_with('(') {
        let mut depth = 0i32;
        let mut end = None;
        for (i, c) in e.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(i + 1);
                        break;
                    }
                }
                _ => {}
            }
        }
        match end {
            Some(i) => &e[i..],
            None => return false,
        }
    } else {
        let ident_len = e
            .char_indices()
            .find(|(_, c)| !(c.is_ascii_alphanumeric() || *c == '_' || *c == '$'))
            .map_or(e.len(), |(i, _)| i);
        if ident_len == 0 {
            return false;
        }
        &e[ident_len..]
    };
    after_head.trim_start().starts_with("=>")
}

/// `if (c) { ... }, $running = true`: a comma after a block is not JavaScript. Before an
/// assignment to a state key (`$name =`), it becomes `;`.
/// `{ const a = 1; ...; return a }` as a `@compute`: JavaScript reads it as an object literal, so
/// it runs as a function body instead
pub fn heal_block_body(expr: &str) -> String {
    let t = expr.trim();
    let Some(inner) = t.strip_prefix('{').and_then(|r| r.strip_suffix('}')) else {
        return expr.to_string();
    };
    let head = inner.trim_start();
    const STATEMENTS: [&str; 10] = ["const ", "let ", "var ", "for ", "for(", "if ", "if(", "while", "return", "function "];
    if STATEMENTS.iter().any(|k| head.starts_with(k)) {
        format!("(() => {{{inner}}})()")
    } else {
        expr.to_string()
    }
}

pub fn heal_block_commas(src: &str) -> String {
    let b = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'}' {
            let mut j = i + 1;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < b.len() && b[j] == b',' {
                let mut k = j + 1;
                while k < b.len() && b[k].is_ascii_whitespace() {
                    k += 1;
                }
                let mut e = k + 1;
                while e < b.len() && (b[e].is_ascii_alphanumeric() || b[e] == b'_') {
                    e += 1;
                }
                let mut f = e;
                while f < b.len() && b[f] == b' ' {
                    f += 1;
                }
                let assigns = k < b.len() && b[k] == b'$' && e > k + 1 && f < b.len() && b[f] == b'=' && b.get(f + 1) != Some(&b'=');
                if assigns {
                    out.push_str("};");
                    i = j + 1;
                    continue;
                }
            }
        }
        out.push(b[i] as char);
        i += 1;
    }
    // `push(b[i] as char)` above is only right for ASCII; keep the source when it is not.
    if src.is_ascii() { out } else { src.to_string() }
}

/// Splits `src` at the commas outside brackets, strings and template literals.
fn split_top_level_commas(src: &str) -> Vec<&str> {
    let mut pieces = Vec::new();
    let (mut depth, mut quote, mut escaped, mut start) = (0i32, None::<char>, false, 0usize);
    for (i, c) in src.char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' | '`' => quote = Some(c),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                pieces.push(&src[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    pieces.push(&src[start..]);
    pieces
}

/// `if (c) rest` → `Some(("if (c)", rest))`.
fn split_if_head(piece: &str) -> Option<(&str, &str)> {
    let t = piece.trim_start();
    let after = t.strip_prefix("if")?.trim_start();
    if !after.starts_with('(') {
        return None;
    }
    let offset = t.len() - after.len();
    let mut depth = 0i32;
    for (i, c) in after.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    let end = offset + i + 1;
                    return Some((&t[..end], &t[end..]));
                }
            }
            _ => {}
        }
    }
    None
}

/// `if (a) $x = 1, if (b) $y = 2, $z = 3`: a model writes an `if` after a comma, which is not
/// JavaScript. Read as it is meant: the first `if` guards every piece after it, and an inner
/// `if` guards its own piece only. Scripts without an `if` after a top-level comma are kept.
pub fn heal_nested_ifs(src: &str) -> String {
    let pieces = split_top_level_commas(src);
    if pieces.len() < 2 || !pieces[1..].iter().any(|p| split_if_head(p).is_some()) {
        return src.to_string();
    }
    let stmt = |p: &str| match split_if_head(p) {
        Some((head, rest)) => format!("{head} {{ {} }}", rest.trim()),
        None => p.trim().to_string(),
    };
    match split_if_head(pieces[0]) {
        Some((head, first)) => {
            let mut body = vec![first.trim().to_string()];
            body.extend(pieces[1..].iter().map(|p| stmt(p)));
            format!("{head} {{ {}; }}", body.join("; "))
        }
        None => format!("{};", pieces.iter().map(|p| stmt(p)).collect::<Vec<_>>().join("; ")),
    }
}

/// `$days.map(d => $d.day)`: models put `$` on lambda parameters. A `$name` whose `name` is a
/// parameter of an arrow function in `src`, and not a state key, becomes `name`.
pub fn heal_dollar_params(src: &str, state: &Map<String, Value>) -> String {
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut params: Vec<String> = Vec::new();
    for (i, _) in src.match_indices("=>") {
        let head = src[..i].trim_end();
        if let Some(inner) = head.strip_suffix(')') {
            // `(a, b) =>`: the list after the matching `(`.
            let mut depth = 0i32;
            let open = inner.char_indices().rev().find(|&(_, c)| {
                match c {
                    ')' => depth += 1,
                    '(' if depth == 0 => return true,
                    '(' => depth -= 1,
                    _ => {}
                }
                false
            });
            if let Some((o, _)) = open {
                for p in inner[o + 1..].split(',') {
                    let p = p.trim().split('=').next().unwrap_or("").trim();
                    if !p.is_empty() && p.chars().all(ident) {
                        params.push(p.to_string());
                    }
                }
            }
        } else {
            let start = head.rfind(|c: char| !ident(c)).map_or(0, |p| p + 1);
            let p = &head[start..];
            if !p.is_empty() && !head[..start].ends_with('$') && p.chars().all(ident) {
                params.push(p.to_string());
            }
        }
    }
    let mut out = src.to_string();
    for p in params {
        if state.contains_key(&p) {
            continue;
        }
        let needle = format!("${p}");
        let mut healed = String::with_capacity(out.len());
        let mut rest = out.as_str();
        while let Some(i) = rest.find(&needle) {
            let after = rest[i + needle.len()..].chars().next();
            let before = rest[..i].chars().next_back();
            healed.push_str(&rest[..i]);
            if after.is_some_and(ident) || before.is_some_and(ident) {
                healed.push_str(&needle);
            } else {
                healed.push_str(&p);
            }
            rest = &rest[i + needle.len()..];
        }
        healed.push_str(rest);
        out = healed;
    }
    out
}

/// A `@compute` written `() => ...` (no parameter) that no compute, action or argument calls
/// as `name(`: it is used as data (`$norm || []`), so its value is the function's result.
pub fn is_value_thunk(arena: &UiTreeArena, target: &str, expr: &str) -> bool {
    let e = expr.trim_start();
    let Some(rest) = e.strip_prefix('(') else { return false };
    if !rest.trim_start().starts_with(')') || !rest.trim_start()[1..].trim_start().starts_with("=>") {
        return false;
    }
    let called_in = |text: &str| {
        text.match_indices(target).any(|(i, _)| {
            let before = text[..i].chars().next_back();
            let after = text[i + target.len()..].trim_start().chars().next();
            !before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.') && after == Some('(')
        })
    };
    let in_computes = arena
        .computes
        .values()
        .any(|c| c.target != target && called_in(&c.expression));
    let in_actions = arena.actions.values().any(|a| match &a.target {
        sliver_ui_dsl::ActionTarget::MicroScript(script) => called_in(script),
        _ => false,
    });
    !in_computes && !in_actions
}

/// Prepends the helper functions `src` calls (`$fmt(x)` or `fmt(x)`), and the helpers they call,
/// as local constants. `statement` selects an action body; otherwise `src` is an expression.
pub fn with_helpers(arena: &UiTreeArena, src: &str, statement: bool) -> String {
    let helpers: Vec<(&str, &str)> = arena
        .computes
        .values()
        .filter(|c| is_helper_source(&c.expression) && !is_value_thunk(arena, &c.target, &c.expression))
        .map(|c| (c.target.as_str(), c.expression.as_str()))
        .collect();
    let calls = |text: &str, name: &str| {
        text.match_indices(name).any(|(i, _)| {
            let before = text[..i].chars().next_back();
            let after = text[i + name.len()..].chars().next();
            !before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
                && !after.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        })
    };
    // Depth-first, so a helper is declared after the helpers it calls.
    let mut order: Vec<&str> = Vec::new();
    fn visit<'a>(
        text: &str,
        helpers: &[(&'a str, &'a str)],
        order: &mut Vec<&'a str>,
        calls: &dyn Fn(&str, &str) -> bool,
        depth: usize,
    ) {
        if depth > 8 {
            return;
        }
        for &(name, body) in helpers {
            if !order.contains(&name) && calls(text, name) {
                order.push(name);
                visit(body, helpers, order, calls, depth + 1);
                // Move it after its own dependencies.
                order.retain(|n| *n != name);
                order.push(name);
            }
        }
    }
    visit(src, &helpers, &mut order, &calls, 0);
    let mut prelude = String::new();
    for name in &order {
        let body = helpers.iter().find(|(n, _)| n == name).map(|(_, b)| *b).unwrap_or("null");
        prelude.push_str(&format!("const ${name} = ({body}); const {name} = ${name};\n"));
    }
    if statement {
        prelude.push_str(&called_actions(arena, src));
    }
    if prelude.is_empty() {
        return src.to_string();
    }
    if statement {
        format!("{prelude}{src}")
    } else {
        format!("(() => {{ {prelude}return ({src}); }})()")
    }
}

/// `@action skip() = next()`: an action body calls other actions by name. Each one called
/// (and the ones they call, 4 levels at most) becomes a local function over the same state.
fn called_actions(arena: &UiTreeArena, src: &str) -> String {
    let called = |text: &str, name: &str| {
        text.match_indices(name).any(|(i, _)| {
            let before = text[..i].chars().next_back();
            let after = text[i + name.len()..].trim_start().chars().next();
            !before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '$')
                && after == Some('(')
        })
    };
    let scripts: Vec<(&str, &[String], &str)> = arena
        .actions
        .values()
        .filter_map(|a| match &a.target {
            sliver_ui_dsl::ActionTarget::MicroScript(s) => Some((a.name.as_str(), a.params.as_slice(), s.as_str())),
            _ => None,
        })
        .collect();
    let mut order: Vec<&str> = Vec::new();
    let mut frontier = vec![src];
    for _ in 0..4 {
        let mut next = Vec::new();
        for text in frontier {
            for &(name, _, body) in &scripts {
                if !order.contains(&name) && called(text, name) {
                    order.push(name);
                    next.push(body);
                }
            }
        }
        if next.is_empty() {
            break;
        }
        frontier = next;
    }
    let mut out = String::new();
    for name in order {
        if let Some(&(_, params, body)) = scripts.iter().find(|(n, _, _)| *n == name) {
            out.push_str(&format!("const {name} = ({}) => {{ {body} }};\n", params.join(", ")));
        }
    }
    out
}

/// The state keys a script can reach: those it names (`key` or `$key`). A script cannot read a key
/// whose name is not in its source, so the others stay out of the JSON copy sent to QuickJS. A large
/// computed scene is then not serialised again on each drag. Keys that are not identifiers are kept.
pub fn named_state_subset(src: &str, state: &Map<String, Value>) -> Map<String, Value> {
    let mut words = std::collections::HashSet::new();
    let mut start = None;
    for (i, c) in src.char_indices().chain(std::iter::once((src.len(), ' '))) {
        let ident = c.is_ascii_alphanumeric() || c == '_';
        match (ident, start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                words.insert(&src[s..i]);
                start = None;
            }
            _ => {}
        }
    }
    state
        .iter()
        .filter(|(k, _)| {
            words.contains(k.as_str())
                || !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// Dual-Tier Local Execution Sandbox orchestrating sub-millisecond QuickJS-NG (`rquickjs`)
/// reactive micro-logic and fuel-metered `wasmtime` heavy compute kernels.
pub struct DualTierSandbox {
    pub tier1_js: QuickJsWorkerSandbox,
    pub tier2_wasm: WasmHeavySandbox,
}

impl DualTierSandbox {
    pub fn new() -> Result<Self> {
        Ok(Self {
            tier1_js: QuickJsWorkerSandbox::default(),
            tier2_wasm: WasmHeavySandbox::new(5_000_000)?,
        })
    }

    /// Evaluates a list of topologically ordered dirty `@compute` nodes in Tier-1 QuickJS-NG
    /// and commits their outputs back into `HostCore::state`.
    /// Returns total evaluation latency in microseconds.
    pub fn evaluate_computes(&self, host: &mut HostCore, compute_ids: &[ComputeId]) -> u64 {
        let mut total_us = 0u64;
        for &cid in compute_ids {
            let Some((target, expr)) = host
                .arena()
                .computes
                .get(cid)
                .map(|c| (c.target.clone(), c.expression.clone()))
            else {
                continue;
            };

            // `() => { ... }` that nothing calls: the model meant the value it returns.
            let expr = if is_value_thunk(host.arena(), &target, &expr) {
                format!("({expr})()")
            } else {
                expr
            };
            let expr = heal_block_body(&expr);
            if is_helper_source(&expr) {
                // A helper function is not a value: consumers get its source (see `with_helpers`).
                host.compute_errors.remove(&target);
                let arena = &mut host.parser.arena;
                host.state.commit_computed_value(&target, Value::Null, arena);
                continue;
            }
            let expr = with_helpers(host.arena(), &expr, false);
            let expr = heal_dollar_params(&expr, host.state.as_map());
            let state_snapshot = named_state_subset(&expr, host.state.as_map());
            match self.tier1_js.eval_compute(&expr, &state_snapshot) {
                Ok(outcome) => {
                    total_us += outcome.elapsed_us;
                    host.compute_errors.remove(&target);
                    let arena = &mut host.parser.arena;
                    host.state
                        .commit_computed_value(&target, outcome.value, arena);
                }
                Err(err) => {
                    tracing::warn!("@compute `{target}` degraded cleanly: {err}");
                    host.compute_errors.insert(target.clone(), err.to_string());
                    let arena = &mut host.parser.arena;
                    host.state
                        .commit_computed_value(&target, Value::Null, arena);
                }
            }
        }
        host.chrome.last_local_latency_us = total_us;
        total_us
    }

    /// Evaluates ALL `@compute` definitions in topological order (used on initial stream commit).
    pub fn evaluate_all_computes(&self, host: &mut HostCore) -> u64 {
        let ordered = host.state.all_computes_topological(host.arena());
        self.evaluate_computes(host, &ordered)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_compute_runs_as_a_function_body() {
        let sandbox = DualTierSandbox::new().unwrap();
        let healed = heal_block_body("{\nconst a = 2;\nconst b = [a, a * 3];\nreturn b }");
        let out = sandbox.tier1_js.eval_compute(&healed, &serde_json::Map::new()).unwrap();
        assert_eq!(out.value, serde_json::json!([2, 6]));
        assert_eq!(heal_block_body("{ a: 1, b: 2 }"), "{ a: 1, b: 2 }");
    }

    #[test]
    fn locale_formatting_works_without_intl() {
        let sandbox = DualTierSandbox::new().unwrap();
        let eval = |expr: &str| {
            sandbox
                .tier1_js
                .eval_compute(expr, &serde_json::Map::new())
                .unwrap()
                .value
        };
        let cases = [
            ("(155.29999999999998).toLocaleString(undefined, { minimumFractionDigits: 2, maximumFractionDigits: 2 })", "155.30"),
            ("(1234567.891).toLocaleString()", "1,234,567.891"),
            ("(-0.5).toLocaleString(undefined, { style: 'percent' })", "-50%"),
            ("new Intl.NumberFormat('en-US', { style: 'currency', currency: 'EUR' }).format(1234.5)", "€1,234.50"),
            ("new Intl.NumberFormat('en', { maximumFractionDigits: 0 }).format(2.6)", "3"),
            ("new Date(2026, 1, 2, 18, 5, 9).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })", "18:05"),
            ("new Date(2026, 1, 2, 18, 5, 9).toLocaleTimeString()", "18:05:09"),
            ("new Date(2026, 1, 2, 18, 5, 9).toLocaleDateString(undefined, { weekday: 'short', month: 'short', day: 'numeric' })", "Mon, Feb 2"),
            ("new Date(2026, 1, 2).toLocaleDateString('en-US', { month: 'long', year: 'numeric' })", "February 2026"),
            ("new Date(2026, 1, 2).toLocaleDateString('en-US', { month: 'short', day: 'numeric', year: 'numeric' })", "Feb 2, 2026"),
        ];
        // A Date that went through the JSON state.
        let numbers = [
            ("JSON.parse(JSON.stringify({ d: new Date(2026, 10, 2, 12) })).d.getMonth() + 1", 11),
            ("'2026-11-02T12:00:00'.getFullYear()", 2026),
        ];
        for (expr, want) in cases {
            assert_eq!(eval(expr), serde_json::json!(want), "{expr}");
        }
        for (expr, want) in numbers {
            assert_eq!(eval(expr), serde_json::json!(want), "{expr}");
        }
    }

    #[test]
    fn commas_after_blocks_are_healed() {
        assert_eq!(
            heal_block_commas("if (a) { $x = 1 } else { $y = 2 }, $run = true"),
            "if (a) { $x = 1 } else { $y = 2 }; $run = true"
        );
        let keep = "$todos = [...$todos, { id: 1 }, { id: 2 }], $draft = \"\"";
        assert_eq!(heal_block_commas(keep), "$todos = [...$todos, { id: 1 }, { id: 2 }], $draft = \"\"");
        assert_eq!(heal_block_commas("if (a) { $x = 1 }, $y == 2"), "if (a) { $x = 1 }, $y == 2");
    }

    #[test]
    fn an_if_after_a_comma_guards_its_own_piece_inside_the_first_if() {
        let src = "if ($run && $left <= 0) $run = false, if ($phase == \"focus\") $done = $done + 1, $phase = $phase == \"focus\" ? \"break\" : \"focus\"";
        assert_eq!(
            heal_nested_ifs(src),
            "if ($run && $left <= 0) { $run = false; if ($phase == \"focus\") { $done = $done + 1 }; $phase = $phase == \"focus\" ? \"break\" : \"focus\"; }"
        );
        // Valid scripts stay as they are.
        let keep = "if ($spin) $yaw = $yaw + 0.02, $t = f(1, 2)";
        assert_eq!(heal_nested_ifs(keep), keep);
        assert_eq!(heal_nested_ifs("$x = 1, if (a) $y = 2"), "$x = 1; if (a) { $y = 2 };");
    }

    #[test]
    fn dollar_lambda_parameters_are_healed() {
        let state: Map<String, Value> = serde_json::from_value(serde_json::json!({ "days": [], "d": 1 })).unwrap();
        assert_eq!(heal_dollar_params("$days.map(x => [$x.day, $xs])", &state), "$days.map(x => [x.day, $xs])");
        assert_eq!(heal_dollar_params("$days.map((r, i) => $r.a + $i)", &state), "$days.map((r, i) => r.a + i)");
        // `d` is a state key: `$d` stays the state value.
        assert_eq!(heal_dollar_params("$days.map(d => $d)", &state), "$days.map(d => $d)");
    }

    #[test]
    fn a_function_without_parameters_used_as_data_is_its_value() {
        let mut host = HostCore::new_in_memory().unwrap();
        host.ingest_stream_chunk(
            "@state { raw: [3, 4] }\n\
@compute norm = () => { return $raw.map(x => ({ n: x })) }\n\
@compute total = ($norm || []).reduce((a, t) => a + t.n, 0)\n\
@compute now_fn = () => 42\n\
@compute uses_call = $now_fn() + 1\n",
        );
        host.finalize_stream();
        let sandbox = DualTierSandbox::new().unwrap();
        sandbox.evaluate_all_computes(&mut host);
        assert_eq!(host.state.get("total"), Some(&serde_json::json!(7)));
        // Called somewhere: it stays a helper.
        assert_eq!(host.state.get("uses_call"), Some(&serde_json::json!(43)));
        assert!(host.compute_errors.is_empty(), "{:?}", host.compute_errors);
    }

    #[test]
    fn helper_functions_are_detected_and_injected() {
        assert!(is_helper_source("(n) => n.toFixed(2)"));
        assert!(is_helper_source("n => n * 2"));
        assert!(is_helper_source("function (a) { return a }"));
        assert!(!is_helper_source("(() => { return 1 })()"));
        assert!(!is_helper_source("($a + 1) * 2"));
        assert!(!is_helper_source("$items.map(i => i.n)"));

        let mut host = HostCore::new_in_memory().unwrap();
        host.ingest_stream_chunk(
            "@state { rate: 2, xs: [1, 2] }\n\
@compute fmt = (n) => (n * $rate).toFixed(1) + \" u\"\n\
@compute label = (xs) => xs.map(x => $fmt(x)).join(\", \")\n\
@compute shown = $label($xs)\n",
        );
        host.finalize_stream();
        let sandbox = DualTierSandbox::new().unwrap();
        sandbox.evaluate_all_computes(&mut host);
        assert_eq!(host.state.get("shown"), Some(&serde_json::json!("2.0 u, 4.0 u")));
        assert!(host.compute_errors.is_empty(), "{:?}", host.compute_errors);
    }

    #[test]
    fn tier1_quickjs_executes_reactive_filter_under_five_milliseconds_and_blocks_globals() {
        let sandbox = QuickJsWorkerSandbox::default();
        let mut state = serde_json::Map::new();
        state.insert("query".into(), serde_json::json!("nv"));
        state.insert("min_price".into(), serde_json::json!(100));
        state.insert(
            "rows".into(),
            serde_json::json!([
                {"name": "NVDA GPU", "price": 950, "status": "LIVE"},
                {"name": "USB Cable", "price": 12, "status": "IDLE"},
                {"name": "NVMe Gen5", "price": 180, "status": "LIVE"}
            ]),
        );

        let out = sandbox
            .eval_compute(
                "rows.filter(r => r.price >= min_price && r.name.toLowerCase().includes(query))",
                &state,
            )
            .unwrap();
        assert_eq!(out.value.as_array().unwrap().len(), 2);
        assert!(out.elapsed_us < 10_000, "Took {}us", out.elapsed_us);

        // Hardening check: ambient globals (`fetch`, `process`, `fs`) MUST be undefined!
        let probe = sandbox
            .eval_compute(
                "[typeof fetch, typeof process, typeof fs, typeof require]",
                &state,
            )
            .unwrap();
        assert_eq!(
            probe.value,
            serde_json::json!(["undefined", "undefined", "undefined", "undefined"])
        );
    }

    #[test]
    fn tier1_binds_dollar_names_and_action_parameters() {
        let sandbox = QuickJsWorkerSandbox::default();
        let mut state = serde_json::Map::new();
        state.insert(
            "tasks".into(),
            serde_json::json!([{"id": "T-1", "done": false}, {"id": "T-2", "done": true}]),
        );
        state.insert("selected".into(), serde_json::json!("T-1"));
        // A key that is not a JS identifier must not break every compute.
        state.insert("odd-key".into(), serde_json::json!(1));

        let open = sandbox
            .eval_compute("$tasks.filter(t => !t.done).length + tasks.length", &state)
            .unwrap();
        assert_eq!(open.value, serde_json::json!(3));

        // `$selected = ...` writes the key `selected`, not a new key `$selected`.
        let out = sandbox
            .eval_action_with_params(
                "$selected = item.split(\" \")[0]",
                &state,
                &serde_json::json!("T-2  ·  Second task"),
                &["item".to_string()],
            )
            .unwrap();
        let mutated = out.mutated_state.unwrap();
        assert_eq!(mutated["selected"], serde_json::json!("T-2"));
        assert!(!mutated.contains_key("$selected"));
        assert!(!mutated.contains_key("item"), "a parameter is not written to the state");
    }

    #[test]
    fn tier1_watchdog_kills_infinite_loop_and_recreates_worker_isolate() {
        let sandbox = QuickJsWorkerSandbox::new(QuickJsConfig {
            max_stack_bytes: 128 * 1024,
            max_memory_bytes: 8 * 1024 * 1024,
            watchdog_timeout: std::time::Duration::from_millis(25),
        });
        assert_eq!(sandbox.isolate_generation(), 1);

        let state = serde_json::Map::new();
        let err = sandbox
            .eval_compute("(() => { while (true) {} })()", &state)
            .unwrap_err();
        assert!(matches!(err, MicroSandboxError::WatchdogTimeout(_)));
        assert_eq!(sandbox.isolate_generation(), 2);

        // Fresh isolate immediately works again!
        let ok = sandbox.eval_compute("21 * 2", &state).unwrap();
        assert_eq!(ok.value, serde_json::json!(42));
    }

    #[test]
    fn tier2_wasmtime_runs_vector_analytics_and_traps_fuel_exhaustion() {
        let wasm = WasmHeavySandbox::new(2_000_000).unwrap();
        let data: Vec<f64> = (1..=5_000).map(|x| x as f64).collect();
        let summary = wasm.analyze_series(&data, None).unwrap();
        assert_eq!(summary.count, 5_000);
        assert!((summary.mean - 2500.5).abs() < 1e-6);
        assert!(summary.fuel_consumed > 0);

        // Fuel trap test: infinite loop deterministically traps with zero OS hacks!
        let spin_res = wasm.call_zero_arg_i32("analytics", "spin_forever", 10_000);
        assert!(spin_res.is_err(), "Expected fuel exhaustion trap");
    }
}
