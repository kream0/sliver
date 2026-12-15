use serde::{Deserialize, Serialize};
use serde_json::Value;
use slotmap::{SlotMap, new_key_type};
use smallvec::SmallVec;
use std::collections::{BTreeMap, BTreeSet};

new_key_type! {
    /// Generational arena handle for a UI widget node in the SlotMap.
    pub struct NodeId;
    /// Generational arena handle for a reactive `@compute` derived pointer.
    pub struct ComputeId;
    /// Generational arena handle for a declarative `@action` handler.
    pub struct ActionId;
}

/// Bitmask tracking incremental layout and GPU paint invalidation per UI node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct DirtyFlags(pub u8);

impl DirtyFlags {
    pub const NONE: Self = Self(0);
    pub const LAYOUT: Self = Self(1 << 0);
    pub const PAINT: Self = Self(1 << 1);
    pub const STATE_BINDING: Self = Self(1 << 2);
    pub const SUBTREE: Self = Self(1 << 3);
    pub const ALL: Self = Self(0b0000_1111);

    #[inline]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[inline]
    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    #[inline]
    pub fn clear(&mut self) {
        self.0 = 0;
    }

    #[inline]
    pub const fn is_clean(self) -> bool {
        self.0 == 0
    }
}

/// Strict 30-Primitive Native GPU Widget Catalog (+ 2 internal streaming resilience nodes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WidgetKind {
    // Layout & Containers (6)
    Stack,
    Grid,
    Split,
    Tabs,
    Scroll,
    Card,
    // Typography & Visual Structure (5)
    Title,
    Text,
    Badge,
    Divider,
    Spacer,
    // Zero-Latency Interactive Controls (6)
    Button,
    Input,
    Slider,
    Toggle,
    Select,
    Checkbox,
    // Data Display & Telemetry (6)
    Progress,
    Stat,
    VirtualTable,
    Chart,
    Sparkline,
    Canvas2D,
    /// GPU fragment shader written by the model (`@shader`), drawn in the widget's box.
    Shader,
    // Rich Content & Navigation (7)
    Markdown,
    CodeView,
    CommandBar,
    List,
    Tree,
    Avatar,
    MediaView,
    // Streaming Resilience Internal Variants
    PendingPlaceholder,
    DiagnosticFallback,
}

impl WidgetKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Stack => "Stack",
            Self::Grid => "Grid",
            Self::Split => "Split",
            Self::Tabs => "Tabs",
            Self::Scroll => "Scroll",
            Self::Card => "Card",
            Self::Title => "Title",
            Self::Text => "Text",
            Self::Badge => "Badge",
            Self::Divider => "Divider",
            Self::Spacer => "Spacer",
            Self::Button => "Button",
            Self::Input => "Input",
            Self::Slider => "Slider",
            Self::Toggle => "Toggle",
            Self::Select => "Select",
            Self::Checkbox => "Checkbox",
            Self::Progress => "Progress",
            Self::Stat => "Stat",
            Self::VirtualTable => "VirtualTable",
            Self::Chart => "Chart",
            Self::Sparkline => "Sparkline",
            Self::Canvas2D => "Canvas2D",
            Self::Shader => "Shader",
            Self::Markdown => "Markdown",
            Self::CodeView => "CodeView",
            Self::CommandBar => "CommandBar",
            Self::List => "List",
            Self::Tree => "Tree",
            Self::Avatar => "Avatar",
            Self::MediaView => "MediaView",
            Self::PendingPlaceholder => "PendingPlaceholder",
            Self::DiagnosticFallback => "DiagnosticFallback",
        }
    }

    pub const fn is_catalog_primitive(self) -> bool {
        !matches!(self, Self::PendingPlaceholder | Self::DiagnosticFallback)
    }
}

/// Property or positional argument passed to a widget constructor in OpenUI Lang.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum PropValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    /// Reactive pointer into host state (`$query`, `$min_price`, `$/metrics/cpu`).
    StatePointer(String),
    /// Symbolic or inline child widget node allocated in the `SlotMap`.
    Node(NodeId),
    /// Symbolic action binding (`@action` name or inline event expression).
    ActionRef(String),
    /// Homogeneous or heterogeneous list of values / child node references.
    List(Vec<PropValue>),
    /// Inline key-value map (`{ gap: 12, accent: "#38bdf8" }`).
    Map(BTreeMap<String, PropValue>),
}

impl PropValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Number(n) => Some(*n),
            Self::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            Self::Number(n) => Some(*n != 0.0),
            _ => None,
        }
    }

    pub fn as_state_pointer(&self) -> Option<&str> {
        match self {
            Self::StatePointer(p) => Some(p.as_str()),
            _ => None,
        }
    }

    /// Converts static literal values to `serde_json::Value`.
    pub fn to_json_value(&self) -> Value {
        match self {
            Self::Null => Value::Null,
            Self::Bool(b) => Value::Bool(*b),
            Self::Number(n) => serde_json::Number::from_f64(*n)
                .map(Value::Number)
                .unwrap_or(Value::Null),
            Self::String(s) => Value::String(s.clone()),
            Self::StatePointer(p) => Value::String(format!("${p}")),
            Self::ActionRef(a) => Value::String(format!("@{a}")),
            Self::Node(_) => Value::String("<node>".to_string()),
            Self::List(items) => Value::Array(items.iter().map(Self::to_json_value).collect()),
            Self::Map(map) => Value::Object(
                map.iter()
                    .map(|(k, v)| (k.clone(), v.to_json_value()))
                    .collect(),
            ),
        }
    }

    /// Recursively collects all reactive `$pointer` names referenced by this prop.
    pub fn collect_pointers(&self, out: &mut BTreeSet<String>) {
        match self {
            Self::StatePointer(ptr) => {
                out.insert(normalize_pointer_root(ptr));
            }
            Self::List(items) => {
                for item in items {
                    item.collect_pointers(out);
                }
            }
            Self::Map(map) => {
                for val in map.values() {
                    val.collect_pointers(out);
                }
            }
            _ => {}
        }
    }
}

/// Extracts the root state key from either `query` or `/rows/0/price`.
pub fn normalize_pointer_root(ptr: &str) -> String {
    let trimmed = ptr.trim_start_matches('$').trim_start_matches('/');
    trimmed.split('/').next().unwrap_or(trimmed).to_string()
}

/// Single arena-allocated UI node inside `UiTreeArena`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiNode {
    pub id: NodeId,
    /// Optional top-level symbol identifier (e.g. `root`, `sidebar`, `main`).
    pub symbol: Option<String>,
    pub kind: WidgetKind,
    /// Positional arguments in source order.
    pub args: Vec<PropValue>,
    /// Named keyword properties (`dir: "row"`, `gap: 12`, `on_click: ...`).
    pub named_props: BTreeMap<String, PropValue>,
    /// Resolved direct child widget IDs for O(1) layout & GPU scene traversal.
    pub children: SmallVec<[NodeId; 8]>,
    /// Parent node if attached.
    pub parent: Option<NodeId>,
    /// Reactive state pointers bound directly to this widget.
    pub bound_pointers: SmallVec<[String; 2]>,
    /// Dirty flags for incremental layout & GPU paint invalidation.
    pub dirty: DirtyFlags,
    /// Source line number (1-indexed) where this node was committed.
    pub source_line: usize,
    /// Monotonic revision counter bumped on incremental patch.
    pub revision: u64,
}

impl UiNode {
    pub fn new(id: NodeId, symbol: Option<String>, kind: WidgetKind, source_line: usize) -> Self {
        Self {
            id,
            symbol,
            kind,
            args: Vec::new(),
            named_props: BTreeMap::new(),
            children: SmallVec::new(),
            parent: None,
            bound_pointers: SmallVec::new(),
            dirty: DirtyFlags::ALL,
            source_line,
            revision: 1,
        }
    }

    /// State key a control writes: its first argument when that is a `$pointer`, otherwise its
    /// first bound pointer. (`bound_pointers` is sorted by name, so it can name a label pointer.)
    pub fn binding(&self) -> Option<&str> {
        match self.args.first() {
            Some(PropValue::StatePointer(p)) => Some(p.as_str()),
            _ => self.bound_pointers.first().map(String::as_str),
        }
    }

    pub fn named_or_arg(&self, name: &str, positional_idx: usize) -> Option<&PropValue> {
        self.named_props
            .get(name)
            .or_else(|| self.args.get(positional_idx))
    }
}

/// Reactive `@compute` derived state definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputeDef {
    pub id: ComputeId,
    /// Output pointer name (e.g., `filtered_rows`).
    pub target: String,
    /// JavaScript / micro-expression evaluated in Tier-1 `rquickjs` worker pool.
    pub expression: String,
    /// Automatically extracted upstream state/compute variable dependencies.
    pub dependencies: Vec<String>,
    pub source_line: usize,
}

/// Execution target for an `@action` directive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActionTarget {
    /// Inline Tier-1 `rquickjs` state mutation script (`count = count + 1`).
    MicroScript(String),
    /// Capability-gated Model Context Protocol tool invocation (`mcp://github/list_prs`).
    McpTool {
        server: String,
        tool: String,
        args_expr: String,
    },
    /// Tier-2 fuel-metered Wasmtime heavy compute call (`wasm://analytics/summarize`).
    WasmPlugin {
        module: String,
        func: String,
        args_expr: String,
    },
    /// Explicit host capability request (`cap://fs.write`, `cap://http.post`, `cap://shell.exec`).
    HostCapability {
        capability: String,
        resource: String,
        payload_expr: String,
    },
}

/// Declarative `@action` definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionDef {
    pub id: ActionId,
    pub name: String,
    pub params: Vec<String>,
    pub target: ActionTarget,
    pub source_line: usize,
}

/// A2UI v1.0 workspace metadata & requested capability manifest.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceMeta {
    pub title: Option<String>,
    pub description: Option<String>,
    pub accent: Option<String>,
    pub requested_capabilities: Vec<String>,
    #[serde(default)]
    pub goals: Vec<String>,
    /// follow-ups the host offers as buttons when the answer ends
    #[serde(default)]
    pub next: Vec<String>,
    /// a question the model asks the user, shown with `next`
    #[serde(default)]
    pub ask: Option<String>,
}

/// `@source name = { url: "https://...{$key}...", every: 300, pick: "data.items", headers: {...} }`.
/// The host fetches the URL (HTTPS GET, JSON), stores the picked part in `$name`, and keeps
/// `$name_status` ("waiting", "loading", "ok", "error"), `$name_error` and `$name_updated` (time of
/// the last good read) up to date.
/// GLSL written by the model: Shadertoy's `mainImage`, run on the GPU for each pixel.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ShaderDef {
    pub code: String,
    /// Line of the `@shader` statement: compile errors are reported from it.
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SourceDef {
    pub name: String,
    /// `{$key}` placeholders take state values; `{secret:name}` is refused in the URL.
    pub url: String,
    /// Seconds between refreshes; `None` fetches once (and again when a placeholder value changes).
    pub every_secs: Option<u64>,
    /// Dotted path into the JSON answer (`data.items`, `results.0`).
    pub pick: Option<String>,
    /// Header values may hold `{secret:name}`, filled by the host from an `@input` secret.
    pub headers: BTreeMap<String, String>,
    /// A local file the user chooses instead of a URL: the expected format (`"csv"`, `"json"`, `"any"`).
    #[serde(default)]
    pub file: Option<String>,
    /// What the host shows when it asks for the file (`"Bank export (CSV)"`).
    #[serde(default)]
    pub label: Option<String>,
    /// A reading of this computer instead of a URL: `"stats"` (CPU, memory, load).
    #[serde(default)]
    pub system: Option<String>,
    /// The host keeps the last `keep` reads in `$name_history`, for charts over time.
    #[serde(default)]
    pub keep: Option<usize>,
    pub line: usize,
}

/// `@input name = { label: "City", placeholder: "Paris", help: "...", secret: false, optional: false }`.
/// A plain input is a state key the host asks for while it is empty. A secret (`secret: true`,
/// `host: "api.example.com"`) never enters the state: the host keeps it and sends it only in the
/// headers of requests to that host.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct InputDef {
    pub name: String,
    pub label: String,
    pub placeholder: Option<String>,
    pub help: Option<String>,
    pub secret: bool,
    pub host: Option<String>,
    pub optional: bool,
    pub line: usize,
}

/// Severity of a non-fatal streaming parser diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiagnosticSeverity {
    Autofixed,
    Warning,
    DegradedLine,
}

/// Self-healing diagnostic emitted during streaming parse without halting rendering.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParseDiagnostic {
    pub line: usize,
    pub severity: DiagnosticSeverity,
    pub message: String,
    pub raw_line: String,
}

/// Complete arena-allocated UI tree, state schema, `@compute` DAG, and `@action` table.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiTreeArena {
    pub nodes: SlotMap<NodeId, UiNode>,
    pub symbols: BTreeMap<String, NodeId>,
    pub root: Option<NodeId>,
    pub initial_state: serde_json::Map<String, Value>,
    pub computes: SlotMap<ComputeId, ComputeDef>,
    pub compute_by_target: BTreeMap<String, ComputeId>,
    pub actions: SlotMap<ActionId, ActionDef>,
    pub action_by_name: BTreeMap<String, ActionId>,
    /// `@every <ms> = <script>` timers: action name -> interval in milliseconds.
    #[serde(default)]
    pub timers: BTreeMap<String, u64>,
    /// `@source name = { url: ... }` HTTPS JSON sources that fill `$name`.
    #[serde(default)]
    pub sources: BTreeMap<String, SourceDef>,
    /// `@input name = { label: ... }` values the host asks the user for.
    #[serde(default)]
    pub inputs: BTreeMap<String, InputDef>,
    /// `@shader name = """ ... """` GLSL sources, drawn by `Shader(name: ...)` widgets.
    #[serde(default)]
    pub shaders: BTreeMap<String, ShaderDef>,
    /// the model replied `@done`: it found nothing left to change
    #[serde(skip)]
    pub done_said: bool,
    pub meta: WorkspaceMeta,
    pub diagnostics: Vec<ParseDiagnostic>,
    pub committed_lines: usize,
    pub revision: u64,
    /// The text of every committed statement, in commit order (later ones override earlier
    /// ones by name). `canonical_source` folds it into one statement per name.
    #[serde(default)]
    pub statements: Vec<String>,
}

impl Default for UiTreeArena {
    fn default() -> Self {
        Self::new()
    }
}

impl UiTreeArena {
    pub fn new() -> Self {
        Self {
            nodes: SlotMap::with_key(),
            symbols: BTreeMap::new(),
            root: None,
            initial_state: serde_json::Map::new(),
            computes: SlotMap::with_key(),
            compute_by_target: BTreeMap::new(),
            actions: SlotMap::with_key(),
            action_by_name: BTreeMap::new(),
            timers: BTreeMap::new(),
            sources: BTreeMap::new(),
            inputs: BTreeMap::new(),
            shaders: BTreeMap::new(),
            done_said: false,
            meta: WorkspaceMeta::default(),
            diagnostics: Vec::new(),
            committed_lines: 0,
            revision: 0,
            statements: Vec::new(),
        }
    }

    /// The workspace as it stands: one statement per name, with its latest text. Built from the
    /// statement texts only, never from the runtime state, so no loaded data or typed value
    /// enters it.
    pub fn canonical_source(&self) -> String {
        crate::fold::fold_statements(&self.statements)
    }

    /// Returns count of unresolved forward-referenced symbols still waiting on streamed lines.
    pub fn unresolved_placeholder_count(&self) -> usize {
        self.nodes
            .values()
            .filter(|n| n.kind == WidgetKind::PendingPlaceholder)
            .count()
    }

    /// Look up a node by its top-level DSL identifier (`root`, `sidebar`, `main`).
    pub fn node_by_symbol(&self, symbol: &str) -> Option<&UiNode> {
        let id = self.symbols.get(symbol).copied()?;
        self.nodes.get(id)
    }

    /// Marks a node and its ancestor chain dirty for incremental layout/paint.
    pub fn mark_dirty_bubble(&mut self, node_id: NodeId, flags: DirtyFlags) {
        if let Some(node) = self.nodes.get_mut(node_id) {
            node.dirty.insert(flags);
            node.revision += 1;
        }
        let mut cursor = self.nodes.get(node_id).and_then(|n| n.parent);
        let mut steps = 0;
        while let Some(pid) = cursor {
            steps += 1;
            if steps > self.nodes.len() {
                break;
            }
            if let Some(parent) = self.nodes.get_mut(pid) {
                parent.dirty.insert(DirtyFlags::SUBTREE);
                if flags.contains(DirtyFlags::LAYOUT) {
                    parent.dirty.insert(DirtyFlags::LAYOUT);
                }
                cursor = parent.parent;
            } else {
                break;
            }
        }
        self.revision += 1;
    }

    /// Clears dirty flags across all nodes after a GPU frame completes.
    pub fn clear_all_dirty(&mut self) {
        for node in self.nodes.values_mut() {
            node.dirty.clear();
        }
    }
}
