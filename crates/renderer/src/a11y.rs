use crate::layout::DirtyLayoutEngine;
use accesskit::{Node, NodeId as A11yNodeId, Rect, Role, TreeId, TreeInfo, TreeUpdate};
use slotmap::Key;
use sliver_host_core::HostCore;
use sliver_ui_dsl::{NodeId, WidgetKind};

const HOST_ROOT_A11Y_ID: A11yNodeId = A11yNodeId(1);
const TRUSTED_BAR_A11Y_ID: A11yNodeId = A11yNodeId(2);

/// Synthesizes a native OS `AccessKit` v0.25 Accessibility `TreeUpdate` from the live `SlotMap` UI arena.
pub fn build_accesskit_tree_update(host: &HostCore, layout: &DirtyLayoutEngine) -> TreeUpdate {
    let mut nodes: Vec<(A11yNodeId, Node)> = Vec::with_capacity(host.arena().nodes.len() + 3);

    let mut window_node = Node::new(Role::Window);
    window_node.set_label(host.chrome.workspace_title.clone());

    let mut bar_node = Node::new(Role::Banner);
    bar_node.set_label(format!(
        "SLIVER Trusted Host Bar — {}",
        host.chrome.active_provider
    ));
    nodes.push((TRUSTED_BAR_A11Y_ID, bar_node));

    let mut root_children = vec![TRUSTED_BAR_A11Y_ID];
    if let Some(guest_root) = host.arena().root {
        let guest_a11y = slot_key_to_a11y(guest_root);
        root_children.push(guest_a11y);
        collect_a11y_recursive(host, layout, guest_root, &mut nodes, 0);
    }

    window_node.set_children(root_children);
    nodes.push((HOST_ROOT_A11Y_ID, window_node));

    TreeUpdate {
        nodes,
        tree: Some(TreeInfo::new(HOST_ROOT_A11Y_ID)),
        tree_id: TreeId::ROOT,
        focus: HOST_ROOT_A11Y_ID,
    }
}

fn collect_a11y_recursive(
    host: &HostCore,
    layout: &DirtyLayoutEngine,
    id: NodeId,
    out: &mut Vec<(A11yNodeId, Node)>,
    depth: usize,
) {
    if depth > 28 {
        return;
    }
    let Some(ui_node) = host.arena().nodes.get(id) else {
        return;
    };

    let role = map_widget_role(ui_node.kind);
    let mut a11y = Node::new(role);

    if let Some(b) = layout.rect_of(id) {
        a11y.set_bounds(Rect {
            x0: b.x as f64,
            y0: b.y as f64,
            x1: (b.x + b.width) as f64,
            y1: (b.y + b.height) as f64,
        });
    }

    if let Some(first_arg) = ui_node.args.first() {
        let label_opt = match first_arg {
            sliver_ui_dsl::PropValue::StatePointer(ptr) => match host.state.get(ptr) {
                Some(serde_json::Value::Array(arr)) => Some(format!("{} rows", arr.len())),
                Some(serde_json::Value::Object(map)) => Some(format!("{} fields", map.len())),
                _ => {
                    let t = host.state.resolve_text(first_arg);
                    (!t.is_empty() && t.len() <= 160).then_some(t)
                }
            },
            _ => {
                let t = host.state.resolve_text(first_arg);
                (!t.is_empty() && t.len() <= 160).then_some(t)
            }
        };
        if let Some(text) = label_opt {
            a11y.set_label(text);
        }
    } else if let Some(sym) = &ui_node.symbol {
        a11y.set_label(sym.clone());
    }

    let child_ids: Vec<A11yNodeId> = ui_node
        .children
        .iter()
        .map(|&cid| slot_key_to_a11y(cid))
        .collect();
    if !child_ids.is_empty() {
        a11y.set_children(child_ids);
    }

    out.push((slot_key_to_a11y(id), a11y));

    for &cid in &ui_node.children {
        collect_a11y_recursive(host, layout, cid, out, depth + 1);
    }
}

fn slot_key_to_a11y(id: NodeId) -> A11yNodeId {
    A11yNodeId(id.data().as_ffi().saturating_add(100))
}

const fn map_widget_role(kind: WidgetKind) -> Role {
    match kind {
        WidgetKind::Stack | WidgetKind::Stat => Role::Group,
        WidgetKind::Grid => Role::Grid,
        WidgetKind::Split | WidgetKind::Divider => Role::Splitter,
        WidgetKind::Tabs => Role::TabList,
        WidgetKind::Scroll => Role::ScrollView,
        WidgetKind::Card => Role::Region,
        WidgetKind::Title => Role::Heading,
        WidgetKind::Text => Role::Label,
        WidgetKind::Badge => Role::Status,
        WidgetKind::Spacer => Role::GenericContainer,
        WidgetKind::Button => Role::Button,
        WidgetKind::Input => Role::TextInput,
        WidgetKind::Slider => Role::Slider,
        WidgetKind::Toggle => Role::Switch,
        WidgetKind::Select => Role::ComboBox,
        WidgetKind::Checkbox => Role::CheckBox,
        WidgetKind::Progress => Role::ProgressIndicator,
        WidgetKind::VirtualTable => Role::Table,
        WidgetKind::Chart | WidgetKind::Sparkline => Role::GraphicsObject,
        WidgetKind::Canvas2D | WidgetKind::Shader => Role::Canvas,
        WidgetKind::Markdown => Role::Document,
        WidgetKind::CodeView => Role::Code,
        WidgetKind::CommandBar => Role::Search,
        WidgetKind::List => Role::List,
        WidgetKind::Tree => Role::Tree,
        WidgetKind::Avatar => Role::Image,
        WidgetKind::MediaView => Role::Figure,
        WidgetKind::PendingPlaceholder | WidgetKind::DiagnosticFallback => Role::Note,
    }
}
