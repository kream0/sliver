use serde::{Deserialize, Serialize};
use serde_json::Value;
use sliver_host_core::ReactiveStateStore;
use sliver_ui_dsl::{DirtyFlags, NodeId, PropValue, UiNode, UiTreeArena, WidgetKind};
use crate::text::{FontFamily, TextMetrics};
use std::collections::HashMap;
use taffy::prelude::*;

/// Height reserved exclusively at the top of the screen for Non-Spoofable Trusted Host Chrome.
pub const TRUSTED_CHROME_HEIGHT: f32 = 54.0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct LayoutBox {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl LayoutBox {
    pub fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.width && py >= self.y && py <= self.y + self.height
    }
}

/// Narrowest host AI command bar worth drawing; a narrower window hides it.
pub const HOST_COMMAND_BAR_MIN_WIDTH: f32 = 160.0;

/// Width of the "History" button at the right of the command bar.
pub const HISTORY_BUTTON_W: f32 = 124.0;

/// Host AI command bar: the trusted chrome strip, minus a 16 px margin on each side and the
/// "History" button. The scene draws it and the window hit-tests it with this same rectangle,
/// in logical pixels.
pub fn host_command_bar_rect(viewport_w: f32) -> LayoutBox {
    LayoutBox {
        x: 16.0,
        y: 11.0,
        width: (viewport_w - 32.0 - HISTORY_BUTTON_W - 10.0).max(0.0),
        height: 32.0,
    }
}

/// The button that shows or hides the history column, at the right of the command bar.
pub fn history_button_rect(viewport_w: f32) -> LayoutBox {
    LayoutBox {
        x: (viewport_w - 16.0 - HISTORY_BUTTON_W).max(0.0),
        y: 11.0,
        width: HISTORY_BUTTON_W,
        height: 32.0,
    }
}

/// Boxes of the host setup panel (data the workspace needs), shared by the scene and the window.
#[derive(Debug, Clone, PartialEq)]
pub struct SetupPanelGeometry {
    pub panel: LayoutBox,
    /// Text box of each field.
    pub fields: Vec<LayoutBox>,
    /// Button of each failed source (Retry, Allow, Fix with AI).
    pub retry: Vec<LayoutBox>,
    /// "Later" with fields to fill, "Hide" when the panel only lists failed sources.
    pub later: LayoutBox,
    pub connect: LayoutBox,
}

pub const SETUP_PAD: f32 = 18.0;
pub const SETUP_HEADER_H: f32 = 52.0;
pub const SETUP_FIELD_BLOCK_H: f32 = 94.0;
pub const SETUP_ERROR_H: f32 = 46.0;
pub const SETUP_ERROR_BUTTON_W: f32 = 100.0;

/// The panel sits at the top right of the workspace, under the host bar.
pub fn setup_panel_geometry(
    viewport_w: f32,
    viewport_h: f32,
    n_fields: usize,
    n_errors: usize,
) -> SetupPanelGeometry {
    let width = 460.0f32.min(viewport_w - 32.0).max(200.0);
    let x = viewport_w - width - 16.0;
    let y = TRUSTED_CHROME_HEIGHT + 12.0;
    let buttons_h = if n_fields + n_errors > 0 { 36.0 + 14.0 } else { 0.0 };
    let height = (SETUP_PAD * 2.0
        + SETUP_HEADER_H
        + n_fields as f32 * SETUP_FIELD_BLOCK_H
        + n_errors as f32 * SETUP_ERROR_H
        + buttons_h)
        .min(viewport_h - y - 12.0);
    let inner_x = x + SETUP_PAD;
    let inner_w = width - SETUP_PAD * 2.0;
    let mut cy = y + SETUP_PAD + SETUP_HEADER_H;
    let fields = (0..n_fields)
        .map(|_| {
            let b = LayoutBox {
                x: inner_x,
                y: cy + 20.0,
                width: inner_w,
                height: 34.0,
            };
            cy += SETUP_FIELD_BLOCK_H;
            b
        })
        .collect();
    let retry = (0..n_errors)
        .map(|_| {
            let b = LayoutBox {
                x: inner_x + inner_w - SETUP_ERROR_BUTTON_W,
                y: cy + 6.0,
                width: SETUP_ERROR_BUTTON_W,
                height: 28.0,
            };
            cy += SETUP_ERROR_H;
            b
        })
        .collect();
    let by = y + height - SETUP_PAD - 36.0;
    SetupPanelGeometry {
        panel: LayoutBox { x, y, width, height },
        fields,
        retry,
        later: LayoutBox {
            x: inner_x + inner_w - if n_fields > 0 { 236.0 } else { 100.0 },
            y: by,
            width: 100.0,
            height: 36.0,
        },
        connect: LayoutBox {
            x: inner_x + inner_w - 124.0,
            y: by,
            width: 124.0,
            height: 36.0,
        },
    }
}

/// Frame of the capability gate modal, centered in the viewport.
pub fn capability_modal_rect(viewport_w: f32, viewport_h: f32) -> LayoutBox {
    let width = 640.0f32.min(viewport_w - 40.0);
    let height = 340.0f32.min(viewport_h - 80.0);
    LayoutBox {
        x: (viewport_w - width) * 0.5,
        y: (viewport_h - height) * 0.5,
        width,
        height,
    }
}

/// Deny and Approve buttons of the capability gate modal, in this order.
pub fn capability_modal_buttons(viewport_w: f32, viewport_h: f32) -> (LayoutBox, LayoutBox) {
    let m = capability_modal_rect(viewport_w, viewport_h);
    let y = m.y + m.height - 54.0;
    (
        LayoutBox {
            x: m.x + m.width - 278.0,
            y,
            width: 120.0,
            height: 36.0,
        },
        LayoutBox {
            x: m.x + m.width - 144.0,
            y,
            width: 122.0,
            height: 36.0,
        },
    )
}

/// Interactive hit-testing region exported per frame for <1ms local mouse/touch dispatch.
#[derive(Debug, Clone)]
pub struct HitRegion {
    pub node_id: NodeId,
    pub kind: WidgetKind,
    pub rect: LayoutBox,
    pub bound_pointer: Option<String>,
    pub action_name: Option<String>,
}

/// Taffy Flexbox/CSS Grid layout engine with dirty-subtree cache invalidation.
pub struct DirtyLayoutEngine {
    taffy: TaffyTree<NodeId>,
    node_map: HashMap<NodeId, taffy::NodeId>,
    boxes: HashMap<NodeId, LayoutBox>,
    pub hit_regions: Vec<HitRegion>,
    last_viewport: (u32, u32),
    last_arena_revision: u64,
    pub layout_recomputed_count: u64,
    pub layout_cache_hits: u64,
    /// Measures the labels of row items (`Button`, `Badge`, `Text`...), which have no intrinsic width.
    pub text: TextMetrics,
    /// Scroll the host asks for; the workspace moves up by it, within `overflow`.
    pub scroll_y: f32,
    overflow: f32,
    applied_scroll: f32,
}

impl Default for DirtyLayoutEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl DirtyLayoutEngine {
    pub fn new() -> Self {
        Self {
            taffy: TaffyTree::new(),
            node_map: HashMap::with_capacity(128),
            boxes: HashMap::with_capacity(128),
            hit_regions: Vec::with_capacity(64),
            last_viewport: (0, 0),
            last_arena_revision: u64::MAX,
            layout_recomputed_count: 0,
            layout_cache_hits: 0,
            text: TextMetrics::default(),
            scroll_y: 0.0,
            overflow: 0.0,
            applied_scroll: 0.0,
        }
    }

    /// How far the workspace reaches below the window, in pixels (0 when it fits).
    pub fn overflow(&self) -> f32 {
        self.overflow
    }

    /// The scroll applied at the last layout.
    pub fn scroll(&self) -> f32 {
        self.applied_scroll
    }

    fn place(&mut self, arena: &UiTreeArena, root_id: NodeId, scroll: f32) {
        self.boxes.clear();
        self.hit_regions.clear();
        self.collect_absolute_boxes(arena, root_id, 0.0, TRUSTED_CHROME_HEIGHT - scroll, 0);
        self.applied_scroll = scroll;
    }

    pub fn boxes(&self) -> &HashMap<NodeId, LayoutBox> {
        &self.boxes
    }

    pub fn rect_of(&self, id: NodeId) -> Option<LayoutBox> {
        self.boxes.get(&id).copied()
    }

    /// Resolves constraints for the guest UI tree inside `(0, TRUSTED_CHROME_HEIGHT, width, height - TRUSTED_CHROME_HEIGHT)`.
    /// Skips Taffy recomputation completely when viewport is unchanged and no node carries `DirtyFlags::LAYOUT`.
    pub fn resolve_layout(
        &mut self,
        arena: &UiTreeArena,
        state: &ReactiveStateStore,
        viewport_w: u32,
        viewport_h: u32,
    ) {
        let Some(root_id) = arena.root else {
            self.boxes.clear();
            self.hit_regions.clear();
            return;
        };

        let any_layout_dirty = arena
            .nodes
            .values()
            .any(|n| n.dirty.contains(DirtyFlags::LAYOUT));

        if self.last_viewport == (viewport_w, viewport_h)
            && self.last_arena_revision == arena.revision
            && !any_layout_dirty
            && !self.boxes.is_empty()
        {
            let scroll = self.scroll_y.clamp(0.0, self.overflow);
            if (scroll - self.applied_scroll).abs() > 0.01 {
                self.place(arena, root_id, scroll);
            }
            self.layout_cache_hits += 1;
            return;
        }

        self.layout_recomputed_count += 1;
        self.last_viewport = (viewport_w, viewport_h);
        self.last_arena_revision = arena.revision;

        self.taffy.clear();
        self.node_map.clear();
        self.boxes.clear();
        self.hit_regions.clear();

        let guest_w = (viewport_w as f32).max(320.0);
        let guest_h = ((viewport_h as f32) - TRUSTED_CHROME_HEIGHT).max(200.0);

        let Ok(taffy_root) = self.build_taffy_subtree(arena, state, root_id, None, 0) else {
            return;
        };

        // Force root workspace container to fill the guest viewport cleanly with outer padding
        if let Ok(mut root_style) = self.taffy.style(taffy_root).cloned() {
            root_style.size = Size {
                width: length(guest_w),
                height: length(guest_h),
            };
            root_style.padding = Rect {
                left: length(16.0),
                right: length(16.0),
                top: length(14.0),
                bottom: length(16.0),
            };
            let _ = self.taffy.set_style(taffy_root, root_style);
        }

        let _ = self.taffy.compute_layout(
            taffy_root,
            Size {
                width: AvailableSpace::Definite(guest_w),
                height: AvailableSpace::Definite(guest_h),
            },
        );

        // The layout stays the one that fits the window; what reaches below it can be scrolled to.
        self.place(arena, root_id, 0.0);
        // The root box is the window itself; its content plus the bottom padding may reach further.
        let bottom = self
            .boxes
            .iter()
            .filter(|(id, _)| **id != root_id)
            .map(|(_, b)| b.y + b.height)
            .fold(0.0f32, f32::max);
        self.overflow = (bottom + 16.0 - viewport_h as f32).max(0.0);
        if self.overflow < 1.0 {
            self.overflow = 0.0;
        }
        let scroll = self.scroll_y.clamp(0.0, self.overflow);
        if scroll > 0.0 {
            self.place(arena, root_id, scroll);
        }
    }

    fn build_taffy_subtree(
        &mut self,
        arena: &UiTreeArena,
        state: &ReactiveStateStore,
        node_id: NodeId,
        override_width_pct: Option<f32>,
        depth: usize,
    ) -> Result<taffy::NodeId, taffy::TaffyError> {
        if depth > 28 {
            return self.taffy.new_leaf(Style::default());
        }
        let Some(node) = arena.nodes.get(node_id) else {
            return self.taffy.new_leaf(Style::default());
        };

        let mut style = compute_widget_style(node, state);
        let row = is_row_stack(node);
        if node.kind == WidgetKind::Card && has_growable_content(arena, node, 0) {
            // A card holding a table, list or chart fills the free height of its column.
            style.flex_grow = 1.0;
        }
        if row && is_compact_row(arena, node) {
            // A toolbar-like row keeps its content height instead of filling the column.
            style.flex_grow = 0.0;
            style.flex_shrink = 0.0;
            style.align_items = AlignItems::CENTER;
        }
        if let Some(pct) = override_width_pct {
            style.size.width = percent(pct);
            style.flex_grow = 0.0;
            style.flex_shrink = 1.0;
        }

        let mut child_taffy_ids = Vec::with_capacity(node.children.len());

        if node.kind == WidgetKind::Split && node.children.len() >= 2 {
            let ratio = node
                .args
                .first()
                .and_then(PropValue::as_f64)
                .unwrap_or(0.30)
                .clamp(0.12, 0.88) as f32;
            let first = self.build_taffy_subtree(
                arena,
                state,
                node.children[0],
                Some(ratio),
                depth + 1,
            )?;
            let second = self.build_taffy_subtree(
                arena,
                state,
                node.children[1],
                None,
                depth + 1,
            )?;
            if let Ok(mut s2) = self.taffy.style(second).cloned() {
                s2.flex_grow = 1.0;
                s2.flex_basis = zero();
                let _ = self.taffy.set_style(second, s2);
            }
            child_taffy_ids.push(first);
            child_taffy_ids.push(second);
        } else if node.kind == WidgetKind::Tabs && !node.children.is_empty() {
            // Only lay out the active tab panel
            let active_idx = resolve_active_tab_index(node, state).min(node.children.len() - 1);
            let active_child = self.build_taffy_subtree(
                arena,
                state,
                node.children[active_idx],
                None,
                depth + 1,
            )?;
            child_taffy_ids.push(active_child);
        } else {
            for &cid in &node.children {
                let child_tid = self.build_taffy_subtree(arena, state, cid, None, depth + 1)?;
                if row {
                    if let (Some(child), Ok(child_style)) =
                        (arena.nodes.get(cid), self.taffy.style(child_tid).cloned())
                    {
                        let sized = row_item_style(child, state, &self.text, child_style);
                        let _ = self.taffy.set_style(child_tid, sized);
                    }
                }
                child_taffy_ids.push(child_tid);
            }
        }

        if is_hidden(node, state) {
            // `visible: $flag` false (or `hidden: $flag` true): the widget takes no room and is not drawn.
            style.display = Display::None;
        }
        let tid = self
            .taffy
            .new_with_children(style, &child_taffy_ids)?;
        self.node_map.insert(node_id, tid);
        Ok(tid)
    }

    fn collect_absolute_boxes(
        &mut self,
        arena: &UiTreeArena,
        node_id: NodeId,
        offset_x: f32,
        offset_y: f32,
        depth: usize,
    ) {
        if depth > 28 {
            return;
        }
        let Some(&tid) = self.node_map.get(&node_id) else {
            return;
        };
        let Ok(layout) = self.taffy.layout(tid) else {
            return;
        };

        let abs_x = offset_x + layout.location.x;
        let abs_y = offset_y + layout.location.y;
        let rect = LayoutBox {
            x: abs_x,
            y: abs_y,
            width: layout.size.width,
            height: layout.size.height,
        };
        self.boxes.insert(node_id, rect);

        if let Some(node) = arena.nodes.get(node_id) {
            if matches!(
                node.kind,
                WidgetKind::Button
                    | WidgetKind::Input
                    | WidgetKind::Slider
                    | WidgetKind::Toggle
                    | WidgetKind::Select
                    | WidgetKind::Checkbox
                    | WidgetKind::CommandBar
                    | WidgetKind::Tabs
            ) || (node.kind == WidgetKind::List && node.named_or_arg("on_select", 1).is_some())
                || (node.kind == WidgetKind::Canvas2D
                    && ["drag", "click", "wheel"]
                        .iter()
                        .any(|e| crate::canvas::canvas_handler(node, e).is_some()))
                || node.kind == WidgetKind::Shader
            {
                let bound_pointer = node.binding().map(str::to_string);
                let action_name = node
                    .args
                    .iter()
                    .chain(node.named_props.values())
                    .find_map(|p| match p {
                        PropValue::ActionRef(a) => Some(a.clone()),
                        _ => None,
                    });
                self.hit_regions.push(HitRegion {
                    node_id,
                    kind: node.kind,
                    rect,
                    bound_pointer,
                    action_name,
                });
            }

            for &cid in &node.children {
                self.collect_absolute_boxes(arena, cid, abs_x, abs_y, depth + 1);
            }
        }
    }
}

pub fn resolve_active_tab_index(node: &UiNode, state: &ReactiveStateStore) -> usize {
    if let Some(ptr_prop) = node.named_or_arg("active", 2) {
        let val = state.resolve_prop(ptr_prop);
        if let Some(idx) = val.as_u64() {
            return idx as usize;
        }
        if let Some(label) = val.as_str() {
            if let Some(PropValue::List(labels)) = node.args.first() {
                if let Some(pos) = labels
                    .iter()
                    .position(|l| l.as_str().is_some_and(|s| s.eq_ignore_ascii_case(label)))
                {
                    return pos;
                }
            }
        }
    }
    0
}

/// `visible:` (or `show:`) resolving to a falsy value, or `hidden:` to a truthy one.
fn is_hidden(node: &UiNode, state: &ReactiveStateStore) -> bool {
    let truthy = |v: Value| match v {
        Value::Null => false,
        Value::Bool(b) => b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty() && s != "false",
        Value::Array(a) => !a.is_empty(),
        Value::Object(_) => true,
    };
    if let Some(p) = node.named_props.get("visible").or_else(|| node.named_props.get("show")) {
        return !truthy(state.resolve_prop(p));
    }
    node.named_props
        .get("hidden")
        .is_some_and(|p| truthy(state.resolve_prop(p)))
}

/// True when a container holds a widget that uses extra height (table, list, chart, text block).
fn has_growable_content(arena: &UiTreeArena, node: &UiNode, depth: usize) -> bool {
    depth < 6
        && node.children.iter().any(|&c| {
            arena.nodes.get(c).is_some_and(|n| match n.kind {
                WidgetKind::VirtualTable
                | WidgetKind::List
                | WidgetKind::Tree
                | WidgetKind::Chart
                | WidgetKind::Canvas2D
                | WidgetKind::Shader
                | WidgetKind::Markdown
                | WidgetKind::CodeView => true,
                _ => has_growable_content(arena, n, depth + 1),
            })
        })
}

fn is_row_stack(node: &UiNode) -> bool {
    node.kind == WidgetKind::Stack
        && node
            .named_props
            .get("dir")
            .and_then(PropValue::as_str)
            .is_some_and(|d| d.eq_ignore_ascii_case("row"))
}

/// True when a row holds only controls and text (a toolbar), possibly grouped in column stacks.
fn is_compact_row(arena: &UiTreeArena, node: &UiNode) -> bool {
    fn compact(arena: &UiTreeArena, id: NodeId, depth: usize) -> bool {
        let Some(n) = arena.nodes.get(id) else {
            return true;
        };
        match n.kind {
            WidgetKind::Title
            | WidgetKind::Text
            | WidgetKind::Badge
            | WidgetKind::Divider
            | WidgetKind::Spacer
            | WidgetKind::Button
            | WidgetKind::Input
            | WidgetKind::CommandBar
            | WidgetKind::Select
            | WidgetKind::Slider
            | WidgetKind::Toggle
            | WidgetKind::Checkbox
            | WidgetKind::Progress
            | WidgetKind::Sparkline
            | WidgetKind::Avatar => true,
            WidgetKind::Stack if depth < 3 => n.children.iter().all(|&c| compact(arena, c, depth + 1)),
            _ => false,
        }
    }
    !node.children.is_empty() && node.children.iter().all(|&c| compact(arena, c, 0))
}

/// Width of one item of a row `Stack`. The leaf styles only set heights (they were made for
/// columns): without this a badge, a button or a text in a row has a zero width and is not drawn.
fn row_item_style(child: &UiNode, state: &ReactiveStateStore, text: &TextMetrics, mut s: Style) -> Style {
    let label = |name: &str, idx: usize| {
        child
            .named_or_arg(name, idx)
            .map(|p| state.resolve_text(p))
            .unwrap_or_default()
    };
    match child.kind {
        WidgetKind::Button => {
            let w = text.width(&label("label", 0), 13.5, FontFamily::SansSemiBold);
            s.size.width = length(w + 36.0);
            s.flex_shrink = 0.0;
        }
        WidgetKind::Badge => {
            let w = text.width(&label("label", 0), 12.0, FontFamily::Mono);
            s.size.width = length(w + 24.0);
            s.flex_shrink = 0.0;
        }
        WidgetKind::Text | WidgetKind::Title => {
            let (px, family) = if child.kind == WidgetKind::Title {
                (font_px(child), FontFamily::SansSemiBold)
            } else if child
                .named_or_arg("tone", 1)
                .and_then(PropValue::as_str)
                .is_some_and(|t| t == "mono")
            {
                (font_px(child), FontFamily::Mono)
            } else {
                (font_px(child), FontFamily::SansRegular)
            };
            s.flex_basis = length(text.width(&label("text", 0), px, family) + 6.0);
            s.flex_shrink = 1.0;
            s.min_size.width = length(0.0);
        }
        WidgetKind::Toggle | WidgetKind::Checkbox => {
            let w = text.width(&label("label", 1), 13.0, FontFamily::SansRegular);
            s.size.width = length(w + 62.0);
            s.flex_shrink = 0.0;
        }
        WidgetKind::Spacer => {
            if let Some(px) = child.args.first().and_then(PropValue::as_f64) {
                s.size.width = length(px as f32);
                s.size.height = Dimension::auto();
                s.flex_shrink = 0.0;
            }
        }
        WidgetKind::Avatar => {}
        WidgetKind::Select => {
            // As wide as its longest option, not as wide as the row.
            let longest = match child.args.get(1).map(|p| state.resolve_prop(p)) {
                Some(serde_json::Value::Array(options)) => options
                    .iter()
                    .map(|o| {
                        let t = o.as_str().map_or_else(|| o.to_string(), str::to_string);
                        text.width(&t, 13.5, FontFamily::SansRegular)
                    })
                    .fold(0.0f32, f32::max),
                _ => 120.0,
            };
            s.size.width = length((longest + 56.0).clamp(120.0, 320.0));
            s.flex_shrink = 0.0;
        }
        WidgetKind::Input | WidgetKind::CommandBar => {
            s.flex_grow = 1.0;
            s.flex_basis = length(160.0);
            s.min_size.width = length(120.0);
        }
        WidgetKind::Slider | WidgetKind::Progress | WidgetKind::Sparkline => {
            // A slider stretched over a whole toolbar puts its value far from its thumb.
            s.flex_grow = 1.0;
            s.flex_basis = length(160.0);
            s.min_size.width = length(80.0);
            s.max_size.width = length(320.0);
        }
        _ => {
            s.flex_grow = s.flex_grow.max(1.0);
            s.flex_basis = zero();
            s.min_size.width = length(0.0);
        }
    }
    s
}

fn compute_widget_style(node: &UiNode, _state: &ReactiveStateStore) -> Style {
    let gap_px = node
        .named_props
        .get("gap")
        .and_then(PropValue::as_f64)
        .unwrap_or(12.0) as f32;
    let pad_px = node
        .named_props
        .get("pad")
        .and_then(PropValue::as_f64)
        .unwrap_or(0.0) as f32;

    let mut style = Style {
        box_sizing: BoxSizing::BorderBox,
        ..Default::default()
    };

    match node.kind {
        WidgetKind::Stack => {
            style.display = Display::Flex;
            let is_row = node
                .named_props
                .get("dir")
                .and_then(PropValue::as_str)
                .is_some_and(|d| d.eq_ignore_ascii_case("row"));
            style.flex_direction = if is_row {
                FlexDirection::Row
            } else {
                FlexDirection::Column
            };
            style.flex_grow = 1.0;
            style.gap = Size {
                width: length(gap_px),
                height: length(gap_px),
            };
            if pad_px > 0.0 {
                style.padding = Rect::length(pad_px);
            }
        }
        WidgetKind::Grid => {
            let cols = node
                .args
                .first()
                .and_then(PropValue::as_f64)
                .unwrap_or(3.0)
                .clamp(1.0, 12.0) as usize;
            style.display = Display::Grid;
            style.grid_template_columns = vec![fr(1.0); cols];
            style.gap = Size {
                width: length(gap_px),
                height: length(gap_px),
            };
            style.size.width = percent(1.0);
        }
        WidgetKind::Split => {
            style.display = Display::Flex;
            let is_col = node
                .named_props
                .get("dir")
                .and_then(PropValue::as_str)
                .is_some_and(|d| d.eq_ignore_ascii_case("col"));
            style.flex_direction = if is_col {
                FlexDirection::Column
            } else {
                FlexDirection::Row
            };
            style.flex_grow = 1.0;
            style.size = Size {
                width: percent(1.0),
                height: percent(1.0),
            };
            style.gap = Size {
                width: length(14.0),
                height: length(14.0),
            };
        }
        WidgetKind::Card => {
            style.display = Display::Flex;
            style.flex_direction = FlexDirection::Column;
            style.gap = Size {
                width: length(12.0),
                height: length(12.0),
            };
            // Reserve 44px top padding for Card header bar
            style.padding = Rect {
                left: length(16.0),
                right: length(16.0),
                top: length(48.0),
                bottom: length(16.0),
            };
        }
        WidgetKind::Tabs => {
            style.display = Display::Flex;
            style.flex_direction = FlexDirection::Column;
            style.flex_grow = 1.0;
            style.padding = Rect {
                left: length(0.0),
                right: length(0.0),
                top: length(42.0),
                bottom: length(0.0),
            };
        }
        WidgetKind::Scroll => {
            style.display = Display::Flex;
            style.flex_direction = FlexDirection::Column;
            style.flex_grow = 1.0;
        }
        WidgetKind::Title => {
            style.size.height = length((font_px(node) * 1.55).max(30.0));
            style.flex_shrink = 0.0;
        }
        WidgetKind::Text => {
            style.size.height = length((font_px(node) * 1.6).max(22.0));
            style.flex_shrink = 0.0;
        }
        WidgetKind::Badge => {
            style.size.height = length(26.0);
            style.flex_shrink = 0.0;
        }
        WidgetKind::Divider => {
            style.size.height = length(2.0);
            style.flex_shrink = 0.0;
        }
        WidgetKind::Spacer => {
            let fixed = node.args.first().and_then(PropValue::as_f64);
            if let Some(px) = fixed {
                style.size.height = length(px as f32);
            } else {
                style.flex_grow = 1.0;
            }
        }
        WidgetKind::Button => {
            style.size.height = length(38.0);
            style.flex_shrink = 0.0;
        }
        WidgetKind::Input | WidgetKind::CommandBar | WidgetKind::Select => {
            style.size.height = length(40.0);
            style.flex_shrink = 0.0;
        }
        WidgetKind::Slider => {
            style.size.height = length(54.0);
            style.flex_shrink = 0.0;
        }
        WidgetKind::Toggle | WidgetKind::Checkbox => {
            style.size.height = length(34.0);
            style.flex_shrink = 0.0;
        }
        WidgetKind::Progress => {
            style.size.height = length(44.0);
            style.flex_shrink = 0.0;
        }
        WidgetKind::Stat => {
            style.min_size.height = length((font_px(node) * 1.4 + 54.0).max(84.0));
            style.flex_shrink = 0.0;
        }
        WidgetKind::Sparkline => {
            style.size.height = length(46.0);
            style.flex_shrink = 0.0;
        }
        WidgetKind::Chart => {
            style.min_size.height = length(210.0);
            style.flex_grow = 0.85;
        }
        WidgetKind::VirtualTable => {
            style.min_size.height = length(220.0);
            style.flex_grow = 1.35;
        }
        WidgetKind::Canvas2D | WidgetKind::MediaView | WidgetKind::Shader => {
            let h = node
                .named_or_arg("height", 1)
                .and_then(PropValue::as_f64)
                .unwrap_or(180.0) as f32;
            style.min_size.height = length(h);
            style.flex_grow = 1.0;
        }
        WidgetKind::Markdown | WidgetKind::CodeView | WidgetKind::List | WidgetKind::Tree => {
            style.min_size.height = length(140.0);
            style.flex_grow = 1.0;
        }
        WidgetKind::Avatar => {
            style.size = Size {
                width: length(40.0),
                height: length(40.0),
            };
            style.flex_shrink = 0.0;
        }
        WidgetKind::PendingPlaceholder | WidgetKind::DiagnosticFallback => {
            style.size.height = length(44.0);
            style.flex_shrink = 0.0;
        }
    }

    style
}

// ------------------------------------------------------------------ history column

/// Font size of a `Title`, `Text` or `Stat` value: `size:` in pixels, else the level of a
/// `Title` (1 = 26 px … 4 = 14 px), else the widget's default.
pub(crate) fn font_px(node: &UiNode) -> f32 {
    if let Some(px) = node.named_props.get("size").and_then(PropValue::as_f64) {
        return (px as f32).clamp(10.0, 120.0);
    }
    match node.kind {
        WidgetKind::Title => match node.named_or_arg("level", 1).and_then(PropValue::as_f64) {
            Some(l) if l <= 1.0 => 26.0,
            Some(l) if l <= 2.0 => 20.0,
            Some(l) if l <= 3.0 => 16.0,
            Some(_) => 14.0,
            None => 18.0,
        },
        WidgetKind::Stat => 22.0,
        _ => 13.5,
    }
}

/// Width of the history column at the right of the window, in logical pixels.
pub const HISTORY_WIDTH: f32 = 320.0;
/// A narrower window hides the column (the workspace keeps at least this width).
pub const HISTORY_MIN_GUEST_W: f32 = 480.0;
const HISTORY_HEADER_H: f32 = 44.0;
const HISTORY_BANNER_H: f32 = 74.0;
const HISTORY_CARD_GAP: f32 = 8.0;
const HISTORY_LINE_H: f32 = 17.0;
const HISTORY_PROMPT_LINES: usize = 3;
/// Approximate advance of the 12.5 px sans font, for wrapping without the glyph atlas.
const HISTORY_CHAR_W: f32 = 6.6;

/// Width the history column takes from the window (0 when hidden or when the window is narrow).
pub fn history_width(panel: &sliver_host_core::HistoryPanel, viewport_w: f32) -> f32 {
    if panel.visible && viewport_w - HISTORY_WIDTH >= HISTORY_MIN_GUEST_W {
        HISTORY_WIDTH
    } else {
        0.0
    }
}

/// Boxes of one card, shared by the scene and the window.
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryCardGeometry {
    /// Index in `HistoryPanel::cards`.
    pub index: usize,
    pub card: LayoutBox,
    pub rerun: LayoutBox,
    pub edit: LayoutBox,
    /// The prompt, wrapped (the last line ends with `…` when cut).
    pub prompt_lines: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HistoryGeometry {
    pub panel: LayoutBox,
    pub close: LayoutBox,
    /// Buttons of the "older version on screen" banner.
    pub restore: Option<LayoutBox>,
    pub latest: Option<LayoutBox>,
    pub cards: Vec<HistoryCardGeometry>,
    /// Some cards above or below are not shown (the wheel scrolls).
    pub more_above: bool,
    pub more_below: bool,
}

/// Splits `text` into lines of at most `max_chars` characters at spaces; at most `max_lines`
/// lines, the last one ends with `…` when text remains.
pub fn wrap_chars(text: &str, max_chars: usize, max_lines: usize) -> Vec<String> {
    let max_chars = max_chars.max(8);
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let mut word = word.to_string();
        while word.chars().count() > max_chars {
            let head: String = word.chars().take(max_chars).collect();
            if !current.is_empty() {
                lines.push(std::mem::take(&mut current));
            }
            lines.push(head);
            word = word.chars().skip(max_chars).collect();
        }
        let len = current.chars().count();
        if len > 0 && len + 1 + word.chars().count() > max_chars {
            lines.push(std::mem::take(&mut current));
        }
        if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(&word);
    }
    if !current.is_empty() {
        lines.push(current);
    }
    if lines.len() > max_lines {
        lines.truncate(max_lines);
        if let Some(last) = lines.last_mut() {
            let keep: String = last.chars().take(max_chars.saturating_sub(1)).collect();
            *last = format!("{}…", keep.trim_end());
        }
    }
    lines
}

fn history_card_height(prompt_lines: usize) -> f32 {
    // Padding, chip row, prompt, summary, detail, padding.
    10.0 + 20.0 + prompt_lines.max(1) as f32 * HISTORY_LINE_H + 2.0 + 16.0 + 16.0 + 8.0
}

fn history_prompt_lines(card: &sliver_host_core::HistoryCard, inner_w: f32) -> Vec<String> {
    let max_chars = ((inner_w - 24.0) / HISTORY_CHAR_W) as usize;
    let lines = wrap_chars(&card.prompt, max_chars, HISTORY_PROMPT_LINES);
    if lines.is_empty() { vec![String::new()] } else { lines }
}

/// The column's boxes, or `None` when it is hidden.
pub fn history_geometry(
    panel: &sliver_host_core::HistoryPanel,
    viewport_w: f32,
    viewport_h: f32,
) -> Option<HistoryGeometry> {
    let w = history_width(panel, viewport_w);
    if w <= 0.0 {
        return None;
    }
    let x = viewport_w - w;
    let top = TRUSTED_CHROME_HEIGHT;
    let frame = LayoutBox { x, y: top, width: w, height: (viewport_h - top).max(0.0) };
    let close = LayoutBox { x: x + w - 36.0, y: top + 10.0, width: 24.0, height: 24.0 };
    let mut y = top + HISTORY_HEADER_H;
    let (mut restore, mut latest) = (None, None);
    if panel.viewing_old.is_some() {
        let by = y + 36.0;
        restore = Some(LayoutBox { x: x + 12.0, y: by, width: 132.0, height: 28.0 });
        latest = Some(LayoutBox { x: x + 152.0, y: by, width: 120.0, height: 28.0 });
        y += HISTORY_BANNER_H;
    }
    let inner_x = x + 12.0;
    let inner_w = w - 24.0;
    let bottom = viewport_h - 10.0;
    let mut cards = Vec::new();
    let first = panel.first.min(panel.cards.len().saturating_sub(1));
    let mut more_below = false;
    for (index, card) in panel.cards.iter().enumerate().skip(first) {
        let prompt_lines = history_prompt_lines(card, inner_w);
        let h = history_card_height(prompt_lines.len());
        if y + h > bottom && !cards.is_empty() {
            more_below = true;
            break;
        }
        let b = LayoutBox { x: inner_x, y, width: inner_w, height: h };
        cards.push(HistoryCardGeometry {
            index,
            card: b,
            rerun: LayoutBox { x: b.x + b.width - 108.0, y: b.y + 7.0, width: 54.0, height: 22.0 },
            edit: LayoutBox { x: b.x + b.width - 50.0, y: b.y + 7.0, width: 42.0, height: 22.0 },
            prompt_lines,
        });
        y += h + HISTORY_CARD_GAP;
    }
    Some(HistoryGeometry {
        panel: frame,
        close,
        restore,
        latest,
        cards,
        more_above: first > 0,
        more_below,
    })
}

/// The `first` index that shows the latest cards (a chat scrolls to its end).
pub fn history_first_for_latest(
    panel: &sliver_host_core::HistoryPanel,
    viewport_w: f32,
    viewport_h: f32,
) -> usize {
    let w = history_width(panel, viewport_w);
    if w <= 0.0 || panel.cards.is_empty() {
        return 0;
    }
    let mut room = viewport_h - 10.0 - TRUSTED_CHROME_HEIGHT - HISTORY_HEADER_H;
    if panel.viewing_old.is_some() {
        room -= HISTORY_BANNER_H;
    }
    let inner_w = w - 24.0;
    let mut first = panel.cards.len();
    for (i, card) in panel.cards.iter().enumerate().rev() {
        let h = history_card_height(history_prompt_lines(card, inner_w).len()) + HISTORY_CARD_GAP;
        if room < h && first < panel.cards.len() {
            break;
        }
        room -= h;
        first = i;
    }
    first
}

#[cfg(test)]
mod history_column_tests {
    use super::*;
    use sliver_host_core::{HistoryCard, HistoryPanel};

    #[test]
    fn a_long_prompt_wraps_and_ends_with_an_ellipsis() {
        let lines = wrap_chars("add a cube on top of the pyramid and make every edge glow in orange please", 20, 3);
        assert_eq!(lines.len(), 3);
        assert!(lines.iter().all(|l| l.chars().count() <= 20), "{lines:?}");
        assert!(lines[2].ends_with('…'), "{lines:?}");
        assert_eq!(wrap_chars("3d cube", 20, 3), vec!["3d cube".to_string()]);
    }

    #[test]
    fn the_column_shows_the_latest_cards_and_hides_in_a_narrow_window() {
        let cards = (1..=30)
            .map(|n| HistoryCard { version: n, mode: "Edit".into(), prompt: format!("prompt {n}"), ..Default::default() })
            .collect();
        let mut panel = HistoryPanel { visible: true, cards, ..Default::default() };
        panel.first = history_first_for_latest(&panel, 1440.0, 900.0);
        let g = history_geometry(&panel, 1440.0, 900.0).expect("visible");
        assert_eq!(g.cards.last().map(|c| c.index), Some(29));
        assert!(g.more_above && !g.more_below);
        assert!(g.cards.iter().all(|c| c.card.y + c.card.height <= 900.0));
        // A window too narrow for the workspace and the column hides the column.
        assert!(history_geometry(&panel, 700.0, 900.0).is_none());
        assert_eq!(history_width(&panel, 700.0), 0.0);
    }
}
