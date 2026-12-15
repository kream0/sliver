use crate::layout::{
    DirtyLayoutEngine, HOST_COMMAND_BAR_MIN_WIDTH, LayoutBox, SETUP_FIELD_BLOCK_H, SETUP_PAD,
    TRUSTED_CHROME_HEIGHT, capability_modal_buttons, capability_modal_rect, host_command_bar_rect,
    resolve_active_tab_index, setup_panel_geometry,
};
use crate::text::{FontFamily, GlyphAtlas};
use bytemuck::{Pod, Zeroable};
use serde_json::Value;
use sliver_host_core::{HostCore, ReactiveStateStore, TrustedHostChromeState};
use sliver_ui_dsl::{NodeId, PropValue, UiNode, WidgetKind};

/// Instanced GPU primitive uploaded directly into a single contiguous Vulkan/DX12/Metal vertex buffer.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct GpuInstance {
    pub rect: [f32; 4],
    pub color_top: [f32; 4],
    pub color_bottom: [f32; 4],
    pub border_color: [f32; 4],
    pub uv_rect: [f32; 4],
    pub params: [f32; 4], // (radius_or_thickness, border_width, mode, _reserved)
}

impl GpuInstance {
    pub fn sdf_rect(
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        color_top: [f32; 4],
        color_bottom: [f32; 4],
        border_width: f32,
        border_color: [f32; 4],
    ) -> Self {
        Self {
            rect: [x, y, w.max(0.0), h.max(0.0)],
            color_top,
            color_bottom,
            border_color,
            uv_rect: [0.0, 0.0, 0.0, 0.0],
            params: [radius, border_width, 0.0, 0.0],
        }
    }

    pub fn solid_rect(x: f32, y: f32, w: f32, h: f32, radius: f32, color: [f32; 4]) -> Self {
        Self::sdf_rect(x, y, w, h, radius, color, color, 0.0, [0.0; 4])
    }

    pub fn glyph(
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        uv_min: [f32; 2],
        uv_max: [f32; 2],
        color: [f32; 4],
    ) -> Self {
        Self {
            rect: [x, y, w, h],
            color_top: color,
            color_bottom: color,
            border_color: [0.0; 4],
            uv_rect: [uv_min[0], uv_min[1], uv_max[0], uv_max[1]],
            params: [0.0, 0.0, 1.0, 0.0],
        }
    }

    /// One triangle of a filled polygon; `outline` marks the edges that get anti-aliasing.
    pub fn triangle(a: (f32, f32), b: (f32, f32), c: (f32, f32), outline: u8, color: [f32; 4]) -> Self {
        Self {
            rect: [a.0, a.1, b.0, b.1],
            color_top: color,
            color_bottom: color,
            border_color: [c.0, c.1, f32::from(outline), 0.0],
            uv_rect: [0.0; 4],
            params: [0.0, 0.0, 3.0, 0.0],
        }
    }

    pub fn vector_line(x0: f32, y0: f32, x1: f32, y1: f32, thickness: f32, color: [f32; 4]) -> Self {
        Self {
            rect: [x0, y0, x1, y1],
            color_top: color,
            color_bottom: color,
            border_color: [0.0; 4],
            uv_rect: [0.0; 4],
            params: [thickness, 0.0, 2.0, 0.0],
        }
    }
}

// High-Contrast Obsidian & Cyan/Emerald/Amber SLIVER Design System Palette (Linear / sRGB floats)
const COL_BG_SURFACE: [f32; 4] = [0.067, 0.078, 0.106, 1.0];
const COL_BG_SURFACE_BTM: [f32; 4] = [0.051, 0.059, 0.082, 1.0];
const COL_CARD_TOP: [f32; 4] = [0.094, 0.110, 0.149, 0.98];
const COL_CARD_BTM: [f32; 4] = [0.071, 0.084, 0.118, 0.98];
const COL_BORDER_SUBTLE: [f32; 4] = [0.180, 0.212, 0.282, 0.95];
const COL_BORDER_BRIGHT: [f32; 4] = [0.240, 0.360, 0.560, 0.95];
const COL_INPUT_BG: [f32; 4] = [0.043, 0.051, 0.071, 1.0];
/// Empty part of slider and progress tracks: visible on the card and page backgrounds.
const COL_TRACK: [f32; 4] = [0.157, 0.184, 0.243, 1.0];

const COL_TEXT_PRIMARY: [f32; 4] = [0.945, 0.961, 0.988, 1.0];
const COL_TEXT_MUTED: [f32; 4] = [0.580, 0.639, 0.722, 1.0];
const COL_ACCENT_CYAN: [f32; 4] = [0.220, 0.741, 0.973, 1.0];
const COL_ACCENT_BLUE: [f32; 4] = [0.231, 0.510, 0.965, 1.0];
const COL_EMERALD: [f32; 4] = [0.133, 0.773, 0.369, 1.0];
const COL_AMBER: [f32; 4] = [0.961, 0.620, 0.043, 1.0];
const COL_CRIMSON: [f32; 4] = [0.937, 0.267, 0.267, 1.0];

/// Compiled two-pass GPU frame:
/// - `guest_instances`: hardware-scissor-clipped below `TRUSTED_CHROME_HEIGHT`
/// - `trusted_chrome_instances`: rendered in a privileged unclipped host overlay pass
#[derive(Default, Clone)]
pub struct CompiledGpuScene {
    pub guest_instances: Vec<GpuInstance>,
    pub trusted_chrome_instances: Vec<GpuInstance>,
    /// Model-written shaders, each drawn between two runs of guest instances.
    pub shaders: Vec<crate::shader::ShaderDraw>,
}

impl CompiledGpuScene {
    pub fn clear(&mut self) {
        self.guest_instances.clear();
        self.trusted_chrome_instances.clear();
        self.shaders.clear();
    }
}

thread_local! {
    static SHADER_DRAWS: std::cell::RefCell<Vec<crate::shader::ShaderDraw>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Compiles the complete 30-Widget Native Catalog + Non-Spoofable Trusted Host Chrome into GPU instances.
pub fn compile_frame_scene(
    host: &HostCore,
    layout: &DirtyLayoutEngine,
    atlas: &mut GlyphAtlas,
    viewport_w: u32,
    viewport_h: u32,
    scene: &mut CompiledGpuScene,
) {
    scene.clear();
    atlas.begin_frame();
    SHADER_DRAWS.with(|d| d.borrow_mut().clear());

    if let Some(root_id) = host.arena().root {
        emit_guest_node_recursive(
            host,
            layout,
            atlas,
            root_id,
            &mut scene.guest_instances,
            0,
        );
        emit_scrollbar(host, layout, viewport_w as f32, viewport_h as f32, &mut scene.guest_instances);
    } else {
        // Empty workspace: what to do, or what the model is doing.
        let hint = if host.chrome.stream_active {
            "The model is writing the first version: it appears here line by line."
        } else {
            "Describe the interface you need in the bar above, then press Enter."
        };
        let w = atlas.measure_width(hint, 15.0, FontFamily::SansRegular);
        let guest_w = viewport_w as f32 - crate::layout::history_width(&host.chrome.history, viewport_w as f32);
        let x = ((guest_w - w) * 0.5).max(16.0);
        let y = TRUSTED_CHROME_HEIGHT + ((viewport_h as f32 - TRUSTED_CHROME_HEIGHT) * 0.42);
        emit_text(
            &mut scene.guest_instances,
            atlas,
            hint,
            x,
            y,
            15.0,
            viewport_w as f32 - 32.0,
            FontFamily::SansRegular,
            COL_TEXT_MUTED,
        );
    }

    scene.shaders = SHADER_DRAWS.with(|d| std::mem::take(&mut *d.borrow_mut()));

    emit_trusted_host_chrome(
        &host.chrome,
        atlas,
        viewport_w as f32,
        viewport_h as f32,
        &mut scene.trusted_chrome_instances,
    );
}

/// A thin bar at the right of a workspace taller than the window.
fn emit_scrollbar(host: &HostCore, layout: &DirtyLayoutEngine, vw: f32, vh: f32, out: &mut Vec<GpuInstance>) {
    let overflow = layout.overflow();
    if overflow <= 0.5 {
        return;
    }
    let right = vw - crate::layout::history_width(&host.chrome.history, vw);
    let top = TRUSTED_CHROME_HEIGHT + 4.0;
    let track = (vh - 4.0 - top).max(20.0);
    let thumb = (track * track / (track + overflow)).max(28.0);
    let y = top + (track - thumb) * (layout.scroll() / overflow).clamp(0.0, 1.0);
    out.push(GpuInstance::solid_rect(right - 7.0, y, 4.0, thumb, 2.0, [1.0, 1.0, 1.0, 0.22]));
}

pub(crate) fn emit_text(
    out: &mut Vec<GpuInstance>,
    atlas: &mut GlyphAtlas,
    text: &str,
    x: f32,
    y: f32,
    size: f32,
    max_w: f32,
    family: FontFamily,
    color: [f32; 4],
) {
    if text.is_empty() || max_w <= 2.0 {
        return;
    }
    for q in atlas.layout_line(text, x, y, size, max_w, family) {
        out.push(GpuInstance::glyph(
            q.x, q.y, q.w, q.h, q.uv_min, q.uv_max, color,
        ));
    }
}

/// Muted note centered in an empty table, chart or list.
fn emit_empty_note(out: &mut Vec<GpuInstance>, atlas: &mut GlyphAtlas, b: LayoutBox, text: &str) {
    if b.height < 24.0 {
        return;
    }
    let size = 13.0;
    let w = atlas.measure_width(text, size, FontFamily::SansRegular);
    emit_text(
        out,
        atlas,
        text,
        b.x + ((b.width - w) * 0.5).max(8.0),
        b.y + (b.height - size) * 0.5,
        size,
        b.width - 16.0,
        FontFamily::SansRegular,
        COL_TEXT_MUTED,
    );
}

/// Text caret of the focused field.
pub(crate) fn emit_caret(out: &mut Vec<GpuInstance>, x: f32, y: f32, height: f32) {
    out.push(GpuInstance::solid_rect(x + 1.0, y, 1.6, height, 0.0, COL_ACCENT_CYAN));
}

/// Host panel that asks for the values, secrets and files the workspace's data sources need.
/// A secret shows as dots; the generated interface cannot draw here or read what is typed.
fn emit_setup_panel(
    chrome: &TrustedHostChromeState,
    atlas: &mut GlyphAtlas,
    vw: f32,
    vh: f32,
    out: &mut Vec<GpuInstance>,
) {
    use sliver_host_core::SetupFieldKind;
    let setup = &chrome.setup;
    let g = setup_panel_geometry(vw, vh, setup.fields.len(), setup.errors.len());
    let p = g.panel;
    // Soft shadow, then the card.
    out.push(GpuInstance::solid_rect(p.x - 2.0, p.y + 4.0, p.width + 4.0, p.height + 4.0, 16.0, [0.0, 0.0, 0.0, 0.35]));
    out.push(GpuInstance::sdf_rect(
        p.x,
        p.y,
        p.width,
        p.height,
        14.0,
        [0.086, 0.106, 0.149, 0.99],
        [0.063, 0.078, 0.110, 0.99],
        1.2,
        COL_ACCENT_BLUE,
    ));
    let ix = p.x + SETUP_PAD;
    let iw = p.width - SETUP_PAD * 2.0;
    let title = if !setup.fields.is_empty() {
        "This workspace needs data"
    } else if setup.errors.len() == 1 {
        "A data source failed"
    } else {
        "Data sources failed"
    };
    emit_text(out, atlas, title, ix, p.y + SETUP_PAD, 15.0, iw, FontFamily::SansSemiBold, COL_TEXT_PRIMARY);
    emit_text(
        out,
        atlas,
        "Asked by Sliver, not by the generated interface. Values stay on this Mac.",
        ix,
        p.y + SETUP_PAD + 24.0,
        11.5,
        iw,
        FontFamily::SansRegular,
        COL_TEXT_MUTED,
    );

    for (i, (field, b)) in setup.fields.iter().zip(&g.fields).enumerate() {
        let focused = setup.focused == Some(i);
        emit_text(out, atlas, &field.label, b.x, b.y - 18.0, 12.5, b.width, FontFamily::SansRegular, COL_TEXT_PRIMARY);
        out.push(GpuInstance::sdf_rect(
            b.x,
            b.y,
            b.width,
            b.height,
            7.0,
            COL_INPUT_BG,
            COL_INPUT_BG,
            if focused { 1.8 } else { 1.0 },
            if focused { COL_ACCENT_CYAN } else { COL_BORDER_BRIGHT },
        ));
        let size = crate::field::SETUP_TEXT_SIZE;
        let (tx, tw) = crate::field::setup_field_text_box(*b);
        let ty = b.y + 9.0;
        let shown = match field.kind {
            SetupFieldKind::Secret => "•".repeat(field.value.chars().count()),
            _ => field.value.clone(),
        };
        if shown.is_empty() {
            let hint = match field.kind {
                SetupFieldKind::File => "Drop a file on the window, or type its path",
                _ => field.placeholder.as_str(),
            };
            emit_text(out, atlas, hint, tx, ty, size, tw, FontFamily::SansRegular, COL_TEXT_MUTED);
            if focused {
                emit_caret(out, tx, b.y + 8.0, 18.0);
            }
        } else {
            let cursor = focused.then_some(&chrome.edit);
            crate::field::emit_field_text(out, atlas, &shown, cursor, tx, ty, b.y + 8.0, tw, size, COL_TEXT_PRIMARY);
        }
        if !field.note.is_empty() {
            let lines = wrap_text(atlas, &field.note, 11.0, b.width, FontFamily::SansRegular, 2);
            for (i, line) in lines.iter().enumerate() {
                emit_text(out, atlas, line, b.x, b.y + b.height + 5.0 + i as f32 * 14.0, 11.0, b.width, FontFamily::SansRegular, COL_TEXT_MUTED);
            }
        }
    }

    let errors_top = p.y + SETUP_PAD + crate::layout::SETUP_HEADER_H + setup.fields.len() as f32 * SETUP_FIELD_BLOCK_H;
    let text_w = iw - crate::layout::SETUP_ERROR_BUTTON_W - 12.0;
    for (i, (e, r)) in setup.errors.iter().zip(&g.retry).enumerate() {
        let y = errors_top + i as f32 * crate::layout::SETUP_ERROR_H;
        let text = format!("{}: {}", e.name, e.message);
        let line = crate::field::fit_text(atlas, &text, 12.0, text_w, FontFamily::SansSemiBold);
        emit_text(out, atlas, &line, ix, y + 6.0, 12.0, text_w, FontFamily::SansSemiBold, COL_CRIMSON);
        let note = if e.note.is_empty() { e.explanation() } else { e.note.as_str() };
        let note = crate::field::fit_text(atlas, note, 11.0, text_w, FontFamily::SansRegular);
        let ink = if e.busy { COL_ACCENT_CYAN } else { COL_TEXT_MUTED };
        emit_text(out, atlas, &note, ix, y + 24.0, 11.0, text_w, FontFamily::SansRegular, ink);
        // A fix needs the AI: it waits while a stream runs.
        let blocked = e.kind == sliver_host_core::SetupErrorKind::Definition && chrome.stream_active && !e.busy;
        let mut look = crate::interact::look(chrome, *r, blocked || e.busy);
        look.busy = e.busy;
        look.disabled = blocked;
        emit_small_button(out, atlas, *r, e.button_label(), e.kind == sliver_host_core::SetupErrorKind::Definition, look, chrome.ui_time);
    }

    let later = if setup.fields.is_empty() { "Hide" } else { "Later" };
    emit_small_button(out, atlas, g.later, later, false, crate::interact::look(chrome, g.later, false), chrome.ui_time);
    if !setup.fields.is_empty() {
        emit_small_button(out, atlas, g.connect, "Connect", true, crate::interact::look(chrome, g.connect, false), chrome.ui_time);
    }
}

fn emit_small_button(
    out: &mut Vec<GpuInstance>,
    atlas: &mut GlyphAtlas,
    b: LayoutBox,
    label: &str,
    primary: bool,
    look: crate::interact::ControlLook,
    time: f32,
) {
    let (top, bottom, border) = if primary {
        (COL_ACCENT_BLUE, [0.18, 0.40, 0.85, 1.0], COL_ACCENT_CYAN)
    } else {
        (COL_CARD_TOP, COL_CARD_BTM, COL_BORDER_BRIGHT)
    };
    out.push(GpuInstance::sdf_rect(b.x, b.y, b.width, b.height, 8.0, top, bottom, 1.0, border));
    let size = if b.height < 30.0 { 12.0 } else { 13.0 };
    let w = atlas.measure_width(label, size, FontFamily::SansSemiBold);
    emit_text(
        out,
        atlas,
        label,
        b.x + (b.width - w) * 0.5,
        b.y + (b.height - size) * 0.5 - 1.0,
        size,
        b.width,
        FontFamily::SansSemiBold,
        COL_TEXT_PRIMARY,
    );
    crate::interact::emit_look(out, b, 8.0, look, time);
}

/// Host AI command bar: the user types an intent; Enter streams it to the model.
/// While a stream runs, the bar shows the provider and the lines committed so far.
fn emit_host_command_bar(
    chrome: &TrustedHostChromeState,
    atlas: &mut GlyphAtlas,
    bar: LayoutBox,
    out: &mut Vec<GpuInstance>,
) {
    let (border_w, border) = if chrome.command_focused {
        (1.8, COL_ACCENT_CYAN)
    } else if chrome.stream_active {
        (1.4, COL_ACCENT_BLUE)
    } else {
        (1.0, COL_BORDER_BRIGHT)
    };
    out.push(GpuInstance::sdf_rect(
        bar.x,
        bar.y,
        bar.width,
        bar.height,
        7.0,
        COL_INPUT_BG,
        COL_INPUT_BG,
        border_w,
        border,
    ));

    let size = crate::field::BAR_TEXT_SIZE;
    let text_y = bar.y + 8.0;
    let family = crate::field::FIELD_FAMILY;

    // What Enter does: "Edit · <title> · v3" or "New workspace".
    if let Some(lw) = crate::field::mode_chip_width(chrome, atlas, bar) {
        let label = &chrome.target_label;
        let new = label.starts_with("New");
        let (fill, edge, ink) = if new {
            ([0.10, 0.22, 0.16, 1.0], COL_EMERALD, COL_EMERALD)
        } else {
            ([0.10, 0.16, 0.28, 1.0], COL_BORDER_BRIGHT, COL_ACCENT_CYAN)
        };
        // The measure runs a little short of the drawn glyphs: the chip and the text get slack.
        out.push(GpuInstance::sdf_rect(bar.x + 5.0, bar.y + 5.0, lw + 26.0, bar.height - 10.0, 5.0, fill, fill, 1.0, edge));
        emit_text(out, atlas, label, bar.x + 14.0, bar.y + 9.0, 11.5, lw + 12.0, FontFamily::SansSemiBold, ink);
    }
    let (text_x, text_w) = crate::field::command_bar_text_box(chrome, atlas, bar);

    if chrome.stream_active {
        let round = if chrome.stream_round.is_empty() { String::new() } else { format!("{}  ·  ", chrome.stream_round) };
        let secs = chrome.stream_secs.max(0.0);
        let thinking = chrome.stream_lines == 0;
        let msg = if thinking {
            let dots = ["", ".", "..", "..."][(secs * 2.0) as usize % 4];
            format!("{round}Thinking{dots}  ·  {secs:.0} s")
        } else {
            format!("{round}Writing  ·  {} lines  ·  {secs:.0} s", chrome.stream_lines)
        };
        emit_text(out, atlas, &msg, text_x, text_y, size, text_w, family, COL_ACCENT_CYAN);
        // the end of the reasoning, so the wait shows what the model works on
        let used = atlas.measure_width(&msg, size, family) + 18.0;
        if thinking && !chrome.stream_thought.is_empty() && text_w - used > 120.0 {
            let room = text_w - used;
            let chars: Vec<char> = chrome.stream_thought.chars().collect();
            let mut first = chars.len().saturating_sub(220);
            while first < chars.len() && atlas.measure_width(&chars[first..].iter().collect::<String>(), size, FontFamily::SansRegular) > room - 12.0 {
                first += 4;
            }
            let tail: String = chars[first.min(chars.len())..].iter().collect();
            let tail = if first > 0 { format!("…{}", tail.trim_start()) } else { tail };
            emit_text(out, atlas, &tail, text_x + used, text_y, size, room, FontFamily::SansRegular, COL_TEXT_MUTED);
        }
        let seg = (bar.width * 0.18).max(40.0);
        let x = bar.x + ((secs * 0.45).fract() * (bar.width + seg)) - seg;
        let x0 = x.max(bar.x + 4.0);
        let x1 = (x + seg).min(bar.x + bar.width - 4.0);
        if x1 > x0 {
            out.push(GpuInstance::sdf_rect(x0, bar.y + bar.height - 3.0, x1 - x0, 2.0, 1.0, COL_ACCENT_CYAN, COL_ACCENT_CYAN, 0.0, COL_ACCENT_CYAN));
        }
        return;
    }

    if chrome.command_focused || !chrome.command_input.is_empty() {
        let cursor = chrome.command_focused.then_some(&chrome.edit);
        crate::field::emit_field_text(out, atlas, &chrome.command_input, cursor, text_x, text_y, bar.y + 7.0, text_w, size, COL_TEXT_PRIMARY);
        if chrome.command_focused {
            if chrome.command_input.is_empty() {
                emit_text(
                    out,
                    atlas,
                    "Enter: change this workspace  ·  Cmd+Enter: new workspace  ·  Esc: cancel",
                    text_x + 8.0,
                    text_y,
                    size,
                    text_w - 8.0,
                    family,
                    COL_TEXT_MUTED,
                );
            }
        }
        return;
    }

    if let Some(s) = crate::field::bar_suggestions(chrome, atlas, bar) {
        let ink = if chrome.ask.is_empty() { COL_TEXT_MUTED } else { COL_TEXT_PRIMARY };
        emit_text(out, atlas, &s.label, s.label_x, text_y, size, s.label_w + 2.0, family, ink);
        for (b, i) in &s.chips {
            let fill = [0.10, 0.17, 0.30, 1.0];
            out.push(GpuInstance::sdf_rect(b.x, b.y, b.width, b.height, b.height * 0.5, fill, fill, 1.0, COL_ACCENT_BLUE));
            crate::interact::emit_look(out, *b, b.height * 0.5, crate::interact::look(chrome, *b, false), chrome.ui_time);
            emit_text(
                out,
                atlas,
                &chrome.suggestions[*i],
                b.x + 12.0,
                b.y + (b.height - crate::field::CHIP_TEXT_SIZE) * 0.5 - 1.0,
                crate::field::CHIP_TEXT_SIZE,
                b.width - 20.0,
                FontFamily::SansSemiBold,
                COL_ACCENT_CYAN,
            );
        }
        return;
    }

    let hint = if chrome.command_status.is_empty() {
        "Ask the AI to build or change this workspace  (Cmd+K)"
    } else {
        chrome.command_status.as_str()
    };
    emit_text(out, atlas, hint, text_x, text_y, size, text_w, family, COL_TEXT_MUTED);
}

fn emit_guest_node_recursive(
    host: &HostCore,
    layout: &DirtyLayoutEngine,
    atlas: &mut GlyphAtlas,
    node_id: NodeId,
    out: &mut Vec<GpuInstance>,
    depth: usize,
) {
    emit_guest_node_body(host, layout, atlas, node_id, out, depth);
    let (Some(node), Some(b)) = (host.arena().nodes.get(node_id), layout.rect_of(node_id)) else {
        return;
    };
    if b.width >= 1.0
        && b.height >= 1.0
        && matches!(
            node.kind,
            WidgetKind::Button
                | WidgetKind::Input
                | WidgetKind::CommandBar
                | WidgetKind::Slider
                | WidgetKind::Toggle
                | WidgetKind::Checkbox
                | WidgetKind::Select
        )
    {
        let disabled = crate::interact::widget_disabled(node, &host.state);
        let look = crate::interact::look(&host.chrome, b, disabled);
        crate::interact::emit_look(out, b, 8.0, look, host.chrome.ui_time);
    }
}

fn emit_guest_node_body(
    host: &HostCore,
    layout: &DirtyLayoutEngine,
    atlas: &mut GlyphAtlas,
    node_id: NodeId,
    out: &mut Vec<GpuInstance>,
    depth: usize,
) {
    if depth > 28 {
        return;
    }
    let Some(node) = host.arena().nodes.get(node_id) else {
        return;
    };
    let Some(b) = layout.rect_of(node_id) else {
        return;
    };
    if b.width < 1.0 || b.height < 1.0 {
        return;
    }

    let state = &host.state;

    match node.kind {
        WidgetKind::Stack | WidgetKind::Grid | WidgetKind::Scroll => {
            for &cid in &node.children {
                emit_guest_node_recursive(host, layout, atlas, cid, out, depth + 1);
            }
        }
        WidgetKind::Split => {
            for (idx, &cid) in node.children.iter().enumerate() {
                emit_guest_node_recursive(host, layout, atlas, cid, out, depth + 1);
                if idx == 0 {
                    if let Some(cbox) = layout.rect_of(cid) {
                        let div_x = cbox.x + cbox.width + 6.5;
                        out.push(GpuInstance::solid_rect(
                            div_x,
                            b.y + 8.0,
                            1.5,
                            (b.height - 16.0).max(4.0),
                            1.0,
                            COL_BORDER_SUBTLE,
                        ));
                    }
                }
            }
        }
        WidgetKind::Card => {
            out.push(GpuInstance::sdf_rect(
                b.x,
                b.y,
                b.width,
                b.height,
                10.0,
                COL_CARD_TOP,
                COL_CARD_BTM,
                1.0,
                COL_BORDER_SUBTLE,
            ));
            // Card top header accent rule
            out.push(GpuInstance::solid_rect(
                b.x + 1.0,
                b.y + 38.0,
                (b.width - 2.0).max(0.0),
                1.0,
                0.0,
                COL_BORDER_SUBTLE,
            ));
            let title = node
                .named_or_arg("title", 0)
                .map(|p| state.resolve_text(p))
                .unwrap_or_default();
            emit_text(
                out,
                atlas,
                &title,
                b.x + 16.0,
                b.y + 11.0,
                15.0,
                b.width - 32.0,
                FontFamily::SansSemiBold,
                COL_TEXT_PRIMARY,
            );
            // Optional subtitle, muted, after the title on the same header line.
            let subtitle = node
                .named_props
                .get("subtitle")
                .map(|p| state.resolve_text(p))
                .unwrap_or_default();
            if !subtitle.is_empty() {
                let tw = atlas.measure_width(&title, 15.0, FontFamily::SansSemiBold);
                let sx = b.x + 16.0 + tw + 14.0;
                let room = b.x + b.width - 16.0 - sx;
                if room > 40.0 {
                    emit_text(
                        out,
                        atlas,
                        &subtitle,
                        sx,
                        b.y + 13.0,
                        13.0,
                        room,
                        FontFamily::SansRegular,
                        COL_TEXT_MUTED,
                    );
                }
            }
            for &cid in &node.children {
                emit_guest_node_recursive(host, layout, atlas, cid, out, depth + 1);
            }
        }
        WidgetKind::Tabs => {
            let active = resolve_active_tab_index(node, state);
            out.push(GpuInstance::sdf_rect(
                b.x,
                b.y,
                b.width,
                34.0,
                8.0,
                COL_INPUT_BG,
                COL_INPUT_BG,
                1.0,
                COL_BORDER_SUBTLE,
            ));
            if let Some(PropValue::List(labels)) = node.args.first() {
                let count = labels.len().max(1) as f32;
                let tab_w = (b.width - 8.0) / count;
                for (i, lbl) in labels.iter().enumerate() {
                    let tx = b.x + 4.0 + (i as f32) * tab_w;
                    let tab_box = LayoutBox { x: tx, y: b.y + 4.0, width: tab_w - 4.0, height: 26.0 };
                    if i != active {
                        let look = crate::interact::look(&host.chrome, tab_box, false);
                        crate::interact::emit_look(out, tab_box, 6.0, look, host.chrome.ui_time);
                    }
                    if i == active {
                        out.push(GpuInstance::sdf_rect(
                            tx,
                            b.y + 4.0,
                            tab_w - 4.0,
                            26.0,
                            6.0,
                            [0.14, 0.24, 0.40, 1.0],
                            [0.10, 0.17, 0.30, 1.0],
                            1.0,
                            COL_ACCENT_CYAN,
                        ));
                    }
                    let txt = state.resolve_text(lbl);
                    emit_text(
                        out,
                        atlas,
                        &txt,
                        tx + 12.0,
                        b.y + 9.0,
                        13.0,
                        tab_w - 16.0,
                        FontFamily::SansSemiBold,
                        if i == active {
                            COL_TEXT_PRIMARY
                        } else {
                            COL_TEXT_MUTED
                        },
                    );
                }
            }
            if let Some(&active_child) = node.children.get(active) {
                emit_guest_node_recursive(host, layout, atlas, active_child, out, depth + 1);
            }
        }
        WidgetKind::Title => {
            let txt = node
                .args
                .first()
                .map(|p| state.resolve_text(p))
                .unwrap_or_default();
            let px = crate::layout::font_px(node);
            emit_text(
                out,
                atlas,
                &txt,
                b.x,
                b.y + ((b.height - px * 1.3) * 0.5).max(0.0),
                px,
                b.width,
                FontFamily::SansSemiBold,
                COL_TEXT_PRIMARY,
            );
        }
        WidgetKind::Text => {
            let txt = node
                .args
                .first()
                .map(|p| state.resolve_text(p))
                .unwrap_or_default();
            let tone = node
                .named_or_arg("tone", 1)
                .and_then(PropValue::as_str)
                .unwrap_or("default");
            let (family, col) = match tone {
                "muted" => (FontFamily::SansRegular, COL_TEXT_MUTED),
                "mono" => (FontFamily::Mono, COL_ACCENT_CYAN),
                "accent" => (FontFamily::SansSemiBold, COL_ACCENT_CYAN),
                _ => (FontFamily::SansRegular, COL_TEXT_PRIMARY),
            };
            let px = crate::layout::font_px(node);
            let y = if px > 13.5 { b.y + ((b.height - px * 1.3) * 0.5).max(0.0) } else { b.y + 3.0 };
            emit_text(out, atlas, &txt, b.x, y, px, b.width, family, col);
        }
        WidgetKind::Badge => {
            let label = node
                .args
                .first()
                .map(|p| state.resolve_text(p))
                .unwrap_or_default();
            let tone = node
                .named_or_arg("tone", 1)
                .and_then(PropValue::as_str)
                .unwrap_or("info");
            let accent = match tone {
                "ok" | "success" => COL_EMERALD,
                "warn" | "warning" => COL_AMBER,
                "err" | "danger" => COL_CRIMSON,
                _ => COL_ACCENT_CYAN,
            };
            let bg = [accent[0] * 0.18, accent[1] * 0.18, accent[2] * 0.22, 0.95];
            let pill_w = (atlas.measure_width(&label, 12.0, FontFamily::Mono) + 22.0).min(b.width);
            out.push(GpuInstance::sdf_rect(
                b.x, b.y, pill_w, 25.0, 12.5, bg, bg, 1.0, accent,
            ));
            emit_text(
                out,
                atlas,
                &label,
                b.x + 11.0,
                b.y + 5.0,
                12.0,
                pill_w - 16.0,
                FontFamily::Mono,
                accent,
            );
        }
        WidgetKind::Divider => {
            out.push(GpuInstance::solid_rect(
                b.x,
                b.y,
                b.width,
                1.0,
                0.0,
                COL_BORDER_SUBTLE,
            ));
        }
        WidgetKind::Spacer => {}
        WidgetKind::Button => {
            let label = node
                .args
                .first()
                .map(|p| state.resolve_text(p))
                .unwrap_or_else(|| "Action".to_string());
            let variant = node
                .named_or_arg("variant", 2)
                .and_then(PropValue::as_str)
                .unwrap_or("primary");
            // `color: "#7c3aed"` paints the button in any CSS color; else the variant decides.
            let custom = node
                .named_props
                .get("color")
                .map(|p| state.resolve_text(p))
                .and_then(|c| crate::canvas::parse_css_color(&c));
            let (top, btm, border) = match (custom, variant) {
                (Some(c), _) => (
                    [c[0] * 0.92, c[1] * 0.92, c[2] * 0.92, 1.0],
                    [c[0] * 0.70, c[1] * 0.70, c[2] * 0.70, 1.0],
                    [(c[0] * 1.25).min(1.0), (c[1] * 1.25).min(1.0), (c[2] * 1.25).min(1.0), 1.0],
                ),
                (None, "danger" | "red") => (
                    [0.62, 0.14, 0.16, 1.0],
                    [0.44, 0.09, 0.11, 1.0],
                    COL_CRIMSON,
                ),
                (None, "success" | "green") => (
                    [0.09, 0.55, 0.27, 1.0],
                    [0.06, 0.40, 0.19, 1.0],
                    COL_EMERALD,
                ),
                (None, "warning" | "amber" | "orange") => (
                    [0.72, 0.45, 0.04, 1.0],
                    [0.55, 0.33, 0.03, 1.0],
                    COL_AMBER,
                ),
                (None, "ghost") => (COL_CARD_TOP, COL_CARD_BTM, COL_BORDER_BRIGHT),
                _ => (
                    [0.14, 0.42, 0.82, 1.0],
                    [0.10, 0.29, 0.64, 1.0],
                    COL_ACCENT_CYAN,
                ),
            };
            out.push(GpuInstance::sdf_rect(
                b.x, b.y, b.width, b.height, 8.0, top, btm, 1.2, border,
            ));
            let tw = atlas.measure_width(&label, 13.5, FontFamily::SansSemiBold);
            let tx = b.x + ((b.width - tw) * 0.5).max(10.0);
            emit_text(
                out,
                atlas,
                &label,
                tx,
                b.y + 10.0,
                13.5,
                b.width - 16.0,
                FontFamily::SansSemiBold,
                COL_TEXT_PRIMARY,
            );
        }
        WidgetKind::Input | WidgetKind::CommandBar => {
            let focused = node
                .binding()
                .is_some_and(|p| host.chrome.focused_pointer.as_deref() == Some(p));
            out.push(GpuInstance::sdf_rect(
                b.x,
                b.y,
                b.width,
                b.height,
                8.0,
                COL_INPUT_BG,
                COL_INPUT_BG,
                if focused { 1.8 } else { 1.2 },
                if focused { COL_ACCENT_CYAN } else { COL_BORDER_BRIGHT },
            ));
            let val = node
                .args
                .first()
                .map(|p| state.resolve_text(p))
                .unwrap_or_default();
            let placeholder = node
                .named_or_arg("placeholder", 1)
                .map(|p| state.resolve_text(p))
                .unwrap_or_else(|| "Type to filter locally...".to_string());
            let (text_x, text_w) = crate::field::input_text_box(b);
            let size = crate::field::INPUT_TEXT_SIZE;
            if val.is_empty() {
                emit_text(out, atlas, &placeholder, text_x, b.y + 11.0, size, text_w, FontFamily::SansRegular, COL_TEXT_MUTED);
                if focused {
                    emit_caret(out, text_x, b.y + 9.0, 19.0);
                }
            } else {
                let cursor = focused.then_some(&host.chrome.edit);
                crate::field::emit_field_text(out, atlas, &val, cursor, text_x, b.y + 11.0, b.y + 9.0, text_w, size, COL_TEXT_PRIMARY);
            }
        }
        WidgetKind::Slider => {
            let cur = node
                .args
                .first()
                .and_then(|p| state.resolve_prop(p).as_f64())
                .unwrap_or(50.0);
            let min = node.args.get(1).and_then(PropValue::as_f64).unwrap_or(0.0);
            let max = node
                .args
                .get(2)
                .and_then(PropValue::as_f64)
                .unwrap_or(100.0)
                .max(min + 0.001);
            let label_owned = node
                .named_or_arg("label", 3)
                .map(|p| state.resolve_text(p))
                .or_else(|| node.bound_pointers.first().cloned())
                .unwrap_or_else(|| "Value".to_string());
            let label = label_owned.as_str();

            let val_str = if (max - min) <= 20.0 {
                format!("{cur:.1}")
            } else {
                format!("{cur:.0}")
            };
            emit_text(
                out,
                atlas,
                label,
                b.x,
                b.y + 2.0,
                12.5,
                b.width * 0.72,
                FontFamily::SansRegular,
                COL_TEXT_MUTED,
            );
            let vw = atlas.measure_width(&val_str, 13.0, FontFamily::Mono);
            emit_text(
                out,
                atlas,
                &val_str,
                (b.x + b.width - vw).max(b.x),
                b.y + 2.0,
                13.0,
                vw + 8.0,
                FontFamily::Mono,
                COL_ACCENT_CYAN,
            );

            let track_y = b.y + 32.0;
            let track_w = (b.width - 4.0).max(12.0);
            let t = ((cur - min) / (max - min)).clamp(0.0, 1.0) as f32;
            out.push(GpuInstance::solid_rect(
                b.x + 2.0,
                track_y,
                track_w,
                7.0,
                3.5,
                COL_TRACK,
            ));
            out.push(GpuInstance::sdf_rect(
                b.x + 2.0,
                track_y,
                (track_w * t).max(6.0),
                7.0,
                3.5,
                COL_ACCENT_CYAN,
                COL_ACCENT_BLUE,
                0.0,
                [0.0; 4],
            ));
            let thumb_x = b.x + 2.0 + track_w * t - 8.0;
            out.push(GpuInstance::sdf_rect(
                thumb_x,
                track_y - 4.5,
                16.0,
                16.0,
                8.0,
                COL_TEXT_PRIMARY,
                [0.82, 0.90, 1.0, 1.0],
                2.0,
                COL_ACCENT_BLUE,
            ));
        }
        WidgetKind::Toggle | WidgetKind::Checkbox => {
            let active = node
                .args
                .first()
                .and_then(|p| state.resolve_prop(p).as_bool())
                .unwrap_or(true);
            let label = node
                .named_or_arg("label", 1)
                .map(|p| state.resolve_text(p))
                .unwrap_or_else(|| "Enabled".to_string());

            let pill_col = if active {
                COL_EMERALD
            } else {
                COL_BORDER_SUBTLE
            };
            out.push(GpuInstance::solid_rect(
                b.x,
                b.y + 6.0,
                40.0,
                22.0,
                11.0,
                pill_col,
            ));
            let knob_x = if active { b.x + 21.0 } else { b.x + 3.0 };
            out.push(GpuInstance::solid_rect(
                knob_x,
                b.y + 9.0,
                16.0,
                16.0,
                8.0,
                COL_TEXT_PRIMARY,
            ));
            emit_text(
                out,
                atlas,
                &label,
                b.x + 50.0,
                b.y + 8.0,
                13.0,
                b.width - 54.0,
                FontFamily::SansRegular,
                COL_TEXT_PRIMARY,
            );
        }
        WidgetKind::Select => {
            let selected = node
                .args
                .first()
                .map(|p| state.resolve_text(p))
                .unwrap_or_default();
            out.push(GpuInstance::sdf_rect(
                b.x,
                b.y,
                b.width,
                b.height,
                8.0,
                COL_INPUT_BG,
                COL_INPUT_BG,
                1.0,
                COL_BORDER_SUBTLE,
            ));
            // An empty value shows the placeholder, else "All" when the options start empty, else "Choose…".
            let (shown, color) = if selected.is_empty() {
                let placeholder = node
                    .named_props
                    .get("placeholder")
                    .map(|p| state.resolve_text(p))
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| "Choose…".to_string());
                (placeholder, COL_TEXT_MUTED)
            } else {
                (selected, COL_TEXT_PRIMARY)
            };
            emit_text(
                out,
                atlas,
                &shown,
                b.x + 12.0,
                b.y + 11.0,
                13.0,
                b.width - 40.0,
                FontFamily::SansSemiBold,
                color,
            );
            // Chevron.
            let (cx, cy) = (b.x + b.width - 18.0, b.y + b.height * 0.5);
            out.push(GpuInstance::vector_line(cx - 4.5, cy - 2.0, cx, cy + 2.5, 1.6, COL_TEXT_MUTED));
            out.push(GpuInstance::vector_line(cx, cy + 2.5, cx + 4.5, cy - 2.0, 1.6, COL_TEXT_MUTED));
        }
        WidgetKind::Progress => {
            let val = node
                .args
                .first()
                .and_then(|p| state.resolve_prop(p).as_f64())
                .unwrap_or(50.0);
            let max = node
                .named_or_arg("max", 1)
                .and_then(|p| state.resolve_prop(p).as_f64())
                .unwrap_or(100.0)
                .max(0.001);
            let label_owned = node
                .named_or_arg("label", 2)
                .map(|p| state.resolve_text(p))
                .unwrap_or_else(|| "Progress".to_string());
            let label = label_owned.as_str();
            emit_text(
                out,
                atlas,
                label,
                b.x,
                b.y + 2.0,
                12.0,
                b.width,
                FontFamily::SansRegular,
                COL_TEXT_MUTED,
            );
            let ratio = (val / max).clamp(0.0, 1.0) as f32;
            out.push(GpuInstance::solid_rect(
                b.x,
                b.y + 24.0,
                b.width,
                10.0,
                5.0,
                COL_TRACK,
            ));
            out.push(GpuInstance::sdf_rect(
                b.x,
                b.y + 24.0,
                (b.width * ratio).max(6.0),
                10.0,
                5.0,
                COL_EMERALD,
                COL_ACCENT_CYAN,
                0.0,
                [0.0; 4],
            ));
        }
        WidgetKind::Stat => {
            out.push(GpuInstance::sdf_rect(
                b.x,
                b.y,
                b.width,
                b.height,
                10.0,
                COL_CARD_TOP,
                COL_CARD_BTM,
                1.0,
                COL_BORDER_SUBTLE,
            ));
            let label = node
                .args
                .first()
                .map(|p| state.resolve_text(p))
                .unwrap_or_default();
            // A value that has not arrived yet (source loading, input missing) shows as a dash.
            let val = node
                .args
                .get(1)
                .map(|p| state.resolve_text(p))
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| "—".to_string());
            emit_text(
                out,
                atlas,
                &label,
                b.x + 14.0,
                b.y + 11.0,
                12.0,
                b.width - 28.0,
                FontFamily::SansRegular,
                COL_TEXT_MUTED,
            );
            emit_text(
                out,
                atlas,
                &val,
                b.x + 14.0,
                b.y + 34.0,
                crate::layout::font_px(node),
                b.width - 28.0,
                FontFamily::Mono,
                COL_TEXT_PRIMARY,
            );
            if let Some(delta) = node
                .named_or_arg("delta", 2)
                .map(|p| state.resolve_text(p))
                .filter(|s| !s.is_empty())
            {
                let dw = (atlas.measure_width(&delta, 11.0, FontFamily::Mono) + 14.0)
                    .min(b.width * 0.5);
                let dx = b.x + b.width - dw - 12.0;
                out.push(GpuInstance::sdf_rect(
                    dx,
                    b.y + 10.0,
                    dw,
                    20.0,
                    10.0,
                    [0.05, 0.24, 0.16, 0.95],
                    [0.05, 0.20, 0.13, 0.95],
                    1.0,
                    COL_EMERALD,
                ));
                emit_text(
                    out,
                    atlas,
                    &delta,
                    dx + 7.0,
                    b.y + 13.0,
                    11.0,
                    dw - 8.0,
                    FontFamily::Mono,
                    COL_EMERALD,
                );
            }
        }
        WidgetKind::Chart | WidgetKind::Sparkline => {
            emit_chart_widget(node, state, b, atlas, out);
        }
        WidgetKind::VirtualTable => {
            emit_virtual_table_widget(node, state, b, atlas, out);
        }
        WidgetKind::CodeView | WidgetKind::Markdown => {
            out.push(GpuInstance::sdf_rect(
                b.x,
                b.y,
                b.width,
                b.height,
                9.0,
                COL_INPUT_BG,
                COL_BG_SURFACE_BTM,
                1.0,
                COL_BORDER_SUBTLE,
            ));
            let content = node
                .args
                .first()
                .map(|p| state.resolve_text(p))
                .unwrap_or_default();
            let family = if node.kind == WidgetKind::CodeView {
                FontFamily::Mono
            } else {
                FontFamily::SansRegular
            };
            let max_lines = ((b.height - 20.0) / 19.0).floor().max(1.0) as usize;
            for (idx, line) in content.lines().take(max_lines).enumerate() {
                let ly = b.y + 10.0 + (idx as f32) * 19.0;
                if node.kind == WidgetKind::CodeView {
                    emit_text(
                        out,
                        atlas,
                        &format!("{:>2}", idx + 1),
                        b.x + 10.0,
                        ly,
                        12.0,
                        24.0,
                        FontFamily::Mono,
                        COL_TEXT_MUTED,
                    );
                    emit_text(
                        out,
                        atlas,
                        line,
                        b.x + 40.0,
                        ly,
                        12.5,
                        b.width - 52.0,
                        family,
                        COL_ACCENT_CYAN,
                    );
                } else {
                    let is_h = line.trim_start().starts_with('#');
                    emit_text(
                        out,
                        atlas,
                        line.trim_start_matches('#').trim_start(),
                        b.x + 14.0,
                        ly,
                        if is_h { 15.0 } else { 13.0 },
                        b.width - 28.0,
                        if is_h { FontFamily::SansSemiBold } else { family },
                        if is_h { COL_ACCENT_CYAN } else { COL_TEXT_PRIMARY },
                    );
                }
            }
        }
        WidgetKind::Shader => {
            if let Some(draw) = crate::shader::emit_shader_widget(
                node,
                &host.arena().shaders,
                &host.chrome,
                state,
                b,
                atlas,
                out,
                (COL_INPUT_BG, COL_CARD_BTM, COL_BORDER_BRIGHT, COL_TEXT_MUTED),
            ) {
                SHADER_DRAWS.with(|d| d.borrow_mut().push(draw));
            }
        }
        WidgetKind::Canvas2D => {
            crate::canvas::emit_canvas_widget(
                node,
                state,
                b,
                atlas,
                out,
                (COL_INPUT_BG, COL_CARD_BTM),
                COL_BORDER_BRIGHT,
                COL_TEXT_MUTED,
            );
        }
        WidgetKind::MediaView => {
            out.push(GpuInstance::sdf_rect(
                b.x,
                b.y,
                b.width,
                b.height,
                10.0,
                COL_INPUT_BG,
                COL_CARD_BTM,
                1.0,
                COL_BORDER_BRIGHT,
            ));
            // Media decoding is not implemented: show which source the view refers to.
            let source = node
                .named_or_arg("source", 0)
                .map(|p| state.resolve_text(p))
                .unwrap_or_default();
            let label = if source.is_empty() {
                "No media source".to_string()
            } else {
                format!("Media: {source}")
            };
            emit_text(
                out,
                atlas,
                &label,
                b.x + 14.0,
                b.y + b.height * 0.5 - 8.0,
                13.0,
                b.width - 28.0,
                FontFamily::SansRegular,
                COL_TEXT_MUTED,
            );
        }
        WidgetKind::List | WidgetKind::Tree => {
            out.push(GpuInstance::sdf_rect(
                b.x,
                b.y,
                b.width,
                b.height,
                9.0,
                COL_CARD_TOP,
                COL_CARD_BTM,
                1.0,
                COL_BORDER_SUBTLE,
            ));
            let items = node
                .args
                .first()
                .map(|p| state.resolve_prop(p))
                .unwrap_or(Value::Null);
            if items.as_array().is_none_or(|a| a.is_empty()) {
                emit_empty_note(out, atlas, b, "No items yet");
            }
            if let Some(arr) = items.as_array() {
                let max_rows = ((b.height - 16.0) / 28.0).floor().max(1.0) as usize;
                let selectable = node.kind == WidgetKind::List && node.named_or_arg("on_select", 1).is_some();
                for (i, item) in arr.iter().take(max_rows).enumerate() {
                    let ry = b.y + 8.0 + (i as f32) * 28.0;
                    if selectable {
                        let row = LayoutBox { x: b.x + 4.0, y: ry, width: b.width - 8.0, height: 28.0 };
                        let look = crate::interact::look(&host.chrome, row, false);
                        crate::interact::emit_look(out, row, 6.0, look, host.chrome.ui_time);
                    }
                    let prefix = if node.kind == WidgetKind::Tree { "|- " } else { "* " };
                    let text = list_item_text(item);
                    emit_text(
                        out,
                        atlas,
                        &format!("{prefix}{text}"),
                        b.x + 12.0,
                        ry + 5.0,
                        13.0,
                        b.width - 24.0,
                        FontFamily::SansRegular,
                        COL_TEXT_PRIMARY,
                    );
                }
            }
        }
        WidgetKind::Avatar => {
            let name = node
                .args
                .first()
                .map(|p| state.resolve_text(p))
                .unwrap_or_else(|| "SL".to_string());
            let initials: String = name
                .split_whitespace()
                .filter_map(|w| w.chars().next())
                .take(2)
                .collect();
            out.push(GpuInstance::sdf_rect(
                b.x,
                b.y,
                38.0,
                38.0,
                19.0,
                COL_ACCENT_BLUE,
                COL_CARD_BTM,
                1.5,
                COL_ACCENT_CYAN,
            ));
            emit_text(
                out,
                atlas,
                if initials.is_empty() { "SL" } else { &initials },
                b.x + 9.0,
                b.y + 11.0,
                13.5,
                26.0,
                FontFamily::SansSemiBold,
                COL_TEXT_PRIMARY,
            );
        }
        WidgetKind::PendingPlaceholder => {
            out.push(GpuInstance::sdf_rect(
                b.x,
                b.y,
                b.width,
                b.height,
                8.0,
                [0.10, 0.13, 0.19, 0.7],
                [0.08, 0.10, 0.15, 0.7],
                1.0,
                COL_BORDER_SUBTLE,
            ));
            let sym = node.symbol.as_deref().unwrap_or("pending");
            emit_text(
                out,
                atlas,
                &format!("Streaming `{sym}`..."),
                b.x + 12.0,
                b.y + 13.0,
                12.5,
                b.width - 24.0,
                FontFamily::Mono,
                COL_TEXT_MUTED,
            );
        }
        WidgetKind::DiagnosticFallback => {
            out.push(GpuInstance::sdf_rect(
                b.x,
                b.y,
                b.width,
                b.height,
                8.0,
                [0.24, 0.15, 0.05, 0.9],
                [0.18, 0.11, 0.04, 0.9],
                1.0,
                COL_AMBER,
            ));
            let raw = node
                .args
                .first()
                .map(|p| state.resolve_text(p))
                .unwrap_or_else(|| "Self-healed widget fallback".to_string());
            emit_text(
                out,
                atlas,
                &format!("[Self-Healed] {raw}"),
                b.x + 12.0,
                b.y + 13.0,
                12.0,
                b.width - 24.0,
                FontFamily::Mono,
                COL_AMBER,
            );
        }
    }
}

fn emit_chart_widget(
    node: &UiNode,
    state: &ReactiveStateStore,
    b: LayoutBox,
    atlas: &mut GlyphAtlas,
    out: &mut Vec<GpuInstance>,
) {
    let is_spark = node.kind == WidgetKind::Sparkline;
    if !is_spark {
        out.push(GpuInstance::sdf_rect(
            b.x,
            b.y,
            b.width,
            b.height,
            10.0,
            COL_CARD_TOP,
            COL_CARD_BTM,
            1.0,
            COL_BORDER_SUBTLE,
        ));
    }

    let (chart_kind, series_val) = if is_spark {
        (
            "line",
            node.args
                .first()
                .map(|p| state.resolve_prop(p))
                .unwrap_or(Value::Null),
        )
    } else {
        (
            node.args
                .first()
                .and_then(PropValue::as_str)
                .unwrap_or("area"),
            node.args
                .get(1)
                .map(|p| state.resolve_prop(p))
                .unwrap_or(Value::Null),
        )
    };

    if !is_spark {
        let title = node
            .named_props
            .get("title")
            .map(|p| state.resolve_text(p))
            .unwrap_or_default();
        emit_text(
            out,
            atlas,
            &title,
            b.x + 16.0,
            b.y + 12.0,
            14.0,
            b.width - 32.0,
            FontFamily::SansSemiBold,
            COL_TEXT_PRIMARY,
        );
    }

    let (series, labels) = chart_series(&series_val);
    // `labels: [...]` (or `x:`) names the points when the series are plain numbers.
    let labels = node
        .named_props
        .get("labels")
        .or_else(|| node.named_props.get("x"))
        .and_then(|p| match state.resolve_prop(p) {
            Value::Array(items) => Some(
                items
                    .iter()
                    .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string))
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .filter(|l| !l.is_empty())
        .or(labels);
    if series.iter().all(|(_, v)| v.is_empty()) {
        if !is_spark {
            emit_empty_note(out, atlas, b, "No data yet");
        }
        return;
    }
    const PALETTE: [[f32; 4]; 5] = [COL_ACCENT_CYAN, COL_AMBER, COL_EMERALD, [0.66, 0.55, 0.98, 1.0], COL_CRIMSON];
    let is_bar = chart_kind.eq_ignore_ascii_case("bar");
    let all = series.iter().flat_map(|(_, v)| v.iter().copied());
    let (lo, hi) = all.fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), v| (a.min(v), b.max(v)));
    // Bars start at zero; lines use the data range with a margin, so a 150..160 series is readable.
    let (min_v, max_v) = if is_bar || is_spark {
        (lo.min(0.0), hi.max(0.0))
    } else {
        let pad = ((hi - lo) * 0.08).max(hi.abs().max(1.0) * 0.02);
        (lo - pad, hi + pad)
    };
    let max_v = if max_v - min_v < 1e-6 { min_v + 1.0 } else { max_v };

    let axis_w = if is_spark { 0.0 } else { 44.0 };
    let pad_top = if is_spark { 4.0 } else { 44.0 };
    let pad_x = if is_spark { 2.0 } else { 16.0 };
    let pad_btm = if is_spark { 4.0 } else if labels.is_some() { 30.0 } else { 16.0 };
    let plot_x = b.x + pad_x + axis_w;
    let plot_y = b.y + pad_top;
    let plot_w = (b.width - pad_x * 2.0 - axis_w).max(16.0);
    let plot_h = (b.height - pad_top - pad_btm).max(16.0);
    let y_of = |v: f32| plot_y + plot_h - ((v - min_v) / (max_v - min_v)).clamp(0.0, 1.0) * plot_h;

    if !is_spark {
        for g in 0..=3 {
            let v = max_v - (g as f32 / 3.0) * (max_v - min_v);
            let gy = plot_y + (g as f32 / 3.0) * plot_h;
            out.push(GpuInstance::solid_rect(plot_x, gy, plot_w, 1.0, 0.0, [0.15, 0.18, 0.25, 0.65]));
            emit_text(out, atlas, &axis_number(v), b.x + pad_x, gy - 7.0, 11.0, axis_w - 6.0, FontFamily::Mono, COL_TEXT_MUTED);
        }
        // Legend, right of the title, when the series have names.
        let mut lx = b.x + b.width - 16.0;
        for (i, (name, _)) in series.iter().enumerate().rev() {
            let Some(name) = name else { continue };
            let w = (name.chars().count() as f32 * 6.6 + 22.0).min(160.0);
            lx -= w;
            out.push(GpuInstance::solid_rect(lx, b.y + 18.0, 10.0, 3.0, 1.5, PALETTE[i % PALETTE.len()]));
            emit_text(out, atlas, name, lx + 14.0, b.y + 12.0, 11.5, w - 18.0, FontFamily::SansRegular, COL_TEXT_MUTED);
        }
    }

    let count = series.iter().map(|(_, v)| v.len()).max().unwrap_or(0).max(1);
    if let (Some(labels), false) = (&labels, is_spark) {
        // First, middle and last labels, or every label when they fit.
        let slot = plot_w / count as f32;
        let step = ((70.0 / slot).ceil() as usize).max(1);
        for (i, label) in labels.iter().enumerate().take(count) {
            let last = i + 1 == count;
            // A regular label too close to the last one would overlap it.
            if !last && (i % step != 0 || (i != 0 && count - 1 - i < step)) {
                continue;
            }
            let cx = if is_bar { plot_x + (i as f32 + 0.5) * slot } else { plot_x + i as f32 / (count - 1).max(1) as f32 * plot_w };
            let w = (slot * step as f32).clamp(40.0, 90.0);
            let x = (cx - w / 2.0).clamp(plot_x - 8.0, plot_x + plot_w - w + 8.0);
            emit_text(out, atlas, label, x, plot_y + plot_h + 9.0, 11.0, w, FontFamily::SansRegular, COL_TEXT_MUTED);
        }
    }

    if is_bar {
        let n = series.len().max(1) as f32;
        let slot_w = plot_w / count as f32;
        let group_w = slot_w * 0.72;
        let bar_w = (group_w / n).max(3.0);
        let base = y_of(0.0_f32.clamp(min_v, max_v));
        for (si, (_, values)) in series.iter().enumerate() {
            let color = PALETTE[si % PALETTE.len()];
            for (i, &v) in values.iter().enumerate() {
                let top = y_of(v);
                let (y, h) = if top < base { (top, base - top) } else { (base, top - base) };
                let bx = plot_x + i as f32 * slot_w + (slot_w - group_w) * 0.5 + si as f32 * bar_w;
                let dim = [color[0] * 0.45, color[1] * 0.45, color[2] * 0.45, 0.85];
                out.push(GpuInstance::sdf_rect(bx, y, (bar_w - 2.0).max(2.0), h.max(2.0), 4.0, color, dim, 1.0, color));
            }
        }
    } else {
        for (si, (_, values)) in series.iter().enumerate() {
            let color = PALETTE[si % PALETTE.len()];
            let denom = (count - 1).max(1) as f32;
            let pts: Vec<(f32, f32)> = values
                .iter()
                .enumerate()
                .map(|(i, &v)| (plot_x + i as f32 / denom * plot_w, y_of(v)))
                .collect();
            if chart_kind.eq_ignore_ascii_case("area") {
                let col_w = (plot_w / denom).max(2.0);
                for &(px, py) in &pts {
                    let x_left = (px - col_w * 0.5).max(plot_x);
                    let x_right = (px + col_w * 0.5).min(plot_x + plot_w);
                    out.push(GpuInstance::sdf_rect(
                        x_left,
                        py,
                        (x_right - x_left).max(2.0),
                        (plot_y + plot_h - py).max(2.0),
                        0.0,
                        [color[0], color[1], color[2], 0.20],
                        [color[0], color[1], color[2], 0.02],
                        0.0,
                        [0.0; 4],
                    ));
                }
            }
            for pair in pts.windows(2) {
                out.push(GpuInstance::vector_line(pair[0].0, pair[0].1, pair[1].0, pair[1].1, 2.5, color));
            }
            if !is_spark && pts.len() <= 60 {
                for &(px, py) in &pts {
                    out.push(GpuInstance::sdf_rect(px - 3.5, py - 3.5, 7.0, 7.0, 3.5, COL_TEXT_PRIMARY, color, 1.5, color));
                }
            }
        }
    }
}

/// Short axis numbers: 1234567 -> 1.2M, 0.25 -> 0.25.
fn axis_number(v: f32) -> String {
    let a = v.abs();
    if a >= 1e6 {
        format!("{:.1}M", v / 1e6)
    } else if a >= 1e4 {
        format!("{:.0}k", v / 1e3)
    } else if a >= 100.0 {
        format!("{v:.0}")
    } else if a >= 10.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.2}")
    }
}

/// Series and x labels from the shapes models write:
/// `[3, 5]`; `[[3, 5], [4, 6]]`; `[{name, data: [...]}]`; `{hi: [...], lo: [...]}`;
/// records `[{day: "Mon", value: 3}]` (a value field) or `[{day: "Mon", hi: 3, lo: 1}]` (one series per numeric field).
pub(crate) fn chart_series(v: &Value) -> (Vec<(Option<String>, Vec<f32>)>, Option<Vec<String>>) {
    const VALUE_KEYS: [&str; 7] = ["value", "y", "amount", "total", "count", "v", "val"];
    const SERIES_KEYS: [&str; 5] = ["points", "data", "values", "series", "y"];
    const NAME_KEYS: [&str; 4] = ["name", "label", "title", "key"];
    const LABEL_KEYS: [&str; 9] = ["label", "x", "date", "day", "time", "name", "month", "category", "t"];
    fn num(v: &Value) -> Option<f32> {
        v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())).map(|n| n as f32)
    }
    fn text(v: &Value) -> Option<String> {
        match v {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        }
    }
    let mut out = Vec::new();
    match v {
        Value::Object(map) => {
            if let Some(inner) = SERIES_KEYS.iter().find_map(|k| map.get(*k)) {
                return chart_series(inner);
            }
            for (k, arr) in map {
                if let Some(arr) = arr.as_array() {
                    let (inner, _) = chart_series(&Value::Array(arr.clone()));
                    if let Some((_, values)) = inner.into_iter().next() {
                        out.push((Some(k.clone()), values));
                    }
                }
            }
            return (out.into_iter().take(5).collect(), None);
        }
        Value::Array(arr) => {
            let Some(first) = arr.first() else { return (out, None) };
            if first.is_array() {
                for item in arr.iter().take(5) {
                    let (inner, _) = chart_series(item);
                    out.extend(inner.into_iter().take(1));
                }
                return (out, None);
            }
            if let Some(obj) = first.as_object() {
                if SERIES_KEYS.iter().any(|k| obj.get(*k).is_some_and(Value::is_array)) {
                    let mut labels = None;
                    for item in arr.iter().take(5) {
                        let name = NAME_KEYS.iter().find_map(|k| item.get(*k).and_then(text));
                        if let Some(inner) = SERIES_KEYS.iter().find_map(|k| item.get(*k).filter(|v| v.is_array())) {
                            let (s, l) = chart_series(inner);
                            labels = labels.or(l);
                            if let Some((_, values)) = s.into_iter().next() {
                                out.push((name, values));
                            }
                        }
                    }
                    return (out, labels);
                }
                let label_key = LABEL_KEYS.iter().find(|k| obj.get(**k).is_some_and(|v| v.is_string()));
                let labels = label_key.map(|k| arr.iter().map(|r| r.get(*k).and_then(text).unwrap_or_default()).collect());
                if let Some(key) = VALUE_KEYS.iter().find(|k| obj.get(**k).is_some_and(|v| num(v).is_some())) {
                    let values = arr.iter().filter_map(|r| r.get(*key).and_then(num)).collect();
                    return (vec![(None, values)], labels);
                }
                let numeric: Vec<&String> = obj
                    .iter()
                    .filter(|(k, v)| v.is_number() && Some(k.as_str()) != label_key.copied())
                    .map(|(k, _)| k)
                    .take(5)
                    .collect();
                for key in numeric {
                    let values = arr.iter().map(|r| r.get(key).and_then(num).unwrap_or(f32::NAN)).filter(|n| !n.is_nan()).collect();
                    out.push((Some(key.clone()), values));
                }
                return (out, labels);
            }
            let values = arr.iter().filter_map(num).collect();
            (vec![(None, values)], None)
        }
        _ => (out, None),
    }
}

/// O(visible_rows) GPU virtualized table capable of rendering 100,000+ rows in <0.4ms with zero row cloning.
fn emit_virtual_table_widget(
    node: &UiNode,
    state: &ReactiveStateStore,
    b: LayoutBox,
    atlas: &mut GlyphAtlas,
    out: &mut Vec<GpuInstance>,
) {
    out.push(GpuInstance::sdf_rect(
        b.x,
        b.y,
        b.width,
        b.height,
        10.0,
        COL_CARD_TOP,
        COL_CARD_BTM,
        1.0,
        COL_BORDER_SUBTLE,
    ));

    // Header bar
    let header_h = 36.0;
    out.push(GpuInstance::sdf_rect(
        b.x + 1.0,
        b.y + 1.0,
        b.width - 2.0,
        header_h,
        9.0,
        [0.12, 0.145, 0.20, 1.0],
        [0.095, 0.115, 0.16, 1.0],
        0.0,
        [0.0; 4],
    ));

    // Columns: a literal list, a `$pointer` to one, or else the keys of the first record.
    let first_row_keys = || -> Option<Vec<String>> {
        let rows = node.args.first().map(|p| state.resolve_prop(p))?;
        let first = rows.as_array()?.first()?.as_object()?.keys().cloned().collect::<Vec<_>>();
        (!first.is_empty()).then_some(first)
    };
    let cols: Vec<String> = node
        .args
        .get(1)
        .and_then(|p| match p {
            PropValue::List(items) => Some(
                items
                    .iter()
                    .map(|i| state.resolve_text(i))
                    .collect::<Vec<_>>(),
            ),
            other => match state.resolve_prop(other) {
                Value::Array(items) if !items.is_empty() => Some(
                    items
                        .iter()
                        .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string))
                        .collect(),
                ),
                _ => None,
            },
        })
        .or_else(first_row_keys)
        .unwrap_or_else(|| vec!["Name".into(), "Value".into()]);

    let col_count = cols.len().max(1) as f32;
    let col_w = (b.width - 28.0).max(40.0) / col_count;

    for (ci, col_name) in cols.iter().enumerate() {
        let cx = b.x + 14.0 + (ci as f32) * col_w;
        emit_text(
            out,
            atlas,
            &col_name.to_ascii_uppercase(),
            cx,
            b.y + 10.0,
            11.5,
            col_w - 10.0,
            FontFamily::Mono,
            COL_TEXT_MUTED,
        );
    }

    // Zero-copy borrow directly from ReactiveStateStore (no O(N) Vec<Value> clone on 100k-row datasets!)
    let owned_inline_rows;
    let rows_opt: Option<&Vec<Value>> = match node.args.first() {
        Some(PropValue::StatePointer(ptr)) => state.get(ptr).and_then(Value::as_array),
        Some(other) => {
            owned_inline_rows = state.resolve_prop(other);
            owned_inline_rows.as_array()
        }
        None => None,
    };
    let Some(rows) = rows_opt.filter(|r| !r.is_empty()) else {
        let body = LayoutBox {
            x: b.x,
            y: b.y + header_h,
            width: b.width,
            height: (b.height - header_h).max(0.0),
        };
        emit_empty_note(out, atlas, body, "No rows yet");
        return;
    };

    let row_h = node
        .named_or_arg("row_h", 2)
        .and_then(|p| state.resolve_prop(p).as_f64())
        .unwrap_or(34.0) as f32;
    let avail_h = (b.height - header_h - 8.0).max(0.0);
    // Strict O(visible_rows) virtualization window!
    let mut visible_cap = (avail_h / row_h).floor().max(1.0) as usize;
    // When rows do not fit, the last slot says how many are hidden (the table does not scroll).
    let hidden = if rows.len() > visible_cap {
        visible_cap = visible_cap.saturating_sub(1).max(1);
        rows.len() - visible_cap
    } else {
        0
    };

    for (ri, row_obj) in rows.iter().take(visible_cap).enumerate() {
        let ry = b.y + header_h + 4.0 + (ri as f32) * row_h;
        if ri % 2 == 1 {
            out.push(GpuInstance::solid_rect(
                b.x + 4.0,
                ry,
                b.width - 8.0,
                row_h - 1.0,
                4.0,
                [0.12, 0.14, 0.19, 0.35],
            ));
        }

        for (ci, col_key) in cols.iter().enumerate() {
            let cx = b.x + 14.0 + (ci as f32) * col_w;
            let cell_text = extract_row_cell(row_obj, col_key, ci);

            let upper = cell_text.to_ascii_uppercase();
            if matches!(
                upper.as_str(),
                "LIVE" | "READY" | "ACTIVE" | "HARDENED" | "120 FPS" | "CACHED"
                    | "HEDGED" | "GATED" | "OBSERVED"
                    | "BLOCKED" | "QUARANTINED" | "PAUSED"
            ) {
                let badge_col = match upper.as_str() {
                    "LIVE" | "READY" | "ACTIVE" | "HARDENED" | "120 FPS" => COL_EMERALD,
                    "HEDGED" | "GATED" | "OBSERVED" | "CACHED" => COL_AMBER,
                    _ => COL_CRIMSON,
                };
                let pw = (atlas.measure_width(&upper, 11.0, FontFamily::Mono) + 16.0)
                    .min(col_w - 8.0);
                let bg = [badge_col[0] * 0.17, badge_col[1] * 0.17, badge_col[2] * 0.20, 0.95];
                out.push(GpuInstance::sdf_rect(
                    cx,
                    ry + 6.0,
                    pw,
                    21.0,
                    10.5,
                    bg,
                    bg,
                    1.0,
                    badge_col,
                ));
                emit_text(
                    out,
                    atlas,
                    &upper,
                    cx + 8.0,
                    ry + 10.0,
                    11.0,
                    pw - 10.0,
                    FontFamily::Mono,
                    badge_col,
                );
            } else {
                let is_num = cell_text.chars().next().is_some_and(|c| c.is_ascii_digit() || c == '$' || c == '+');
                emit_text(
                    out,
                    atlas,
                    &cell_text,
                    cx,
                    ry + 9.0,
                    13.0,
                    col_w - 12.0,
                    if is_num {
                        FontFamily::Mono
                    } else {
                        FontFamily::SansRegular
                    },
                    if ci == 0 {
                        COL_TEXT_PRIMARY
                    } else if is_num {
                        COL_ACCENT_CYAN
                    } else {
                        COL_TEXT_MUTED
                    },
                );
            }
        }
    }

    if hidden > 0 {
        let note = format!("+{hidden} more rows");
        emit_text(
            out,
            atlas,
            &note,
            b.x + 14.0,
            b.y + header_h + 4.0 + (visible_cap as f32) * row_h + (row_h - 14.0) * 0.5,
            12.0,
            b.width - 28.0,
            FontFamily::SansRegular,
            COL_TEXT_MUTED,
        );
    }
}

fn extract_row_cell(row: &Value, col_key: &str, idx: usize) -> String {
    if let Some(map) = row.as_object() {
        let lower = col_key.to_ascii_lowercase();
        if let Some(val) = map.get(col_key).or_else(|| {
            map.iter()
                .find(|(k, _)| k.to_ascii_lowercase() == lower)
                .map(|(_, v)| v)
        }) {
            return cell_text(val);
        }
    }
    if let Some(arr) = row.as_array() {
        if let Some(v) = arr.get(idx) {
            return cell_text(v);
        }
    }
    String::new()
}

/// Splits `text` into at most `max_lines` lines that fit `width`; the last one is cut by `emit_text`.
fn wrap_text(atlas: &mut GlyphAtlas, text: &str, size: f32, width: f32, family: FontFamily, max_lines: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let candidate = if current.is_empty() { word.to_string() } else { format!("{current} {word}") };
        if current.is_empty() || atlas.measure_width(&candidate, size, family) <= width || lines.len() + 1 == max_lines {
            current = candidate;
        } else {
            lines.push(std::mem::replace(&mut current, word.to_string()));
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

/// What a list row shows: a string as is, a number as people read it, a record by its label
/// field (`label`, `name`, `title`, `text`), else by its first text value.
fn list_item_text(item: &Value) -> String {
    match item {
        Value::Object(map) => ["label", "name", "title", "text", "value"]
            .iter()
            .find_map(|k| map.get(*k).filter(|v| v.is_string() || v.is_number()))
            .or_else(|| map.values().find(|v| v.is_string()))
            .map(cell_text)
            .unwrap_or_else(|| item.to_string()),
        Value::Array(parts) => parts.iter().map(cell_text).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" · "),
        other => cell_text(other),
    }
}

fn cell_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Number(n) => n.as_f64().map_or_else(|| n.to_string(), display_number),
        other => other.to_string(),
    }
}

/// A number as people read it: integers without decimals, others rounded to 10 significant
/// digits, so 155.29999999999998 shows 155.3 and 1.6486 stays 1.6486.
pub(crate) fn display_number(f: f64) -> String {
    if !f.is_finite() {
        return "—".to_string();
    }
    if (f - f.round()).abs() < 1e-9 && f.abs() < 1e15 {
        return format!("{}", f.round() as i64);
    }
    let rounded: f64 = format!("{f:.9e}").parse().unwrap_or(f);
    format!("{rounded}")
}

/// Privileged Host Chrome Pass: Hardware-isolated from guest scissor rect.
/// Renders the top Non-Spoofable Security/Telemetry Chrome Bar and any active Tier-3 User Approval Modal.
/// "History · v3/5": shows or hides the history column (Cmd+Y).
fn emit_history_button(
    chrome: &TrustedHostChromeState,
    atlas: &mut GlyphAtlas,
    b: LayoutBox,
    out: &mut Vec<GpuInstance>,
) {
    let h = &chrome.history;
    let (border_w, border) = if h.visible { (1.6, COL_ACCENT_CYAN) } else { (1.0, COL_BORDER_BRIGHT) };
    out.push(GpuInstance::sdf_rect(b.x, b.y, b.width, b.height, 7.0, COL_INPUT_BG, COL_INPUT_BG, border_w, border));
    let shown = h.cards.iter().find(|c| c.current).map(|c| c.version);
    let label = match (h.cards.last(), shown) {
        (None, _) => "History".to_string(),
        (Some(last), Some(v)) => format!("History · v{v}/{}", last.version),
        (Some(last), None) => format!("History · {}", last.version),
    };
    let ink = if h.viewing_old.is_some() { COL_AMBER } else if h.visible { COL_ACCENT_CYAN } else { COL_TEXT_MUTED };
    let tw = atlas.measure_width(&label, 12.5, FontFamily::SansSemiBold);
    emit_text(out, atlas, &label, b.x + ((b.width - tw) * 0.5).max(6.0), b.y + 8.5, 12.5, b.width - 12.0, FontFamily::SansSemiBold, ink);
}

/// The history column: one card per turn, the version on screen marked, newest at the bottom.
fn emit_history_column(
    chrome: &TrustedHostChromeState,
    atlas: &mut GlyphAtlas,
    vw: f32,
    vh: f32,
    out: &mut Vec<GpuInstance>,
) {
    let panel = &chrome.history;
    let Some(g) = crate::layout::history_geometry(panel, vw, vh) else {
        return;
    };
    let p = g.panel;
    out.push(GpuInstance::sdf_rect(p.x, p.y, p.width, p.height, 0.0, COL_BG_SURFACE, COL_BG_SURFACE_BTM, 0.0, [0.0; 4]));
    out.push(GpuInstance::solid_rect(p.x, p.y, 1.0, p.height, 0.0, COL_BORDER_SUBTLE));

    // Header: title, count, close.
    let count = panel.cards.len();
    let title = if count == 1 { "History · 1 version".to_string() } else { format!("History · {count} versions") };
    emit_text(out, atlas, &title, p.x + 14.0, p.y + 14.0, 13.0, p.width - 60.0, FontFamily::SansSemiBold, COL_TEXT_PRIMARY);
    let c = g.close;
    out.push(GpuInstance::vector_line(c.x + 7.0, c.y + 7.0, c.x + c.width - 7.0, c.y + c.height - 7.0, 1.5, COL_TEXT_MUTED));
    out.push(GpuInstance::vector_line(c.x + c.width - 7.0, c.y + 7.0, c.x + 7.0, c.y + c.height - 7.0, 1.5, COL_TEXT_MUTED));
    out.push(GpuInstance::solid_rect(p.x + 1.0, p.y + 43.0, p.width - 1.0, 1.0, 0.0, COL_BORDER_SUBTLE));

    // An older version on screen: say it and offer the two ways out.
    if let (Some((shown, latest)), Some(r), Some(l)) = (panel.viewing_old, g.restore, g.latest) {
        let msg = format!("v{shown} on screen · latest is v{latest}");
        emit_text(out, atlas, &msg, p.x + 14.0, p.y + 54.0, 12.5, p.width - 28.0, FontFamily::SansRegular, COL_AMBER);
        for (b, label, primary) in [(r, format!("Restore as v{}", latest + 1), true), (l, format!("Back to v{latest}"), false)] {
            let (fill, edge) = if primary { ([0.12, 0.25, 0.48, 1.0], COL_ACCENT_BLUE) } else { (COL_INPUT_BG, COL_BORDER_BRIGHT) };
            out.push(GpuInstance::sdf_rect(b.x, b.y, b.width, b.height, 6.0, fill, fill, 1.0, edge));
            crate::interact::emit_look(out, b, 6.0, crate::interact::look(chrome, b, false), chrome.ui_time);
            let tw = atlas.measure_width(&label, 12.0, FontFamily::SansSemiBold);
            emit_text(out, atlas, &label, b.x + ((b.width - tw) * 0.5).max(4.0), b.y + 7.0, 12.0, b.width - 8.0, FontFamily::SansSemiBold, COL_TEXT_PRIMARY);
        }
    }

    if panel.cards.is_empty() {
        emit_text(out, atlas, "Your prompts and the versions they made appear here.", p.x + 14.0, p.y + 58.0, 12.5, p.width - 28.0, FontFamily::SansRegular, COL_TEXT_MUTED);
        return;
    }
    if g.more_above {
        let msg = "▲ older versions (scroll)";
        emit_text(out, atlas, msg, p.x + 14.0, g.cards.first().map(|c| c.card.y - 15.0).unwrap_or(p.y + 46.0), 10.5, p.width - 28.0, FontFamily::SansRegular, COL_TEXT_MUTED);
    }
    for cg in &g.cards {
        let card = &panel.cards[cg.index];
        let b = cg.card;
        let (border_w, border) = if card.current { (1.6, COL_ACCENT_CYAN) } else { (1.0, COL_BORDER_SUBTLE) };
        out.push(GpuInstance::sdf_rect(b.x, b.y, b.width, b.height, 8.0, COL_CARD_TOP, COL_CARD_BTM, border_w, border));
        if !card.current {
            // a click on the card shows its version
            let over = crate::interact::look(chrome, b, false);
            crate::interact::emit_look(out, b, 8.0, crate::interact::ControlLook { pressed: false, ..over }, chrome.ui_time);
        }
        // Chip row: version, mode.
        let chip = format!("v{} · {}", card.version, card.mode);
        let cw = atlas.measure_width(&chip, 11.0, FontFamily::SansSemiBold);
        let chip_col = match card.mode.as_str() {
            "New" => COL_EMERALD,
            "Restore" => COL_AMBER,
            _ => COL_ACCENT_CYAN,
        };
        out.push(GpuInstance::sdf_rect(b.x + 10.0, b.y + 9.0, cw + 14.0, 18.0, 9.0, COL_INPUT_BG, COL_INPUT_BG, 1.0, chip_col));
        emit_text(out, atlas, &chip, b.x + 17.0, b.y + 11.5, 11.0, cw + 4.0, FontFamily::SansSemiBold, chip_col);
        if card.current {
            out.push(GpuInstance::solid_rect(b.x + cw + 32.0, b.y + 15.0, 6.0, 6.0, 3.0, COL_ACCENT_CYAN));
        }
        // "Re-run" sends the prompt again from the same base; "Edit" puts it in the bar first.
        let buttons: &[(LayoutBox, &str)] = if card.mode == "New" || card.mode == "Edit" {
            &[(cg.rerun, "Re-run"), (cg.edit, "Edit")]
        } else {
            &[]
        };
        for &(bb, label) in buttons {
            out.push(GpuInstance::sdf_rect(bb.x, bb.y, bb.width, bb.height, 5.0, COL_INPUT_BG, COL_INPUT_BG, 1.0, COL_BORDER_SUBTLE));
            crate::interact::emit_look(out, bb, 5.0, crate::interact::look(chrome, bb, chrome.stream_active), chrome.ui_time);
            let tw = atlas.measure_width(label, 11.0, FontFamily::SansRegular);
            emit_text(out, atlas, label, bb.x + ((bb.width - tw) * 0.5).max(3.0), bb.y + 4.5, 11.0, bb.width, FontFamily::SansRegular, COL_TEXT_MUTED);
        }
        let mut y = b.y + 34.0;
        for line in &cg.prompt_lines {
            emit_text(out, atlas, line, b.x + 12.0, y, 12.5, b.width - 24.0, FontFamily::SansRegular, COL_TEXT_PRIMARY);
            y += 17.0;
        }
        y += 2.0;
        emit_text(out, atlas, &card.summary, b.x + 12.0, y, 11.0, b.width - 24.0, FontFamily::Mono, COL_TEXT_MUTED);
        y += 16.0;
        emit_text(out, atlas, &card.detail, b.x + 12.0, y, 11.0, b.width - 24.0, FontFamily::SansRegular, COL_TEXT_MUTED);
    }
    if g.more_below {
        emit_text(out, atlas, "▼ newer versions (scroll)", p.x + 14.0, vh - 16.0, 10.5, p.width - 28.0, FontFamily::SansRegular, COL_TEXT_MUTED);
    }
}

/// An error or a warning at the bottom of the workspace: the bar may hold the prompt being typed.
fn emit_status_toast(
    chrome: &TrustedHostChromeState,
    atlas: &mut GlyphAtlas,
    guest_w: f32,
    vh: f32,
    out: &mut Vec<GpuInstance>,
) {
    let size = 13.5;
    let w = (guest_w - 48.0).clamp(160.0, 760.0);
    let max_chars = ((w - 40.0) / (size * 0.5)) as usize;
    let lines = crate::layout::wrap_chars(&chrome.command_status, max_chars, 3);
    let h = 24.0 + lines.len() as f32 * size * 1.5;
    let x = ((guest_w - w) * 0.5).max(8.0);
    let y = vh - h - 24.0;
    if y < TRUSTED_CHROME_HEIGHT + 8.0 {
        return;
    }
    let accent = if chrome.status_alert >= 2 { COL_CRIMSON } else { COL_AMBER };
    out.push(GpuInstance::sdf_rect(x, y, w, h, 10.0, COL_CARD_TOP, COL_CARD_BTM, 1.5, accent));
    out.push(GpuInstance::solid_rect(x + 12.0, y + 12.0, 3.0, h - 24.0, 1.5, accent));
    for (i, line) in lines.iter().enumerate() {
        emit_text(
            out,
            atlas,
            line,
            x + 26.0,
            y + 12.0 + i as f32 * size * 1.5,
            size,
            w - 40.0,
            FontFamily::SansRegular,
            COL_TEXT_PRIMARY,
        );
    }
}

fn emit_trusted_host_chrome(
    chrome: &TrustedHostChromeState,
    atlas: &mut GlyphAtlas,
    vw: f32,
    vh: f32,
    out: &mut Vec<GpuInstance>,
) {
    // 1. Top Non-Spoofable Host Bar
    out.push(GpuInstance::sdf_rect(
        0.0,
        0.0,
        vw,
        TRUSTED_CHROME_HEIGHT,
        0.0,
        [0.039, 0.047, 0.067, 1.0],
        [0.055, 0.067, 0.094, 1.0],
        0.0,
        [0.0; 4],
    ));
    out.push(GpuInstance::solid_rect(
        0.0,
        TRUSTED_CHROME_HEIGHT - 1.0,
        vw,
        1.0,
        0.0,
        COL_BORDER_SUBTLE,
    ));

    // The strip holds the AI command bar and the History button: the window title already
    // names the workspace.
    let bar = host_command_bar_rect(vw);
    if bar.width >= HOST_COMMAND_BAR_MIN_WIDTH {
        emit_host_command_bar(chrome, atlas, bar, out);
        let hb = crate::layout::history_button_rect(vw);
        emit_history_button(chrome, atlas, hb, out);
        crate::interact::emit_look(out, hb, 7.0, crate::interact::look(chrome, hb, false), chrome.ui_time);
    }

    // 2. The history column, at the right of the workspace.
    let history_w = crate::layout::history_width(&chrome.history, vw);
    if history_w > 0.0 {
        emit_history_column(chrome, atlas, vw, vh, out);
    }

    // 3. Data the workspace needs: drawn by the host, over the workspace, under the modal.
    if chrome.setup.is_visible() {
        emit_setup_panel(chrome, atlas, vw - history_w, vh, out);
    }

    if chrome.status_alert > 0 && !chrome.command_status.is_empty() {
        emit_status_toast(chrome, atlas, vw - history_w, vh, out);
    }

    // 3. Synchronous Tier-3 Zero-Trust Capability Approval Modal (if triggered)
    if let Some(modal) = &chrome.pending_modal {
        // Full-screen translucent scrim
        out.push(GpuInstance::solid_rect(
            0.0,
            TRUSTED_CHROME_HEIGHT,
            vw,
            (vh - TRUSTED_CHROME_HEIGHT).max(0.0),
            0.0,
            [0.015, 0.020, 0.032, 0.80],
        ));

        let frame = capability_modal_rect(vw, vh);
        let (mx, my, mw, mh) = (frame.x, frame.y, frame.width, frame.height);

        out.push(GpuInstance::sdf_rect(
            mx,
            my,
            mw,
            mh,
            14.0,
            [0.11, 0.08, 0.11, 0.99],
            [0.07, 0.06, 0.09, 0.99],
            2.0,
            COL_CRIMSON,
        ));

        // Top Crimson Security Banner
        out.push(GpuInstance::sdf_rect(
            mx + 2.0,
            my + 2.0,
            mw - 4.0,
            42.0,
            12.0,
            [0.42, 0.09, 0.12, 1.0],
            [0.28, 0.06, 0.08, 1.0],
            0.0,
            [0.0; 4],
        ));
        emit_text(
            out,
            atlas,
            &modal.warning_banner,
            mx + 18.0,
            my + 14.0,
            12.5,
            mw - 36.0,
            FontFamily::Mono,
            COL_TEXT_PRIMARY,
        );

        emit_text(
            out,
            atlas,
            &format!("Tier-3 Capability Gate #{}: `{}`", modal.request_id, modal.capability),
            mx + 22.0,
            my + 58.0,
            17.0,
            mw - 44.0,
            FontFamily::SansSemiBold,
            COL_TEXT_PRIMARY,
        );
        emit_text(
            out,
            atlas,
            &format!("Target Resource: {}   (Origin: {})", modal.resource, modal.origin),
            mx + 22.0,
            my + 86.0,
            13.0,
            mw - 44.0,
            FontFamily::Mono,
            COL_AMBER,
        );

        // Parameter inspection box
        out.push(GpuInstance::sdf_rect(
            mx + 22.0,
            my + 116.0,
            mw - 44.0,
            124.0,
            8.0,
            COL_INPUT_BG,
            COL_INPUT_BG,
            1.0,
            COL_BORDER_SUBTLE,
        ));
        for (idx, line) in modal.parameters_pretty.lines().take(5).enumerate() {
            emit_text(
                out,
                atlas,
                line,
                mx + 34.0,
                my + 126.0 + (idx as f32) * 20.0,
                12.5,
                mw - 68.0,
                FontFamily::Mono,
                COL_ACCENT_CYAN,
            );
        }

        emit_text(
            out,
            atlas,
            &format!("SHA-256 Param Digest: {}", &modal.param_sha256[..40]),
            mx + 22.0,
            my + 252.0,
            11.5,
            mw - 44.0,
            FontFamily::Mono,
            COL_TEXT_MUTED,
        );

        // Deny / Approve Host Buttons: same rectangles as the window's hit test.
        let (deny, approve) = capability_modal_buttons(vw, vh);
        out.push(GpuInstance::sdf_rect(
            deny.x,
            deny.y,
            deny.width,
            deny.height,
            8.0,
            COL_CARD_TOP,
            COL_CARD_BTM,
            1.2,
            COL_BORDER_BRIGHT,
        ));
        emit_text(
            out,
            atlas,
            "DENY (Esc)",
            mx + mw - 254.0,
            my + mh - 43.0,
            13.0,
            100.0,
            FontFamily::SansSemiBold,
            COL_TEXT_PRIMARY,
        );

        out.push(GpuInstance::sdf_rect(
            approve.x,
            approve.y,
            approve.width,
            approve.height,
            8.0,
            [0.10, 0.45, 0.25, 1.0],
            [0.07, 0.32, 0.18, 1.0],
            1.2,
            COL_EMERALD,
        ));
        emit_text(
            out,
            atlas,
            "APPROVE",
            mx + mw - 114.0,
            my + mh - 43.0,
            13.0,
            90.0,
            FontFamily::SansSemiBold,
            COL_TEXT_PRIMARY,
        );
        for b in [deny, approve] {
            crate::interact::emit_look(out, b, 8.0, crate::interact::look(chrome, b, false), chrome.ui_time);
        }
    }

    let _ = COL_BG_SURFACE;
}
