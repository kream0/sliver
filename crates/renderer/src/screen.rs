//! What the user sees, as text for the model: each visible widget with its box and the shape of its
//! text, and the layout problems the host can measure (text cut by its box, a widget past the right
//! edge, a child that overflows its card, a value still empty once the data arrived).
//!
//! Data values never appear: digits become 9, and a word the workspace source does not contain
//! becomes x. Typed values only show their length.

use crate::layout::{DirtyLayoutEngine, LayoutBox, TRUSTED_CHROME_HEIGHT, font_px, resolve_active_tab_index};
use crate::text::{FontFamily, GlyphAtlas};
use serde_json::Value;
use sliver_host_core::HostCore;
use sliver_ui_dsl::{NodeId, PropValue, UiNode, WidgetKind};
use std::collections::BTreeSet;

#[derive(Debug, Default, Clone)]
pub struct ScreenDigest {
    pub lines: Vec<String>,
    /// text cut by its box, a widget past the window edge or out of its card
    pub layout: Vec<String>,
    /// a value still empty once the sources answered, NaN or undefined on screen
    pub data: Vec<String>,
}

impl ScreenDigest {
    pub fn text(&self) -> String {
        let mut out = self.lines.join("\n");
        let found: Vec<&String> = self.layout.iter().chain(&self.data).collect();
        if !found.is_empty() {
            out.push_str("\nWhat looks wrong on this screen:");
            for p in found {
                out.push_str("\n- ");
                out.push_str(p);
            }
        }
        out
    }
}

const MAX_LINES: usize = 90;
/// What a value shows before its data exists, or when a compute read a missing field.
const PLACEHOLDERS: [&str; 9] = ["—", "-", "--", "–", "…", "...", "N/A", "n/a", "?"];
/// words the host itself writes in the state (source statuses)
const HOST_WORDS: [&str; 5] = ["ok", "error", "loading", "waiting", "idle"];
const BROKEN: [&str; 5] = ["undefined", "NaN", "[object Object]", "Invalid Date", "null"];

/// `data_loaded`: every source answered and at least one brought data, so an empty value is a bug.
pub fn describe_screen(
    host: &HostCore,
    layout: &DirtyLayoutEngine,
    atlas: &mut GlyphAtlas,
    viewport: (f32, f32),
    data_loaded: bool,
) -> ScreenDigest {
    let arena = host.arena();
    let words: BTreeSet<String> = arena
        .canonical_source()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    let mut d = Describer { host, layout, atlas, words, viewport, data_loaded, out: ScreenDigest::default(), page_bottom: 0.0 };
    let Some(root) = arena.root else {
        d.out.lines.push("The workspace is empty: no `root` yet.".to_string());
        return d.out;
    };
    d.walk(root, None, 0);
    let (vw, vh) = viewport;
    let area_h = vh - TRUSTED_CHROME_HEIGHT;
    let mut head = vec![format!(
        "Window {vw:.0}x{vh:.0}; the workspace area under the host's command bar is {vw:.0}x{area_h:.0}, from y {TRUSTED_CHROME_HEIGHT:.0}."
    )];
    let page = d.page_bottom - TRUSTED_CHROME_HEIGHT;
    if page > area_h + 4.0 {
        head.push(format!(
            "The page is {page:.0} px tall: {:.0} px are below the window; the user must scroll to see them.",
            page - area_h
        ));
    }
    head.extend(source_lines(host));
    let setup = &host.chrome.setup;
    if setup.is_visible() {
        let asks: Vec<&str> = setup.fields.iter().map(|f| f.label.as_str()).collect();
        let failed: Vec<&str> = setup.errors.iter().map(|e| e.name.as_str()).collect();
        head.push(format!(
            "The host's setup panel covers the top right of the workspace (asks for: [{}]; failed sources: [{}]).",
            asks.join(", "),
            failed.join(", ")
        ));
    }
    if d.out.lines.len() > MAX_LINES {
        let more = d.out.lines.len() - MAX_LINES;
        d.out.lines.truncate(MAX_LINES);
        d.out.lines.push(format!("… {more} more widgets"));
    }
    head.push("Widgets, in tree order (x,y w×h in logical pixels):".to_string());
    head.append(&mut d.out.lines);
    d.out.lines = head;
    d.out
}

fn source_lines(host: &HostCore) -> Vec<String> {
    let names: Vec<&String> = host.arena().sources.keys().collect();
    if names.is_empty() {
        return Vec::new();
    }
    let status: Vec<String> = names
        .iter()
        .map(|n| {
            let s = host.state.get(&format!("{n}_status")).and_then(Value::as_str).unwrap_or("not read");
            format!("`{n}` {s}")
        })
        .collect();
    vec![format!("Sources: {}.", status.join(", "))]
}

struct Describer<'a> {
    host: &'a HostCore,
    layout: &'a DirtyLayoutEngine,
    atlas: &'a mut GlyphAtlas,
    words: BTreeSet<String>,
    viewport: (f32, f32),
    data_loaded: bool,
    out: ScreenDigest,
    page_bottom: f32,
}

impl Describer<'_> {
    fn walk(&mut self, id: NodeId, parent: Option<(NodeId, LayoutBox)>, depth: usize) {
        if depth > 28 {
            return;
        }
        let Some(node) = self.host.arena().nodes.get(id) else { return };
        let Some(b) = self.layout.rect_of(id) else { return };
        if b.width < 1.0 || b.height < 1.0 {
            return;
        }
        self.page_bottom = self.page_bottom.max(b.y + b.height);
        let name = self.symbol(id);
        self.check_box(node, &name, b, parent);
        if let Some(line) = self.describe(node, &name) {
            let indent = "  ".repeat(depth.min(8));
            let name = name.as_deref().map(|n| format!("`{n}` ")).unwrap_or_default();
            self.out.lines.push(format!(
                "{indent}{name}{} {:.0},{:.0} {:.0}×{:.0}{line}",
                node.kind.as_str(),
                b.x,
                b.y,
                b.width,
                b.height
            ));
        }
        let children: Vec<NodeId> = if node.kind == WidgetKind::Tabs {
            let active = resolve_active_tab_index(node, &self.host.state);
            node.children.get(active).copied().into_iter().collect()
        } else {
            node.children.to_vec()
        };
        let child_depth = if matches!(node.kind, WidgetKind::Stack | WidgetKind::Scroll) { depth } else { depth + 1 };
        for c in children {
            self.walk(c, Some((id, b)), child_depth);
        }
    }

    fn symbol(&self, id: NodeId) -> Option<String> {
        self.host.arena().symbols.iter().find(|(_, v)| **v == id).map(|(k, _)| k.clone())
    }

    /// The widget's own line after its box, or `None` for a plain container.
    fn describe(&mut self, node: &UiNode, name: &Option<String>) -> Option<String> {
        let host = self.host;
        let state = &host.state;
        let text = |p: Option<&PropValue>| p.map(|p| state.resolve_text(p)).unwrap_or_default();
        let disabled = if crate::interact::widget_disabled(node, state) { " (disabled)" } else { "" };
        Some(match node.kind {
            WidgetKind::Stack | WidgetKind::Scroll | WidgetKind::Spacer | WidgetKind::Divider => return None,
            WidgetKind::Grid => {
                let cols = node.named_or_arg("cols", 0).and_then(PropValue::as_f64).unwrap_or(0.0);
                if cols > 0.0 { format!(" {cols:.0} columns") } else { String::new() }
            }
            WidgetKind::Card => format!(" {}", self.shown(node.named_or_arg("title", 0))),
            WidgetKind::Tabs => {
                let labels: Vec<String> = match node.args.first() {
                    Some(PropValue::List(l)) => l.iter().map(|p| self.mask(&state.resolve_text(p))).collect(),
                    _ => Vec::new(),
                };
                let active = resolve_active_tab_index(node, state);
                format!(
                    " [{}], \"{}\" open (the other tabs are hidden)",
                    labels.join(", "),
                    labels.get(active).cloned().unwrap_or_default()
                )
            }
            WidgetKind::Title | WidgetKind::Text | WidgetKind::Badge => format!(" {}", self.shown(node.args.first())),
            WidgetKind::Stat => format!(
                " {} = {}",
                self.shown(node.named_or_arg("label", 0)),
                self.shown(node.named_or_arg("value", 1))
            ),
            WidgetKind::Button => format!(" {}{disabled}", self.shown(node.args.first())),
            WidgetKind::Input | WidgetKind::CommandBar => {
                let typed = node.binding().and_then(|p| state.get(p)).and_then(Value::as_str).unwrap_or("");
                let placeholder = text(node.named_or_arg("placeholder", 1));
                let shown = if typed.is_empty() {
                    format!("empty, placeholder \"{}\"", self.mask(&placeholder))
                } else {
                    format!("filled ({} chars)", typed.chars().count())
                };
                format!(" {shown}{disabled}")
            }
            WidgetKind::Toggle | WidgetKind::Checkbox => {
                let on = node.binding().and_then(|p| state.get(p)).and_then(Value::as_bool).unwrap_or(false);
                format!(" {} {}{disabled}", self.shown(node.named_or_arg("label", 1)), if on { "on" } else { "off" })
            }
            WidgetKind::Slider => format!(" {}{disabled}", self.shown(node.named_or_arg("label", 3))),
            WidgetKind::Select => format!(" {}{disabled}", self.shown(node.args.first())),
            WidgetKind::Progress => format!(" {}", self.shown(node.named_or_arg("label", 2))),
            WidgetKind::Chart | WidgetKind::Sparkline => {
                let series_prop = if node.kind == WidgetKind::Sparkline { node.args.first() } else { node.args.get(1) };
                let value = series_prop.map(|p| state.resolve_prop(p)).unwrap_or(Value::Null);
                let (series, _) = crate::scene::chart_series(&value);
                let points: usize = series.iter().map(|(_, s)| s.len()).sum();
                let title = text(node.named_props.get("title"));
                let summary = if points == 0 {
                    self.empty_with_data(node, name, series_prop, "has no points");
                    "empty, no points".to_string()
                } else {
                    format!("{} series, {points} points", series.len())
                };
                format!(" \"{}\" {summary}", self.mask(&title))
            }
            WidgetKind::VirtualTable | WidgetKind::List | WidgetKind::Tree => {
                let rows = node.args.first().map(|p| state.resolve_prop(p)).unwrap_or(Value::Null);
                let n = rows.as_array().map_or(0, Vec::len);
                if n == 0 {
                    self.empty_with_data(node, name, node.args.first(), "has no rows");
                }
                let columns = match node.named_or_arg("columns", 1) {
                    Some(PropValue::List(c)) if node.kind == WidgetKind::VirtualTable => {
                        let c: Vec<String> = c.iter().map(|p| self.mask(&state.resolve_text(p))).collect();
                        format!(" columns [{}],", c.join(", "))
                    }
                    _ => String::new(),
                };
                format!("{columns} {n} rows")
            }
            WidgetKind::Shader => {
                let name = crate::shader::shader_name(node, state);
                format!(" `@shader {name}` (its pixels are checked separately)")
            }
            WidgetKind::Canvas2D => {
                let cmds = node.named_or_arg("source", 0).map(|p| state.resolve_prop(p)).unwrap_or(Value::Null);
                format!(" {} draw commands", cmds.as_array().map_or(0, Vec::len))
            }
            WidgetKind::Avatar | WidgetKind::MediaView | WidgetKind::Markdown | WidgetKind::CodeView => String::new(),
            WidgetKind::Split | WidgetKind::PendingPlaceholder | WidgetKind::DiagnosticFallback => String::new(),
        })
    }

    /// `"literal"` for the workspace's own text, the masked shape for a value from the state.
    fn shown(&self, p: Option<&PropValue>) -> String {
        let Some(p) = p else { return "\"\"".to_string() };
        let raw = self.host.state.resolve_text(p);
        let raw = raw.trim();
        if raw.is_empty() {
            return "\"—\"".to_string();
        }
        match p {
            PropValue::String(lit) if !lit.contains('$') => format!("\"{}\"", raw.chars().take(80).collect::<String>()),
            _ => format!("\"{}\"", self.mask(raw)),
        }
    }

    /// Digits become 9; a word the workspace source does not contain becomes x.
    fn mask(&self, text: &str) -> String {
        let mut out = String::new();
        let mut word = String::new();
        let flush = |word: &mut String, out: &mut String| {
            if !word.is_empty() {
                let known = HOST_WORDS.contains(&word.to_lowercase().as_str());
                if known || self.words.contains(&word.to_lowercase()) || BROKEN.contains(&word.as_str()) {
                    out.push_str(word);
                } else {
                    out.extend(std::iter::repeat_n('x', word.chars().count().min(12)));
                }
                word.clear();
            }
        };
        for c in text.chars().take(80) {
            if c.is_ascii_digit() {
                flush(&mut word, &mut out);
                out.push('9');
            } else if c.is_alphanumeric() {
                word.push(c);
            } else {
                flush(&mut word, &mut out);
                out.push(c);
            }
        }
        flush(&mut word, &mut out);
        if text.chars().count() > 80 {
            out.push('…');
        }
        out
    }

    fn label_of(&self, node: &UiNode) -> String {
        let p = match node.kind {
            WidgetKind::Stat => node.named_or_arg("label", 0),
            WidgetKind::Card => node.named_or_arg("title", 0),
            WidgetKind::Chart => node.named_props.get("title"),
            _ => node.args.first(),
        };
        p.filter(|p| matches!(p, PropValue::String(_)))
            .map(|p| format!(" \"{}\"", self.host.state.resolve_text(p)))
            .unwrap_or_default()
    }

    fn who(&self, node: &UiNode, name: &Option<String>) -> String {
        match name {
            Some(n) => format!("`{n}` ({}{})", node.kind.as_str(), self.label_of(node)),
            None => format!("a {}{}", node.kind.as_str(), self.label_of(node)),
        }
    }

    /// A pointer to a compute or a state key: an undefined name is reported by the workspace check.
    fn defined(&self, p: Option<&PropValue>) -> bool {
        let Some(PropValue::StatePointer(ptr)) = p else { return false };
        let root = ptr.trim_start_matches('$').split(['.', '[']).next().unwrap_or("");
        self.host.arena().compute_by_target.contains_key(root) || self.host.state.get(root).is_some()
    }

    fn empty_with_data(&mut self, node: &UiNode, name: &Option<String>, p: Option<&PropValue>, what: &str) {
        if self.data_loaded && self.defined(p) {
            let who = self.who(node, name);
            self.out.data.push(format!(
                "{who} {what} on screen although the sources are loaded: its compute reads fields the data does not have \
(check the field names against the source's data shape in the catalog)"
            ));
        }
    }

    /// Problems the host measures on one widget's box and text.
    fn check_box(&mut self, node: &UiNode, name: &Option<String>, b: LayoutBox, parent: Option<(NodeId, LayoutBox)>) {
        let (vw, _) = self.viewport;
        let who = self.who(node, name);
        if b.x + b.width > vw + 1.0 && b.x < vw {
            self.out.layout.push(format!(
                "{who} goes past the right edge of the window ({:.0} px cut): the page does not scroll sideways, so make it fit the width",
                b.x + b.width - vw
            ));
        }
        if let Some((pid, p)) = parent {
            let parent_kind = self.host.arena().nodes.get(pid).map(|n| n.kind);
            if parent_kind == Some(WidgetKind::Card) && b.y + b.height > p.y + p.height + 4.0 {
                let pname = self.symbol(pid).map(|n| format!("`{n}`")).unwrap_or_else(|| "its card".to_string());
                self.out.layout.push(format!(
                    "{who} overflows {pname} by {:.0} px: give the card room or make the content smaller",
                    b.y + b.height - p.y - p.height
                ));
            }
        }
        let host = self.host;
        let state = &host.state;
        // The text each widget draws on one line, the room it has, and its font.
        let (value_prop, room, px, family) = match node.kind {
            WidgetKind::Text => {
                let mono = node.named_or_arg("tone", 1).and_then(PropValue::as_str) == Some("mono");
                let family = if mono { FontFamily::Mono } else { FontFamily::SansRegular };
                (node.args.first(), b.width, font_px(node), family)
            }
            WidgetKind::Title => (node.args.first(), b.width, font_px(node), FontFamily::SansSemiBold),
            WidgetKind::Stat => (node.named_or_arg("value", 1), b.width - 28.0, font_px(node), FontFamily::Mono),
            WidgetKind::Button => (node.args.first(), b.width - 16.0, 13.5, FontFamily::SansSemiBold),
            _ => (None, 0.0, 0.0, FontFamily::SansRegular),
        };
        let Some(p) = value_prop else { return };
        let raw = state.resolve_text(p);
        let raw = raw.trim();
        let from_state = !matches!(p, PropValue::String(_));
        if BROKEN.contains(&raw) || raw.contains("NaN") || raw.contains("undefined") || raw.contains("[object Object]") {
            let bad = BROKEN.iter().find(|w| raw.contains(*w)).unwrap_or(&"NaN");
            self.out.data.push(format!(
                "{who} shows \"{bad}\" on screen: its compute reads a missing field or does math on a missing value"
            ));
            return;
        }
        if from_state && self.data_loaded && self.defined(Some(p)) && (raw.is_empty() || PLACEHOLDERS.contains(&raw)) {
            self.out.data.push(format!(
                "{who} still shows \"{}\" although the sources are loaded: its compute reads fields the data does not \
have (check the field names against the source's data shape in the catalog)",
                if raw.is_empty() { "—" } else { raw }
            ));
            return;
        }
        if room > 8.0 && !raw.is_empty() {
            let need = self.atlas.measure_width(raw, px, family);
            if need > room + 2.0 {
                self.out.layout.push(format!(
                    "{who} is cut: its text needs {need:.0} px and its box has {room:.0} px. Shorten the text, give the \
widget more room, or use a smaller `size`"
                ));
            }
        }
    }
}
