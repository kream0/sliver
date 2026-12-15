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
pub static NATIVE_CATALOG: [WidgetSpec; 31] = [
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
        summary: "Plain column kept for older workspaces; the workspace scrolls by itself",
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
        signature: "Title(text: str|$ptr, level?: 1..4, size?: px)",
        a11y_role: "Heading",
        summary: "High-contrast shaped section or workspace heading",
    },
    WidgetSpec {
        kind: WidgetKind::Text,
        name: "Text",
        category: "typography",
        signature: "Text(text: str|$ptr, tone?: \"default\"|\"muted\"|\"mono\"|\"accent\", size?: px)",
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
        signature: "Button(label: str, action?: @action_name, variant?: \"primary\"|\"ghost\"|\"danger\"|\"success\"|\"warning\", color?: css_color, disabled?: bool|$ptr)",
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
        signature: "Stat(label: str, value: str|num|$ptr, delta?: str, size?: px)",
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
        signature: "Chart(kind: \"line\"|\"area\"|\"bar\", series: $ptr|[...], title?: str, labels?: $ptr|[str])",
        a11y_role: "GraphicsObject",
        summary: "Line, area or bar chart. `series` is a number list, a list of number lists, `[{name, data: [numbers]}]` \
(named series get a legend) or records `[{day: \"Mon\", value: 3}]`; `labels` names the x points",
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
        signature: "Canvas2D(commands: $ptr, height?: num, view?: [w, h], on_drag?: @action, on_wheel?: @action, on_click?: @action, caption?: str)",
        a11y_role: "Canvas",
        summary: "Vector drawing surface (see the Canvas2D section): diagrams, gauges, maps, 2D and 3D scenes the mouse can drive",
    },
    WidgetSpec {
        kind: WidgetKind::Shader,
        name: "Shader",
        category: "telemetry",
        signature: "Shader(name: str, inputs?: {name: $ptr}, series?: {name: $ptr}, height?: num, overlay?: $ptr)",
        a11y_role: "Canvas",
        summary: "GPU pixel canvas running your @shader GLSL (see the Shader section): art, fractals, organic and 3D scenes",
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
        signature: "CommandBar(binding: $ptr, placeholder?: str)",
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
        "Shader" => Some(WidgetKind::Shader),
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
        "shader" | "glsl" | "shadertoy" => (WidgetKind::Shader, None),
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

/// One positional argument slot of a widget: its canonical name and the other names a model may use for it.
pub type ArgSlot = (&'static str, &'static [&'static str]);

/// Positional argument slots of each widget, in the order the layout engine and the renderer read
/// `UiNode::args`. The parser moves a named argument (`label: "Open"`) into its slot so that
/// `Stat(label: "Open", value: $n)` and `Stat("Open", $n)` build the same node.
///
/// Arguments the renderer reads by name only (`dir`, `gap`, `pad`, `title` of a chart, `caption`,
/// `subtitle`, `accent`) have no slot and stay in `named_props`.
pub fn arg_slots(kind: WidgetKind) -> &'static [ArgSlot] {
    const CHILDREN: ArgSlot = ("children", &["items", "content", "child", "body"]);
    const BINDING: ArgSlot = ("binding", &["value", "bind", "state", "model"]);
    match kind {
        WidgetKind::Stack => &[CHILDREN],
        WidgetKind::Grid => &[("cols", &["columns"]), CHILDREN],
        WidgetKind::Split => &[("ratio", &["split", "position"]), ("panes", &["children", "items"])],
        WidgetKind::Tabs => &[
            ("labels", &["tabs", "titles"]),
            ("panels", &["children", "content", "views"]),
            ("active", &["value", "selected", "binding"]),
        ],
        WidgetKind::Scroll => &[("child", &["children", "content", "body"]), ("max_h", &["height", "max_height"])],
        WidgetKind::Card => &[("title", &["label", "header"]), CHILDREN],
        WidgetKind::Title => &[("text", &["value", "content", "label", "title"]), ("level", &["size"])],
        WidgetKind::Text => &[("text", &["value", "content", "label"]), ("tone", &["variant", "style"])],
        WidgetKind::Badge => &[("label", &["text", "value"]), ("tone", &["variant", "color"])],
        WidgetKind::Spacer => &[("size", &["height", "width", "h", "w"])],
        WidgetKind::Button => &[
            ("label", &["text", "title"]),
            ("action", &["on_click", "onClick", "onclick", "on_press", "onPress"]),
            ("variant", &["tone", "kind", "style"]),
        ],
        WidgetKind::Input | WidgetKind::CommandBar => {
            &[BINDING, ("placeholder", &["hint", "label"]), ("shortcut", &["hotkey"])]
        }
        WidgetKind::Slider => &[BINDING, ("min", &[]), ("max", &[]), ("label", &["title"])],
        WidgetKind::Toggle | WidgetKind::Checkbox => &[BINDING, ("label", &["text", "title"])],
        WidgetKind::Select => &[BINDING, ("options", &["items", "choices"])],
        WidgetKind::Progress => &[("value", &["progress", "percent"]), ("max", &[]), ("label", &["title"])],
        WidgetKind::Stat => &[("label", &["title", "name"]), ("value", &[]), ("delta", &["change", "trend", "hint"])],
        WidgetKind::VirtualTable => &[
            ("rows", &["data", "items"]),
            ("columns", &["cols", "headers"]),
            ("row_h", &["row_height"]),
        ],
        WidgetKind::Chart => &[("kind", &["type"]), ("series", &["data", "values", "points"])],
        WidgetKind::Sparkline => &[("points", &["data", "values", "series"]), ("color", &[])],
        WidgetKind::Canvas2D => &[("commands", &["points", "data"]), ("height", &["h"])],
        WidgetKind::Shader => &[("name", &["shader", "src", "source", "code"]), ("height", &["h"])],
        WidgetKind::MediaView => &[("source", &["src", "url"]), ("height", &["h"])],
        WidgetKind::Markdown => &[("content", &["text", "source", "md"])],
        WidgetKind::CodeView => &[("code", &["content", "source", "text"]), ("lang", &["language"])],
        WidgetKind::List => &[
            ("items", &["data", "options"]),
            ("on_select", &["onSelect", "on_click", "onClick", "action"]),
        ],
        WidgetKind::Tree => &[("nodes", &["items", "data"])],
        WidgetKind::Avatar => &[("name", &["label", "text"]), ("status", &[])],
        _ => &[],
    }
}

/// Generates the byte-for-byte deterministic, immutable system prompt prefix for 90% cloud KV-cache hits.
pub fn frozen_system_prompt_prefix() -> String {
    let mut out = String::with_capacity(4096);
    out.push_str(
        "You are SLIVER UI Synthesizer. Emit ONLY streaming OpenUI Lang (A2UI v1.0 dialect). \
Never wrap in markdown fences or prose. Every line MUST commit independently on `\\n`.\n\n\
## Grammar\n\
1. `@meta { title: \"...\", goals?: [\"...\"], next?: [\"...\"], ask?: \"...\", capabilities: [\"...\"] }` (workspace header; the title names the window)\n\
2. `@state { key: initial_value, ... }` (local state, one line)\n\
3. `ident = Widget(args..., key: value)` (`root` is the entry node; forward refs allowed)\n\
4. `@compute target = <JS expression over state keys>` (recomputed when a key it reads changes)\n\
5. `@action name(params) = <JS state mutation | mcp://server/tool(json) | wasm://mod/fn(json)>`\n\
6. `@every <ms> = <JS state mutation>` (runs again every <ms> while the window is open: animation, clocks; \
one `@every` per interval, with all its work in one script)\n\
6b. `@source name = { url: \"https://...\", pick?: \"path\", every?: seconds }` or `{ file: \"csv\", label: \"...\" }` (real data, see Data sources)\n\
6c. `@input key = { label: \"...\", placeholder?: \"...\", help?: \"...\", secret?: true, host?: \"api.host\" }` (a value the user must give)\n\
6d. `@shader name = \"\"\"` alone on a line, then GLSL lines, then `\"\"\"` alone on a line (a GPU program, see Shader)\n\
7. State pointers use `$key` (e.g. `$query`, `$filtered_rows`).\n\
8. A `@compute`, `@action` or `@state` may span several lines while its brackets are open.\n\n\
## Rules\n\
- Write in this order: `@meta`, `@state`, `root` and the layout widgets, then `@compute`, `@action`, `@every` and `@source`, \
then the `@shader` blocks last. The host draws each line as it arrives, so the user sees the layout at once and each part fills in.\n\
- In `@meta`, give `next`: 2 to 4 short follow-ups the user may want for this version, each a prompt the host sends \
when the user clicks it (\"Add a night mode\", \"Show the last 30 days\"). When a choice that changes the result is open \
(style, rules, data), make the best choice, build it, and ask about it in `ask` (one short question) with the \
alternatives in `next`.\n\
- Build only what the request needs. Every element shows the user's data or lets the user act on it.\n\
- No decorative or marketing text, no taglines, no footer, no claims about speed, GPU or API calls.\n\
- No invented trends (`+2 vs last week`): a `delta` must come from a `@compute` over `@state`.\n\
- When the request needs records, names no real source and gives none, put realistic sample data in `@state` (5 to 12 records).\n\
- When the request is about real or personal data (an API, a feed, prices, weather, the user's file or account), \
declare a `@source` and never invent that data.\n\
- Every control must do something: a toggle that should animate needs an `@every` timer that reads it.\n\
- The host gives every control its feedback (hover, press, cursor). `disabled: $key` (or a short expression) on a Button, \
Input, Slider, Toggle, Checkbox or Select fades it and ignores clicks: disable a control while its action does not apply \
(Start while a run goes on, Next on the last page, Save with nothing to save) instead of hiding it or letting a click do nothing.\n\
- Controls are widgets: never draw a button, a slider or a menu inside a shader or a canvas, the host cannot make it react. \
Put the controls next to the view; a shader may still light up its own objects under `iMouse`.\n\
- For a game or a simulation (something the user plays or watches move), put `goals` in `@meta`: 3 to 6 short checks a user can see on screen (\"the arrow keys steer the car\"). The host then plays each version and sends you what it saw, round by round, until the goals are met. A tool, a form, a list, a timer or a dashboard gets no `goals`.\n\
- Every `$pointer` a widget reads is a key of `@state` or the target of a `@compute`.\n\
- Derive values with `@compute` (`@compute open_ct = $tasks.filter(t => !t.done).length`), not with paths like `$tasks.length`.\n\
- In `@compute` and `@action`, write state keys as `$key`. An action assigns with `$key = value`.\n\
- `@action pick(item) = ...` on `List(items: ..., on_select: @pick)` receives the clicked item.\n\
- A widget argument is a literal, a `$pointer`, a `[list]`, a nested widget or a short JS expression (`$done_ct + \" done\"`).\n\
- `Stack(children: [...], dir: \"row\")` makes a toolbar of buttons, badges and inputs.\n\
- Show or hide any widget with `visible: <condition>` (`Badge(label: $err, tone: \"err\", visible: $feed_status == \"error\")`). \
An argument cannot choose between widgets: `cond ? A(...) : B(...)` does not parse.\n\
- A `@compute` written as a function is a helper that other computes and actions call: `@compute fmt = (n) => n.toFixed(2) + \" €\"`, then `$fmt($total)`. \
JavaScript never builds widgets: `$items.map(t => Stack(...))` does not work. Give the data to `List(items: $rows, on_select: pick)` \
or `VirtualTable(rows: $rows, columns: [...], on_select: pick)`, which draw one row per item. \
Every other value is JSON: a Date becomes a string, so keep times as numbers (`Date.now()`) and call `new Date($t)` where you format them.\n\
- The window is about 1440x850 px. The workspace scrolls when it is taller, so give charts, tables and canvases \
the height they need, and put what matters most at the top. Never wrap content in `Scroll`: the page scrolls by itself.\n\n\
## Example\n\
@meta { title: \"Reading list\", next: [\"Add a rating to each book\", \"Group the books by author\"] }\n\
@state { books: [{ title: \"Dune\", author: \"Herbert\", done: false }, { title: \"Emma\", author: \"Austen\", done: true }, { title: \"Ulysses\", author: \"Joyce\", done: false }], query: \"\" }\n\
root = Stack(children: [toolbar, stats, VirtualTable(rows: $rows, columns: [\"Title\", \"Author\", \"Status\"])], gap: 12)\n\
toolbar = Stack(children: [Input(binding: $query, placeholder: \"Filter by title\"), Button(\"Mark all read\", @markAllRead, \"primary\")], dir: \"row\", gap: 8)\n\
stats = Grid(cols: 2, children: [Stat(label: \"Books\", value: $total), Stat(label: \"Read\", value: $done_ct)], gap: 12)\n\
@compute shown = $books.filter(b => b.title.toLowerCase().includes($query.toLowerCase()))\n\
@compute rows = $shown.map(b => [b.title, b.author, b.done ? \"read\" : \"to read\"])\n\
@compute done_ct = $books.filter(b => b.done).length\n\
@compute total = $books.length\n\
@action markAllRead() = $books = $books.map(b => ({ ...b, done: true }))\n\n\
## Data sources and missing data\n\
- `@source rates = { url: \"https://api.frankfurter.app/latest?from={$base}\", pick: \"rates\", every: 600 }`: the host reads the URL \
(HTTPS GET, JSON or CSV) and puts the picked part in `$rates`. `{$key}` inserts a state value; the read waits until it is not empty. \
`url` is one string literal; when it varies more, build it in a `@compute` and write `url: $full_url`. \
`{$key}` inserts one URL-encoded value, so write each query parameter in the template (`latitude={$lat}&longitude={$lon}`), \
never a fragment such as `{$query}` holding `a=1&b=2`. Use the parameter names the API documents.\n\
- `@source tx = { file: \"csv\", label: \"Bank export (CSV)\" }`: the user chooses a local file (CSV becomes a list of records).\n\
- `@source sys = { system: \"stats\", every: 2, keep: 60 }`: this computer, read locally (no network, no approval): \
`$sys.cpu` (percent, all cores), `$sys.cores` (percent per core), `$sys.core_count`, `$sys.mem_used_gb`, `$sys.mem_total_gb`, \
`$sys.mem_percent`, `$sys.load` ([1, 5, 15] minutes). `every` may be 1 s here. `keep: N` keeps the last N reads in \
`$sys_history` (oldest first), for a chart over time: `@compute cpu_series = ($sys_history || []).map(s => s.cpu)`. \
For CPU, memory or load of this machine, always use this source: never invent or simulate them.\n\
- Other readings of this computer, also local: `{ system: \"processes\", every: 3 }` gives up to 100 processes \
(the 50 largest in memory and the 50 busiest in CPU), sorted by memory: `[{ pid, name, cpu, mem_mb, mem_gb, mem_percent }]`. \
`{ system: \"disk\", every: 30 }` gives the volumes: `[{ mount, name, total_gb, used_gb, free_gb, percent }]` (the start \
volume has `mount: \"/\"`). `{ system: \"gpu\", every: 1, keep: 60 }` gives one object (macOS): \
`{ model, cores, util, renderer, tiler, mem_used_gb, mem_alloc_gb }` (`util` in percent; the memory is shared with the CPU). \
These four are the only `system:` readings; nothing else of this computer can be read (no temperature, no power, no network). \
A reading that fails sets `$name_status` to \"error\": show its `$name_error` where its data would be.\n\
- `@input base = { label: \"Base currency\", placeholder: \"EUR\" }`: the host asks the user for it while it is empty. \
Do not build your own form for an `@input`.\n\
- Keys: `@input gh = { label: \"GitHub token\", secret: true, host: \"api.github.com\" }`, used only in a header: \
`@source repos = { url: \"https://api.github.com/user/repos\", headers: { Authorization: \"Bearer {secret:gh}\" } }`. \
A secret never goes in a URL or in `@state`; the generated interface cannot read it.\n\
- Prefer public APIs that need no key; the user approves each host once.\n\
- The host keeps `$name_status` (\"waiting\", \"loading\", \"ok\", \"error\"), `$name_error`, `$name_updated` (the local time of the last read as display text, like \"14:05:09\": show it as it is) \
and `$name_updated_ms` (the same time in epoch milliseconds, 0 before the first read). \
Show the status and the error near the data. Computes must accept `null` before the data arrives: `($tx || []).filter(...)`.\n\n\
## Canvas2D: drawings, diagrams and 2D scenes\n\
- `Canvas2D(commands: $scene, height: 460, view: [800, 460], on_drag: @pan, on_wheel: @zoom_by, on_click: @pick)`.\n\
- `view: [w, h]` is the coordinate box of the commands, scaled to fit the widget; y grows downward.\n\
- Commands are objects: `{type: \"line\", x1, y1, x2, y2}`, `{type: \"polyline\", points: [[x, y], ...], closed?}`, `{type: \"circle\", x, y, r}`, `{type: \"ellipse\", x, y, rx, ry}`, `{type: \"arc\", x, y, r, start, end}` (radians), `{type: \"rect\", x, y, w, h}`, `{type: \"text\", x, y, text, size?, align?}`. Style keys: `stroke`, `fill` (CSS colors), `lineWidth` (screen pixels), `opacity`. `fill` fills rect, circle, ellipse, polyline (closed for the fill, concave allowed) and arc (a pie slice); with `fill` alone there is no outline, add `stroke` for one.\n\
- Build `commands` in a `@compute` from state; the scene changes when the state changes.\n\
- `on_drag` receives `{x, y, dx, dy}` in view units, `on_wheel` receives `{x, y, delta}` (delta > 0 zooms in), `on_click` receives `{x, y}`.\n\
- Size the drawing to fill most of its view box, and give the canvas the free height of the window.\n\
\n\
## Shader: 3D scenes, fractals, organic and generative visuals\n\
- Use a `Shader` whenever the request asks for a visual rather than a plain chart or table: 3D objects or scenes, fractals, a \"living\", organic or biological view, art, particles, fluids, a simulation. You write the pixels on the GPU: invent the look the request suggests instead of falling back to a chart or to wireframe lines.\n\
- `Shader(name: \"flow\", inputs: {cpu: $cpu, mem: $mem}, series: {cores: $core_list, hist: $cpu_hist}, height: 520)` draws `@shader flow`. Each `inputs` key becomes a GLSL function `float cpu()`; each `series` key becomes `float cores(int i)` and `int cores_len()`. Inputs are raw numbers (a percent is 0 to 100): scale them in GLSL. A series is a list of numbers: turn objects into numbers in a `@compute` (`($stats_history || []).map(s => s.cpu)`).\n\
- Write Shadertoy GLSL: `void mainImage(out vec4 fragColor, in vec2 fragCoord)`, with `fragCoord` in pixels from the bottom left of the widget. Built in: `iResolution` (vec3, pixels), `iTime` (seconds), `iMouse` (vec4: x, y in pixels, z is 1 while the button is down), `iDrag` (vec2: pixels dragged since the start, x right, y up), `iZoom` (float, 1 at the start, the wheel changes it). No textures, no `iChannel`, no `#version`, no `uniform` or `in`/`out` declarations.\n\
- GLSL is strict: write floats with a dot (`1.0`), convert ints (`float(i)`), define a function before you call it, give every loop a constant bound (128 steps at most) and `break` early.\n\
- Mouse: rotate a 3D camera with `iDrag` and move it closer with `iZoom`; y points up in 3D. Draw 3D with signed distance functions and raymarching, with light and shading, so solids look solid.\n\
- Built-in GLSL helpers, tested: for these shapes call the helper rather than your own version, and build detailed objects from many of them. Shapes are centered on `p = 0` unless said: `slSphere(p, r)`, `slBox(p, halfSize)`, `slRoundBox(p, halfSize, r)`, `slTorus(p, ring, tube)` (flat in xz), `slCylinder(p, halfHeight, r)` (along y), `slCapsule(p, a, b, r)`, `slOctahedron(p, s)`, `slPyramid(p, halfBase, height)` and `slCone(p, r, height)` (base on y = 0, tip at y = height). `slSmoothUnion(a, b, k)`, `slRot(angle)` (`p.xz = slRot(a) * p.xz`), `slNoise(p)` and `slFbm(p)` (0 to 1, for organic shapes). `slOrbitCamera(fragCoord, target, distance, ro, rd)` gives the ray of a camera that the mouse turns around `target` and the wheel moves closer. `slSky(rd, sunDir)` is a sky with a sun (linear color), `slTonemap(col)` turns linear light into the final color (filmic curve and gamma): end `mainImage` with it. Move a shape by its argument: `slBox(p - vec3(0.0, 1.2, 0.0), vec3(0.3))`.\n\
- Frame the scene: aim the camera (`target`) at the center of the objects and set its distance so they all fit in the box with a margin. Frame it again after every change.\n\
- Look: make it as good as you can, never a minimum. Model objects with detail (a car has a body, a cabin, wheels, lights), \
give materials color variation (`slFbm`, stripes, wear), and light the scene: a sun with soft shadows, sky light, ambient occlusion, \
specular highlights and fresnel on shiny parts, fog toward the sky, then `slTonemap`. Flat diffuse color on plain boxes looks like 1995. \
The examples below show the lighting; go further when the request allows it (reflections, glow, particles, night lights, water).\n\
- One object is one distance function at its own position. Repeat it with `fract` or `mod` only when the user asks for many copies.\n\
- Shadows: start the shadow ray at `p + n * 0.02` and march toward the light. A ray that starts inside the surface or goes away from the light makes everything black.\n\
- Data that changes (`cpu()`, a series) can drive size, speed, color, branching or turbulence: the visual moves when the data moves.\n\
- `overlay: $labels` with `view: [w, h]` draws Canvas2D commands over the shader (labels, values). Put exact numbers in `Stat`s or the overlay: a shader shows shape and motion.\n\
- An edit that changes the shader sends the whole `@shader` block again.\n\
\n\
## Example: 3D object rotated with the mouse\n\
@meta { title: \"Cube viewer\", next: [\"Add a glass sphere beside it\", \"Make it spin slowly\", \"Switch to a sunset light\"] }\n\
root = Stack(children: [Text(\"Drag to rotate, scroll to zoom.\"), Shader(name: \"scene\", height: 520)], gap: 12)\n\
@shader scene = \"\"\"\n\
float map(vec3 p) {\n\
    float cube = slRoundBox(p - vec3(0.0, 0.8, 0.0), vec3(0.7), 0.12);\n\
    return min(cube, p.y);\n\
}\n\
vec3 normalAt(vec3 p) {\n\
    vec2 e = vec2(0.001, 0.0);\n\
    return normalize(vec3(map(p + e.xyy) - map(p - e.xyy), map(p + e.yxy) - map(p - e.yxy), map(p + e.yyx) - map(p - e.yyx)));\n\
}\n\
float shadow(vec3 ro, vec3 rd) {\n\
    float res = 1.0;\n\
    float t = 0.02;\n\
    for (int i = 0; i < 48; i++) {\n\
        float h = map(ro + rd * t);\n\
        res = min(res, 10.0 * h / t);\n\
        t += clamp(h, 0.02, 0.25);\n\
        if (res < 0.001 || t > 12.0) break;\n\
    }\n\
    return clamp(res, 0.0, 1.0);\n\
}\n\
float occlusion(vec3 p, vec3 n) {\n\
    float occ = 0.0;\n\
    float w = 1.0;\n\
    for (int i = 1; i <= 5; i++) {\n\
        float h = 0.03 * float(i * i);\n\
        occ += (h - map(p + n * h)) * w;\n\
        w *= 0.7;\n\
    }\n\
    return clamp(1.0 - 2.0 * occ, 0.0, 1.0);\n\
}\n\
void mainImage(out vec4 fragColor, in vec2 fragCoord) {\n\
    vec3 ro;\n\
    vec3 rd;\n\
    slOrbitCamera(fragCoord, vec3(0.0, 0.7, 0.0), 6.0, ro, rd);\n\
    vec3 sun = normalize(vec3(0.6, 0.7, 0.4));\n\
    vec3 col = slSky(rd, sun);\n\
    float t = 0.0;\n\
    for (int i = 0; i < 128; i++) {\n\
        float d = map(ro + rd * t);\n\
        if (d < 0.001 || t > 40.0) break;\n\
        t += d;\n\
    }\n\
    if (t < 40.0) {\n\
        vec3 p = ro + rd * t;\n\
        vec3 n = normalAt(p);\n\
        bool ground = p.y < 0.002;\n\
        vec3 base = ground ? vec3(0.2) * (0.75 + 0.25 * slFbm(p * 3.0)) : vec3(0.03, 0.22, 0.75);\n\
        float rough = ground ? 0.9 : 0.25;\n\
        float sh = shadow(p + n * 0.02, sun);\n\
        float occ = occlusion(p, n);\n\
        float diff = max(dot(n, sun), 0.0) * sh;\n\
        float spec = pow(max(dot(n, normalize(sun - rd)), 0.0), mix(16.0, 128.0, 1.0 - rough)) * sh * (1.0 - rough);\n\
        float fres = pow(1.0 - max(dot(n, -rd), 0.0), 5.0);\n\
        vec3 light = diff * vec3(1.3, 1.2, 1.0) * 1.6 + occ * (0.35 + 0.25 * n.y) * vec3(0.45, 0.6, 0.85);\n\
        col = base * light + spec * vec3(1.0, 0.95, 0.85) * 2.0 + fres * occ * 0.25 * slSky(reflect(rd, n), sun);\n\
        col = mix(col, slSky(rd, sun), 1.0 - exp(-0.0006 * t * t));\n\
    }\n\
    fragColor = vec4(slTonemap(col), 1.0);\n\
}\n\
\"\"\"\n\
\n\
\n\
## Games and simulations\n\
- One `@every 33` loop runs the game: it computes `dt` from `Date.now()`, reads `$keys`, moves things, checks collisions and updates the score. Nothing else moves the game.\n\
- The host fills `$keys` while keys are held: `$keys.ArrowLeft`, `$keys.ArrowRight`, `$keys.ArrowUp`, `$keys.ArrowDown`, `$keys.Space`, `$keys.Enter`, `$keys.Shift`, letters in lower case (`$keys.w`). Do not declare `keys` in `@state`.\n\
- A button passes no argument: write one action per button, and a `Start` action that resets the run.\n\
- Keep positions in `@state` as numbers and lists of objects, and give them to the `Shader` with `inputs` and `series` (`@compute obs_x = $obs.map(o => o.x)`), so the picture follows the game. A game view uses a fixed camera that follows the player, not `slOrbitCamera`.\n\
- Frame the game view so the whole play area and the player stay inside the box: the player is never cut by the edge, and the ball or the target is large enough to see.\n\
- Show the score, the state (\"Crashed: press Start\") and the controls.\n\
\n\
## Example: a game played with the keys\n\
@meta { title: \"Lane racer\", goals: [\"the arrow keys move the car between the lanes\", \"blocks come down the road faster and faster\", \"hitting a block ends the run and shows the score\", \"Start begins a new run\"], next: [\"Add a night mode with headlights\", \"Add coins to collect\", \"Make the road curve\"] }\n\
@state { x: 0, obs: [], score: 0, best: 0, speed: 8, travel: 0, running: false, crashed: false, last: 0, spawn: 0 }\n\
root = Stack(children: [hud, stats, Shader(name: \"road\", inputs: {carx: $x, travel: $travel, crashed: $crashed}, series: {obs_x: $obs_x, obs_z: $obs_z}, height: 520)], gap: 12)\n\
hud = Stack(children: [Button(\"Start\", @start, \"primary\", disabled: $running), Text($status)], dir: \"row\", gap: 12)\n\
stats = Grid(cols: 2, children: [Stat(label: \"Score\", value: $score), Stat(label: \"Best\", value: $best)], gap: 12)\n\
@compute obs_x = $obs.map(o => o.x)\n\
@compute obs_z = $obs.map(o => o.z)\n\
@compute status = $crashed ? \"Crashed: press Start\" : ($running ? \"Arrows or A/D to steer\" : \"Press Start\")\n\
@action start() = { $x = 0; $obs = []; $score = 0; $speed = 8; $travel = 0; $spawn = 0; $crashed = false; $running = true; $last = Date.now() }\n\
@every 33 = {\n\
  const now = Date.now(); const dt = Math.min(0.05, $last ? (now - $last) / 1000 : 0.033); $last = now;\n\
  if ($running) {\n\
    const k = $keys || {};\n\
    if (k.ArrowLeft || k.a) $x = Math.max(-1, $x - 2.5 * dt);\n\
    if (k.ArrowRight || k.d) $x = Math.min(1, $x + 2.5 * dt);\n\
    $speed = Math.min(22, $speed + 0.25 * dt); $travel = $travel + $speed * dt; $spawn = $spawn - dt;\n\
    const obs = $obs.map(o => ({ x: o.x, z: o.z - $speed * dt })).filter(o => o.z > -3);\n\
    if ($spawn <= 0) { obs.push({ x: [-1, 0, 1][Math.floor(Math.random() * 3)], z: 45 }); $spawn = Math.max(0.3, 1.1 - $speed * 0.03); }\n\
    if (obs.some(o => Math.abs(o.z) < 0.9 && Math.abs(o.x - $x) < 0.5)) { $running = false; $crashed = true; $best = Math.max($best, $score); }\n\
    $obs = obs; $score = Math.floor($travel);\n\
  }\n\
}\n\
@shader road = \"\"\"\n\
float carX() { return carx() * 1.6; }\n\
float carBody(vec3 p) {\n\
    p.x -= carX();\n\
    float body = slRoundBox(p - vec3(0.0, 0.34, 0.0), vec3(0.44, 0.13, 0.85), 0.09);\n\
    float cabin = slRoundBox(p - vec3(0.0, 0.56, -0.12), vec3(0.34, 0.11, 0.4), 0.1);\n\
    return slSmoothUnion(body, cabin, 0.1);\n\
}\n\
float wheels(vec3 p) {\n\
    p.x -= carX();\n\
    vec3 w = vec3(abs(p.x) - 0.44, p.y - 0.2, abs(p.z) - 0.52);\n\
    return slCylinder(w.yxz, 0.09, 0.2);\n\
}\n\
float blocks(vec3 p) {\n\
    float d = 1e5;\n\
    for (int i = 0; i < 12; i++) {\n\
        if (i >= obs_x_len()) break;\n\
        d = min(d, slRoundBox(p - vec3(obs_x(i) * 1.6, 0.4, obs_z(i)), vec3(0.42, 0.4, 0.42), 0.06));\n\
    }\n\
    return d;\n\
}\n\
vec2 scene(vec3 p) {\n\
    vec2 r = vec2(p.y, 0.0);\n\
    float b = carBody(p);\n\
    if (b < r.x) r = vec2(b, 1.0);\n\
    float w = wheels(p);\n\
    if (w < r.x) r = vec2(w, 2.0);\n\
    float o = blocks(p);\n\
    if (o < r.x) r = vec2(o, 3.0);\n\
    return r;\n\
}\n\
float map(vec3 p) { return scene(p).x; }\n\
vec3 normalAt(vec3 p) {\n\
    vec2 e = vec2(0.002, 0.0);\n\
    return normalize(vec3(map(p + e.xyy) - map(p - e.xyy), map(p + e.yxy) - map(p - e.yxy), map(p + e.yyx) - map(p - e.yyx)));\n\
}\n\
float shadow(vec3 ro, vec3 rd) {\n\
    float res = 1.0;\n\
    float t = 0.02;\n\
    for (int i = 0; i < 40; i++) {\n\
        float h = map(ro + rd * t);\n\
        res = min(res, 10.0 * h / t);\n\
        t += clamp(h, 0.02, 0.3);\n\
        if (res < 0.001 || t > 10.0) break;\n\
    }\n\
    return clamp(res, 0.0, 1.0);\n\
}\n\
void mainImage(out vec4 fragColor, in vec2 fragCoord) {\n\
    vec2 uv = (fragCoord - 0.5 * iResolution.xy) / iResolution.y;\n\
    vec3 ro = vec3(carX() * 0.5, 2.2, -5.5);\n\
    vec3 fw = normalize(vec3(carX() * 0.5, 0.4, 6.0) - ro);\n\
    vec3 rt = normalize(cross(vec3(0.0, 1.0, 0.0), fw));\n\
    vec3 up = cross(fw, rt);\n\
    vec3 rd = normalize(fw * 1.5 + uv.x * rt + uv.y * up);\n\
    vec3 sun = normalize(vec3(-0.5, 0.8, 0.4));\n\
    vec3 col = slSky(rd, sun);\n\
    float t = 0.0;\n\
    vec2 h = vec2(1.0, 0.0);\n\
    for (int i = 0; i < 128; i++) {\n\
        h = scene(ro + rd * t);\n\
        if (h.x < 0.002 || t > 80.0) break;\n\
        t += h.x;\n\
    }\n\
    if (t < 80.0) {\n\
        vec3 p = ro + rd * t;\n\
        vec3 n = normalAt(p);\n\
        float z = p.z + travel();\n\
        vec3 base = vec3(0.09) * (0.85 + 0.3 * slNoise(vec3(p.x, 0.0, z) * 8.0));\n\
        float shine = 0.0;\n\
        if (h.y < 0.5) {\n\
            if (abs(p.x) > 2.6) base = vec3(0.06, 0.17, 0.05) * (0.6 + 0.8 * slFbm(vec3(p.x, 0.0, z) * 1.5));\n\
            if (abs(abs(p.x) - 0.8) < 0.05 && mod(z, 3.0) < 1.5) base = vec3(0.7);\n\
            if (abs(abs(p.x) - 2.55) < 0.08) base = mod(z, 2.0) < 1.0 ? vec3(0.6, 0.06, 0.05) : vec3(0.7);\n\
        } else if (h.y < 1.5) {\n\
            base = crashed() > 0.5 ? vec3(0.9, 0.45, 0.1) : vec3(0.75, 0.04, 0.05);\n\
            shine = 1.0;\n\
        } else if (h.y < 2.5) {\n\
            base = vec3(0.03);\n\
        } else {\n\
            base = vec3(0.95, 0.7, 0.1) * (0.8 + 0.2 * slNoise(p * 6.0));\n\
            shine = 0.4;\n\
        }\n\
        float sh = shadow(p + n * 0.02, sun);\n\
        float diff = max(dot(n, sun), 0.0) * sh;\n\
        float spec = pow(max(dot(n, normalize(sun - rd)), 0.0), 64.0) * sh * shine;\n\
        float fres = pow(1.0 - max(dot(n, -rd), 0.0), 5.0) * shine;\n\
        col = base * (diff * vec3(1.4, 1.3, 1.1) * 1.6 + (0.3 + 0.2 * n.y) * vec3(0.4, 0.55, 0.8)) + spec * 2.5 + fres * 0.3 * slSky(reflect(rd, n), sun);\n\
        col = mix(col, slSky(rd, sun), 1.0 - exp(-0.00012 * t * t));\n\
    }\n\
    fragColor = vec4(slTonemap(col), 1.0);\n\
}\n\
\"\"\"\n\
\n\
## Native GPU Catalog\n",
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
