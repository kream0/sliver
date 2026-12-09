use crate::ast::{
    ActionDef, ActionId, ActionTarget, ComputeDef, ComputeId, DiagnosticSeverity, DirtyFlags,
    NodeId, ParseDiagnostic, PropValue, UiNode, UiTreeArena, WidgetKind, normalize_pointer_root,
};
use crate::catalog::resolve_widget_name;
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
    brace_balance: i32,
    current_line_no: usize,
}

impl StreamingParser {
    pub fn new() -> Self {
        Self {
            arena: UiTreeArena::new(),
            line_buffer: String::with_capacity(256),
            multiline_block: None,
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

        // Accumulate multiline `@state { ... }` or `@meta { ... }` blocks if braces span lines.
        if let Some(mut acc) = self.multiline_block.take() {
            acc.push(' ');
            acc.push_str(trimmed);
            self.brace_balance += brace_delta(trimmed);
            if self.brace_balance <= 0 {
                self.brace_balance = 0;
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

        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
            return Some(LinePatch::NoOp {
                line: self.current_line_no,
            });
        }

        // Ignore accidental markdown code fences from uncalibrated local models (self-healing!)
        if trimmed.starts_with("```") {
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

        let delta = brace_delta(trimmed);
        if (trimmed.starts_with("@state")
            || trimmed.starts_with("@meta")
            || (trimmed.contains('=') && !trimmed.starts_with("@compute") && !trimmed.starts_with("@action")))
            && delta > 0
        {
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

fn brace_delta(s: &str) -> i32 {
    let mut delta = 0i32;
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' => {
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

/// Parses and commits a single statement line into `UiTreeArena` with full self-healing.
pub fn commit_statement(arena: &mut UiTreeArena, line: &str, line_no: usize) -> LinePatch {
    arena.committed_lines = arena.committed_lines.max(line_no);

    // 1. Handle `@compute ident = <raw JS expression>` directly before general token parsing
    if let Some(rest) = line.strip_prefix("@compute") {
        let rest = rest.trim();
        if let Some(eq_idx) = rest.find('=') {
            let target = rest[..eq_idx].trim().trim_start_matches('$').to_string();
            let expr = rest[eq_idx + 1..].trim().to_string();
            if !target.is_empty() && !expr.is_empty() {
                let deps = extract_js_dependencies(&expr);
                let id = if let Some(&existing_id) = arena.compute_by_target.get(&target) {
                    if let Some(c) = arena.computes.get_mut(existing_id) {
                        c.expression = expr;
                        c.dependencies = deps.clone();
                        c.source_line = line_no;
                    }
                    existing_id
                } else {
                    let id = arena.computes.insert_with_key(|id| ComputeDef {
                        id,
                        target: target.clone(),
                        expression: expr,
                        dependencies: deps.clone(),
                        source_line: line_no,
                    });
                    arena.compute_by_target.insert(target.clone(), id);
                    id
                };
                arena.revision += 1;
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
            let val = cursor.parse_prop_value(arena, line_no, raw_line)?;
            named_props.insert(key, val);
        } else {
            let val = cursor.parse_prop_value(arena, line_no, raw_line)?;
            args.push(val);
        }

        if matches!(cursor.peek(), Some(Token::Comma)) {
            cursor.next();
        }
    }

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

    for &child_id in &children {
        if let Some(child) = arena.nodes.get_mut(child_id) {
            child.parent = Some(node_id);
        }
    }

    Ok((node_id, resolved.kind, resolved_placeholder))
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
    let trimmed = raw.trim_start_matches('$');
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
