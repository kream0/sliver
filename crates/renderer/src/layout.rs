use serde::{Deserialize, Serialize};
use sliver_host_core::ReactiveStateStore;
use sliver_ui_dsl::{DirtyFlags, NodeId, PropValue, UiNode, UiTreeArena, WidgetKind};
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
        }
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

        self.collect_absolute_boxes(arena, root_id, 0.0, TRUSTED_CHROME_HEIGHT, 0);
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
                child_taffy_ids.push(self.build_taffy_subtree(
                    arena,
                    state,
                    cid,
                    None,
                    depth + 1,
                )?);
            }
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
            ) {
                let bound_pointer = node.bound_pointers.first().cloned();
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
            style.size.height = length(30.0);
            style.flex_shrink = 0.0;
        }
        WidgetKind::Text => {
            style.size.height = length(22.0);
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
            style.min_size.height = length(84.0);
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
        WidgetKind::Canvas2D | WidgetKind::MediaView => {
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
