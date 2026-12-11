use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sliver_ui_dsl::{
    ComputeId, DirtyFlags, NodeId, PropValue, UiTreeArena, ast::normalize_pointer_root,
};
use smallvec::SmallVec;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Outcome of a local reactive state mutation (before & after `@compute` evaluation).
#[derive(Debug, Clone, Default)]
pub struct StateMutationPlan {
    pub revision: u64,
    pub changed_roots: Vec<String>,
    /// Topologically ordered `@compute` nodes that must be re-evaluated in Tier-1 `rquickjs`.
    pub dirty_computes: Vec<ComputeId>,
    /// Exact UI `NodeId`s whose bound pointers changed (for sub-millisecond dirty-subtree layout/paint).
    pub dirty_ui_nodes: SmallVec<[NodeId; 16]>,
}

/// Arena-indexed reactive state store with RFC 6901 JSON-Pointer addressing,
/// topological `@compute` Dirty-DAG planning, and <50µs Undo/Redo time-travel ring buffer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReactiveStateStore {
    values: Map<String, Value>,
    revision: u64,
    #[serde(skip)]
    node_subscribers: BTreeMap<String, SmallVec<[NodeId; 8]>>,
    #[serde(skip)]
    compute_dependents: BTreeMap<String, SmallVec<[ComputeId; 4]>>,
    #[serde(skip)]
    undo_ring: VecDeque<Map<String, Value>>,
    #[serde(skip)]
    redo_ring: VecDeque<Map<String, Value>>,
    max_history: usize,
}

impl Default for ReactiveStateStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ReactiveStateStore {
    pub fn new() -> Self {
        Self {
            values: Map::new(),
            revision: 0,
            node_subscribers: BTreeMap::new(),
            compute_dependents: BTreeMap::new(),
            undo_ring: VecDeque::with_capacity(64),
            redo_ring: VecDeque::with_capacity(64),
            max_history: 64,
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn as_map(&self) -> &Map<String, Value> {
        &self.values
    }

    pub fn to_json_value(&self) -> Value {
        Value::Object(self.values.clone())
    }

    /// Hydrates initial keys from `@state { ... }` without clobbering already-modified live keys unless `overwrite` is true.
    pub fn hydrate_from_arena(&mut self, arena: &UiTreeArena, overwrite: bool) {
        for (k, v) in &arena.initial_state {
            if overwrite || !self.values.contains_key(k) {
                self.values.insert(k.clone(), v.clone());
            }
        }
        self.rebuild_subscriptions(arena);
        self.revision += 1;
    }

    /// Rebuilds O(1) `$pointer -> [NodeId]` and `$pointer -> [ComputeId]` lookup tables from the `UiTreeArena`.
    pub fn rebuild_subscriptions(&mut self, arena: &UiTreeArena) {
        self.node_subscribers.clear();
        self.compute_dependents.clear();

        for (node_id, node) in &arena.nodes {
            for ptr in &node.bound_pointers {
                let root = normalize_pointer_root(ptr);
                let list = self.node_subscribers.entry(root).or_default();
                if !list.contains(&node_id) {
                    list.push(node_id);
                }
            }
        }

        for (cid, comp) in &arena.computes {
            for dep in &comp.dependencies {
                let root = normalize_pointer_root(dep);
                let list = self.compute_dependents.entry(root).or_default();
                if !list.contains(&cid) {
                    list.push(cid);
                }
            }
        }
    }

    /// Reads any key (`query` or `$query`) or deep RFC 6901 JSON pointer (`/rows/0/name` or `$/rows/0/name`).
    pub fn get(&self, pointer: &str) -> Option<&Value> {
        let trimmed = pointer.trim_start_matches('$');
        if trimmed.starts_with('/') {
            let mut segs = trimmed.trim_start_matches('/').splitn(2, '/');
            let root = segs.next()?;
            let root_val = self.values.get(root)?;
            if let Some(rest) = segs.next() {
                let sub_ptr = format!("/{rest}");
                root_val.pointer(&sub_ptr)
            } else {
                Some(root_val)
            }
        } else {
            self.values.get(trimmed)
        }
    }

    /// Resolves a `PropValue` dynamically against live state (returning concrete JSON `Value`).
    pub fn resolve_prop(&self, prop: &PropValue) -> Value {
        match prop {
            PropValue::StatePointer(ptr) => self.get(ptr).cloned().unwrap_or_else(|| {
                // `$items.length` reaches here as `/items/length`: give the size of the list or text.
                ptr.strip_suffix("/length")
                    .and_then(|parent| self.get(parent))
                    .and_then(|v| match v {
                        Value::Array(a) => Some(Value::from(a.len())),
                        Value::String(s) => Some(Value::from(s.chars().count())),
                        Value::Object(o) => Some(Value::from(o.len())),
                        _ => None,
                    })
                    .unwrap_or(Value::Null)
            }),
            PropValue::List(items) => {
                Value::Array(items.iter().map(|i| self.resolve_prop(i)).collect())
            }
            PropValue::Map(map) => Value::Object(
                map.iter()
                    .map(|(k, v)| (k.clone(), self.resolve_prop(v)))
                    .collect(),
            ),
            other => other.to_json_value(),
        }
    }

    /// Formats a `PropValue` as human-readable UI text after resolving `$state` pointers.
    pub fn resolve_text(&self, prop: &PropValue) -> String {
        match self.resolve_prop(prop) {
            Value::Null => String::new(),
            Value::String(s) => s,
            Value::Bool(b) => b.to_string(),
            Value::Number(n) => {
                if let Some(f) = n.as_f64() {
                    if (f - f.round()).abs() < 1e-9 {
                        format!("{}", f as i64)
                    } else {
                        format!("{f:.2}")
                    }
                } else {
                    n.to_string()
                }
            }
            other => serde_json::to_string(&other).unwrap_or_default(),
        }
    }

    /// Mutates a state key or deep JSON pointer, records an Undo checkpoint,
    /// marks subscribed UI nodes dirty, and computes the topological `@compute` re-evaluation order.
    pub fn set(
        &mut self,
        pointer: &str,
        new_value: Value,
        arena: &mut UiTreeArena,
        record_undo: bool,
    ) -> StateMutationPlan {
        let trimmed = pointer.trim_start_matches('$');
        let root_key = normalize_pointer_root(trimmed);

        // Skip no-op writes so 120 FPS pointer hover/drag doesn't churn clean subtrees
        if self.get(trimmed) == Some(&new_value) {
            return StateMutationPlan {
                revision: self.revision,
                ..Default::default()
            };
        }

        if record_undo {
            if self.undo_ring.len() >= self.max_history {
                self.undo_ring.pop_front();
            }
            self.undo_ring.push_back(self.values.clone());
            self.redo_ring.clear();
        }

        if trimmed.starts_with('/') && trimmed.trim_start_matches('/').contains('/') {
            let mut segs = trimmed.trim_start_matches('/').splitn(2, '/');
            if let (Some(root), Some(rest)) = (segs.next(), segs.next()) {
                let entry = self
                    .values
                    .entry(root.to_string())
                    .or_insert_with(|| Value::Object(Map::new()));
                let sub_ptr = format!("/{rest}");
                if let Some(slot) = entry.pointer_mut(&sub_ptr) {
                    *slot = new_value;
                }
            }
        } else {
            self.values.insert(root_key.clone(), new_value);
        }

        self.revision += 1;
        self.plan_dirty_for_roots(std::slice::from_ref(&root_key), arena)
    }

    /// Batch-merges multiple key mutations (e.g., returned by a Tier-1 `@action` micro-script or MCP tool)
    /// and returns a unified dirty propagation plan.
    pub fn apply_patch_map(
        &mut self,
        patch: Map<String, Value>,
        arena: &mut UiTreeArena,
        record_undo: bool,
    ) -> StateMutationPlan {
        let mut changed_roots = Vec::new();
        let mut snapshotted = false;

        for (k, v) in patch {
            if self.values.get(&k) != Some(&v) {
                if record_undo && !snapshotted {
                    if self.undo_ring.len() >= self.max_history {
                        self.undo_ring.pop_front();
                    }
                    self.undo_ring.push_back(self.values.clone());
                    self.redo_ring.clear();
                    snapshotted = true;
                }
                self.values.insert(k.clone(), v);
                changed_roots.push(k);
            }
        }

        if changed_roots.is_empty() {
            return StateMutationPlan {
                revision: self.revision,
                ..Default::default()
            };
        }

        self.revision += 1;
        self.plan_dirty_for_roots(&changed_roots, arena)
    }

    /// Stores a newly computed `@compute` output without creating an Undo frame, marking subscribed UI nodes dirty.
    pub fn commit_computed_value(
        &mut self,
        target: &str,
        value: Value,
        arena: &mut UiTreeArena,
    ) -> SmallVec<[NodeId; 8]> {
        let changed = self.values.get(target) != Some(&value);
        self.values.insert(target.to_string(), value);
        let mut dirty_nodes = SmallVec::new();
        if changed {
            self.revision += 1;
            if let Some(subs) = self.node_subscribers.get(target) {
                for &nid in subs {
                    arena.mark_dirty_bubble(
                        nid,
                        DirtyFlags(DirtyFlags::LAYOUT.0 | DirtyFlags::PAINT.0 | DirtyFlags::STATE_BINDING.0),
                    );
                    dirty_nodes.push(nid);
                }
            }
        }
        dirty_nodes
    }

    /// Returns ALL `@compute` IDs in topological evaluation order for initial workspace boot.
    pub fn all_computes_topological(&self, arena: &UiTreeArena) -> Vec<ComputeId> {
        let all_ids: BTreeSet<ComputeId> = arena.computes.keys().collect();
        topological_order_subset(&all_ids, arena)
    }

    /// Instant `<50µs` local Undo across state mutations.
    pub fn undo(&mut self, arena: &mut UiTreeArena) -> Option<StateMutationPlan> {
        let prev = self.undo_ring.pop_back()?;
        let current = std::mem::replace(&mut self.values, prev);
        self.redo_ring.push_back(current);
        self.revision += 1;
        let all_keys: Vec<String> = self.values.keys().cloned().collect();
        Some(self.plan_dirty_for_roots(&all_keys, arena))
    }

    /// Instant `<50µs` local Redo across state mutations.
    pub fn redo(&mut self, arena: &mut UiTreeArena) -> Option<StateMutationPlan> {
        let next = self.redo_ring.pop_back()?;
        let current = std::mem::replace(&mut self.values, next);
        self.undo_ring.push_back(current);
        self.revision += 1;
        let all_keys: Vec<String> = self.values.keys().cloned().collect();
        Some(self.plan_dirty_for_roots(&all_keys, arena))
    }

    fn plan_dirty_for_roots(
        &self,
        changed_roots: &[String],
        arena: &mut UiTreeArena,
    ) -> StateMutationPlan {
        // BFS transitive closure over `@compute` dependencies
        let mut queue: VecDeque<String> = changed_roots.iter().cloned().collect();
        let mut seen_keys: BTreeSet<String> = changed_roots.iter().cloned().collect();
        let mut affected_computes: BTreeSet<ComputeId> = BTreeSet::new();

        while let Some(key) = queue.pop_front() {
            if let Some(cids) = self.compute_dependents.get(&key) {
                for &cid in cids {
                    if affected_computes.insert(cid) {
                        if let Some(comp) = arena.computes.get(cid) {
                            if seen_keys.insert(comp.target.clone()) {
                                queue.push_back(comp.target.clone());
                            }
                        }
                    }
                }
            }
        }

        let ordered_computes = topological_order_subset(&affected_computes, arena);
        let mut dirty_ui_nodes: SmallVec<[NodeId; 16]> = SmallVec::new();

        for key in &seen_keys {
            if let Some(nodes) = self.node_subscribers.get(key) {
                for &nid in nodes {
                    if !dirty_ui_nodes.contains(&nid) {
                        arena.mark_dirty_bubble(
                            nid,
                            DirtyFlags(
                                DirtyFlags::LAYOUT.0
                                    | DirtyFlags::PAINT.0
                                    | DirtyFlags::STATE_BINDING.0,
                            ),
                        );
                        dirty_ui_nodes.push(nid);
                    }
                }
            }
        }

        StateMutationPlan {
            revision: self.revision,
            changed_roots: changed_roots.to_vec(),
            dirty_computes: ordered_computes,
            dirty_ui_nodes,
        }
    }
}

/// Orders a subset of `@compute` nodes topologically so chained derived values evaluate in 1 pass.
fn topological_order_subset(subset: &BTreeSet<ComputeId>, arena: &UiTreeArena) -> Vec<ComputeId> {
    // Map target name -> ComputeId within the subset
    let mut producer_of: BTreeMap<&str, ComputeId> = BTreeMap::new();
    for &cid in subset {
        if let Some(c) = arena.computes.get(cid) {
            producer_of.insert(c.target.as_str(), cid);
        }
    }

    let mut in_degree: BTreeMap<ComputeId, usize> = BTreeMap::new();
    let mut edges: BTreeMap<ComputeId, Vec<ComputeId>> = BTreeMap::new();

    for &cid in subset {
        in_degree.insert(cid, 0);
    }

    for &cid in subset {
        if let Some(c) = arena.computes.get(cid) {
            for dep in &c.dependencies {
                if let Some(&upstream) = producer_of.get(dep.as_str()) {
                    if upstream != cid {
                        edges.entry(upstream).or_default().push(cid);
                        *in_degree.entry(cid).or_default() += 1;
                    }
                }
            }
        }
    }

    let mut ready: VecDeque<ComputeId> = in_degree
        .iter()
        .filter_map(|(&cid, &deg)| if deg == 0 { Some(cid) } else { None })
        .collect();
    let mut out = Vec::with_capacity(subset.len());

    while let Some(cid) = ready.pop_front() {
        out.push(cid);
        if let Some(children) = edges.get(&cid) {
            for &next in children {
                if let Some(deg) = in_degree.get_mut(&next) {
                    *deg -= 1;
                    if *deg == 0 {
                        ready.push_back(next);
                    }
                }
            }
        }
    }

    // Cycle fallback: append any remaining nodes deterministically by source line
    if out.len() < subset.len() {
        for &cid in subset {
            if !out.contains(&cid) {
                out.push(cid);
            }
        }
    }

    out
}
