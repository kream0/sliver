use serde::{Deserialize, Serialize};
use serde_json::Value;
use sliver_ui_dsl::NodeId;
use std::collections::VecDeque;

/// Input and UI intent events routed strictly through the local Rust host first (Stage 1 of Pipeline).
/// Pure UI interactions execute locally in <1ms with zero network traffic.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum UiEvent {
    /// Live text edit in an `Input` or `CommandBar` bound to `$pointer`.
    InputChanged {
        pointer: String,
        value: String,
    },
    /// Continuous 120 FPS drag on a `Slider` bound to `$pointer`.
    SliderChanged {
        pointer: String,
        value: f64,
    },
    /// Boolean flip on a `Toggle` or `Checkbox` bound to `$pointer`.
    ToggleFlipped {
        pointer: String,
    },
    /// Option chosen in a `Select` control bound to `$pointer`.
    SelectChanged {
        pointer: String,
        selected: String,
    },
    /// Local tab switch on a `Tabs` container.
    TabSelected {
        node_id: Option<NodeId>,
        tab_index: usize,
        pointer: Option<String>,
    },
    /// Column sort click on a `VirtualTable` (executes locally in 0 API calls).
    TableSortToggled {
        rows_pointer: String,
        column: String,
        ascending: bool,
    },
    /// Smooth scroll delta on a `Scroll` or `VirtualTable` viewport.
    ScrollViewport {
        node_id: NodeId,
        offset_rows: usize,
    },
    /// Button or list item invoking a declarative `@action`.
    ActionInvoked {
        action_name: String,
        args: Value,
    },
    /// User submitted a natural-language evolution prompt in the Non-Spoofable Host Command Bar.
    AiIntentSubmitted {
        prompt: String,
        force_deep_tier: bool,
    },
    /// User clicked Approve or Deny in the Non-Spoofable Host Capability Gate Modal.
    CapabilityGateDecision {
        request_id: u64,
        approved: bool,
    },
    /// Instant local state time-travel (`Ctrl+Z` / `Ctrl+Shift+Z`).
    Undo,
    Redo,
}

/// Low-overhead local event queue draining per 8.3ms frame tick.
#[derive(Debug, Default)]
pub struct EventBus {
    queue: VecDeque<UiEvent>,
    dispatched_count: u64,
}

impl EventBus {
    pub fn new() -> Self {
        Self {
            queue: VecDeque::with_capacity(64),
            dispatched_count: 0,
        }
    }

    #[inline]
    pub fn push(&mut self, event: UiEvent) {
        self.queue.push_back(event);
        self.dispatched_count += 1;
    }

    #[inline]
    pub fn pop(&mut self) -> Option<UiEvent> {
        self.queue.pop_front()
    }

    #[inline]
    pub fn drain_all(&mut self) -> Vec<UiEvent> {
        self.queue.drain(..).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    pub fn total_dispatched(&self) -> u64 {
        self.dispatched_count
    }
}
