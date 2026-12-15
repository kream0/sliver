pub mod build;
pub mod desktop;
pub mod history;
pub mod platform;
pub mod playtest;
pub mod presets;
pub mod sources;
pub mod studio;
pub mod logfile;
pub mod text_edit;

pub use platform::{DeploymentMode, HeadlessGpuSurfaceHost, detect_best_deployment_mode};
pub use presets::{
    PRESET_AI_OS_COMMAND, PRESET_QUANT_TERMINAL, PRESET_SECURITY_TRIAGE, preset_by_name,
};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sliver_ai_bridge::{AiBridge, RouteSelection};
use sliver_host_core::{
    CapabilityDecision, CapabilityRequest, HostCore, UiEvent,
};
use sliver_renderer::{FrameStats, SurfaceHost};
use sliver_sandbox::DualTierSandbox;
use sliver_ui_dsl::ActionTarget;
use std::path::Path;
use std::time::Instant;

/// Telemetry returned by a Stage-1 local UI interaction (proving <1ms, 0 API calls).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalInteractionReceipt {
    pub elapsed_us: u64,
    pub dirty_computes_evaluated: usize,
    pub dirty_ui_nodes_marked: usize,
    pub cloud_api_calls: usize,
    pub triggered_user_gate: Option<u64>,
}

/// Complete 5-Stage End-to-End SLIVER Native GPU Generative AI-OS Runtime.
pub struct SliverRuntime {
    pub host: HostCore,
    pub sandbox: DualTierSandbox,
    pub ai: AiBridge,
    /// playtest clock: `Date.now()` in timers and actions returns it
    pub sim_clock_ms: Option<f64>,
    /// PNG of the workspace for the next request (a build round of a visual workspace)
    pub next_image: Option<Vec<u8>>,
}

// above it a shader box runs under about 20 frames a second at its most pixels
const SLOW_SHADER_MS_PER_MPX: f32 = 40.0;
/// Words of the slow shader problem.
pub const SLOW_SHADER_MARK: &str = "` is slow: about ";

impl SliverRuntime {
    pub fn boot_in_memory() -> Result<Self> {
        Ok(Self {
            host: HostCore::new_in_memory()?,
            sandbox: DualTierSandbox::new()?,
            ai: AiBridge::new()?,
            sim_clock_ms: None,
            next_image: None,
        })
    }

    pub fn boot_with_db(db_path: impl AsRef<Path>) -> Result<Self> {
        Ok(Self {
            host: HostCore::open_with_db(db_path)?,
            sandbox: DualTierSandbox::new()?,
            ai: AiBridge::new()?,
            sim_clock_ms: None,
            next_image: None,
        })
    }

    /// Loads an OpenUI Lang document progressively line-by-line and evaluates all initial `@compute` nodes.
    /// Writes the workspace source to `~/.sliver/workspaces/<title-slug>.openui` (or to
    /// `$SLIVER_WORKSPACE_DIR`) and returns the path.
    pub fn save_workspace(&self) -> std::io::Result<std::path::PathBuf> {
        let dir = match std::env::var_os("SLIVER_WORKSPACE_DIR") {
            Some(d) if !d.is_empty() => std::path::PathBuf::from(d),
            _ => std::env::var_os("HOME")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| std::path::PathBuf::from("."))
                .join(".sliver")
                .join("workspaces"),
        };
        let path = dir.join(format!(
            "{}.openui",
            crate::desktop::file_slug(&self.host.chrome.workspace_title)
        ));
        std::fs::create_dir_all(&dir)?;
        // The current state only, not the log of every version.
        let folded = self.host.arena().canonical_source();
        let text = if folded.trim().is_empty() { &self.host.dsl_transcript } else { &folded };
        std::fs::write(&path, text)?;
        Ok(path)
    }

    pub fn load_openui_document(&mut self, source: &str) -> usize {
        let n = self.load_openui_document_only(source);
        self.ensure_host_keys();
        n
    }

    fn load_openui_document_only(&mut self, source: &str) -> usize {
        self.host.dsl_transcript.clear();
        self.host.parser = sliver_ui_dsl::StreamingParser::new();
        let patches = self.host.ingest_stream_chunk(source);
        let tail = self.host.finalize_stream();
        self.heal_state_lines();
        self.sandbox.evaluate_all_computes(&mut self.host);
        patches.len() + tail.len()
    }

    /// `@state { t: Date.now() }`: the parser reads literals only. Such a line is evaluated once
    /// in QuickJS, and its keys that the state does not hold yet are seeded.
    pub fn heal_state_lines(&mut self) {
        self.heal_picked_reads();
        self.heal_flat_fields();
        self.heal_literal_state_lines();
    }

    /// `@source geo = { pick: "results" }` already keeps only `results`: a compute that reads
    /// `$geo.results` again gets nothing. Such reads become `$geo`.
    fn heal_picked_reads(&mut self) {
        let picks: Vec<(String, String)> = self
            .host
            .arena()
            .sources
            .iter()
            .filter_map(|(name, d)| {
                let pick = d.pick.as_deref()?.trim();
                let simple = !pick.is_empty()
                    && pick.split('.').all(|part| {
                        !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    });
                simple.then(|| (name.clone(), pick.to_string()))
            })
            .collect();
        if picks.is_empty() {
            return;
        }
        let ids: Vec<_> = self.host.arena().computes.keys().collect();
        for id in ids {
            let Some(expr) = self.host.arena().computes.get(id).map(|c| c.expression.clone()) else {
                continue;
            };
            let mut healed = expr.clone();
            for (name, pick) in &picks {
                for sep in [".", "?."] {
                    healed = drop_field_read(&healed, &format!("${name}{sep}{pick}"), &format!("${name}"));
                }
            }
            if healed != expr {
                let deps = sliver_ui_dsl::lexer::extract_js_dependencies(&healed);
                if let Some(c) = self.host.arena_mut().computes.get_mut(id) {
                    c.expression = healed;
                    c.dependencies = deps;
                }
            }
        }
    }

    /// `$geo_h` when only `geo` exists: the model meant the field `h` of `$geo`. Such names
    /// become `$geo.h` in each compute, and its dependencies are read again.
    fn heal_flat_fields(&mut self) {
        let arena = self.host.arena();
        let mut known: std::collections::BTreeSet<String> =
            arena.compute_by_target.keys().cloned().collect();
        known.extend(self.host.state.as_map().keys().cloned());
        known.extend(arena.action_by_name.keys().cloned());
        // A source keeps its own `_status`, `_error`, `_updated` names: never split them.
        let sources: Vec<String> = arena.sources.keys().cloned().collect();
        let mut edits = Vec::new();
        for (id, c) in arena.computes.iter() {
            let healed = split_flat_names(&c.expression, &known, &sources);
            if healed != c.expression {
                edits.push((id, healed));
            }
        }
        for (id, expression) in edits {
            let deps = sliver_ui_dsl::lexer::extract_js_dependencies(&expression);
            if let Some(c) = self.host.arena_mut().computes.get_mut(id) {
                c.expression = expression;
                c.dependencies = deps;
            }
        }
    }

    fn heal_literal_state_lines(&mut self) {
        use sliver_ui_dsl::DiagnosticSeverity;
        let lines: Vec<(usize, String)> = self
            .host
            .arena()
            .diagnostics
            .iter()
            .enumerate()
            .filter(|(_, d)| {
                d.severity == DiagnosticSeverity::DegradedLine
                    && d.raw_line.trim_start().starts_with("@state")
            })
            .map(|(i, d)| (i, d.raw_line.clone()))
            .collect();
        for (index, raw) in lines {
            let body = raw.trim_start().trim_start_matches("@state").trim();
            let Ok(outcome) = self
                .sandbox
                .tier1_js
                .eval_compute(&format!("({body})"), &serde_json::Map::new())
            else {
                continue;
            };
            let Value::Object(values) = outcome.value else {
                continue;
            };
            let fresh: serde_json::Map<String, Value> = values
                .into_iter()
                .filter(|(k, _)| self.host.state.get(k).is_none())
                .collect();
            for (k, v) in &fresh {
                self.host
                    .parser
                    .arena
                    .initial_state
                    .entry(k.clone())
                    .or_insert_with(|| v.clone());
            }
            self.set_host_values(fresh);
            if let Some(d) = self.host.parser.arena.diagnostics.get_mut(index) {
                d.severity = DiagnosticSeverity::Autofixed;
                d.message = "Evaluated the @state expressions once in QuickJS".to_string();
            }
        }
    }

    /// Stage 1 & Stage 5: Processes a local UI event in <1ms with ZERO cloud API calls,
    /// routing any `@action` side effects through `DualTierSandbox` and the Zero-Trust `CapabilityBroker`.
    pub async fn dispatch_event(&mut self, event: UiEvent) -> Result<LocalInteractionReceipt> {
        let t0 = Instant::now();
        let mut dirty_computes_evaluated = 0usize;
        let mut dirty_ui_nodes_marked = 0usize;
        let mut triggered_user_gate = None;

        match event {
            UiEvent::InputChanged { pointer, value } => {
                let plan = self.host.state.set(
                    &pointer,
                    Value::String(value),
                    &mut self.host.parser.arena,
                    true,
                );
                dirty_computes_evaluated = plan.dirty_computes.len();
                dirty_ui_nodes_marked = plan.dirty_ui_nodes.len();
                if !plan.dirty_computes.is_empty() {
                    self.sandbox
                        .evaluate_computes(&mut self.host, &plan.dirty_computes);
                }
            }
            UiEvent::SliderChanged { pointer, value } => {
                let plan = self.host.state.set(
                    &pointer,
                    serde_json::json!(value),
                    &mut self.host.parser.arena,
                    false,
                );
                dirty_computes_evaluated = plan.dirty_computes.len();
                dirty_ui_nodes_marked = plan.dirty_ui_nodes.len();
                if !plan.dirty_computes.is_empty() {
                    self.sandbox
                        .evaluate_computes(&mut self.host, &plan.dirty_computes);
                }
            }
            UiEvent::ToggleFlipped { pointer } => {
                let cur = self
                    .host
                    .state
                    .get(&pointer)
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let plan = self.host.state.set(
                    &pointer,
                    Value::Bool(!cur),
                    &mut self.host.parser.arena,
                    true,
                );
                dirty_computes_evaluated = plan.dirty_computes.len();
                dirty_ui_nodes_marked = plan.dirty_ui_nodes.len();
                if !plan.dirty_computes.is_empty() {
                    self.sandbox
                        .evaluate_computes(&mut self.host, &plan.dirty_computes);
                }
            }
            UiEvent::SelectChanged { pointer, selected } => {
                let plan = self.host.state.set(
                    &pointer,
                    Value::String(selected),
                    &mut self.host.parser.arena,
                    true,
                );
                dirty_computes_evaluated = plan.dirty_computes.len();
                dirty_ui_nodes_marked = plan.dirty_ui_nodes.len();
                if !plan.dirty_computes.is_empty() {
                    self.sandbox
                        .evaluate_computes(&mut self.host, &plan.dirty_computes);
                }
            }
            UiEvent::TabSelected {
                tab_index,
                pointer,
                ..
            } => {
                if let Some(ptr) = pointer {
                    let plan = self.host.state.set(
                        &ptr,
                        serde_json::json!(tab_index),
                        &mut self.host.parser.arena,
                        false,
                    );
                    dirty_ui_nodes_marked = plan.dirty_ui_nodes.len();
                }
            }
            UiEvent::TableSortToggled {
                rows_pointer,
                column,
                ascending,
            } => {
                self.host
                    .sort_table_locally(&rows_pointer, &column, ascending);
                self.sandbox.evaluate_all_computes(&mut self.host);
            }
            UiEvent::ScrollViewport { .. } => {}
            UiEvent::ActionInvoked { action_name, args } => {
                triggered_user_gate = self.execute_named_action(&action_name, &args).await?;
            }
            UiEvent::CapabilityGateDecision {
                request_id,
                approved,
            } => {
                let _ = self.host.broker.resolve_user_gate(
                    request_id,
                    approved,
                    &mut self.host.chrome,
                );
            }
            UiEvent::AiIntentSubmitted {
                prompt,
                force_deep_tier,
            } => {
                let tier = if force_deep_tier { sliver_ai_bridge::TierChoice::Deep } else { sliver_ai_bridge::TierChoice::Auto };
                let _ = self.stream_intent(&prompt, tier).await?;
            }
            UiEvent::Undo => {
                if let Some(plan) = self.host.state.undo(&mut self.host.parser.arena) {
                    dirty_computes_evaluated = plan.dirty_computes.len();
                    self.sandbox
                        .evaluate_computes(&mut self.host, &plan.dirty_computes);
                }
            }
            UiEvent::Redo => {
                if let Some(plan) = self.host.state.redo(&mut self.host.parser.arena) {
                    dirty_computes_evaluated = plan.dirty_computes.len();
                    self.sandbox
                        .evaluate_computes(&mut self.host, &plan.dirty_computes);
                }
            }
        }

        let elapsed_us = t0.elapsed().as_micros() as u64;
        self.host.chrome.last_local_latency_us = elapsed_us;

        Ok(LocalInteractionReceipt {
            elapsed_us,
            dirty_computes_evaluated,
            dirty_ui_nodes_marked,
            cloud_api_calls: 0,
            triggered_user_gate,
        })
    }

    /// Stage 2 & Stage 3: Streams an AI synthesis/evolution request over persistent HTTP/2
    /// and evaluates all newly committed `@compute` bindings.
    pub async fn stream_intent(
        &mut self,
        prompt: &str,
        tier: sliver_ai_bridge::TierChoice,
    ) -> Result<(RouteSelection, usize)> {
        let screen = self.host.arena().root.is_some().then(|| self.screen_digest(1440, 900).text());
        let image = self.next_image.take();
        let (route, count) = self
            .ai
            .stream_intent_into_host(&mut self.host, prompt, tier, screen, image)
            .await?;
        self.heal_state_lines();
        self.ensure_host_keys();
        self.sandbox.evaluate_all_computes(&mut self.host);
        Ok((route, count))
    }

    /// Stage 4: Renders one frame on any `SurfaceHost` (`LinuxDrmKms`, `DesktopWindowOrKiosk`, `HeadlessGpu`).
    pub fn render_frame<H: SurfaceHost>(&mut self, surface: &mut H) -> Result<FrameStats> {
        surface.present_frame(&mut self.host)
    }

    /// Problems the model can fix in its own output: lines the parser could not read, widgets used
    /// but never defined, failing computes, and pointers that no state key or compute provides.
    /// The messages hold names, error kinds and the model's own lines, never state values.
    pub fn workspace_problems(&self) -> Vec<String> {
        self.problems_with(scrub_error)
    }

    pub fn has_shader(&self) -> bool {
        self.host.arena().nodes.values().any(|n| n.kind == sliver_ui_dsl::WidgetKind::Shader)
    }

    pub fn shader_probe_problems(&mut self, renderer: &mut sliver_renderer::SliverFrameRenderer, width: u32, height: u32) -> Vec<String> {
        self.shader_probe(renderer, width, height).unwrap_or_default()
    }

    /// What the shader pixels show at `iTime` 2 s, with the pointer as it is. `None` when the
    /// offscreen render failed: the pixels are unknown, not clean.
    pub fn shader_probe(&mut self, renderer: &mut sliver_renderer::SliverFrameRenderer, width: u32, height: u32) -> Option<Vec<String>> {
        if !self.has_shader() {
            return Some(Vec::new());
        }
        let time = std::mem::replace(&mut self.host.chrome.shader_time, 2.0);
        let probes = renderer.probe_shaders(&mut self.host, width, height);
        self.host.chrome.shader_time = time;
        let probes = match probes {
            Ok(p) => p,
            Err(e) => {
                eprintln!("SLIVER shader: probe failed: {e:#}");
                return None;
            }
        };
        let mut out = Vec::new();
        for p in probes {
            let name = &p.name;
            eprintln!(
                "SLIVER shader: probe `{name}`: flat {}, no object {}, ignores data {}, ignores mouse {}, {:.0} ms a frame per Mpx",
                p.flat, p.no_shape, p.ignores_data, p.ignores_pointer, p.ms_per_mpx
            );
            // one flat color or no object explains the rest: report that alone
            if p.flat {
                out.push(format!("`@shader {name}` draws one flat color: it must vary with `fragCoord`, `iTime` and its inputs"));
                continue;
            }
            if p.no_shape {
                out.push(format!(
                    "`@shader {name}` shows no object, only a smooth background: put the camera outside the objects, \
looking at them, march far enough to reach them, and repeat a shape with `fract` or `mod` only when many copies are asked for"
                ));
                continue;
            }
            if p.ignores_data {
                out.push(format!(
                    "`@shader {name}` gets `inputs` or `series`, but its pixels do not change when their values change: \
let the data drive size, color, speed or shape (percents go from 0 to 100)"
                ));
            }
            if p.ignores_pointer {
                out.push(format!(
                    "`@shader {name}` reads the mouse, but a drag or the wheel does not change its pixels: build the \
camera or the view from `iDrag` and `iZoom`"
                ));
            }
            if p.ms_per_mpx > SLOW_SHADER_MS_PER_MPX {
                out.push(format!(
                    "`@shader {name}{SLOW_SHADER_MARK}{:.0} ms a frame for a million pixels (keep it under 25), so it stutters \
or runs blurred. Keep the look, make it cheaper: test a cheap bounding sphere or box before each detailed object, \
loop only over the objects near the ray, at most 100 march steps, at most 24 soft shadow steps, AO and shadows only \
on near hits",
                    p.ms_per_mpx
                ));
            }
        }
        Some(out)
    }

    /// Lines the parser dropped that define nothing (`)`, `</tag>`, stray prose): not problems,
    /// but listed by `sliver check` so a cut statement stays visible.
    pub fn ignored_lines(&self) -> Vec<String> {
        self.host
            .arena()
            .diagnostics
            .iter()
            .filter(|d| d.severity == sliver_ui_dsl::DiagnosticSeverity::DegradedLine && is_unnamed_line(&d.raw_line))
            .map(|d| d.raw_line.trim().chars().take(80).collect())
            .collect()
    }

    /// `describe` turns a JavaScript error message into the text the problem shows.
    fn problems_with(&self, describe: fn(&str) -> String) -> Vec<String> {
        use sliver_ui_dsl::{DiagnosticSeverity, PropValue, WidgetKind, normalize_pointer_root};
        let arena = self.host.arena();
        let mut out = Vec::new();
        for (name, def) in &arena.sources {
            if def.url.contains("{secret:") {
                out.push(format!(
                    "`@source {name}` puts a secret in its URL, and the runtime refuses to send it. A secret goes \
only in `headers` (`Authorization: \"Bearer {{secret:x}}\"`); the URL names the signed-in user the way the API \
documents it, without the secret."
                ));
                continue;
            }
            // Without the state: only defects of the definition itself, never a value the user typed.
            let plan = sliver_ai_bridge::sources::plan_source(def, &serde_json::Map::new(), &self.host.source_secrets, None);
            if let sliver_ai_bridge::sources::SourcePlan::Invalid(reason) = plan {
                out.push(format!("`@source {name}` cannot be read: {reason}."));
            }
        }
        for action in arena.actions.values() {
            if let sliver_ui_dsl::ActionTarget::McpTool { server, tool, .. } = &action.target {
                if !self.ai.mcp.offers_tool(server, tool) {
                    out.push(format!(
                        "`@action {}` calls `mcp://{server}/{tool}`, which does not exist here. To read this computer, \
use a `@source` with `system:` (\"stats\", \"processes\", \"disk\" or \"gpu\"): it reads again by itself with \
`every:`, so no button is needed to refresh it. Remove this action and the buttons that call it.",
                        action.name
                    ));
                }
            }
        }
        fn walk(p: &PropValue, roots: &mut std::collections::BTreeSet<String>) {
            match p {
                PropValue::StatePointer(ptr) => {
                    roots.insert(normalize_pointer_root(ptr));
                }
                PropValue::List(items) => items.iter().for_each(|i| walk(i, roots)),
                PropValue::Map(m) => m.values().for_each(|i| walk(i, roots)),
                _ => {}
            }
        }
        let mut roots = std::collections::BTreeSet::new();
        for node in arena.nodes.values() {
            node.args.iter().chain(node.named_props.values()).for_each(|p| walk(p, &mut roots));
        }
        let defined = |symbol: &str| {
            arena
                .symbols
                .get(symbol)
                .and_then(|&id| arena.nodes.get(id))
                .is_some_and(|n| n.kind != WidgetKind::PendingPlaceholder)
        };
        for d in &arena.diagnostics {
            if d.severity != DiagnosticSeverity::DegradedLine {
                continue;
            }
            // A line with no name and no directive (`)`, `</tag>`, stray prose) defines nothing,
            // and a repair round can only replace a statement by its name: it is not a problem.
            if is_unnamed_line(&d.raw_line) {
                continue;
            }
            // A later line that defines the same name replaced this one.
            let symbol = d.raw_line.split_once('=').map(|(l, _)| l.trim()).unwrap_or("");
            if !symbol.is_empty() && !symbol.starts_with('@') && defined(symbol) {
                continue;
            }
            let raw: String = d.raw_line.chars().take(160).collect();
            out.push(format!("line {}: {} in `{raw}`{}", d.line, d.message, grammar_hint(&d.raw_line)));
        }
        if arena.root.is_none() && !arena.nodes.is_empty() {
            out.push("there is no `root = ...` line, so nothing is shown".to_string());
        }
        // Nodes the root shows: a placeholder that a replaced line left behind is not a problem.
        let mut shown = std::collections::BTreeSet::new();
        let mut stack: Vec<_> = arena.root.into_iter().collect();
        while let Some(id) = stack.pop() {
            if shown.insert(id) {
                if let Some(n) = arena.nodes.get(id) {
                    stack.extend(n.children.iter().copied());
                }
            }
        }
        for (symbol, &id) in &arena.symbols {
            if shown.contains(&id) && arena.nodes.get(id).is_some_and(|n| n.kind == WidgetKind::PendingPlaceholder) {
                out.push(format!("`{symbol}` is used as a child but never defined"));
            }
        }
        for id in &shown {
            let Some(node) = arena.nodes.get(*id).filter(|n| n.kind == WidgetKind::Shader) else {
                continue;
            };
            out.extend(shader_problems(node, &arena.shaders, &self.host.state));
        }
        for id in &shown {
            let Some(node) = arena.nodes.get(*id).filter(|n| n.kind == WidgetKind::Button) else {
                continue;
            };
            let label = node.args.first().and_then(PropValue::as_str).unwrap_or("");
            for p in node.args.iter().chain(node.named_props.values()) {
                let PropValue::ActionRef(a) = p else { continue };
                let a = a.trim_start_matches('@');
                let Some(def) = arena.action_by_name.get(a).and_then(|&i| arena.actions.get(i)) else {
                    continue;
                };
                if !def.params.is_empty() {
                    out.push(format!(
                        "`Button(\"{label}\")` calls `@{a}`, which takes `{}`: a button passes no argument, so it is \
undefined. Write one action without parameters per button, such as `@action {a}_left() = ...`",
                        def.params.join("`, `")
                    ));
                }
            }
        }
        for (target, error) in &self.host.compute_errors {
            // Inline expressions of a replaced line are no longer read by any widget.
            if target.starts_with("__expr_") && !roots.contains(target) {
                continue;
            }
            let name = match target.strip_prefix("__expr_") {
                // `__expr_<symbol>_<offset>`: say which line, and which expression, failed.
                Some(rest) => {
                    let owner = rest.rsplit_once('_').map_or(rest, |(o, _)| o);
                    let expr: String = arena
                        .computes
                        .values()
                        .find(|c| &c.target == target)
                        .map(|c| c.expression.chars().take(120).collect())
                        .unwrap_or_default();
                    format!("the inline expression `{expr}` in `{owner} = ...`")
                }
                None => format!("`@compute {target}`"),
            };
            let expression = arena.computes.values().find(|c| &c.target == target).map(|c| c.expression.as_str());
            let hint = if expression.is_some_and(builds_widgets) {
                " (JavaScript never builds widgets: give the data to `List(items: $rows, on_select: pick)` or `VirtualTable(rows: $rows, columns: [...])`, which draw one row per item)"
            } else {
                error_hint(error)
            };
            out.push(format!("{name} fails: {}{hint}", describe(error)));
        }
        for root in roots {
            let declared = self.host.state.get(&root).is_some()
                || arena.compute_by_target.contains_key(&root)
                || arena.initial_state.contains_key(&root);
            if !declared && !root.is_empty() && root != "keys" {
                out.push(format!("`${root}` is read by a widget but no @state key or @compute defines it"));
            }
        }
        out.truncate(12);
        out
    }

    /// Writes host-owned values (source data and status, values typed in the setup panel) into
    /// the state without an undo step, then re-evaluates the computes that read them.
    pub fn set_host_values(&mut self, values: serde_json::Map<String, Value>) {
        if values.is_empty() {
            return;
        }
        let plan = self
            .host
            .state
            .apply_patch_map(values, &mut self.host.parser.arena, false);
        if !plan.dirty_computes.is_empty() {
            self.sandbox
                .evaluate_computes(&mut self.host, &plan.dirty_computes);
        }
    }

    /// Runs a script action without an undo step: pointer drags, wheel turns and `@every` timers
    /// fire many times per second and must not flood the undo history. Returns `false` when the
    /// workspace has no script action of that name.
    pub fn run_transient_action(&mut self, action_name: &str, args: &Value) -> Result<bool> {
        let action = self
            .host
            .arena()
            .action_by_name
            .get(action_name)
            .and_then(|&id| self.host.arena().actions.get(id))
            .map(|a| (a.target.clone(), a.params.clone()));
        let Some((ActionTarget::MicroScript(script), params)) = action else {
            return Ok(false);
        };
        let script = sliver_sandbox::with_helpers(self.host.arena(), &script, true);
        let script = sliver_sandbox::heal_dollar_params(&script, self.host.state.as_map());
        let script = sliver_sandbox::heal_block_commas(&script);
        let script = sliver_sandbox::heal_nested_ifs(&script);
        let snap = sliver_sandbox::named_state_subset(&script, self.host.state.as_map());
        let script = match self.sim_clock_ms {
            Some(now) => format!(
                "Date.now = function () {{ return {now}; }};\n\
                 Math.random = (function () {{ let s = {seed}; return function () {{ s = (s * 16807) % 2147483647; return (s - 1) / 2147483646; }}; }})();\n{script}",
                seed = ((now as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 33) % 2_147_483_646 + 1
            ),
            None => script,
        };
        let res = self
            .sandbox
            .tier1_js
            .eval_action_with_params(&script, &snap, args, &params)?;
        if let Some(mutated) = res.mutated_state {
            let plan = self
                .host
                .state
                .apply_patch_map(mutated, &mut self.host.parser.arena, false);
            if !plan.dirty_computes.is_empty() {
                self.sandbox
                    .evaluate_computes(&mut self.host, &plan.dirty_computes);
            }
        }
        Ok(true)
    }

    /// Seeds `$keys`, the keys held down, when the workspace reads it and declares nothing else
    /// under that name.
    pub fn ensure_host_keys(&mut self) {
        let reads = self.host.arena().statements.iter().any(|s| s.contains("$keys"));
        if reads && self.host.state.get("keys").is_none() {
            let mut m = serde_json::Map::new();
            m.insert("keys".to_string(), serde_json::json!({}));
            self.set_host_values(m);
        }
    }

    async fn execute_named_action(
        &mut self,
        action_name: &str,
        args: &Value,
    ) -> Result<Option<u64>> {
        let action = self
            .host
            .arena()
            .action_by_name
            .get(action_name)
            .and_then(|&id| self.host.arena().actions.get(id))
            .map(|a| (a.target.clone(), a.params.clone()));

        let Some((target, params)) = action else {
            return Ok(None);
        };

        match target {
            ActionTarget::MicroScript(script) => {
                let script = sliver_sandbox::with_helpers(self.host.arena(), &script, true);
        let script = sliver_sandbox::heal_dollar_params(&script, self.host.state.as_map());
        let script = sliver_sandbox::heal_block_commas(&script);
        let script = sliver_sandbox::heal_nested_ifs(&script);
                let snap = sliver_sandbox::named_state_subset(&script, self.host.state.as_map());
                let res = self
                    .sandbox
                    .tier1_js
                    .eval_action_with_params(&script, &snap, args, &params)?;
                if let Some(mutated) = res.mutated_state {
                    let plan = self.host.state.apply_patch_map(
                        mutated,
                        &mut self.host.parser.arena,
                        true,
                    );
                    if !plan.dirty_computes.is_empty() {
                        self.sandbox
                            .evaluate_computes(&mut self.host, &plan.dirty_computes);
                    }
                }
                Ok(None)
            }
            ActionTarget::McpTool {
                server,
                tool,
                args_expr,
            } => {
                let parsed_args: Value =
                    serde_json::from_str(&args_expr).unwrap_or_else(|_| serde_json::json!({}));
                let out = self
                    .ai
                    .mcp
                    .call_tool_gated(
                        &mut self.host,
                        &server,
                        &tool,
                        parsed_args,
                        Some("$last_mcp_result"),
                    )
                    .await?;
                Ok(out.pending_user_gate_id)
            }
            ActionTarget::WasmPlugin { func, .. } => {
                let samples: Vec<f64> = (1..=4096).map(|v| (v as f64) * 0.75).collect();
                if func == "analyze_series" || func == "run" {
                    let summary = self.sandbox.tier2_wasm.analyze_series(&samples, None)?;
                    self.host.state.set(
                        "$wasm_summary",
                        serde_json::to_value(summary)?,
                        &mut self.host.parser.arena,
                        false,
                    );
                }
                Ok(None)
            }
            ActionTarget::HostCapability {
                capability,
                resource,
                payload_expr,
            } => {
                let params: Value =
                    serde_json::from_str(&payload_expr).unwrap_or(Value::String(payload_expr));
                let decision = self.host.broker.evaluate(
                    CapabilityRequest {
                        capability,
                        resource,
                        parameters: params,
                        origin: format!("@action({action_name})"),
                    },
                    &mut self.host.chrome,
                );
                if let CapabilityDecision::RequiresUserApproval { request_id, .. } = decision {
                    return Ok(Some(request_id));
                }
                Ok(None)
            }
        }
    }
}

/// Request for the single repair round after a generation.
impl SliverRuntime {
    /// Sources the API refused with HTTP 4xx (not 401, 403 or 429): most often a wrong URL or
    /// parameter name in the generated workspace. Only the source name and the status code go to
    /// the model: never the response body, the URL with its values, or what the user typed.
    pub fn source_problems(&self) -> Vec<String> {
        let state = self.host.state.as_map();
        let mut out = Vec::new();
        for name in self.host.arena().sources.keys() {
            let text = |suffix: &str| state.get(&format!("{name}{suffix}")).and_then(Value::as_str).unwrap_or("");
            if text("_status") != "error" {
                continue;
            }
            let code = text("_error")
                .strip_prefix("HTTP ")
                .and_then(|r| r.get(..3))
                .and_then(|c| c.parse::<u16>().ok());
            let Some(code) = code.filter(|c| (400..500).contains(c) && ![401, 403, 429].contains(c)) else {
                continue;
            };
            out.push(format!(
                "`@source {name}`: the API refuses the request with HTTP {code}. Check the URL path and its query \
parameter names and values against the API documentation (the URL template is in the workspace above). Never \
swap a name the request is about (an owner, a repository, a city, an account) for another one you know: when \
that name may not exist, ask the user for it with an `@input`."
            ));
        }
        out
    }
}

impl SliverRuntime {
    /// True when every source has answered (ok or error): errors seen before are often only
    /// data that has not arrived yet.
    pub fn sources_settled(&self) -> bool {
        let state = self.host.state.as_map();
        let stuck = self.stuck_sources();
        let settled = self.host.arena().sources.keys().all(|name| {
            matches!(
                state.get(&format!("{name}_status")).and_then(Value::as_str),
                Some("ok" | "error")
            ) || stuck.iter().any(|(s, _)| s == name)
        });
        // Only stuck sources and nothing loaded: there is no data yet, nothing to repair on it.
        settled && (stuck.is_empty() || self.host.arena().sources.keys().any(|name| {
            state.get(&format!("{name}_status")).and_then(Value::as_str) == Some("ok")
        }))
    }

    /// Sources that wait for a computed value which stays empty although every source it is
    /// computed from has loaded, and no value the user must enter is missing: the computes read
    /// the loaded data the wrong way. Returns (source, the value it waits for).
    pub fn stuck_sources(&self) -> Vec<(String, String)> {
        let state = self.host.state.as_map();
        let arena = self.host.arena();
        let status = |name: &str| state.get(&format!("{name}_status")).and_then(Value::as_str).unwrap_or("");
        let mut out = Vec::new();
        for name in arena.sources.keys() {
            if status(name) != "waiting" {
                continue;
            }
            let Some(keys) = state
                .get(&format!("{name}_error"))
                .and_then(Value::as_str)
                .and_then(|e| e.strip_prefix("Waiting for "))
            else {
                continue;
            };
            for key in keys.split(", ").map(str::trim) {
                if !arena.compute_by_target.contains_key(key) {
                    continue;
                }
                // Walk the compute's inputs back to the sources and the plain values.
                let (mut loaded, mut blocked) = (false, false);
                let mut seen = std::collections::BTreeSet::new();
                let mut todo = vec![key.to_string()];
                while let Some(k) = todo.pop() {
                    if !seen.insert(k.clone()) {
                        continue;
                    }
                    if let Some(id) = arena.compute_by_target.get(&k) {
                        todo.extend(arena.computes[*id].dependencies.iter().cloned());
                    } else if arena.sources.contains_key(&k) {
                        match status(&k) {
                            "ok" => loaded = true,
                            _ => blocked = true,
                        }
                    } else if arena.inputs.contains_key(&k)
                        || state.get(&k).is_none_or(|v| v.is_null() || v.as_str() == Some(""))
                    {
                        // A value the user has not entered yet.
                        blocked = true;
                    }
                }
                if loaded && !blocked {
                    out.push((name.clone(), key.to_string()));
                }
            }
        }
        out
    }

    /// The problems once real data is loaded, for a repair round. Every quoted part is removed
    /// (`'…'`): an error message can quote a column name or a value of the user's data. What
    /// remains is the workspace's own code, its names and the kind of each error.
    /// A picture of the workspace may go to the model: `SLIVER_IMAGES=on`, the workspace draws
    /// with a shader or a canvas, and it holds nothing the user gave or fetched (no `@source`, no
    /// `@input`, no typed text).
    pub fn image_allowed(&self) -> bool {
        use sliver_ui_dsl::WidgetKind;
        if !std::env::var("SLIVER_IMAGES").is_ok_and(|v| v == "on") {
            return false;
        }
        let arena = self.host.arena();
        if !arena.sources.is_empty() || !arena.inputs.is_empty() {
            return false;
        }
        let visual = arena.nodes.values().any(|n| matches!(n.kind, WidgetKind::Shader | WidgetKind::Canvas2D));
        let typed = arena.nodes.values().any(|n| {
            matches!(n.kind, WidgetKind::Input | WidgetKind::CommandBar)
                && n.binding()
                    .and_then(|p| self.host.state.get(p))
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty())
        });
        visual && !typed
    }

    /// The workspace as a PNG of `w`×`h` logical pixels, without the history column, shaders at
    /// 2 s or later. `None` when the render fails.
    pub fn snapshot_png(&mut self, renderer: &mut sliver_renderer::SliverFrameRenderer, w: u32, h: u32) -> Option<Vec<u8>> {
        let path = std::env::temp_dir().join(format!("sliver-snapshot-{}.png", std::process::id()));
        let history = std::mem::replace(&mut self.host.chrome.history.visible, false);
        let time = self.host.chrome.shader_time;
        self.host.chrome.shader_time = time.max(2.0);
        let rendered = renderer.render_png_snapshot(&mut self.host, w.min(1440), h.min(900), &path);
        self.host.chrome.history.visible = history;
        self.host.chrome.shader_time = time;
        if let Err(e) = rendered {
            eprintln!("SLIVER build: snapshot failed: {e:#}");
            return None;
        }
        let bytes = std::fs::read(&path).ok();
        let _ = std::fs::remove_file(&path);
        bytes
    }

    /// What the user sees on a workspace area of `w`×`h` logical pixels, values masked.
    pub fn screen_digest(&self, w: u32, h: u32) -> sliver_renderer::screen::ScreenDigest {
        let mut layout = sliver_renderer::DirtyLayoutEngine::new();
        layout.resolve_layout(self.host.arena(), &self.host.state, w.max(320), h.max(240));
        let mut atlas = sliver_renderer::GlyphAtlas::new();
        let sources = &self.host.arena().sources;
        let loaded = !sources.is_empty()
            && sources
                .keys()
                .all(|n| self.host.state.get(&format!("{n}_status")).and_then(Value::as_str) == Some("ok"));
        sliver_renderer::screen::describe_screen(&self.host, &layout, &mut atlas, (w as f32, h as f32), loaded)
    }

    pub fn data_problems(&self) -> Vec<String> {
        // a script error on loaded data may quote a value; the host's own source messages quote only the workspace
        let mut problems: Vec<String> = self
            .problems_with(engine_error)
            .iter()
            .map(|p| if p.starts_with("`@source ") { p.clone() } else { strip_quoted(p) })
            .collect();
        problems.extend(self.screen_digest(1440, 900).data);
        let arena = self.host.arena();
        for (source, key) in self.stuck_sources() {
            let picks: Vec<String> = arena
                .sources
                .iter()
                .filter_map(|(n, d)| d.pick.as_ref().map(|p| format!("`${n}` holds only the `{p}` part of its response")))
                .collect();
            let pick_note = if picks.is_empty() { String::new() } else { format!(" ({})", picks.join("; ")) };
            problems.push(format!(
                "`@source {source}` never starts: `${key}` stays empty although the data it is computed from has \
loaded. Check how the computes read that data{pick_note}."
            ));
        }
        // Causes first: "of null" errors are most often the consequence of another failure.
        problems.sort_by_key(|p| p.contains("of null") || p.contains("of undefined"));
        problems.truncate(10);
        problems
    }
}

/// GLSL calls a builtin "unknown" when no version of it takes the argument types given.
fn builtin_hint(error: &str) -> String {
    const BUILTINS: [&str; 24] = [
        "mix", "clamp", "min", "max", "smoothstep", "step", "dot", "cross", "normalize", "length", "distance",
        "pow", "abs", "sign", "floor", "fract", "mod", "sin", "cos", "exp", "sqrt", "reflect", "atan", "texture",
    ];
    let Some(name) = error.split("Unknown function '").nth(1).and_then(|r| r.split('\'').next()) else {
        return String::new();
    };
    if !BUILTINS.contains(&name) {
        return String::new();
    }
    format!(
        " (`{name}` exists: no version of it takes these argument types. Check the type of each argument and of \
the variable that gets the result, for example a `vec3` color stored in a `float`)"
    )
}

/// What keeps a `Shader` widget from drawing: a missing `@shader`, a name the prelude cannot
/// declare, a compile error (with the line in the shader's own code) or a GPU refusal.
fn shader_problems(
    node: &sliver_ui_dsl::UiNode,
    shaders: &std::collections::BTreeMap<String, sliver_ui_dsl::ShaderDef>,
    state: &sliver_host_core::ReactiveStateStore,
) -> Vec<String> {
    use sliver_renderer::shader;
    let name = shader::shader_name(node, state);
    let mut out = Vec::new();
    for bad in shader::invalid_names(node) {
        out.push(format!(
            "`Shader(name: \"{name}\")` cannot pass `{bad}` to its shader: use a plain GLSL name that is not a \
builtin (`cpu`, `ram_used`, `hist`)"
        ));
    }
    let Some(def) = shaders.get(&name) else {
        out.push(format!("`Shader(name: \"{name}\")` draws `@shader {name}`, which is not defined"));
        return out;
    };
    let iface = shader::interface_of(node);
    match shader::compile(&def.code, &iface) {
        Err(e) => out.push(format!("`@shader {name}` does not compile: {e}{}", builtin_hint(&e.to_string()))),
        Ok(_) => {
            if let Some(e) = shader::gpu_failure(shader::source_key(&def.code, &iface)) {
                out.push(format!("the GPU refused `@shader {name}`: {e}"));
            }
        }
    }
    out
}

/// Replaces each `from` that is not followed by a name character (`$geo.results` but not
/// `$geo.results_count`) with `to`.
fn drop_field_read(expr: &str, from: &str, to: &str) -> String {
    let mut out = String::with_capacity(expr.len());
    let mut rest = expr;
    while let Some(at) = rest.find(from) {
        let after = &rest[at + from.len()..];
        let whole = !after.chars().next().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        out.push_str(&rest[..at]);
        out.push_str(if whole { to } else { from });
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Rewrites each `$a_b` that names nothing into `$a.b` when `a` is a known name (the longest
/// known prefix wins). Source names keep their suffixes.
fn split_flat_names(
    expr: &str,
    known: &std::collections::BTreeSet<String>,
    sources: &[String],
) -> String {
    let bytes = expr.as_bytes();
    let mut out = String::with_capacity(expr.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_')) {
            let start = i + 1;
            let mut end = start;
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                end += 1;
            }
            let name = &expr[start..end];
            if !name.is_empty() && !known.contains(name) {
                let split = name
                    .match_indices('_')
                    .map(|(at, _)| at)
                    .filter(|&at| at > 0 && at + 1 < name.len())
                    .filter(|&at| known.contains(&name[..at]) && !sources.iter().any(|s| s == &name[..at]))
                    .last();
                if let Some(at) = split {
                    let field = &name[at + 1..];
                    if field.as_bytes()[0].is_ascii_alphabetic() {
                        out.push('$');
                        out.push_str(&name[..at]);
                        out.push('.');
                        out.push_str(field);
                        i = end;
                        continue;
                    }
                }
            }
            out.push_str(&expr[i..end]);
            i = end;
            continue;
        }
        let ch = expr[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// A line with no name and no directive defines nothing, and a repair round can only replace
/// a statement by its name.
fn is_unnamed_line(raw: &str) -> bool {
    let t = raw.trim();
    if t.starts_with('@') {
        return false;
    }
    // `name = ...` defines a name; `Text(... a == b ...)` or `)` does not.
    let name_len = t.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')).unwrap_or(t.len());
    let rest = t[name_len..].trim_start();
    !(name_len > 0 && rest.starts_with('=') && !rest.starts_with("=="))
}

/// An error message the JavaScript engine writes itself, kept with its quoted parts removed;
/// any other message (a `throw new Error("Unknown " + value)` in generated code can hold the
/// user's data) becomes "a runtime error".
pub fn engine_error(error: &str) -> String {
    const ENGINE: [&str; 12] = [
        "cannot read property",
        "Cannot read properties",
        "is not defined",
        "not a function",
        "Unexpected token",
        "unexpected token",
        "Error converting from js",
        "Cannot convert undefined or null to object",
        "invalid array length",
        "Maximum call stack",
        "is not iterable",
        "interrupted",
    ];
    let first = error.lines().next().unwrap_or("");
    if ENGINE.iter().any(|p| first.contains(p)) {
        strip_quoted(&scrub_error(first))
    } else {
        "JavaScript evaluation error: a runtime error".to_string()
    }
}

/// Replaces the content of each `'...'` and `"..."` part by `…`.
pub fn strip_quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut quote: Option<char> = None;
    for c in text.chars() {
        match quote {
            Some(q) if c == q => {
                out.push('…');
                out.push(c);
                quote = None;
            }
            Some(_) => {}
            None if c == '\'' || c == '"' => {
                out.push(c);
                quote = Some(c);
            }
            None => out.push(c),
        }
    }
    if quote.is_some() {
        out.push('…');
    }
    out
}

pub fn repair_prompt(problems: &[String]) -> String {
    let mut out = String::from(
        "The host found problems in the interface above. Fix them. Emit only the corrected or missing \
statements as complete lines with the same names, so they replace the old ones. Do not repeat correct \
lines and keep the design.\nProblems:\n",
    );
    for p in problems {
        out.push_str("- ");
        out.push_str(p);
        out.push('\n');
    }
    out
}

/// Explains the grammar mistakes models make most, so the repair round does not repeat them.
fn grammar_hint(line: &str) -> &'static str {
    let picks_widget = line.contains(" ? ") && {
        let after = line.split_once(" ? ").map(|(_, r)| r).unwrap_or("");
        after
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|w| sliver_ui_dsl::resolve_widget_name(w).is_some_and(|r| !r.healed_from_alias) && after.contains(&format!("{w}(")))
    };
    if line.starts_with("@source") || line.starts_with("@input") {
        " (values in `@source` and `@input` are literals: write `url: \"...{$key}...\"`, or build the URL in a @compute and write `url: $full_url`)"
    } else if picks_widget {
        " (a widget argument cannot choose between widgets with `?:`: list both widgets and give each one `visible: <condition>`)"
    } else {
        ""
    }
}

/// `t => Stack(children: ...)`: an expression that calls a catalog widget.
fn builds_widgets(expr: &str) -> bool {
    expr.match_indices('(').any(|(i, _)| {
        let head = &expr[..i];
        let start = head
            .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .map_or(0, |p| p + 1);
        let name = &head[start..];
        let preceded_by_dot = head[..start].ends_with('.');
        name.chars().next().is_some_and(|c| c.is_ascii_uppercase())
            && !preceded_by_dot
            && sliver_ui_dsl::resolve_widget_name(name).is_some_and(|r| !r.healed_from_alias)
    })
}

fn error_hint(error: &str) -> &'static str {
    if error.contains("of null") || error.contains("of undefined") {
        " (the data is null until its @source answers: guard it with `($x || {})`, `($x || [])` or `?.`)"
    } else if error.contains("not a function") {
        " (state and computes hold JSON: a Date becomes a string, so keep times as numbers and call `new Date($t)` where you format them; only a @compute written as `(x) => ...` can be called)"
    } else if error.contains("from js 'undefined'") {
        " (the expression returns undefined: a @compute must return JSON data)"
    } else {
        ""
    }
}

/// Keeps the kind of a JS error and drops long quoted parts, which could hold state values.
pub fn scrub_error(error: &str) -> String {
    let mut out = String::new();
    let mut chars = error.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' || c == '\'' || c == '`' {
            let mut quoted = String::new();
            let mut closed = false;
            for q in chars.by_ref() {
                if q == c {
                    closed = true;
                    break;
                }
                quoted.push(q);
            }
            if quoted.chars().count() > 32 {
                out.push_str("\"…\"");
            } else {
                out.push(c);
                out.push_str(&quoted);
                if closed {
                    out.push(c);
                }
            }
        } else {
            out.push(c);
        }
    }
    out.chars().take(160).collect()
}


#[cfg(test)]
mod tests {
    use super::builds_widgets;

    #[test]
    fn flat_field_names_become_field_reads() {
        let known: std::collections::BTreeSet<String> =
            ["geo", "geo_m", "weather", "t"].iter().map(|s| s.to_string()).collect();
        let sources = vec!["weather".to_string()];
        assert_eq!(
            super::split_flat_names("String($geo_h) + $geo_m + $weather_status + $t", &known, &sources),
            "String($geo.h) + $geo_m + $weather_status + $t"
        );
    }

    #[test]
    fn data_errors_keep_only_engine_messages() {
        assert_eq!(
            super::engine_error("JavaScript evaluation error: cannot read property 'amount' of null"),
            "JavaScript evaluation error: cannot read property '…' of null"
        );
        assert_eq!(
            super::engine_error("JavaScript evaluation error: Error: Unknown category Pharmacie Carouge 18.60"),
            "JavaScript evaluation error: a runtime error"
        );
    }

    #[test]
    fn quoted_parts_are_removed() {
        assert_eq!(
            super::strip_quoted("cannot read property 'amount' of null in `$x + \" · \" + $y`"),
            "cannot read property '…' of null in `$x + \"…\" + $y`"
        );
        assert_eq!(super::strip_quoted("Unexpected token in JSON at \"Carou"), "Unexpected token in JSON at \"…");
    }

    #[test]
    fn widget_calls_in_javascript_are_detected() {
        assert!(builds_widgets("$items.map(t => Stack(children: [Badge(label: t.tag)]))"));
        assert!(!builds_widgets("$items.map(t => new Date(t.at).toLocaleString())"));
        assert!(!builds_widgets("$rows.filter(r => r.Text(1))"));
    }
}
