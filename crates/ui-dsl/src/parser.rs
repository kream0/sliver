use crate::ast::{
    ActionDef, ActionId, ActionTarget, ComputeDef, ComputeId, DiagnosticSeverity, DirtyFlags,
    InputDef, NodeId, ParseDiagnostic, PropValue, ShaderDef, SourceDef, UiNode, UiTreeArena, WidgetKind,
    normalize_pointer_root,
};
use crate::catalog::{arg_slots, resolve_widget_name};
use crate::lexer::{SpannedToken, Token, extract_js_dependencies, lex_line};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use smallvec::SmallVec;
use std::collections::{BTreeMap, BTreeSet};

/// Incremental patch emitted immediately when a single `\n`-delimited line commits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum LinePatch {
    /// Blank or comment line skipped.
    NoOp { line: usize },
    /// `@meta { ... }` workspace header updated.
    MetaUpdated { line: usize },
    /// `@state { ... }` seeded or merged reactive state keys.
    StateSeeded {
        line: usize,
        keys: Vec<String>,
    },
    /// `@compute target = expr` registered in the reactive Dirty-DAG.
    ComputeRegistered {
        line: usize,
        compute_id: ComputeId,
        target: String,
        dependencies: Vec<String>,
    },
    /// `@source name = {...}` or `@input name = {...}` declared.
    DataDeclared { line: usize, name: String },
    /// `@action name(...) = ...` registered.
    ActionRegistered {
        line: usize,
        action_id: ActionId,
        name: String,
    },
    /// Widget node inserted, updated, or resolved from a forward-reference placeholder.
    NodeCommitted {
        line: usize,
        node_id: NodeId,
        symbol: Option<String>,
        kind: WidgetKind,
        resolved_placeholder: bool,
    },
    /// Malformed line isolated and degraded without crashing active UI workspace.
    DegradedFallback {
        line: usize,
        node_id: NodeId,
        reason: String,
    },
}

/// Fault-tolerant streaming parser that accepts arbitrary TCP/SSE chunks and commits line-by-line.
#[derive(Debug, Default)]
pub struct StreamingParser {
    pub arena: UiTreeArena,
    line_buffer: String,
    multiline_block: Option<String>,
    /// An open `@shader name = """` block: its first line and the code read so far.
    shader_block: Option<(String, String)>,
    brace_balance: i32,
    current_line_no: usize,
    /// The last complete `@compute`, `@action` or `@every` statement: a next line that starts
    /// with `.filter(...)` or `&& ...` continues it.
    last_script: Option<String>,
}

impl StreamingParser {
    pub fn new() -> Self {
        Self {
            arena: UiTreeArena::new(),
            line_buffer: String::with_capacity(256),
            multiline_block: None,
            shader_block: None,
            last_script: None,
            brace_balance: 0,
            current_line_no: 0,
        }
    }

    pub fn with_existing_arena(arena: UiTreeArena) -> Self {
        let current_line_no = arena.committed_lines;
        Self {
            arena,
            line_buffer: String::with_capacity(256),
            multiline_block: None,
            shader_block: None,
            last_script: None,
            brace_balance: 0,
            current_line_no,
        }
    }

    /// Feeds an arbitrary streamed network chunk (even 1 byte or partial UTF-8 token slices)
    /// and commits every completed `\n` statement into the `SlotMap` immediately.
    pub fn feed_chunk(&mut self, chunk: &str) -> Vec<LinePatch> {
        let mut patches = Vec::new();
        for ch in chunk.chars() {
            if ch == '\n' {
                let raw = std::mem::take(&mut self.line_buffer);
                if let Some(patch) = self.process_raw_line(&raw) {
                    patches.push(patch);
                }
            } else if ch != '\r' {
                self.line_buffer.push(ch);
            }
        }
        patches
    }

    /// Flushes any trailing line when the HTTP/2 stream reaches EOF without a final `\n`.
    pub fn flush_eof(&mut self) -> Vec<LinePatch> {
        let mut patches = Vec::new();
        if !self.line_buffer.trim().is_empty() {
            let raw = std::mem::take(&mut self.line_buffer);
            if let Some(patch) = self.process_raw_line(&raw) {
                patches.push(patch);
            }
        }
        if let Some((head, code)) = self.shader_block.take() {
            // The stream ended inside the shader: commit what came, the compiler reports the rest.
            self.current_line_no += 1;
            patches.push(commit_statement(&mut self.arena, &format!("{head}\n{code}\"\"\""), self.current_line_no));
        }
        if let Some(block) = self.multiline_block.take() {
            self.brace_balance = 0;
            self.current_line_no += 1;
            patches.push(commit_statement(
                &mut self.arena,
                block.trim(),
                self.current_line_no,
            ));
        }
        patches
    }

    /// Parses a complete multi-line OpenUI Lang document in one shot.
    pub fn parse_document(&mut self, source: &str) -> Vec<LinePatch> {
        let mut patches = self.feed_chunk(source);
        patches.extend(self.flush_eof());
        patches
    }

    fn process_raw_line(&mut self, raw: &str) -> Option<LinePatch> {
        self.current_line_no += 1;
        let trimmed = raw.trim();

        // GLSL is kept line by line, as written, until the closing `"""`.
        if let Some((head, mut code)) = self.shader_block.take() {
            if let Some(last) = trimmed.strip_suffix("\"\"\"") {
                if !last.trim().is_empty() {
                    code.push_str(last.trim_end());
                    code.push('\n');
                }
                let statement = format!("{head}\n{code}\"\"\"");
                return Some(commit_statement(&mut self.arena, &statement, self.current_line_no));
            }
            // missing """: GLSL lines never start with @, and a statement comes once the braces are closed
            let closed_braces = code.matches('{').count() == code.matches('}').count();
            if trimmed.starts_with('@') || (closed_braces && starts_new_statement(trimmed) && !trimmed.ends_with(';')) {
                let statement = format!("{head}\n{code}\"\"\"");
                let closed = commit_statement(&mut self.arena, &statement, self.current_line_no - 1);
                return self.process_raw_line_fresh(raw).or(Some(closed));
            }
            if !trimmed.starts_with("```") {
                code.push_str(raw.trim_end());
                code.push('\n');
            }
            self.shader_block = Some((head, code));
            return None;
        }

        // `@compute xs = $rows` then `  .filter(...)` on the next line: one statement.
        if self.multiline_block.is_none() && is_chain_continuation(trimmed) {
            if let Some(prev) = self.last_script.take() {
                let combined = format!("{prev}\n{trimmed}");
                let balance = brace_delta(&combined);
                if balance > 0 {
                    self.brace_balance = balance;
                    self.multiline_block = Some(combined);
                    return None;
                }
                self.last_script = Some(combined.clone());
                return Some(commit_statement(&mut self.arena, &combined, self.current_line_no));
            }
        }

        // Accumulate a statement whose brackets span several lines (`@state { ...`, `@compute x = [ ...`).
        if let Some(mut acc) = self.multiline_block.take() {
            if starts_new_statement(trimmed) {
                // The open block never closed: commit it as it is (the parser heals what it can)
                // instead of letting one unbalanced bracket swallow the rest of the stream.
                self.brace_balance = 0;
                let flushed = commit_statement(&mut self.arena, &acc, self.current_line_no - 1);
                if let Some(next) = self.process_raw_line_fresh(raw) {
                    return Some(next);
                }
                return Some(flushed);
            }
            acc.push(if acc.starts_with("@compute") || acc.starts_with("@action") || acc.starts_with("@every") {
                '\n'
            } else {
                ' '
            });
            acc.push_str(trimmed);
            self.brace_balance += brace_delta(trimmed);
            if self.brace_balance <= 0 {
                self.brace_balance = 0;
                self.last_script = is_script_statement(&acc).then(|| acc.clone());
                return Some(commit_statement(
                    &mut self.arena,
                    &acc,
                    self.current_line_no,
                ));
            } else {
                self.multiline_block = Some(acc);
                return None;
            }
        }
        let patch = self.process_raw_line_fresh(raw);
        if !trimmed.is_empty() {
            // A one-line script can be continued; anything else ends the chain.
            self.last_script = (self.multiline_block.is_none() && is_script_statement(trimmed)).then(|| trimmed.to_string());
        }
        patch
    }

    /// Handles a line that does not continue an open multi-line block.
    fn process_raw_line_fresh(&mut self, raw: &str) -> Option<LinePatch> {
        let trimmed = raw.trim();

        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
            return Some(LinePatch::NoOp {
                line: self.current_line_no,
            });
        }

        // Ignore accidental markdown code fences and stray HTML tags (`</br>`, `<hr/>`) from models.
        if trimmed.starts_with("```") || is_stray_html_tag(trimmed) {
            self.arena.diagnostics.push(ParseDiagnostic {
                line: self.current_line_no,
                severity: DiagnosticSeverity::Autofixed,
                message: "Stripped markdown code fence cleanly".to_string(),
                raw_line: trimmed.to_string(),
            });
            return Some(LinePatch::NoOp {
                line: self.current_line_no,
            });
        }

        if trimmed.starts_with("@shader") && trimmed.ends_with("\"\"\"") && trimmed.matches("\"\"\"").count() == 1 {
            self.shader_block = Some((trimmed.to_string(), String::new()));
            return None;
        }

        let delta = brace_delta(trimmed);
        if (trimmed.starts_with('@') || trimmed.contains('=')) && delta > 0 {
            self.brace_balance = delta;
            self.multiline_block = Some(trimmed.to_string());
            return None;
        }

        Some(commit_statement(
            &mut self.arena,
            trimmed,
            self.current_line_no,
        ))
    }
}

/// True when `line` begins a new statement: a directive or a widget definition (`name = Widget(`).
fn starts_new_statement(line: &str) -> bool {
    const DIRECTIVES: [&str; 7] = ["@meta", "@state", "@compute", "@action", "@every", "@source", "@shader"];
    if DIRECTIVES.iter().any(|d| line.starts_with(d)) || line.starts_with("@input") {
        return true;
    }
    let Some((lhs, rhs)) = line.split_once('=') else {
        return false;
    };
    let lhs = lhs.trim();
    let rhs = rhs.trim_start();
    // `x = Math.cos(a)` inside a JS block is not a widget definition: the name must be a widget.
    let callee: String = rhs
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    !lhs.is_empty()
        && lhs.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && rhs[callee.len()..].starts_with('(')
        && resolve_widget_name(&callee).is_some()
}

fn brace_delta(s: &str) -> i32 {
    let mut delta = 0i32;
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' | b'`' => {
                let q = bytes[i];
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i += 2;
                    } else if bytes[i] == q {
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                }
                continue;
            }
            b'{' | b'[' | b'(' => delta += 1,
            b'}' | b']' | b')' => delta -= 1,
            _ => {}
        }
        i += 1;
    }
    delta
}

/// `a, m = b, s = c` after `@compute h =`: the parts split at the top-level commas, when each
/// part after the first is `name = expression`. The first entry's name is empty (the caller
/// knows it). `None` for any other expression.
fn split_declaration_list(expr: &str) -> Option<Vec<(String, String)>> {
    let mut parts = Vec::new();
    let (mut depth, mut quote, mut start) = (0i32, None::<char>, 0usize);
    let mut prev = ' ';
    for (i, c) in expr.char_indices() {
        match quote {
            Some(q) => {
                if c == q && prev != '\\' {
                    quote = None;
                }
            }
            None => match c {
                '"' | '\'' | '`' => quote = Some(c),
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth -= 1,
                ',' if depth == 0 => {
                    parts.push(expr[start..i].trim().to_string());
                    start = i + 1;
                }
                _ => {}
            },
        }
        prev = c;
    }
    if parts.is_empty() {
        return None;
    }
    parts.push(expr[start..].trim().to_string());
    let mut out = vec![(String::new(), parts[0].clone())];
    for part in &parts[1..] {
        let (name, value) = part.split_once('=')?;
        let name = name.trim().trim_start_matches('$');
        let value = value.trim();
        let ident = !name.is_empty()
            && name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        // `a == b` or `x => y` is not a declaration.
        if !ident || value.is_empty() || value.starts_with('=') || value.starts_with('>') {
            return None;
        }
        out.push((name.to_string(), value.to_string()));
    }
    if out[0].1.is_empty() {
        return None;
    }
    Some(out)
}

/// Parses and commits a single statement line into `UiTreeArena` with full self-healing.
pub fn commit_statement(arena: &mut UiTreeArena, line: &str, line_no: usize) -> LinePatch {
    arena.committed_lines = arena.committed_lines.max(line_no);
    if line.trim() == "@done" {
        arena.done_said = true;
        return LinePatch::NoOp { line: line_no };
    }
    if !line.trim().is_empty() {
        arena.statements.push(line.trim().to_string());
    }

    // `@shader name = """` + GLSL lines + `"""`.
    if let Some(rest) = line.strip_prefix("@shader") {
        let name: String = rest
            .trim_start()
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        let code = rest
            .split_once("\"\"\"")
            .map(|(_, body)| body.rsplit_once("\"\"\"").map_or(body, |(code, _)| code))
            .unwrap_or("")
            .trim_start_matches('\n')
            .to_string();
        if name.is_empty() {
            return degrade_line(arena, line, line_no, "@shader needs a name: `@shader glow = \"\"\"`".to_string());
        }
        arena.shaders.insert(name.clone(), ShaderDef { code, line: line_no });
        arena.revision += 1;
        return LinePatch::DataDeclared { line: line_no, name };
    }

    // 1. Handle `@compute ident = <raw JS expression>` directly before general token parsing
    if let Some(rest) = line.strip_prefix("@compute") {
        let rest = rest.trim();
        if let Some(eq_idx) = rest.find('=') {
            let target = rest[..eq_idx].trim().trim_start_matches('$').to_string();
            let expr = rest[eq_idx + 1..].trim().to_string();
            // `@compute h = a, m = b, s = c` (a JavaScript `const` list): one compute per name.
            if let Some(more) = split_declaration_list(&expr) {
                let mut last = None;
                for (name, part) in std::iter::once((target.clone(), more[0].1.clone()))
                    .chain(more.into_iter().skip(1))
                {
                    last = Some((register_compute(arena, &name, part, line_no), name));
                }
                if let Some(((id, deps), target)) = last {
                    return LinePatch::ComputeRegistered {
                        line: line_no,
                        compute_id: id,
                        target,
                        dependencies: deps,
                    };
                }
            }
            if !target.is_empty() && !expr.is_empty() {
                let (id, deps) = register_compute(arena, &target, expr, line_no);
                return LinePatch::ComputeRegistered {
                    line: line_no,
                    compute_id: id,
                    target,
                    dependencies: deps,
                };
            }
        }
    }

    // 2. Handle `@action name(params?) = <target>`
    if let Some(rest) = line.strip_prefix("@action") {
        if let Some(patch) = parse_action_directive(arena, rest.trim(), line_no) {
            return patch;
        }
    }

    // 3. Handle `@every <ms> = <JS state mutation>` (animation and polling timers)
    if let Some(rest) = line.strip_prefix("@every") {
        if let Some((lhs, script)) = rest.split_once('=') {
            let digits: String = lhs.trim().chars().take_while(char::is_ascii_digit).collect();
            let script = script.trim();
            if let (Ok(ms), false) = (digits.parse::<u64>(), script.is_empty()) {
                // One timer per interval: re-emitting `@every 33 = ...` replaces the previous one.
                let ms = ms.clamp(16, 3_600_000);
                let name = format!("__every_{ms}");
                if let Some(patch) =
                    parse_action_directive(arena, &format!("{name}() = {script}"), line_no)
                {
                    arena.timers.insert(name, ms);
                    return patch;
                }
            }
        }
    }

    let lexed = lex_line(line);
    if lexed.autofixed_unclosed_string {
        arena.diagnostics.push(ParseDiagnostic {
            line: line_no,
            severity: DiagnosticSeverity::Autofixed,
            message: "Auto-closed unterminated string literal at end of streamed line".to_string(),
            raw_line: line.to_string(),
        });
    }

    if lexed.tokens.is_empty() {
        return LinePatch::NoOp { line: line_no };
    }

    let mut cursor = TokenCursor::new(&lexed.tokens);

    // 3. Handle `@state { ... }` and `@meta { ... }`
    if let Some(Token::Directive(dir)) = cursor.peek() {
        let dir = *dir;
        cursor.next();
        match dir {
            "state" => match cursor.parse_map_or_json(arena, line_no) {
                Ok(map) => {
                    let mut keys = Vec::with_capacity(map.len());
                    for (k, prop) in map {
                        keys.push(k.clone());
                        arena.initial_state.insert(k, prop.to_json_value());
                    }
                    arena.revision += 1;
                    return LinePatch::StateSeeded {
                        line: line_no,
                        keys,
                    };
                }
                Err(reason) => return degrade_line(arena, line, line_no, reason),
            },
            "meta" => match cursor.parse_map_or_json(arena, line_no) {
                Ok(map) => {
                    if let Some(t) = map.get("title").and_then(PropValue::as_str) {
                        arena.meta.title = Some(t.to_string());
                    }
                    if let Some(d) = map.get("description").and_then(PropValue::as_str) {
                        arena.meta.description = Some(d.to_string());
                    }
                    if let Some(a) = map.get("accent").and_then(PropValue::as_str) {
                        arena.meta.accent = Some(a.to_string());
                    }
                    if let Some(PropValue::List(goals)) = map.get("goals") {
                        arena.meta.goals = goals.iter().filter_map(|g| g.as_str().map(str::to_string)).take(10).collect();
                    }
                    // follow-ups belong to the version of this `@meta` line: an absent key clears them
                    arena.meta.next = match map.get("next") {
                        Some(PropValue::List(next)) => next
                            .iter()
                            .filter_map(|g| g.as_str().map(|s| s.trim().chars().take(80).collect::<String>()))
                            .filter(|s| !s.is_empty())
                            .take(4)
                            .collect(),
                        _ => Vec::new(),
                    };
                    arena.meta.ask = map
                        .get("ask")
                        .and_then(PropValue::as_str)
                        .map(str::trim)
                        .filter(|a| !a.is_empty())
                        .map(|a| a.chars().take(140).collect());
                    if let Some(PropValue::List(caps)) = map.get("capabilities") {
                        arena.meta.requested_capabilities = caps
                            .iter()
                            .filter_map(|c| c.as_str().map(str::to_string))
                            .collect();
                    }
                    arena.revision += 1;
                    return LinePatch::MetaUpdated { line: line_no };
                }
                Err(reason) => return degrade_line(arena, line, line_no, reason),
            },
            "source" | "input" => {
                let name = match (cursor.next(), cursor.next()) {
                    (Some(Token::Ident(n) | Token::StatePtr(n)), Some(Token::Equals)) => {
                        n.trim_start_matches(['$', '/']).to_string()
                    }
                    _ => {
                        // `@source: null`, `@source none`, `@input {}`: an empty directive says nothing.
                        let rest = line.trim_start().trim_start_matches('@').trim_start_matches(dir).trim();
                        let rest = rest.trim_start_matches([':', '=']).trim();
                        if matches!(rest, "" | "null" | "none" | "{}" | "[]" | "undefined") {
                            arena.diagnostics.push(ParseDiagnostic {
                                line: line_no,
                                severity: DiagnosticSeverity::Autofixed,
                                message: format!("Ignored an empty `@{dir}` line"),
                                raw_line: line.to_string(),
                            });
                            return LinePatch::NoOp { line: line_no };
                        }
                        return degrade_line(arena, line, line_no, format!("Expected `@{dir} name = {{...}}`"));
                    }
                };
                let map = match cursor.parse_map_or_json(arena, line_no) {
                    Ok(map) => map,
                    Err(reason) => return degrade_line(arena, line, line_no, reason),
                };
                let text = |k: &str| map.get(k).and_then(PropValue::as_str).map(str::to_string);
                let flag = |k: &str| map.get(k).and_then(PropValue::as_bool).unwrap_or(false);
                if dir == "source" {
                    let file = map.get("file").and_then(|v| match v {
                        PropValue::Bool(true) => Some("any".to_string()),
                        PropValue::String(s) => Some(s.trim_start_matches('.').to_ascii_lowercase()),
                        _ => None,
                    });
                    // `url: $full_url` takes the whole URL from a state key or `@compute`.
                    let url = match map.get("url") {
                        Some(PropValue::StatePointer(p)) => format!("${}", p.trim_start_matches(['$', '/'])),
                        _ => text("url").unwrap_or_default(),
                    };
                    let system = text("system").map(|s| s.to_ascii_lowercase());
                    if url.is_empty() && file.is_none() && system.is_none() {
                        return degrade_line(arena, line, line_no, "@source needs a `url`, `file` or `system`".to_string());
                    }
                    let keep = map
                        .get("keep")
                        .and_then(PropValue::as_f64)
                        .filter(|n| *n >= 1.0)
                        .map(|n| (n as usize).min(1000));
                    let headers = match map.get("headers") {
                        Some(PropValue::Map(h)) => h
                            .iter()
                            .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string())))
                            .collect(),
                        _ => BTreeMap::new(),
                    };
                    let every_secs = map
                        .get("every")
                        .and_then(PropValue::as_f64)
                        .filter(|s| *s > 0.0)
                        // A local reading may refresh every second; a web API at most every 10 s.
                        .map(|s| (s as u64).max(if system.is_some() { 1 } else { 10 }));
                    arena.sources.insert(
                        name.clone(),
                        SourceDef {
                            name: name.clone(),
                            url,
                            every_secs,
                            pick: text("pick").or_else(|| text("path")),
                            headers,
                            file,
                            label: text("label"),
                            system,
                            keep,
                            line: line_no,
                        },
                    );
                    if keep.is_some() {
                        arena.initial_state.entry(format!("{name}_history")).or_insert(Value::Array(Vec::new()));
                    }
                    // The data, its status and its error are state keys widgets can read at once.
                    for (key, value) in [
                        (name.clone(), Value::Null),
                        (format!("{name}_status"), Value::String("waiting".into())),
                        (format!("{name}_error"), Value::String(String::new())),
                        (format!("{name}_updated"), Value::String(String::new())),
                        (format!("{name}_updated_ms"), Value::from(0)),
                    ] {
                        arena.initial_state.entry(key).or_insert(value);
                    }
                } else {
                    let secret = flag("secret");
                    arena.inputs.insert(
                        name.clone(),
                        InputDef {
                            name: name.clone(),
                            label: text("label").unwrap_or_else(|| name.replace('_', " ")),
                            placeholder: text("placeholder"),
                            help: text("help"),
                            secret,
                            host: text("host").or_else(|| text("for")),
                            optional: flag("optional"),
                            line: line_no,
                        },
                    );
                    if !secret {
                        let default = map.get("default").map(PropValue::to_json_value);
                        arena
                            .initial_state
                            .entry(name.clone())
                            .or_insert(default.unwrap_or(Value::String(String::new())));
                    }
                }
                arena.revision += 1;
                return LinePatch::DataDeclared { line: line_no, name };
            }
            other => {
                return degrade_line(
                    arena,
                    line,
                    line_no,
                    format!("Unknown directive @{other}"),
                );
            }
        }
    }

    // 4. Handle `identifier = Component(args...)` or bare `Component(args...)` (assumed root)
    let (symbol, comp_name) = match (cursor.peek(), cursor.peek_n(1)) {
        (Some(Token::Ident(sym)), Some(Token::Equals)) => {
            let sym = sym.to_string();
            cursor.next();
            cursor.next();
            match cursor.next() {
                Some(Token::Ident(comp)) => (Some(sym), comp.to_string()),
                _ => {
                    return degrade_line(
                        arena,
                        line,
                        line_no,
                        format!("Expected component constructor after `{sym} =`"),
                    );
                }
            }
        }
        (Some(Token::Ident(comp)), Some(Token::LParen)) => {
            // A bare widget line is the root only while the workspace has none: a stray
            // `Text(...)` after `root = Stack(...)` must not replace the whole interface.
            if arena.symbols.contains_key("root") {
                return degrade_line(
                    arena,
                    line,
                    line_no,
                    "A widget line without a name, after `root`: ignored".to_string(),
                );
            }
            let comp = comp.to_string();
            cursor.next();
            (Some("root".to_string()), comp)
        }
        _ => {
            return degrade_line(
                arena,
                line,
                line_no,
                "Unrecognized OpenUI statement syntax".to_string(),
            );
        }
    };

    match build_widget_node(
        arena,
        &mut cursor,
        symbol.clone(),
        &comp_name,
        line_no,
        line,
    ) {
        Ok((node_id, kind, resolved_placeholder)) => {
            if symbol.as_deref() == Some("root") || arena.root.is_none() {
                arena.root = Some(node_id);
            }
            arena.mark_dirty_bubble(node_id, DirtyFlags::ALL);
            LinePatch::NodeCommitted {
                line: line_no,
                node_id,
                symbol,
                kind,
                resolved_placeholder,
            }
        }
        Err(reason) => degrade_line(arena, line, line_no, reason),
    }
}

fn parse_action_directive(arena: &mut UiTreeArena, rest: &str, line_no: usize) -> Option<LinePatch> {
    let eq_idx = rest.find('=')?;
    let lhs = rest[..eq_idx].trim();
    let rhs = rest[eq_idx + 1..].trim();
    if lhs.is_empty() || rhs.is_empty() {
        return None;
    }

    let (name, params) = if let Some(lp) = lhs.find('(') {
        let name = lhs[..lp].trim().to_string();
        let inner = lhs[lp + 1..].trim_end_matches(')');
        let params = inner
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.trim_start_matches('$').to_string())
            .collect();
        (name, params)
    } else {
        (lhs.to_string(), Vec::new())
    };

    let target = if let Some(uri) = rhs.strip_prefix("mcp://") {
        let (path, args_expr) = split_call_args(uri);
        let mut parts = path.splitn(2, '/');
        let server = parts.next().unwrap_or("default").to_string();
        let tool = parts.next().unwrap_or("call").to_string();
        ActionTarget::McpTool {
            server,
            tool,
            args_expr,
        }
    } else if let Some(uri) = rhs.strip_prefix("wasm://") {
        let (path, args_expr) = split_call_args(uri);
        let mut parts = path.splitn(2, '/');
        let module = parts.next().unwrap_or("analytics").to_string();
        let func = parts.next().unwrap_or("run").to_string();
        ActionTarget::WasmPlugin {
            module,
            func,
            args_expr,
        }
    } else if let Some(uri) = rhs.strip_prefix("cap://") {
        let (path, payload_expr) = split_call_args(uri);
        let mut parts = path.splitn(2, '/');
        let capability = parts.next().unwrap_or("shell.exec").to_string();
        let resource = parts.next().unwrap_or("*").to_string();
        ActionTarget::HostCapability {
            capability,
            resource,
            payload_expr,
        }
    } else {
        ActionTarget::MicroScript(rhs.to_string())
    };

    let action_id = if let Some(&existing) = arena.action_by_name.get(&name) {
        if let Some(act) = arena.actions.get_mut(existing) {
            act.params = params;
            act.target = target;
            act.source_line = line_no;
        }
        existing
    } else {
        let id = arena.actions.insert_with_key(|id| ActionDef {
            id,
            name: name.clone(),
            params,
            target,
            source_line: line_no,
        });
        arena.action_by_name.insert(name.clone(), id);
        id
    };

    // `on_select: pick` written before `@action pick`: the reference became a placeholder node.
    if let Some(&ph) = arena.symbols.get(&name) {
        if arena.nodes.get(ph).is_some_and(|n| n.kind == WidgetKind::PendingPlaceholder) {
            let is_ph = |v: &PropValue| matches!(v, PropValue::Node(id) if *id == ph);
            for node in arena.nodes.values_mut() {
                for v in node.named_props.values_mut().chain(node.args.iter_mut()) {
                    if is_ph(v) {
                        *v = PropValue::ActionRef(name.clone());
                    }
                }
                node.children.retain(|c| *c != ph);
            }
            arena.nodes.remove(ph);
            arena.symbols.remove(&name);
        }
    }

    arena.revision += 1;
    Some(LinePatch::ActionRegistered {
        line: line_no,
        action_id,
        name,
    })
}

fn split_call_args(uri: &str) -> (&str, String) {
    if let Some(lp) = uri.find('(') {
        let path = uri[..lp].trim();
        let args = uri[lp + 1..].trim().trim_end_matches(')').trim();
        (
            path,
            if args.is_empty() {
                "{}".to_string()
            } else {
                args.to_string()
            },
        )
    } else {
        (uri.trim(), "{}".to_string())
    }
}

fn build_widget_node(
    arena: &mut UiTreeArena,
    cursor: &mut TokenCursor<'_>,
    symbol: Option<String>,
    comp_name: &str,
    line_no: usize,
    raw_line: &str,
) -> Result<(NodeId, WidgetKind, bool), String> {
    let resolved = match resolve_widget_name(comp_name) {
        Some(r) => {
            if r.healed_from_alias {
                arena.diagnostics.push(ParseDiagnostic {
                    line: line_no,
                    severity: DiagnosticSeverity::Autofixed,
                    message: format!(
                        "Mapped alias `{comp_name}` -> native primitive `{}`",
                        r.kind.as_str()
                    ),
                    raw_line: raw_line.to_string(),
                });
            }
            r
        }
        None => {
            // Self-healing per spec Section 3: unknown component degrades cleanly to Text card without crashing!
            arena.diagnostics.push(ParseDiagnostic {
                line: line_no,
                severity: DiagnosticSeverity::Warning,
                message: format!(
                    "Unknown widget `{comp_name}` outside 30-primitive catalog; degraded to DiagnosticFallback"
                ),
                raw_line: raw_line.to_string(),
            });
            crate::catalog::ResolvedWidget {
                kind: WidgetKind::DiagnosticFallback,
                healed_from_alias: true,
                implied_dir: None,
            }
        }
    };

    if matches!(cursor.peek(), Some(Token::LParen)) {
        cursor.next();
    }

    let mut args = Vec::new();
    let mut named_props = BTreeMap::new();
    if let Some(dir) = resolved.implied_dir {
        named_props.insert("dir".to_string(), PropValue::String(dir.to_string()));
    }
    if resolved.kind == WidgetKind::DiagnosticFallback {
        named_props.insert(
            "unknown_component".to_string(),
            PropValue::String(comp_name.to_string()),
        );
    }

    while let Some(tok) = cursor.peek() {
        if matches!(tok, Token::RParen) {
            cursor.next();
            break;
        }
        if matches!(tok, Token::Comma) {
            cursor.next();
            continue;
        }

        // Named argument `key: value`
        if let (Some(Token::Ident(key)), Some(Token::Colon)) = (cursor.peek(), cursor.peek_n(1)) {
            let key = key.to_string();
            cursor.next();
            cursor.next();
            let val = parse_arg_value(arena, cursor, line_no, raw_line)?;
            named_props.insert(key, val);
        } else {
            let val = parse_arg_value(arena, cursor, line_no, raw_line)?;
            args.push(val);
        }

        if matches!(cursor.peek(), Some(Token::Comma)) {
            cursor.next();
        }
    }

    let args = bind_named_args(resolved.kind, args, &mut named_props);

    // Collect direct child NodeIds and reactive state pointers
    let mut children: SmallVec<[NodeId; 8]> = SmallVec::new();
    let mut ptr_set = BTreeSet::new();
    for arg in &args {
        collect_child_nodes(arg, &mut children);
        arg.collect_pointers(&mut ptr_set);
    }
    for val in named_props.values() {
        collect_child_nodes(val, &mut children);
        val.collect_pointers(&mut ptr_set);
    }
    let bound_pointers: SmallVec<[String; 2]> = ptr_set.into_iter().collect();

    // Allocate or upgrade an existing forward-reference placeholder in O(1) without breaking parent NodeId edges!
    let mut resolved_placeholder = false;
    let node_id = if let Some(ref sym) = symbol {
        if let Some(&existing_id) = arena.symbols.get(sym) {
            resolved_placeholder = arena
                .nodes
                .get(existing_id)
                .is_some_and(|n| n.kind == WidgetKind::PendingPlaceholder);
            if let Some(existing) = arena.nodes.get_mut(existing_id) {
                // Detach old inline children parent pointers if redefining
                let prev_parent = existing.parent;
                existing.kind = resolved.kind;
                existing.args = args;
                existing.named_props = named_props;
                existing.children = children.clone();
                existing.bound_pointers = bound_pointers;
                existing.source_line = line_no;
                existing.dirty = DirtyFlags::ALL;
                existing.revision += 1;
                existing.parent = prev_parent;
            }
            existing_id
        } else {
            let id = arena.nodes.insert_with_key(|id| {
                let mut n = UiNode::new(id, Some(sym.clone()), resolved.kind, line_no);
                n.args = args;
                n.named_props = named_props;
                n.children = children.clone();
                n.bound_pointers = bound_pointers;
                n
            });
            arena.symbols.insert(sym.clone(), id);
            id
        }
    } else {
        arena.nodes.insert_with_key(|id| {
            let mut n = UiNode::new(id, None, resolved.kind, line_no);
            n.args = args;
            n.named_props = named_props;
            n.children = children.clone();
            n.bound_pointers = bound_pointers;
            n
        })
    };

    // a widget that would contain itself is dropped from the list: a cycle hangs the layout
    let safe: Vec<NodeId> = children.iter().copied().filter(|&c| c != node_id && !contains(arena, c, node_id)).collect();
    if safe.len() != children.len() {
        if let Some(n) = arena.nodes.get_mut(node_id) {
            n.children = safe.iter().copied().collect();
        }
    }
    for &child_id in &safe {
        if let Some(child) = arena.nodes.get_mut(child_id) {
            child.parent = Some(node_id);
        }
    }

    Ok((node_id, resolved.kind, resolved_placeholder))
}

/// `target` is `from` or below it
fn contains(arena: &UiTreeArena, from: NodeId, target: NodeId) -> bool {
    let mut seen = std::collections::BTreeSet::new();
    let mut stack = vec![from];
    while let Some(id) = stack.pop() {
        if id == target {
            return true;
        }
        if seen.insert(id) {
            if let Some(n) = arena.nodes.get(id) {
                stack.extend(n.children.iter().copied());
            }
        }
    }
    false
}

/// Registers or replaces the `@compute` that writes `target`.
fn register_compute(
    arena: &mut UiTreeArena,
    target: &str,
    expr: String,
    line_no: usize,
) -> (ComputeId, Vec<String>) {
    let deps = extract_js_dependencies(&expr);
    let id = if let Some(&existing_id) = arena.compute_by_target.get(target) {
        if let Some(c) = arena.computes.get_mut(existing_id) {
            c.expression = expr;
            c.dependencies = deps.clone();
            c.source_line = line_no;
        }
        existing_id
    } else {
        let id = arena.computes.insert_with_key(|id| ComputeDef {
            id,
            target: target.to_string(),
            expression: expr,
            dependencies: deps.clone(),
            source_line: line_no,
        });
        arena.compute_by_target.insert(target.to_string(), id);
        id
    };
    arena.revision += 1;
    (id, deps)
}

/// Parses one widget argument.
///
/// The lexer drops operator characters, so `"avg " + $p + "%"` arrives as three values. When a
/// scalar value is followed by an operator, a call or a leading `!`, the whole argument is an
/// inline JS expression: it becomes a synthetic `@compute` and the argument points at its result.
fn parse_arg_value(
    arena: &mut UiTreeArena,
    cursor: &mut TokenCursor<'_>,
    line_no: usize,
    raw_line: &str,
) -> Result<PropValue, String> {
    let start = cursor.offset();
    // `Object.keys($budgets)`, `Math.round($x)`, `new Date($t)`: JavaScript, not a child reference.
    if let Some(start) = start {
        const JS_HEADS: [&str; 10] =
            ["Object.", "Math.", "JSON.", "Array.", "Number(", "Number.", "String(", "Date.", "new ", "Boolean("];
        if JS_HEADS.iter().any(|h| raw_line[start..].starts_with(h)) {
            let end = scan_expression_end(raw_line, start);
            let expr = raw_line[start..end].trim().to_string();
            cursor.skip_to(end);
            let owner = line_symbol(raw_line).map_or_else(|| format!("L{line_no}"), str::to_string);
            let target = format!("__expr_{owner}_{start}");
            register_compute(arena, &target, expr, line_no);
            return Ok(PropValue::StatePointer(target));
        }
    }
    // `["Value of " + $fmt($amount), "Rate"]`: a data list holding expressions is one JS expression.
    if let (Some(start), Some(Token::LBracket)) = (start, cursor.peek()) {
        let end = scan_expression_end(raw_line, start);
        let text = &raw_line[start..end];
        let inner = text.trim().trim_start_matches('[');
        let has_call = inner.contains("$") && {
            // `$name(` calls a helper.
            let b = inner.as_bytes();
            (0..b.len()).any(|i| {
                b[i] == b'$' && {
                    let mut j = i + 1;
                    while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_') {
                        j += 1;
                    }
                    j > i + 1 && b.get(j) == Some(&b'(')
                }
            })
        };
        if !calls_widget(text) && (has_call || has_operator_outside_quotes(inner.trim_end_matches(']'))) {
            let expr = text.trim().to_string();
            cursor.skip_to(end);
            let owner = line_symbol(raw_line).map_or_else(|| format!("L{line_no}"), str::to_string);
            let target = format!("__expr_{owner}_{start}");
            register_compute(arena, &target, expr, line_no);
            return Ok(PropValue::StatePointer(target));
        }
    }
    // `(a || b) && c`: a parenthesised expression is never a literal.
    if let (Some(start), Some(Token::LParen)) = (start, cursor.peek()) {
        let end = scan_expression_end(raw_line, start);
        let expr = raw_line[start..end].trim().to_string();
        cursor.skip_to(end);
        let owner = line_symbol(raw_line).map_or_else(|| format!("L{line_no}"), str::to_string);
        let target = format!("__expr_{owner}_{start}");
        register_compute(arena, &target, expr, line_no);
        return Ok(PropValue::StatePointer(target));
    }
    let val = cursor.parse_prop_value(arena, line_no, raw_line)?;
    let Some(start) = start else {
        return Ok(val);
    };
    // `["Sun", "Mon"][$day]`: a list literal indexed or combined is an expression too.
    let data_list = matches!(&val, PropValue::List(items) if !items.iter().any(|i| matches!(i, PropValue::Node(_))));
    if data_list && matches!(cursor.peek(), Some(Token::LBracket)) {
        let end = scan_expression_end(raw_line, start);
        let expr = raw_line[start..end].trim().to_string();
        cursor.skip_to(end);
        let owner = line_symbol(raw_line).map_or_else(|| format!("L{line_no}"), str::to_string);
        let target = format!("__expr_{owner}_{start}");
        register_compute(arena, &target, expr, line_no);
        return Ok(PropValue::StatePointer(target));
    }
    if !matches!(
        val,
        PropValue::String(_)
            | PropValue::Number(_)
            | PropValue::StatePointer(_)
            | PropValue::Bool(_)
            | PropValue::Null
    ) {
        return Ok(val);
    }

    let bytes = raw_line.as_bytes();
    let mut expr_start = start;
    while expr_start > 0 && bytes[expr_start - 1] == b'!' {
        expr_start -= 1;
    }
    let next = cursor.offset();
    let continues = match cursor.peek() {
        None | Some(Token::Comma | Token::RParen | Token::RBracket | Token::RBrace) => false,
        Some(Token::Equals | Token::LParen) => true,
        Some(Token::Number(_)) if next.is_some_and(|o| bytes.get(o) == Some(&b'-')) => true,
        Some(_) => has_operator_outside_quotes(&raw_line[start..next.unwrap_or(raw_line.len())]),
    };
    if expr_start == start && !continues {
        return Ok(val);
    }

    let end = scan_expression_end(raw_line, start);
    let expr = raw_line[expr_start..end].trim().to_string();
    cursor.skip_to(end);
    let owner = line_symbol(raw_line).map_or_else(|| format!("L{line_no}"), str::to_string);
    let target = format!("__expr_{owner}_{expr_start}");
    register_compute(arena, &target, expr, line_no);
    Ok(PropValue::StatePointer(target))
}

/// True when `s` holds a JS operator character outside string literals.
fn is_script_statement(line: &str) -> bool {
    let l = line.trim_start();
    l.starts_with("@compute") || l.starts_with("@action") || l.starts_with("@every")
}

/// `.filter(...)`, `&& $x`, `|| []`, `? a : b`: a line that only makes sense after the previous one.
fn is_chain_continuation(line: &str) -> bool {
    let mut chars = line.chars();
    match (chars.next(), chars.next()) {
        (Some('.'), Some(c)) => c.is_ascii_alphabetic() || c == '.',
        (Some('&'), Some('&')) | (Some('|'), Some('|')) | (Some('?'), Some('?')) => true,
        (Some('?' | ':' | '+' | '*'), Some(' ')) => true,
        _ => false,
    }
}

/// `<br>`, `</br>`, `<hr />`: a line that is one HTML tag and nothing else.
fn is_stray_html_tag(line: &str) -> bool {
    let Some(inner) = line.strip_prefix('<').and_then(|r| r.strip_suffix('>')) else {
        return false;
    };
    let inner = inner.trim().trim_start_matches('/').trim_end_matches('/').trim();
    !inner.is_empty() && inner.len() <= 32 && inner.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '-'))
}

/// True when `text` calls a catalog widget (`Badge(`): such a list holds children, not data.
fn calls_widget(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_alphabetic() && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_' || bytes[i - 1] == b'$' || bytes[i - 1] == b'.')) {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            if bytes.get(i) == Some(&b'(') && resolve_widget_name(&text[start..i]).is_some() {
                return true;
            }
            continue;
        }
        i += 1;
    }
    false
}

fn has_operator_outside_quotes(s: &str) -> bool {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in s.chars() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            '+' | '-' | '*' | '/' | '%' | '?' | '<' | '>' | '=' | '!' | '&' | '|' => return true,
            _ => {}
        }
    }
    false
}

/// Byte offset where the argument that starts at `start` ends: the first `,` or closing bracket
/// at depth 0, outside string literals.
fn scan_expression_end(raw: &str, start: usize) -> usize {
    let bytes = raw.as_bytes();
    let mut depth = 0i32;
    let mut quote: Option<u8> = None;
    let mut i = start;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' | b'`' => quote = Some(b),
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => {
                    if depth == 0 {
                        return i;
                    }
                    depth -= 1;
                }
                b',' if depth == 0 => return i,
                _ => {}
            }
        }
        i += 1;
    }
    bytes.len()
}

/// The symbol a statement line defines (`kpi_open` in `kpi_open = Stat(...)`).
fn line_symbol(raw: &str) -> Option<&str> {
    let (lhs, _) = raw.split_once('=')?;
    let lhs = lhs.trim();
    (!lhs.is_empty() && lhs.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')).then_some(lhs)
}

/// Moves named arguments into the positional slots the renderer reads (`catalog::arg_slots`),
/// then pours the positional arguments into the slots still free.
///
/// `Stat(label: "Open", value: $n)` and `Split(ratio: 0.6, [a, b])` thus build the same nodes as
/// `Stat("Open", $n)` and `Split(0.6, [a, b])`. A widget without named slot arguments keeps its
/// arguments unchanged.
fn bind_named_args(
    kind: WidgetKind,
    args: Vec<PropValue>,
    named: &mut BTreeMap<String, PropValue>,
) -> Vec<PropValue> {
    let slots = arg_slots(kind);
    let mut bound: Vec<Option<PropValue>> = vec![None; slots.len()];
    let mut any_named = false;
    for (slot, (name, aliases)) in bound.iter_mut().zip(slots) {
        let key = std::iter::once(name)
            .chain(aliases.iter())
            .find(|k| named.contains_key(**k));
        if let Some(key) = key {
            *slot = named.remove(*key);
            any_named = true;
        }
    }
    if !any_named {
        return args;
    }

    let mut positional = args.into_iter().peekable();
    for slot in bound.iter_mut().filter(|s| s.is_none()) {
        match positional.next() {
            Some(v) => *slot = Some(v),
            None => break,
        }
    }
    let mut out: Vec<PropValue> = bound
        .into_iter()
        .map(|s| s.unwrap_or(PropValue::Null))
        .collect();
    if positional.peek().is_none() {
        while matches!(out.last(), Some(PropValue::Null)) {
            out.pop();
        }
    }
    out.extend(positional);
    out
}

fn collect_child_nodes(prop: &PropValue, out: &mut SmallVec<[NodeId; 8]>) {
    match prop {
        PropValue::Node(id) => {
            if !out.contains(id) {
                out.push(*id);
            }
        }
        PropValue::List(items) => {
            for item in items {
                collect_child_nodes(item, out);
            }
        }
        _ => {}
    }
}

fn ensure_symbol_placeholder(arena: &mut UiTreeArena, sym: &str, line_no: usize) -> NodeId {
    if let Some(&id) = arena.symbols.get(sym) {
        return id;
    }
    let id = arena.nodes.insert_with_key(|id| {
        let mut n = UiNode::new(
            id,
            Some(sym.to_string()),
            WidgetKind::PendingPlaceholder,
            line_no,
        );
        n.args.push(PropValue::String(sym.to_string()));
        n
    });
    arena.symbols.insert(sym.to_string(), id);
    id
}

fn degrade_line(
    arena: &mut UiTreeArena,
    raw_line: &str,
    line_no: usize,
    reason: String,
) -> LinePatch {
    arena.diagnostics.push(ParseDiagnostic {
        line: line_no,
        severity: DiagnosticSeverity::DegradedLine,
        message: reason.clone(),
        raw_line: raw_line.to_string(),
    });
    let node_id = arena.nodes.insert_with_key(|id| {
        let mut n = UiNode::new(id, None, WidgetKind::DiagnosticFallback, line_no);
        n.args.push(PropValue::String(raw_line.to_string()));
        n.named_props
            .insert("error".to_string(), PropValue::String(reason.clone()));
        n
    });
    if arena.root.is_none() {
        arena.root = Some(node_id);
    }
    arena.revision += 1;
    LinePatch::DegradedFallback {
        line: line_no,
        node_id,
        reason,
    }
}

struct TokenCursor<'a> {
    tokens: &'a [SpannedToken<'a>],
    pos: usize,
}

impl<'a> TokenCursor<'a> {
    fn new(tokens: &'a [SpannedToken<'a>]) -> Self {
        Self { tokens, pos: 0 }
    }

    fn peek(&self) -> Option<&'a Token<'a>> {
        self.tokens.get(self.pos).map(|s| &s.token)
    }

    fn peek_n(&self, offset: usize) -> Option<&'a Token<'a>> {
        self.tokens.get(self.pos + offset).map(|s| &s.token)
    }

    fn next(&mut self) -> Option<&'a Token<'a>> {
        let t = self.tokens.get(self.pos).map(|s| &s.token);
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    /// Byte offset in the source line of the next token.
    fn offset(&self) -> Option<usize> {
        self.tokens.get(self.pos).map(|s| s.offset)
    }

    /// Skips every token that starts before `end`.
    fn skip_to(&mut self, end: usize) {
        while self.offset().is_some_and(|o| o < end) {
            self.pos += 1;
        }
    }

    fn parse_prop_value(
        &mut self,
        arena: &mut UiTreeArena,
        line_no: usize,
        raw_line: &str,
    ) -> Result<PropValue, String> {
        match self.peek() {
            None => Ok(PropValue::Null),
            Some(Token::StringLit(s)) => {
                let s = s.clone();
                self.next();
                Ok(PropValue::String(s))
            }
            Some(Token::Number(n)) => {
                let n = *n;
                self.next();
                Ok(PropValue::Number(n))
            }
            Some(Token::StatePtr(ptr)) => {
                let p = normalize_pointer_path(ptr);
                self.next();
                Ok(PropValue::StatePointer(p))
            }
            Some(Token::Directive(act)) => {
                let a = (*act).to_string();
                self.next();
                Ok(PropValue::ActionRef(a))
            }
            Some(Token::LBracket) => {
                self.next();
                let mut items = Vec::new();
                while let Some(tok) = self.peek() {
                    if matches!(tok, Token::RBracket | Token::RParen) {
                        if matches!(tok, Token::RBracket) {
                            self.next();
                        }
                        break;
                    }
                    if matches!(tok, Token::Comma) {
                        self.next();
                        continue;
                    }
                    items.push(self.parse_prop_value(arena, line_no, raw_line)?);
                    if matches!(self.peek(), Some(Token::Comma)) {
                        self.next();
                    }
                }
                Ok(PropValue::List(items))
            }
            Some(Token::LBrace) => {
                let map = self.parse_map_or_json(arena, line_no)?;
                Ok(PropValue::Map(map))
            }
            Some(Token::Ident(ident)) => {
                let ident_str = *ident;
                match ident_str {
                    "true" => {
                        self.next();
                        Ok(PropValue::Bool(true))
                    }
                    "false" => {
                        self.next();
                        Ok(PropValue::Bool(false))
                    }
                    "null" | "none" => {
                        self.next();
                        Ok(PropValue::Null)
                    }
                    _ => {
                        // Inline widget call `Title("Filter")` vs symbolic node/action reference `sidebar`
                        if matches!(self.peek_n(1), Some(Token::LParen)) {
                            self.next();
                            let (child_id, _, _) = build_widget_node(
                                arena,
                                self,
                                None,
                                ident_str,
                                line_no,
                                raw_line,
                            )?;
                            Ok(PropValue::Node(child_id))
                        } else {
                            self.next();
                            if arena.action_by_name.contains_key(ident_str) {
                                Ok(PropValue::ActionRef(ident_str.to_string()))
                            } else if arena.initial_state.contains_key(ident_str)
                                || arena.compute_by_target.contains_key(ident_str)
                            {
                                Ok(PropValue::StatePointer(normalize_pointer_root(ident_str)))
                            } else {
                                let placeholder_id =
                                    ensure_symbol_placeholder(arena, ident_str, line_no);
                                Ok(PropValue::Node(placeholder_id))
                            }
                        }
                    }
                }
            }
            Some(other) => Err(format!("Unexpected token in expression: {other:?}")),
        }
    }

    fn parse_map_or_json(
        &mut self,
        arena: &mut UiTreeArena,
        line_no: usize,
    ) -> Result<BTreeMap<String, PropValue>, String> {
        if !matches!(self.peek(), Some(Token::LBrace)) {
            return Err("Expected `{` to open map block".to_string());
        }
        self.next();
        let mut out = BTreeMap::new();
        while let Some(tok) = self.peek() {
            if matches!(tok, Token::RBrace) {
                self.next();
                break;
            }
            if matches!(tok, Token::Comma) {
                self.next();
                continue;
            }
            let key = match self.next() {
                Some(Token::Ident(k)) => (*k).to_string(),
                Some(Token::StringLit(k)) => k.clone(),
                other => return Err(format!("Expected map key, found {other:?}")),
            };
            if matches!(self.peek(), Some(Token::Colon | Token::Equals)) {
                self.next();
            }
            let val = self.parse_json_like_value(arena, line_no)?;
            out.insert(key, val);
            if matches!(self.peek(), Some(Token::Comma)) {
                self.next();
            }
        }
        Ok(out)
    }

    /// Parses literal values inside `@state { ... }` or inline `{ ... }` objects without turning unknown identifiers into UI placeholders.
    fn parse_json_like_value(
        &mut self,
        arena: &mut UiTreeArena,
        line_no: usize,
    ) -> Result<PropValue, String> {
        match self.peek() {
            None => Ok(PropValue::Null),
            Some(Token::StringLit(s)) => {
                let s = s.clone();
                self.next();
                Ok(PropValue::String(s))
            }
            Some(Token::Number(n)) => {
                let n = *n;
                self.next();
                Ok(PropValue::Number(n))
            }
            Some(Token::StatePtr(p)) => {
                let p = normalize_pointer_path(p);
                self.next();
                Ok(PropValue::StatePointer(p))
            }
            Some(Token::LBracket) => {
                self.next();
                let mut list = Vec::new();
                while let Some(tok) = self.peek() {
                    if matches!(tok, Token::RBracket) {
                        self.next();
                        break;
                    }
                    if matches!(tok, Token::Comma) {
                        self.next();
                        continue;
                    }
                    list.push(self.parse_json_like_value(arena, line_no)?);
                    if matches!(self.peek(), Some(Token::Comma)) {
                        self.next();
                    }
                }
                Ok(PropValue::List(list))
            }
            Some(Token::LBrace) => {
                let map = self.parse_map_or_json(arena, line_no)?;
                Ok(PropValue::Map(map))
            }
            Some(Token::Ident(id)) => {
                let s = *id;
                self.next();
                match s {
                    "true" => Ok(PropValue::Bool(true)),
                    "false" => Ok(PropValue::Bool(false)),
                    "null" | "none" => Ok(PropValue::Null),
                    other => Ok(PropValue::String(other.to_string())),
                }
            }
            Some(other) => Err(format!("Unexpected token in object literal: {other:?}")),
        }
    }
}

fn normalize_pointer_path(raw: &str) -> String {
    let indexed = raw.trim_start_matches('$').replace('[', ".").replace(']', "");
    let trimmed = indexed.as_str();
    if trimmed.contains('.') && !trimmed.starts_with('/') {
        format!("/{}", trimmed.replace('.', "/"))
    } else {
        trimmed.to_string()
    }
}

/// Converts a `UiTreeArena` to its verbose JSON UI tree equivalent so we can benchmark token efficiency directly.
pub fn arena_to_equivalent_verbose_json(arena: &UiTreeArena) -> Value {
    fn serialize_node(arena: &UiTreeArena, id: NodeId, depth: usize) -> Value {
        if depth > 32 {
            return Value::Null;
        }
        let Some(node) = arena.nodes.get(id) else {
            return Value::Null;
        };
        let mut props = serde_json::Map::new();
        for (idx, arg) in node.args.iter().enumerate() {
            if !matches!(arg, PropValue::Node(_)) {
                props.insert(format!("arg_{idx}"), arg.to_json_value());
            }
        }
        for (k, v) in &node.named_props {
            props.insert(k.clone(), v.to_json_value());
        }
        let children: Vec<Value> = node
            .children
            .iter()
            .map(|&cid| serialize_node(arena, cid, depth + 1))
            .collect();
        serde_json::json!({
            "id": node.symbol.clone().unwrap_or_else(|| format!("node_{:?}", id)),
            "type": node.kind.as_str(),
            "props": props,
            "bindings": node.bound_pointers.as_slice(),
            "children": children,
        })
    }

    let root_json = arena
        .root
        .map(|r| serialize_node(arena, r, 0))
        .unwrap_or(Value::Null);
    let computes: Vec<Value> = arena
        .computes
        .values()
        .map(|c| {
            serde_json::json!({
                "type": "computed_property",
                "target": c.target,
                "dependencies": c.dependencies,
                "expression": c.expression,
            })
        })
        .collect();

    serde_json::json!({
        "schema": "https://json-ui.spec/v1/workspace.json",
        "state": arena.initial_state,
        "computed": computes,
        "root": root_json,
    })
}

#[cfg(test)]
mod shader_tests {
    use super::*;

    #[test]
    fn a_shader_block_keeps_its_glsl_lines_and_folds_by_name() {
        let doc = "@shader glow = \"\"\"\nvoid mainImage(out vec4 fragColor, in vec2 fragCoord) {\n    // a { in a comment\n    fragColor = vec4(1.0);\n}\n\"\"\"\nroot = Shader(name: \"glow\", inputs: {cpu: $cpu}, height: 300)\n@shader glow = \"\"\"\nvoid mainImage(out vec4 c, in vec2 p) { c = vec4(0.5); }\n\"\"\"\n";
        let mut parser = StreamingParser::new();
        parser.parse_document(doc);
        let shader = &parser.arena.shaders["glow"];
        assert_eq!(shader.code, "void mainImage(out vec4 c, in vec2 p) { c = vec4(0.5); }\n");
        let root = parser.arena.root.unwrap();
        assert_eq!(parser.arena.nodes[root].kind, WidgetKind::Shader);
        let folded = crate::fold::fold_statements(&parser.arena.statements);
        assert_eq!(folded.matches("@shader glow").count(), 1);
        assert!(folded.contains("c = vec4(0.5)"));
        let mut again = StreamingParser::new();
        again.parse_document(&folded);
        assert_eq!(again.arena.shaders["glow"].code, shader.code);
    }

    #[test]
    fn a_shader_closes_on_a_glued_quote_or_on_the_next_statement() {
        let mut parser = StreamingParser::new();
        parser.parse_document("@shader a = \"\"\"\nvoid mainImage(out vec4 c, in vec2 p) { c = vec4(1.0); }\"\"\"\nroot = Shader(name: \"a\")\n");
        assert!(parser.arena.shaders["a"].code.ends_with("vec4(1.0); }\n"));
        assert!(parser.arena.root.is_some());

        let mut parser = StreamingParser::new();
        parser.parse_document("@shader b = \"\"\"\nvoid mainImage(out vec4 c, in vec2 p) {\n    c = vec4(1.0);\n}\nroot = Stack(children: [Shader(name: \"b\")])\n@meta { title: \"T\" }\n");
        assert!(parser.arena.shaders["b"].code.contains("c = vec4(1.0);"));
        assert!(!parser.arena.shaders["b"].code.contains("root"));
        assert!(parser.arena.root.is_some());
        assert_eq!(parser.arena.meta.title.as_deref(), Some("T"));
    }

    #[test]
    fn a_wrapped_glsl_call_inside_a_function_stays_in_the_shader() {
        let mut parser = StreamingParser::new();
        parser.parse_document("@shader c = \"\"\"\nvoid mainImage(out vec4 o, in vec2 p) {\n    d = Grid(p,\n        0.5);\n    o = vec4(d);\n}\n\"\"\"\nroot = Shader(name: \"c\")\n");
        assert!(parser.arena.shaders["c"].code.contains("d = Grid(p,"));
        assert!(parser.arena.shaders["c"].code.contains("o = vec4(d);"));
        assert!(parser.arena.root.is_some());
    }

    #[test]
    fn an_unclosed_shader_is_committed_at_the_end_of_the_stream() {
        let mut parser = StreamingParser::new();
        parser.parse_document("@shader s = \"\"\"\nvoid mainImage(out vec4 c, in vec2 p) { c = vec4(1.0); }");
        assert!(parser.arena.shaders["s"].code.contains("mainImage"));
    }
}
