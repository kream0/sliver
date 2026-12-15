//! How controls answer the pointer: hovered, pressed, disabled, busy. The look is drawn over a
//! control already drawn, so every host-drawn and generated control gets the same feedback.

use crate::layout::LayoutBox;
use crate::scene::GpuInstance;
use sliver_host_core::{ReactiveStateStore, TrustedHostChromeState};
use sliver_ui_dsl::{PropValue, UiNode};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ControlLook {
    pub hovered: bool,
    pub pressed: bool,
    pub disabled: bool,
    pub busy: bool,
}

/// The look of a control in `rect`: hovered under the pointer, pressed while the button that went
/// down on it stays down over it.
pub fn look(chrome: &TrustedHostChromeState, rect: LayoutBox, disabled: bool) -> ControlLook {
    let over = |p: Option<(f32, f32)>| p.is_some_and(|(x, y)| rect.contains(x, y));
    let hovered = !disabled && over(chrome.pointer);
    ControlLook { hovered, pressed: hovered && over(chrome.pointer_down), disabled, busy: false }
}

const HOVER: [f32; 4] = [1.0, 1.0, 1.0, 0.10];
const PRESSED: [f32; 4] = [0.0, 0.0, 0.0, 0.24];
const FADED: [f32; 4] = [0.043, 0.055, 0.078, 0.58];

/// Draws the look over the control: lighter when hovered, darker when pressed, faded when
/// disabled, a moving bar at the bottom when busy.
pub fn emit_look(out: &mut Vec<GpuInstance>, rect: LayoutBox, radius: f32, look: ControlLook, time: f32) {
    let LayoutBox { x, y, width, height } = rect;
    if look.disabled || look.busy {
        out.push(GpuInstance::solid_rect(x, y, width, height, radius, FADED));
    } else if look.pressed {
        out.push(GpuInstance::solid_rect(x, y, width, height, radius, PRESSED));
    } else if look.hovered {
        out.push(GpuInstance::solid_rect(x, y, width, height, radius, HOVER));
    }
    if look.busy {
        let seg = (width * 0.35).max(12.0);
        let travel = width + seg;
        let x0 = x + (time * 0.9).fract() * travel - seg;
        let (a, b) = (x0.max(x + 2.0), (x0 + seg).min(x + width - 2.0));
        if b > a {
            let c = [0.40, 0.85, 1.0, 0.95];
            out.push(GpuInstance::solid_rect(a, y + height - 3.0, b - a, 2.0, 1.0, c));
        }
    }
}

/// `disabled: true` or `disabled: $key` on a generated control.
pub fn widget_disabled(node: &UiNode, state: &ReactiveStateStore) -> bool {
    match node.named_props.get("disabled") {
        None => false,
        Some(PropValue::Bool(b)) => *b,
        Some(p) => truthy(&state.resolve_text(p)),
    }
}

fn truthy(text: &str) -> bool {
    !matches!(text.trim(), "" | "false" | "0" | "null" | "undefined" | "NaN")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_control_is_hovered_under_the_pointer_and_pressed_while_held() {
        let mut chrome = TrustedHostChromeState::default();
        let b = LayoutBox { x: 10.0, y: 10.0, width: 80.0, height: 30.0 };
        assert_eq!(look(&chrome, b, false), ControlLook::default());
        chrome.pointer = Some((20.0, 20.0));
        assert!(look(&chrome, b, false).hovered && !look(&chrome, b, false).pressed);
        chrome.pointer_down = Some((15.0, 15.0));
        assert!(look(&chrome, b, false).pressed);
        // the button went down elsewhere: no press here
        chrome.pointer_down = Some((200.0, 15.0));
        assert!(!look(&chrome, b, false).pressed);
        // disabled: no hover, no press
        chrome.pointer_down = Some((15.0, 15.0));
        let l = look(&chrome, b, true);
        assert!(l.disabled && !l.hovered && !l.pressed);
    }
}
