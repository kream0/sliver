use crate::ast::WidgetKind;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Metadata descriptor for one widget in the Strict 30-Primitive Native Catalog.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WidgetSpec {
    pub kind: WidgetKind,
    pub name: &'static str,
    pub category: &'static str,
    pub signature: &'static str,
    pub a11y_role: &'static str,
    pub summary: &'static str,
}

/// Complete 30-Primitive Native GPU Widget Catalog (zero CSS boilerplate).
pub static NATIVE_CATALOG: [WidgetSpec; 30] = [
    WidgetSpec {
        kind: WidgetKind::Stack,
        name: "Stack",
        category: "layout",
        signature: "Stack(children: [...], dir?: \"col\"|\"row\", gap?: num, pad?: num)",
        a11y_role: "Group",
        summary: "Flexbox vertical or horizontal container with uniform spacing",
    },
    WidgetSpec {
        kind: WidgetKind::Grid,
        name: "Grid",
        category: "layout",
        signature: "Grid(cols: num, children: [...], gap?: num)",
        a11y_role: "Grid",
        summary: "Multi-column CSS Grid container laid out via Taffy",
    },
    WidgetSpec {
        kind: WidgetKind::Split,
        name: "Split",
        category: "layout",
        signature: "Split(ratio: 0.0..1.0, [left_or_top, right_or_bottom], dir?: \"row\"|\"col\")",
        a11y_role: "Splitter",
        summary: "Two-pane resizable split workspace",
    },
    WidgetSpec {
        kind: WidgetKind::Tabs,
        name: "Tabs",
        category: "layout",
        signature: "Tabs(labels: [\"...\"], panels: [...], active?: $tab)",
        a11y_role: "TabList",
        summary: "Zero-latency local GPU tab bar and active view switcher",
    },
    WidgetSpec {
        kind: WidgetKind::Scroll,
        name: "Scroll",
        category: "layout",
        signature: "Scroll(child, max_h?: num)",
        a11y_role: "ScrollView",
        summary: "GPU-clipped smooth scrolling viewport",
    },
    WidgetSpec {
        kind: WidgetKind::Card,
        name: "Card",
        category: "layout",
        signature: "Card(title: str, children: [...], subtitle?: str, accent?: str)",
        a11y_role: "Region",
        summary: "Elevated GPU SDF card surface with crisp border and header",
    },
    WidgetSpec {
        kind: WidgetKind::Title,
        name: "Title",
        category: "typography",
        signature: "Title(text: str|$ptr, level?: 1..4)",
        a11y_role: "Heading",
        summary: "High-contrast shaped section or workspace heading",
    },
    WidgetSpec {
        kind: WidgetKind::Text,
        name: "Text",
        category: "typography",
        signature: "Text(text: str|$ptr, tone?: \"default\"|\"muted\"|\"mono\"|\"accent\")",
        a11y_role: "Label",
        summary: "Reactive body, caption, or monospace text run",
    },
    WidgetSpec {
        kind: WidgetKind::Badge,
        name: "Badge",
        category: "typography",
        signature: "Badge(label: str|$ptr, tone?: \"ok\"|\"warn\"|\"err\"|\"info\")",
        a11y_role: "Status",
        summary: "Semantic pill indicator",
    },
    WidgetSpec {
        kind: WidgetKind::Divider,
        name: "Divider",
        category: "typography",
        signature: "Divider()",
        a11y_role: "Splitter",
        summary: "1px crisp hairline divider",
    },
    WidgetSpec {
        kind: WidgetKind::Spacer,
        name: "Spacer",
        category: "typography",
        signature: "Spacer(size?: num)",
        a11y_role: "GenericContainer",
        summary: "Flexible layout spring or fixed spacer",
    },
    WidgetSpec {
        kind: WidgetKind::Button,
        name: "Button",
        category: "control",
        signature: "Button(label: str, action?: @action_name, variant?: \"primary\"|\"ghost\"|\"danger\")",
        a11y_role: "Button",
        summary: "Interactive button triggering local @action or gated MCP tool",
    },
    WidgetSpec {
        kind: WidgetKind::Input,
        name: "Input",
        category: "control",
        signature: "Input(binding: $ptr, placeholder?: str)",
        a11y_role: "TextInput",
        summary: "Sub-millisecond local text input bound directly to $state",
    },
    WidgetSpec {
        kind: WidgetKind::Slider,
        name: "Slider",
        category: "control",
        signature: "Slider(binding: $ptr, min: num, max: num, label?: str)",
        a11y_role: "Slider",
        summary: "120 FPS continuous drag slider mutating numeric $state locally",
    },
    WidgetSpec {
        kind: WidgetKind::Toggle,
        name: "Toggle",
        category: "control",
        signature: "Toggle(binding: $ptr, label?: str)",
        a11y_role: "Switch",
        summary: "Boolean pill switch bound to $state",
    },
    WidgetSpec {
        kind: WidgetKind::Select,
        name: "Select",
        category: "control",
        signature: "Select(binding: $ptr, options: [\"...\"])",
        a11y_role: "ComboBox",
        summary: "Segmented option picker bound to $state",
    },
    WidgetSpec {
        kind: WidgetKind::Checkbox,
        name: "Checkbox",
        category: "control",
        signature: "Checkbox(binding: $ptr, label: str)",
        a11y_role: "CheckBox",
        summary: "Boolean checkbox control",
    },
    WidgetSpec {
        kind: WidgetKind::Progress,
        name: "Progress",
        category: "telemetry",
        signature: "Progress(value: num|$ptr, max?: num, label?: str)",
        a11y_role: "ProgressIndicator",
        summary: "GPU SDF progress meter",
    },
    WidgetSpec {
        kind: WidgetKind::Stat,
        name: "Stat",
        category: "telemetry",
        signature: "Stat(label: str, value: str|num|$ptr, delta?: str)",
        a11y_role: "Group",
        summary: "KPI metric tile with trend delta badge",
    },
    WidgetSpec {
        kind: WidgetKind::VirtualTable,
        name: "VirtualTable",
        category: "telemetry",
        signature: "VirtualTable(rows: $ptr, columns: [\"...\"], row_h?: num)",
        a11y_role: "Table",
        summary: "O(visible) GPU virtualized data grid supporting 100k+ rows at 120 FPS",
    },
    WidgetSpec {
        kind: WidgetKind::Chart,
        name: "Chart",
        category: "telemetry",
        signature: "Chart(kind: \"line\"|\"area\"|\"bar\", series: $ptr|[...], title?: str)",
        a11y_role: "GraphicsObject",
        summary: "Native GPU vector chart with anti-aliased polylines, area fills, and bars",
    },
    WidgetSpec {
        kind: WidgetKind::Sparkline,
        name: "Sparkline",
        category: "telemetry",
        signature: "Sparkline(points: $ptr|[...], color?: str)",
        a11y_role: "GraphicsObject",
        summary: "Compact inline GPU vector trendline",
    },
    WidgetSpec {
        kind: WidgetKind::Canvas2D,
        name: "Canvas2D",
        category: "telemetry",
        signature: "Canvas2D(commands: $ptr|[...], height?: num)",
        a11y_role: "Canvas",
        summary: "Declarative 2D GPU vector scene surface for gauges, topologies, and diagrams",
    },
    WidgetSpec {
        kind: WidgetKind::Markdown,
        name: "Markdown",
        category: "content",
        signature: "Markdown(content: str|$ptr)",
        a11y_role: "Document",
        summary: "Zero-HTML streaming Markdown renderer (headings, lists, callouts, inline code)",
    },
    WidgetSpec {
        kind: WidgetKind::CodeView,
        name: "CodeView",
        category: "content",
        signature: "CodeView(code: str|$ptr, lang?: str)",
        a11y_role: "Code",
        summary: "Line-numbered monospace GPU code viewer with token coloring",
    },
    WidgetSpec {
        kind: WidgetKind::CommandBar,
        name: "CommandBar",
        category: "content",
        signature: "CommandBar(binding: $ptr, placeholder?: str, shortcut?: str)",
        a11y_role: "Search",
        summary: "Quick-dispatch intent bar with shortcut hints",
    },
    WidgetSpec {
        kind: WidgetKind::List,
        name: "List",
        category: "content",
        signature: "List(items: $ptr|[...], on_select?: @action)",
        a11y_role: "List",
        summary: "Virtualized vertical selectable list",
    },
    WidgetSpec {
        kind: WidgetKind::Tree,
        name: "Tree",
        category: "content",
        signature: "Tree(nodes: $ptr|[...])",
        a11y_role: "Tree",
        summary: "Hierarchical explorer tree",
    },
    WidgetSpec {
        kind: WidgetKind::Avatar,
        name: "Avatar",
        category: "content",
        signature: "Avatar(name: str|$ptr, status?: \"online\"|\"busy\"|\"idle\")",
        a11y_role: "Image",
        summary: "Geometric initials badge with presence dot",
    },
    WidgetSpec {
        kind: WidgetKind::MediaView,
        name: "MediaView",
        category: "content",
        signature: "MediaView(source: str|$ptr, caption?: str)",
        a11y_role: "Figure",
        summary: "GPU texture / waveform media viewport",
    },
];

/// Result of resolving a component identifier against the 30-widget catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedWidget {
    pub kind: WidgetKind,
    /// True if resolved via self-healing fuzzy alias (e.g., `HStack` -> `Stack` with `dir: "row"`).
    pub healed_from_alias: bool,
    pub implied_dir: Option<&'static str>,
}

/// Resolves canonical 30-widget names plus common LLM aliases without failing the stream.
pub fn resolve_widget_name(raw: &str) -> Option<ResolvedWidget> {
    let exact = match raw {
        "Stack" => Some(WidgetKind::Stack),
        "Grid" => Some(WidgetKind::Grid),
        "Split" => Some(WidgetKind::Split),
        "Tabs" => Some(WidgetKind::Tabs),
        "Scroll" => Some(WidgetKind::Scroll),
        "Card" => Some(WidgetKind::Card),
        "Title" => Some(WidgetKind::Title),
        "Text" => Some(WidgetKind::Text),
        "Badge" => Some(WidgetKind::Badge),
        "Divider" => Some(WidgetKind::Divider),
        "Spacer" => Some(WidgetKind::Spacer),
        "Button" => Some(WidgetKind::Button),
        "Input" => Some(WidgetKind::Input),
        "Slider" => Some(WidgetKind::Slider),
        "Toggle" => Some(WidgetKind::Toggle),
        "Select" => Some(WidgetKind::Select),
        "Checkbox" => Some(WidgetKind::Checkbox),
        "Progress" => Some(WidgetKind::Progress),
        "Stat" => Some(WidgetKind::Stat),
        "VirtualTable" => Some(WidgetKind::VirtualTable),
        "Chart" => Some(WidgetKind::Chart),
        "Sparkline" => Some(WidgetKind::Sparkline),
        "Canvas2D" => Some(WidgetKind::Canvas2D),
        "Markdown" => Some(WidgetKind::Markdown),
        "CodeView" => Some(WidgetKind::CodeView),
        "CommandBar" => Some(WidgetKind::CommandBar),
        "List" => Some(WidgetKind::List),
        "Tree" => Some(WidgetKind::Tree),
        "Avatar" => Some(WidgetKind::Avatar),
        "MediaView" => Some(WidgetKind::MediaView),
        _ => None,
    };

    if let Some(kind) = exact {
        return Some(ResolvedWidget {
            kind,
            healed_from_alias: false,
            implied_dir: None,
        });
    }

    // Self-healing alias table for zero-retry LLM resilience
    let lower = raw.to_ascii_lowercase();
    let (kind, implied_dir) = match lower.as_str() {
        "vstack" | "column" | "col" | "flex" | "box" | "container" => {
            (WidgetKind::Stack, Some("col"))
        }
        "hstack" | "row" | "toolbar" => (WidgetKind::Stack, Some("row")),
        "table" | "datagrid" | "datatable" => (WidgetKind::VirtualTable, None),
        "heading" | "header" | "h1" | "h2" | "h3" => (WidgetKind::Title, None),
        "label" | "span" | "paragraph" | "p" => (WidgetKind::Text, None),
        "textbox" | "textinput" | "search" | "searchbar" => (WidgetKind::Input, None),
        "switch" => (WidgetKind::Toggle, None),
        "dropdown" | "picker" | "combobox" => (WidgetKind::Select, None),
        "code" | "codeblock" | "editor" => (WidgetKind::CodeView, None),
        "metric" | "kpi" => (WidgetKind::Stat, None),
        "pill" | "tag" | "chip" => (WidgetKind::Badge, None),
        "canvas" => (WidgetKind::Canvas2D, None),
        "image" | "video" | "audio" | "media" => (WidgetKind::MediaView, None),
        "scrollview" => (WidgetKind::Scroll, None),
        "separator" | "hr" => (WidgetKind::Divider, None),
        _ => return None,
    };

    Some(ResolvedWidget {
        kind,
        healed_from_alias: true,
        implied_dir,
    })
}

/// A2UI v1.0 Catalog Negotiation Payload sent during session handshake.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct A2UiCatalogManifest {
    pub protocol: &'static str,
    pub dialect: &'static str,
    pub catalog_sha256: String,
    pub primitive_count: usize,
    pub primitives: Vec<&'static str>,
}

impl A2UiCatalogManifest {
    pub fn current() -> Self {
        let prefix = frozen_system_prompt_prefix();
        let mut hasher = Sha256::new();
        hasher.update(prefix.as_bytes());
        let digest = hex::encode(hasher.finalize());
        Self {
            protocol: "A2UI/1.0",
            dialect: "OpenUI-Lang/SLIVER-1.0",
            catalog_sha256: digest,
            primitive_count: NATIVE_CATALOG.len(),
            primitives: NATIVE_CATALOG.iter().map(|w| w.name).collect(),
        }
    }
}

/// Generates the byte-for-byte deterministic, immutable system prompt prefix for 90% cloud KV-cache hits.
pub fn frozen_system_prompt_prefix() -> String {
    let mut out = String::with_capacity(4096);
    out.push_str(
        "You are SLIVER UI Synthesizer. Emit ONLY streaming OpenUI Lang (A2UI v1.0 dialect). \
Never wrap in markdown fences or prose. Every line MUST commit independently on `\\n`.\n\n\
## Grammar\n\
1. `@meta { title: \"...\", capabilities: [\"...\"] }` (optional workspace header)\n\
2. `@state { key: initial_value, ... }` (reactive local state store)\n\
3. `ident = Widget(pos_args..., key: named_val)` (`root` is the entry node; forward refs allowed)\n\
4. `@compute target = <JS arrow/filter/map/math expression over state keys>` (0-API-call <1ms reactivity)\n\
5. `@action name(params) = <JS state mutation | mcp://server/tool(json) | wasm://mod/fn(json)>`\n\
6. State pointers use `$key` (e.g. `$query`, `$filtered_rows`).\n\n\
## Strict 30-Primitive Native GPU Catalog\n",
    );
    for spec in &NATIVE_CATALOG {
        out.push_str("- `");
        out.push_str(spec.signature);
        out.push_str("` — ");
        out.push_str(spec.summary);
        out.push('\n');
    }
    out
}
