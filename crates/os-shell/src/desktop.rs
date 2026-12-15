//! Native desktop window: `winit` + `wgpu` swapchain, HiDPI aware, with mouse and keyboard input,
//! the host AI command bar, and AI streams that run in the background so the window stays responsive.
//!
//! Controls:
//! - Click a `Button`, `Toggle`, `Checkbox`, `Select` (cycles its options) or a `Tabs` header.
//! - Click or drag a `Slider`.
//! - Drag, click or scroll in a `Canvas2D` that declares `on_drag`, `on_click` or `on_wheel`: the
//!   action receives `{x, y, dx, dy}` (drag), `{x, y}` (click) or `{x, y, delta}` (wheel, trackpad
//!   pinch included) in the canvas view units. Drags and wheel turns are sent once per frame.
//! - `@every <ms> = ...` timers run while the window is open, for animations and polling.
//! - `@source` reads run in the background. The host setup panel asks for missing `@input`
//!   values, secrets and files (drop a file on the window); Tab moves between its fields, Enter
//!   connects. Each new host needs one approval in the host modal.
//! - Click an `Input` or `CommandBar`, then type; Enter or Esc leaves the field.
//! - `Cmd+K` (or a click on the bar) focuses the host AI command bar. Enter evolves the workspace
//!   on screen; `Cmd+Enter` asks for a new workspace; Esc leaves the bar.
//! - `Cmd+Z` / `Cmd+Shift+Z` undo and redo state changes; `Cmd+S` saves the workspace source;
//!   `Cmd+V` pastes into the focused field; `Cmd+Q` or `Cmd+W` closes the window.
//! - The capability gate modal takes Approve or Deny clicks; Esc denies.

use crate::SliverRuntime;
use crate::sources::SourceManager;
use anyhow::Result;
use serde_json::Value;
use sliver_ai_bridge::{AiBridge, AiStreamPacket, ModelTier, TierChoice};
use sliver_host_core::{SetupFieldKind, UiEvent};
use crate::history::{History, TurnMode};
use crate::text_edit::{self, EditOp, UndoStack};
use sliver_renderer::{
    CanvasView, HOST_COMMAND_BAR_MIN_WIDTH, HitRegion, SliverFrameRenderer, TRUSTED_CHROME_HEIGHT,
    canvas_handler, capability_modal_buttons, history_button_rect, history_first_for_latest,
    history_geometry, history_width, host_command_bar_rect, setup_panel_geometry,
    BAR_TEXT_SIZE, INPUT_TEXT_SIZE, SETUP_TEXT_SIZE, char_index_at, command_bar_text_box,
    input_text_box, scroll_to_caret, setup_field_text_box,
};
use sliver_host_core::TextCursor;
use sliver_ui_dsl::{NodeId, PropValue, UiNode, WidgetKind};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::{ElementState, KeyEvent, MouseButton, WindowEvent},
    event::MouseScrollDelta,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    keyboard::{Key, ModifiersState, NamedKey},
    window::{CursorIcon, Fullscreen, Window, WindowAttributes, WindowId},
};

/// Longest error text shown in the command bar; the full error goes to stderr.
const MAX_STATUS_CHARS: usize = 160;
/// An automatic repair starts only after this pause in typing.
const TYPING_PAUSE: Duration = Duration::from_secs(2);

/// Events that the background AI task sends to the window's event loop.
#[derive(Debug)]
pub enum DesktopEvent {
    /// One packet of the AI answer, applied to the host as it arrives.
    Stream(AiStreamPacket),
    /// The AI stream ended: `Ok` when the model finished, `Err` with the error text otherwise.
    StreamDone(std::result::Result<(), String>),
    /// A `@source` read ended.
    SourceDone {
        name: String,
        fingerprint: String,
        result: std::result::Result<Value, String>,
    },
}

/// A prompt from the user, from its send to the version it makes (after its repair round).
struct PendingTurn {
    prompt: String,
    mode: TurnMode,
    /// The version the prompt changes (`None` for a new workspace).
    parent: Option<usize>,
    /// Index of the version on screen before the prompt, shown again if the turn fails.
    before: Option<usize>,
    started: Instant,
    repairs: u32,
}

/// A left-button press that started on a `Canvas2D`.
struct CanvasDrag {
    hit: HitRegion,
    /// Last cursor position, in canvas view units.
    last: (f32, f32),
    press_screen: (f32, f32),
    moved: bool,
    /// Movement not yet sent to the `on_drag` action, in canvas view units.
    pending: (f32, f32),
}

/// Native Cross-Platform Desktop / Borderless Fullscreen Kiosk Host (`winit` + `wgpu` Swapchain)
/// supporting Linux Wayland/X11, Windows Win32+DX12 Shell Launcher, and macOS Metal Kiosk.
/// The text field with the keyboard focus.
#[derive(Debug, Clone, PartialEq, Eq)]
enum FieldRef {
    Command,
    Setup(usize),
    Input(String),
}

pub struct DesktopKioskWindowApp {
    pub runtime: SliverRuntime,
    pub borderless_kiosk: bool,
    window: Option<Arc<Window>>,
    surface: Option<wgpu::Surface<'static>>,
    surface_config: Option<wgpu::SurfaceConfiguration>,
    renderer: Option<SliverFrameRenderer>,
    /// Cursor position in logical pixels, the unit of the layout and the hit regions.
    cursor_pos: (f32, f32),
    /// What the pointer is over: a redraw only when it changes, and the cursor it shows.
    hover: (String, CursorIcon),
    modifiers: ModifiersState,
    /// Slider under a held left button: cursor moves update its value.
    dragging_slider: Option<HitRegion>,
    canvas_drag: Option<CanvasDrag>,
    /// The canvas the user clicked in: it takes the wheel until the pointer leaves it, even when
    /// the page can scroll.
    canvas_engaged: Option<NodeId>,
    /// Wheel or pinch movement over a canvas, summed until the next frame: (canvas, x, y, delta).
    pending_wheel: Option<(HitRegion, f32, f32, f32)>,
    /// `@shader` name under a held left button, and the last cursor position.
    shader_drag: Option<(String, (f32, f32))>,
    /// A visible shader is animated: a frame is drawn about every 16 ms.
    shader_animating: bool,
    /// Frames in a row that took too long while a shader was animated.
    shader_slow_frames: u32,
    /// Animation stopped after slow frames; a click in a shader starts it again.
    shader_paused: bool,
    last_frame_at: Instant,
    /// hidden or covered window: frames wait for a drawable, not counted as slow
    occluded: bool,
    /// frames, worst and total time since the last log line
    shader_frame_stats: (u32, Duration, Duration, Instant),
    shader_pace: ShaderPace,
    probe_after_first_frame: bool,
    /// Per source: the read plan last printed, and whether its last read succeeded.
    source_log: BTreeMap<String, (String, bool)>,
    /// Next run of each `@every` timer, by action name.
    timer_due: BTreeMap<String, Instant>,
    /// Timers whose script failed: they stay stopped until the workspace changes.
    timer_failed: BTreeSet<String>,
    sources: SourceManager,
    opened_at: Instant,
    tokio: tokio::runtime::Handle,
    /// Present only when `new` ran outside a Tokio runtime; keeps the handle above alive.
    _owned_tokio: Option<tokio::runtime::Runtime>,
    proxy: Option<EventLoopProxy<DesktopEvent>>,
    stream_started: Option<Instant>,
    stream_route: String,
    /// Problems sent in the repair round now streaming; `None` for a request from the user.
    repairing: Option<usize>,
    /// rounds of the request on screen; `None` once it finished
    build: Option<crate::build::BuildLoop>,
    stream_tier: TierChoice,
    first_line_seen: bool,
    /// keys held down, given to the workspace as `$keys`
    held_keys: BTreeSet<String>,
    /// Sources the model already fixed in this window.
    source_fixes: std::collections::BTreeSet<String>,
    /// The repair round on loaded data already ran in this window.
    data_repair_done: bool,
    /// The stream running was asked in the command bar (its text is cleared when it ends).
    bar_prompt_pending: bool,
    /// Sources refused by their API whose repair waits (a stream runs, or the user types).
    source_repairs_waiting: std::collections::BTreeSet<String>,
    /// Data arrived and the repair round on it waits for the same reasons.
    data_repair_waiting: bool,
    /// The last key press, so an automatic repair waits for a pause in typing.
    last_key: Option<Instant>,
    /// Prompt sent to the AI as soon as the window exists (`sliver gui --prompt`).
    initial_prompt: Option<String>,
    /// One version per turn; the history column shows it.
    history: History,
    /// Wheel movement over the history column not yet turned into a card step.
    history_wheel: f32,
    /// The user closed the history column: it no longer opens by itself.
    history_closed: bool,
    /// The prompt in progress, recorded as a version when its stream (and repair) ends.
    turn: Option<PendingTurn>,
    /// The bar holds a prompt taken from a "New" card: Enter starts a new workspace.
    next_new: bool,
    field_undo: UndoStack,
    /// The left button went down in a text field: moving the mouse extends the selection.
    text_drag: bool,
    /// Time, place and count of the last click in a text field, for double and triple clicks.
    last_click: Option<(Instant, (f32, f32), u8)>,
}

impl DesktopKioskWindowApp {
    pub fn new(runtime: SliverRuntime, borderless_kiosk: bool) -> Self {
        // AI streams run as Tokio tasks. Inside `#[tokio::main]` they use its worker threads,
        // which keep running while winit holds the main thread.
        let (tokio, owned) = match tokio::runtime::Handle::try_current() {
            Ok(handle) => (handle, None),
            Err(_) => {
                let rt = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                    .expect("SLIVER desktop: cannot build the Tokio runtime for AI streams");
                (rt.handle().clone(), Some(rt))
            }
        };
        Self {
            runtime,
            borderless_kiosk,
            window: None,
            surface: None,
            surface_config: None,
            renderer: None,
            cursor_pos: (0.0, 0.0),
            hover: (String::new(), CursorIcon::Default),
            modifiers: ModifiersState::empty(),
            dragging_slider: None,
            canvas_drag: None,
            canvas_engaged: None,
            pending_wheel: None,
            shader_drag: None,
            shader_animating: false,
            shader_slow_frames: 0,
            shader_paused: false,
            last_frame_at: Instant::now(),
            occluded: false,
            shader_frame_stats: (0, Duration::ZERO, Duration::ZERO, Instant::now()),
            shader_pace: ShaderPace::default(),
            probe_after_first_frame: true,
            source_log: BTreeMap::new(),
            timer_due: BTreeMap::new(),
            timer_failed: BTreeSet::new(),
            sources: SourceManager::default(),
            opened_at: Instant::now(),
            tokio,
            _owned_tokio: owned,
            proxy: None,
            stream_started: None,
            stream_route: String::new(),
            repairing: None,
            build: None,
            stream_tier: TierChoice::Auto,
            first_line_seen: false,
            held_keys: BTreeSet::new(),
            source_fixes: Default::default(),
            data_repair_done: false,
            bar_prompt_pending: false,
            source_repairs_waiting: Default::default(),
            data_repair_waiting: false,
            last_key: None,
            initial_prompt: None,
            history: History::new(),
            history_wheel: 0.0,
            history_closed: false,
            field_undo: UndoStack::default(),
            text_drag: false,
            last_click: None,
            turn: None,
            next_new: false,
        }
    }

    /// Opens the window on a saved history (`sliver gui session.json`): the version that was on
    /// screen is loaded, and new turns are added to the same file.
    pub fn with_history(mut self, history: Option<History>) -> Self {
        if let Some(h) = history {
            if let Some(v) = h.current().or_else(|| h.latest()).cloned() {
                self.runtime.load_openui_document(&v.state);
                self.runtime.host.chrome.workspace_title = v.title.clone();
                self.refresh_suggestions();
            }
            self.history = h;
            if self.history.current.is_none() && !self.history.versions.is_empty() {
                self.history.current = Some(self.history.versions.len() - 1);
            }
        }
        self
    }

    /// Sends `prompt` to the AI when the window opens, so the lines appear as they stream.
    pub fn with_initial_prompt(mut self, prompt: Option<String>) -> Self {
        self.initial_prompt = prompt.filter(|p| !p.trim().is_empty());
        self
    }

    /// Opens the window and blocks until it closes. winit needs the main thread on macOS.
    pub fn run(mut self) -> Result<()> {
        let event_loop = EventLoop::<DesktopEvent>::with_user_event().build()?;
        self.proxy = Some(event_loop.create_proxy());
        event_loop.run_app(&mut self)?;
        Ok(())
    }

    fn request_redraw(&self) {
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }

    /// Keeps a visible shader animated, and stops the animation after slow frames: a shader the
    /// GPU cannot draw in time must not freeze the window.
    fn after_frame(&mut self, took: Duration) {
        let has_shader = self.renderer.as_ref().is_some_and(|r| !r.scene.shaders.is_empty());
        if has_shader && !self.shader_paused && !self.occluded {
            let (frames, worst, total, since) = &mut self.shader_frame_stats;
            *frames += 1;
            *worst = (*worst).max(took);
            *total += took;
            if since.elapsed() >= Duration::from_secs(10) {
                println!(
                    "SLIVER shader: {frames} frames in {:.0} s, {:.1} ms on average, {:.1} ms at worst",
                    since.elapsed().as_secs_f64(),
                    total.as_secs_f64() * 1000.0 / f64::from(*frames),
                    worst.as_secs_f64() * 1000.0
                );
                self.shader_frame_stats = (0, Duration::ZERO, Duration::ZERO, Instant::now());
            }
            self.adapt_shader_resolution(took);
            self.shader_slow_frames = if took > Duration::from_millis(150) { self.shader_slow_frames + 1 } else { 0 };
            if self.shader_slow_frames >= 4 {
                self.shader_paused = true;
                println!("SLIVER shader: animation paused, {} ms a frame", took.as_millis());
                self.set_alert("Shader paused: each frame took too long. Click it to start it again.".to_string(), 1);
            }
        }
        self.shader_animating = has_shader && !self.shader_paused && !self.occluded;
    }

    /// Dynamic resolution: fewer shader pixels while frames are slow, back up to the default when fast.
    fn adapt_shader_resolution(&mut self, took: Duration) {
        let Some(gpu) = self.renderer.as_mut().map(|r| &mut r.gpu) else {
            return;
        };
        let pace = &mut self.shader_pace;
        let ms = took.as_secs_f32() * 1000.0;
        pace.avg = if pace.since == 0 { ms } else { pace.avg * 0.8 + ms * 0.2 };
        pace.since += 1;
        let budget = gpu.shader_pixel_budget;
        let next = if ms > 120.0 || (pace.since >= 12 && pace.avg > 45.0) {
            (budget * 0.7).max(250_000.0)
        } else if pace.since >= 30 && pace.avg < 18.0 {
            (budget * 1.2).min(sliver_renderer::gpu::SHADER_PIXEL_BUDGET)
        } else {
            budget
        };
        if (next - budget).abs() > 1.0 {
            println!("SLIVER shader: resolution {:.2} Mpx at most ({:.0} ms a frame)", next / 1_000_000.0, pace.avg);
            gpu.shader_pixel_budget = next;
            pace.since = 0;
        }
    }

    fn scale_factor(&self) -> f64 {
        self.window.as_ref().map_or(1.0, |w| w.scale_factor())
    }

    fn all_problems(&mut self) -> Vec<String> {
        let mut problems = self.runtime.workspace_problems();
        let (vw, vh) = self.logical_viewport();
        if let Some(renderer) = self.renderer.as_mut() {
            problems.extend(self.runtime.shader_probe_problems(renderer, vw.max(1.0) as u32, vh.max(1.0) as u32));
        }
        problems
    }

    /// Viewport in logical pixels, as the layout sees it.
    /// The workspace area: the window under the command bar, less the history column.
    fn guest_viewport(&self) -> (u32, u32) {
        let (w, h) = self.logical_viewport();
        let history = sliver_renderer::layout::history_width(&self.runtime.host.chrome.history, w);
        ((w - history).max(1.0) as u32, h.max(1.0) as u32)
    }

    fn logical_viewport(&self) -> (f32, f32) {
        let scale = self.scale_factor() as f32;
        self.surface_config.as_ref().map_or((0.0, 0.0), |c| {
            (c.width as f32 / scale, c.height as f32 / scale)
        })
    }

    /// Runs one local UI event through the runtime. An error goes to the command bar status.
    fn dispatch(&mut self, event: UiEvent) {
        if let Err(e) = pollster::block_on(self.runtime.dispatch_event(event)) {
            eprintln!("SLIVER desktop: event failed: {e:#}");
            self.set_alert(format!("Action error: {e}"), 2);
        }
        self.request_redraw();
    }

    fn set_status(&mut self, text: String) {
        let mut status: String = text.chars().take(MAX_STATUS_CHARS).collect();
        if status.len() < text.len() {
            status.push('…');
        }
        self.runtime.host.chrome.command_status = status.replace('\n', " ");
        self.runtime.host.chrome.status_alert = 0;
    }

    /// A status the user must see: 1 a warning, 2 an error.
    fn set_alert(&mut self, text: String, level: u8) {
        self.set_status(text);
        self.runtime.host.chrome.status_alert = level;
    }

    fn unfocus(&mut self) {
        let chrome = &mut self.runtime.host.chrome;
        chrome.command_focused = false;
        chrome.focused_pointer = None;
        chrome.setup.focused = None;
        self.text_drag = false;
    }

    // ----------------------------------------------------------- text fields

    fn focused_field(&self) -> Option<FieldRef> {
        let chrome = &self.runtime.host.chrome;
        if let Some(i) = chrome.setup.focused {
            return Some(FieldRef::Setup(i));
        }
        if chrome.command_focused {
            return Some(FieldRef::Command);
        }
        chrome.focused_pointer.clone().map(FieldRef::Input)
    }

    fn field_value(&self, field: &FieldRef) -> String {
        let chrome = &self.runtime.host.chrome;
        match field {
            FieldRef::Command => chrome.command_input.clone(),
            FieldRef::Setup(i) => chrome.setup.fields.get(*i).map(|f| f.value.clone()).unwrap_or_default(),
            FieldRef::Input(pointer) => self.state_text(pointer),
        }
    }

    fn field_is_secret(&self, field: &FieldRef) -> bool {
        matches!(field, FieldRef::Setup(i) if self.runtime.host.chrome.setup.fields.get(*i).is_some_and(|f| f.kind == SetupFieldKind::Secret))
    }

    /// The text as drawn: a secret shows one dot per character.
    fn field_shown(&self, field: &FieldRef) -> String {
        let value = self.field_value(field);
        if self.field_is_secret(field) {
            "•".repeat(value.chars().count())
        } else {
            value
        }
    }

    fn set_field_value(&mut self, field: &FieldRef, value: String) {
        let chrome = &mut self.runtime.host.chrome;
        match field {
            FieldRef::Command => chrome.command_input = value,
            FieldRef::Setup(i) => {
                if let Some(f) = chrome.setup.fields.get_mut(*i) {
                    f.value = value;
                }
            }
            FieldRef::Input(pointer) => self.dispatch(UiEvent::InputChanged { pointer: pointer.clone(), value }),
        }
    }

    /// Left edge, width and text size of the field's text, as the scene draws it.
    fn field_text_box(&mut self, field: &FieldRef) -> Option<(f32, f32, f32)> {
        let (vw, vh) = self.logical_viewport();
        let chrome = &self.runtime.host.chrome;
        let renderer = self.renderer.as_mut()?;
        match field {
            FieldRef::Command => {
                let (x, w) = command_bar_text_box(chrome, &mut renderer.atlas, host_command_bar_rect(vw));
                Some((x, w, BAR_TEXT_SIZE))
            }
            FieldRef::Setup(i) => {
                let vw = vw - history_width(&chrome.history, vw);
                let g = setup_panel_geometry(vw, vh, chrome.setup.fields.len(), chrome.setup.errors.len());
                let (x, w) = setup_field_text_box(*g.fields.get(*i)?);
                Some((x, w, SETUP_TEXT_SIZE))
            }
            FieldRef::Input(pointer) => {
                let hit = renderer.layout.hit_regions.iter().rev().find(|h| {
                    matches!(h.kind, WidgetKind::Input | WidgetKind::CommandBar)
                        && h.bound_pointer.as_deref() == Some(pointer.as_str())
                })?;
                let (x, w) = input_text_box(hit.rect);
                Some((x, w, INPUT_TEXT_SIZE))
            }
        }
    }

    /// Moves the first shown character so the caret of the focused field stays in view.
    fn sync_field_scroll(&mut self) {
        let Some(field) = self.focused_field() else {
            return;
        };
        let Some((_, w, size)) = self.field_text_box(&field) else {
            return;
        };
        let shown = self.field_shown(&field);
        let n = shown.chars().count();
        let mut cur = self.runtime.host.chrome.edit;
        cur.caret = cur.caret.min(n);
        cur.anchor = cur.anchor.min(n);
        if let Some(r) = self.renderer.as_mut() {
            cur.first = scroll_to_caret(&mut r.atlas, &shown, cur.caret, cur.first, size, w);
        }
        self.runtime.host.chrome.edit = cur;
    }

    /// A field just got the focus: the caret goes to the end of its text, and its undo starts empty.
    fn field_focused(&mut self) {
        let n = self.focused_field().map_or(0, |f| self.field_value(&f).chars().count());
        self.runtime.host.chrome.edit = TextCursor::at(n);
        self.field_undo.clear();
        self.sync_field_scroll();
    }

    fn apply_edit(&mut self, op: EditOp) {
        let Some(field) = self.focused_field() else {
            return;
        };
        let moves_only = matches!(op, EditOp::Move(..) | EditOp::SelectAll | EditOp::Copy);
        if field == FieldRef::Command && self.runtime.host.chrome.stream_active && !moves_only {
            return;
        }
        let mut value = self.field_value(&field);
        let secret = self.field_is_secret(&field);
        let clipboard = if op == EditOp::Paste { clipboard_text() } else { None };
        let mut cur = self.runtime.host.chrome.edit;
        let out = text_edit::apply(&mut value, &mut cur, &op, &mut self.field_undo, clipboard, secret);
        self.runtime.host.chrome.edit = cur;
        if let Some(text) = out.copied {
            set_clipboard_text(&text);
        }
        if out.changed {
            self.set_field_value(&field, value);
        }
        self.sync_field_scroll();
        self.request_redraw();
    }

    /// A press at `cx` in the focused field: one click puts the caret, two select a word, three
    /// select everything; Shift extends the selection.
    /// `fresh`: the field got the focus with this click, and was drawn from its first character.
    fn click_in_field(&mut self, cx: f32, cy: f32, fresh: bool) {
        let Some(field) = self.focused_field() else {
            return;
        };
        if fresh {
            self.runtime.host.chrome.edit.first = 0;
        }
        let Some((x, _, size)) = self.field_text_box(&field) else {
            return;
        };
        let shown = self.field_shown(&field);
        let mut cur = self.runtime.host.chrome.edit;
        let Some(r) = self.renderer.as_mut() else {
            return;
        };
        let index = char_index_at(&mut r.atlas, &shown, cur.first, size, cx - x);
        let now = Instant::now();
        let count = match self.last_click {
            Some((t, (px, py), n)) if now.duration_since(t) < Duration::from_millis(450) && (px - cx).abs() < 5.0 && (py - cy).abs() < 5.0 => n % 3 + 1,
            _ => 1,
        };
        self.last_click = Some((now, (cx, cy), count));
        match count {
            1 if self.modifiers.shift_key() => cur.caret = index,
            1 => {
                cur.caret = index;
                cur.anchor = index;
            }
            2 => {
                let word = text_edit::word_at(&shown, index);
                cur.anchor = word.start;
                cur.caret = word.end;
            }
            _ => {
                cur.anchor = 0;
                cur.caret = shown.chars().count();
            }
        }
        self.runtime.host.chrome.edit = cur;
        self.text_drag = count == 1;
        self.sync_field_scroll();
        self.request_redraw();
    }

    fn drag_in_field(&mut self) {
        let Some(field) = self.focused_field() else {
            self.text_drag = false;
            return;
        };
        let Some((x, _, size)) = self.field_text_box(&field) else {
            return;
        };
        let shown = self.field_shown(&field);
        let first = self.runtime.host.chrome.edit.first;
        if let Some(r) = self.renderer.as_mut() {
            let index = char_index_at(&mut r.atlas, &shown, first, size, self.cursor_pos.0 - x);
            if index != self.runtime.host.chrome.edit.caret {
                self.runtime.host.chrome.edit.caret = index;
                self.sync_field_scroll();
                self.request_redraw();
            }
        }
    }

    /// The user answered the host modal: the broker records it, and a source waiting for that
    /// host starts or fails.
    fn decide_gate(&mut self, request_id: u64, approved: bool) {
        self.dispatch(UiEvent::CapabilityGateDecision {
            request_id,
            approved,
        });
        self.sources.on_gate_decision(request_id, approved);
        self.request_redraw();
    }

    // ---------------------------------------------------------- setup panel

    /// A click in the setup panel. Returns false when the click is outside it.
    fn on_setup_click(&mut self, cx: f32, cy: f32) -> bool {
        let setup = &self.runtime.host.chrome.setup;
        if !setup.is_visible() {
            return false;
        }
        let (vw, vh) = self.logical_viewport();
        let vw = vw - history_width(&self.runtime.host.chrome.history, vw);
        let g = setup_panel_geometry(vw, vh, setup.fields.len(), setup.errors.len());
        if !g.panel.contains(cx, cy) {
            return false;
        }
        if let Some(i) = g.fields.iter().position(|b| b.contains(cx, cy)) {
            let fresh = self.focused_field() != Some(FieldRef::Setup(i));
            if fresh {
                self.unfocus();
                self.runtime.host.chrome.setup.focused = Some(i);
                self.field_focused();
            }
            self.click_in_field(cx, cy, fresh);
        } else if let Some(i) = g.retry.iter().position(|b| b.contains(cx, cy)) {
            if let Some(e) = self.runtime.host.chrome.setup.errors.get(i).cloned() {
                self.on_source_error_button(&e);
            }
        } else if !setup.fields.is_empty() && g.connect.contains(cx, cy) {
            self.submit_setup();
        } else if g.later.contains(cx, cy) {
            self.sources.hide_panel(&mut self.runtime);
        }
        self.request_redraw();
        true
    }

    /// The button of a failed source: read again, ask for the host again, or let the AI fix the
    /// source's definition. A busy row ignores the click: its button already shows the work.
    fn on_source_error_button(&mut self, e: &sliver_host_core::SetupError) {
        use sliver_host_core::SetupErrorKind;
        if e.busy {
            return;
        }
        match e.kind {
            SetupErrorKind::Read => {
                println!("SLIVER sources: retry of {} asked", e.name);
                self.sources.retry(&self.runtime, &e.name);
            }
            SetupErrorKind::Refused => self.sources.allow_again(&e.name),
            SetupErrorKind::Definition => {
                if self.runtime.host.chrome.stream_active {
                    return;
                }
                let problems: Vec<String> = self
                    .runtime
                    .workspace_problems()
                    .into_iter()
                    .filter(|p| p.starts_with(&format!("`@source {}`", e.name)))
                    .collect();
                if problems.is_empty() {
                    self.set_alert(format!("{}: nothing the AI can fix was found", e.name), 1);
                    return;
                }
                for p in &problems {
                    println!("SLIVER desktop: source problem: {p}");
                }
                self.sources.start_fix(&e.name);
                if let Some(row) = self.runtime.host.chrome.setup.errors.iter_mut().find(|r| r.name == e.name) {
                    row.busy = true;
                }
                self.repairing = Some(problems.len());
                self.set_status(format!("The AI fixes the definition of {}…", e.name));
                self.start_stream(crate::repair_prompt(&problems), true);
            }
        }
        // the next loop turn starts the read or the modal, and the row shows it
        let _ = self.run_sources();
    }

    /// Stores what the user typed in the setup panel: plain values in the state, secrets in the
    /// host's scoped store, files in the source manager.
    fn submit_setup(&mut self) {
        let fields = std::mem::take(&mut self.runtime.host.chrome.setup.fields);
        let mut values = serde_json::Map::new();
        let mut kept = Vec::new();
        for mut field in fields {
            let value = field.value.trim().to_string();
            if value.is_empty() {
                kept.push(field);
                continue;
            }
            match field.kind {
                SetupFieldKind::Text => {
                    values.insert(field.key.clone(), Value::String(value));
                }
                SetupFieldKind::Secret => match self.sources.secret_host(&field.key).map(str::to_string) {
                    Some(host) if !host.is_empty() => {
                        self.runtime.host.source_secrets.set(&field.key, &host, value);
                    }
                    _ => {
                        self.set_status(format!("No host is known for the secret {}", field.key));
                        field.value.clear();
                        kept.push(field);
                    }
                },
                SetupFieldKind::File => {
                    let path = expand_home(&value);
                    if path.is_file() {
                        self.sources.set_file(&field.key, path);
                    } else {
                        self.set_status(format!("No file at {}", path.display()));
                        kept.push(field);
                    }
                }
            }
        }
        let setup = &mut self.runtime.host.chrome.setup;
        setup.fields = kept;
        setup.focused = None;
        self.runtime.set_host_values(values);
        self.request_redraw();
    }

    /// A file dropped on the window goes to the focused file field, or to the first one.
    fn on_file_dropped(&mut self, path: PathBuf) {
        let setup = &self.runtime.host.chrome.setup;
        let target = setup
            .focused
            .and_then(|i| setup.fields.get(i))
            .filter(|f| f.kind == SetupFieldKind::File)
            .or_else(|| setup.fields.iter().find(|f| f.kind == SetupFieldKind::File))
            .map(|f| f.key.clone());
        match target {
            Some(name) => {
                self.set_status(format!("Reading {} for {name}", path.display()));
                self.sources.set_file(&name, path);
                self.runtime.host.chrome.setup.focused = None;
            }
            None => self.set_status("This workspace does not ask for a file".to_string()),
        }
        self.request_redraw();
    }

    /// Plans the sources, starts the reads that are ready, and returns when to look again.
    fn run_sources(&mut self) -> Option<Instant> {
        if self.runtime.host.chrome.stream_active || self.window.is_none() {
            return None;
        }
        let (starts, next) = self.sources.tick(&mut self.runtime, Instant::now());
        if !starts.is_empty() {
            self.request_redraw();
        }
        for (name, fingerprint, read) in starts {
            let Some(proxy) = self.proxy.clone() else { break };
            // A source read every second would fill the log: only a new read plan is printed.
            let logged = self.source_log.entry(name.clone()).or_default();
            if logged.0 != fingerprint {
                println!("SLIVER sources: reading {name}: {read:?}");
                *logged = (fingerprint.clone(), false);
            }
            self.tokio.spawn(async move {
                let result = sliver_ai_bridge::sources::read_source(read).await;
                let _ = proxy.send_event(DesktopEvent::SourceDone {
                    name,
                    fingerprint,
                    result,
                });
            });
        }
        next
    }

    /// An automatic repair waits while the user types (it takes the keyboard focus) and while
    /// the command bar holds a prompt the user has not sent yet.
    fn user_is_typing(&self) -> bool {
        let chrome = &self.runtime.host.chrome;
        let recent_key = self.last_key.is_some_and(|t| t.elapsed() < TYPING_PAUSE);
        recent_key || (chrome.command_focused && !chrome.command_input.trim().is_empty())
    }

    /// Starts the repairs that waited, when nothing blocks them any more. Returns when to look
    /// again while one still waits for a pause in typing.
    fn run_waiting_repairs(&mut self) -> Option<Instant> {
        if self.source_repairs_waiting.is_empty() && !self.data_repair_waiting {
            return None;
        }
        if self.user_is_typing() || self.runtime.host.chrome.stream_active || self.repairing.is_some() {
            // A stream end or a key press wakes the loop; a typing pause needs a timed look.
            return Some(Instant::now() + Duration::from_millis(500));
        }
        let waiting: Vec<String> = self.source_repairs_waiting.iter().cloned().collect();
        for name in waiting {
            if self.repair_source(&name) {
                return None;
            }
        }
        if self.data_repair_waiting {
            self.repair_with_data();
        }
        None
    }

    /// The data arrived and parts of the interface fail on it (a column the model guessed wrong,
    /// a Date kept in the state): one repair round per window, without the data itself.
    fn repair_with_data(&mut self) {
        if self.data_repair_done || self.history.viewing_old().is_some() {
            self.data_repair_waiting = false;
            return;
        }
        if self.user_is_typing() || self.runtime.host.chrome.stream_active || self.repairing.is_some() {
            self.data_repair_waiting = true;
            return;
        }
        // A later read ends the wait for the other sources.
        self.data_repair_waiting = false;
        if !self.runtime.sources_settled() {
            return;
        }
        let problems = self.runtime.data_problems();
        if problems.is_empty() {
            return;
        }
        self.data_repair_done = true;
        for p in &problems {
            println!("SLIVER desktop: data problem: {p}");
        }
        self.repairing = Some(problems.len());
        self.set_status(format!(
            "The data arrived but {} part(s) of the interface fail on it: the AI fixes them…",
            problems.len()
        ));
        self.start_stream(crate::repair_prompt(&problems), true);
    }

    /// The API refused a request the workspace built: the model fixes the source once per window.
    /// Returns true when a repair stream started.
    fn repair_source(&mut self, name: &str) -> bool {
        // An older version on screen is for viewing: no automatic call to the AI.
        if self.history.viewing_old().is_some() {
            self.source_repairs_waiting.remove(name);
            return false;
        }
        if self.runtime.host.chrome.stream_active || self.user_is_typing() || self.repairing.is_some() {
            self.source_repairs_waiting.insert(name.to_string());
            return false;
        }
        self.source_repairs_waiting.remove(name);
        // Once per source, and three times per window at most (a repair can rename a source).
        if self.source_fixes.len() >= 3 || !self.source_fixes.insert(name.to_string()) {
            return false;
        }
        let problems: Vec<String> = self
            .runtime
            .source_problems()
            .into_iter()
            .filter(|p| p.starts_with(&format!("`@source {name}`")))
            .collect();
        if problems.is_empty() {
            self.source_fixes.remove(name);
            return false;
        }
        for p in &problems {
            println!("SLIVER desktop: source problem: {p}");
        }
        self.repairing = Some(problems.len());
        self.set_status(format!("The API refused the request of {name}: the AI fixes it…"));
        self.start_stream(crate::repair_prompt(&problems), true);
        true
    }

    fn node_of(&self, hit: &HitRegion) -> Option<&UiNode> {
        self.runtime.host.arena().nodes.get(hit.node_id)
    }

    fn state_text(&self, pointer: &str) -> String {
        match self.runtime.host.state.get(pointer) {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Null) | None => String::new(),
            Some(other) => other.to_string(),
        }
    }

    // ---------------------------------------------------------------- mouse

    fn on_left_press(&mut self) {
        let (cx, cy) = self.cursor_pos;
        let (vw, vh) = self.logical_viewport();

        // The capability gate modal blocks everything else until the user decides.
        if let Some(request_id) = self
            .runtime
            .host
            .chrome
            .pending_modal
            .as_ref()
            .map(|m| m.request_id)
        {
            let (deny, approve) = capability_modal_buttons(vw, vh);
            if deny.contains(cx, cy) || approve.contains(cx, cy) {
                self.decide_gate(request_id, approve.contains(cx, cy));
            }
            return;
        }

        let bar = host_command_bar_rect(vw);
        if bar.width >= HOST_COMMAND_BAR_MIN_WIDTH && bar.contains(cx, cy) {
            let chip = self.renderer.as_mut().and_then(|r| {
                let s = sliver_renderer::field::bar_suggestions(&self.runtime.host.chrome, &mut r.atlas, bar)?;
                s.chips.iter().find(|(b, _)| b.contains(cx, cy)).map(|(_, i)| *i)
            });
            if let Some(i) = chip {
                self.send_suggestion(i);
                return;
            }
            let fresh = self.focused_field() != Some(FieldRef::Command);
            self.focus_command_bar();
            self.click_in_field(cx, cy, fresh);
            return;
        }
        if bar.width >= HOST_COMMAND_BAR_MIN_WIDTH && history_button_rect(vw).contains(cx, cy) {
            self.toggle_history();
            return;
        }
        if self.on_history_click(cx, cy) {
            return;
        }

        if cy < TRUSTED_CHROME_HEIGHT {
            self.unfocus();
            self.request_redraw();
            return;
        }

        if self.on_setup_click(cx, cy) {
            return;
        }

        let hit = self.renderer.as_ref().and_then(|r| {
            r.layout
                .hit_regions
                .iter()
                .rev()
                .find(|h| h.rect.contains(cx, cy))
                .cloned()
        });
        let Some(hit) = hit else {
            self.unfocus();
            self.request_redraw();
            return;
        };

        if !matches!(hit.kind, WidgetKind::Input | WidgetKind::CommandBar) {
            self.unfocus();
        }
        if self.node_of(&hit).is_some_and(|n| sliver_renderer::interact::widget_disabled(n, &self.runtime.host.state)) {
            self.unfocus();
            self.request_redraw();
            return;
        }

        match hit.kind {
            WidgetKind::Input | WidgetKind::CommandBar => {
                let target = hit.bound_pointer.clone().map(FieldRef::Input);
                let fresh = target.is_some() && self.focused_field() != target;
                if fresh {
                    self.unfocus();
                    self.runtime.host.chrome.focused_pointer = hit.bound_pointer.clone();
                    self.field_focused();
                }
                self.click_in_field(cx, cy, fresh);
                self.request_redraw();
            }
            WidgetKind::Toggle | WidgetKind::Checkbox => {
                if let Some(pointer) = hit.bound_pointer.clone() {
                    self.dispatch(UiEvent::ToggleFlipped { pointer });
                }
            }
            WidgetKind::Slider => {
                self.apply_slider(&hit, cx);
                self.dragging_slider = Some(hit);
            }
            WidgetKind::Button => {
                if let Some(action_name) = hit.action_name.clone() {
                    self.dispatch(UiEvent::ActionInvoked {
                        action_name,
                        args: serde_json::json!({}),
                    });
                }
            }
            WidgetKind::Select => self.cycle_select(&hit),
            WidgetKind::Tabs => self.select_tab(&hit, cx, cy),
            WidgetKind::List => self.select_list_item(&hit, cy),
            WidgetKind::Shader => {
                self.canvas_engaged = Some(hit.node_id);
                if self.shader_paused {
                    self.shader_paused = false;
                    self.shader_slow_frames = 0;
                }
                if let Some(name) = self.shader_name_of(&hit) {
                    self.shader_pointer(&name, &hit, true);
                    self.shader_drag = Some((name, (cx, cy)));
                }
                self.request_redraw();
            }
            WidgetKind::Canvas2D => {
                self.canvas_engaged = Some(hit.node_id);
                let last = self.canvas_point(&hit, cx, cy);
                self.canvas_drag = Some(CanvasDrag {
                    hit,
                    last,
                    press_screen: (cx, cy),
                    moved: false,
                    pending: (0.0, 0.0),
                });
            }
            _ => self.request_redraw(),
        }
    }

    /// What the pointer is over, as a key and the cursor it shows. The key changes when the hovered
    /// control (or tab, or list row) changes, so the window redraws only then.
    fn hover_target(&mut self) -> (String, CursorIcon) {
        let Some((cx, cy)) = self.runtime.host.chrome.pointer else {
            return (String::new(), CursorIcon::Default);
        };
        let chip = self.chip_at(cx, cy);
        let chrome = &self.runtime.host.chrome;
        let (vw, vh) = self.logical_viewport();
        let pointer = |key: String| (key, CursorIcon::Pointer);
        if chrome.pending_modal.is_some() {
            let (deny, approve) = capability_modal_buttons(vw, vh);
            return match (deny.contains(cx, cy), approve.contains(cx, cy)) {
                (true, _) => pointer("modal-deny".into()),
                (_, true) => pointer("modal-approve".into()),
                _ => (String::new(), CursorIcon::Default),
            };
        }
        let bar = host_command_bar_rect(vw);
        if bar.width >= HOST_COMMAND_BAR_MIN_WIDTH && bar.contains(cx, cy) {
            if let Some(i) = chip {
                return pointer(format!("chip-{i}"));
            }
            return ("bar".into(), CursorIcon::Text);
        }
        if bar.width >= HOST_COMMAND_BAR_MIN_WIDTH && history_button_rect(vw).contains(cx, cy) {
            return pointer("history-button".into());
        }
        if let Some(g) = history_geometry(&chrome.history, vw, vh).filter(|g| g.panel.contains(cx, cy)) {
            if g.close.contains(cx, cy) {
                return pointer("history-close".into());
            }
            for (key, b) in [("history-restore", g.restore), ("history-latest", g.latest)] {
                if b.is_some_and(|b| b.contains(cx, cy)) {
                    return pointer(key.into());
                }
            }
            if let Some(c) = g.cards.iter().find(|c| c.card.contains(cx, cy)) {
                if c.rerun.contains(cx, cy) || c.edit.contains(cx, cy) {
                    let icon = if chrome.stream_active { CursorIcon::NotAllowed } else { CursorIcon::Pointer };
                    return (format!("history-card-{}-{}", c.index, c.rerun.contains(cx, cy)), icon);
                }
                return pointer(format!("history-card-{}", c.index));
            }
            return ("history".into(), CursorIcon::Default);
        }
        let setup = &chrome.setup;
        if setup.is_visible() {
            let w = vw - history_width(&chrome.history, vw);
            let g = setup_panel_geometry(w, vh, setup.fields.len(), setup.errors.len());
            if g.panel.contains(cx, cy) {
                if let Some(i) = g.fields.iter().position(|b| b.contains(cx, cy)) {
                    return (format!("setup-field-{i}"), CursorIcon::Text);
                }
                if let Some(i) = g.retry.iter().position(|b| b.contains(cx, cy)) {
                    let e = &setup.errors[i];
                    let blocked = e.busy
                        || (e.kind == sliver_host_core::SetupErrorKind::Definition && chrome.stream_active);
                    let icon = if blocked { CursorIcon::NotAllowed } else { CursorIcon::Pointer };
                    return (format!("setup-error-{i}-{}", e.busy), icon);
                }
                if g.later.contains(cx, cy) {
                    return pointer("setup-later".into());
                }
                if !setup.fields.is_empty() && g.connect.contains(cx, cy) {
                    return pointer("setup-connect".into());
                }
                return ("setup".into(), CursorIcon::Default);
            }
        }
        if cy < TRUSTED_CHROME_HEIGHT {
            return (String::new(), CursorIcon::Default);
        }
        let Some(hit) = self
            .renderer
            .as_ref()
            .and_then(|r| r.layout.hit_regions.iter().rev().find(|h| h.rect.contains(cx, cy)).cloned())
        else {
            return (String::new(), CursorIcon::Default);
        };
        let disabled = self
            .node_of(&hit)
            .is_some_and(|n| sliver_renderer::interact::widget_disabled(n, &self.runtime.host.state));
        let id = format!("{:?}", hit.node_id);
        if disabled {
            return (format!("w-{id}-off"), CursorIcon::NotAllowed);
        }
        match hit.kind {
            WidgetKind::Input | WidgetKind::CommandBar => (format!("w-{id}"), CursorIcon::Text),
            WidgetKind::Tabs => {
                let n = self
                    .node_of(&hit)
                    .and_then(|n| match n.args.first() {
                        Some(sliver_ui_dsl::PropValue::List(l)) => Some(l.len().max(1)),
                        _ => None,
                    })
                    .unwrap_or(1) as f32;
                let tab = ((cx - hit.rect.x - 4.0) / ((hit.rect.width - 8.0) / n)).floor();
                if cy <= hit.rect.y + 34.0 {
                    (format!("w-{id}-tab-{tab}"), CursorIcon::Pointer)
                } else {
                    (String::new(), CursorIcon::Default)
                }
            }
            WidgetKind::List => {
                let row = ((cy - hit.rect.y - 8.0) / 28.0).floor();
                (format!("w-{id}-row-{row}"), CursorIcon::Pointer)
            }
            WidgetKind::Shader | WidgetKind::Canvas2D => {
                let grabbing = self.shader_drag.is_some() || self.canvas_drag.is_some();
                (format!("w-{id}"), if grabbing { CursorIcon::Grabbing } else { CursorIcon::Grab })
            }
            _ => (format!("w-{id}"), CursorIcon::Pointer),
        }
    }

    /// Redraws when the hovered control changes, and sets the cursor it calls for.
    fn update_hover(&mut self) {
        let target = self.hover_target();
        if target == self.hover {
            return;
        }
        if target.1 != self.hover.1 {
            if let Some(w) = &self.window {
                w.set_cursor(target.1);
            }
        }
        self.hover = target;
        self.request_redraw();
    }

    fn chip_at(&mut self, cx: f32, cy: f32) -> Option<usize> {
        let (vw, _) = self.logical_viewport();
        let bar = host_command_bar_rect(vw);
        let renderer = self.renderer.as_mut()?;
        let s = sliver_renderer::field::bar_suggestions(&self.runtime.host.chrome, &mut renderer.atlas, bar)?;
        s.chips.iter().find(|(b, _)| b.contains(cx, cy)).map(|(_, i)| *i)
    }

    fn shader_name_of(&self, hit: &HitRegion) -> Option<String> {
        self.node_of(hit)
            .map(|n| sliver_renderer::shader::shader_name(n, &self.runtime.host.state))
            .filter(|n| !n.is_empty())
    }

    fn shader_hit(&self) -> Option<HitRegion> {
        let (cx, cy) = self.cursor_pos;
        self.renderer.as_ref().and_then(|r| {
            r.layout
                .hit_regions
                .iter()
                .rev()
                .find(|h| h.kind == WidgetKind::Shader && h.rect.contains(cx, cy))
                .cloned()
        })
    }

    /// Writes the cursor position (from the bottom left of the shader box) into the shader's input.
    fn shader_pointer(&mut self, name: &str, hit: &HitRegion, pressed: bool) {
        let (cx, cy) = self.cursor_pos;
        let p = self.runtime.host.chrome.shader_pointer.entry(name.to_string()).or_default();
        p.x = (cx - hit.rect.x).clamp(0.0, hit.rect.width);
        p.y = (hit.rect.y + hit.rect.height - cy).clamp(0.0, hit.rect.height);
        p.pressed = pressed;
    }

    fn on_shader_cursor_moved(&mut self) {
        let (cx, cy) = self.cursor_pos;
        if let Some((name, last)) = self.shader_drag.clone() {
            let p = self.runtime.host.chrome.shader_pointer.entry(name.clone()).or_default();
            p.drag_x += cx - last.0;
            p.drag_y -= cy - last.1;
            self.shader_drag = Some((name, (cx, cy)));
        }
        let Some(hit) = self.shader_hit() else {
            return;
        };
        if let Some(name) = self.shader_name_of(&hit) {
            let pressed = self.shader_drag.as_ref().is_some_and(|(n, _)| *n == name);
            self.shader_pointer(&name, &hit, pressed);
            if !self.shader_animating {
                self.request_redraw();
            }
        }
    }

    /// Wheel over a shader: zoom in its input. Same page rule as a canvas.
    fn on_shader_wheel(&mut self, delta: f32, force: bool) -> bool {
        let Some(hit) = self.shader_hit() else {
            return false;
        };
        if !force && self.page_overflow() > 0.0 && self.canvas_engaged != Some(hit.node_id) {
            return false;
        }
        let Some(name) = self.shader_name_of(&hit) else {
            return false;
        };
        let p = self.runtime.host.chrome.shader_pointer.entry(name).or_default();
        p.zoom = (p.zoom * (delta * 0.0025).exp()).clamp(0.02, 50.0);
        self.request_redraw();
        true
    }

    /// Cursor position in the view units of the canvas under `hit`.
    fn canvas_point(&self, hit: &HitRegion, cx: f32, cy: f32) -> (f32, f32) {
        self.node_of(hit).map_or((cx - hit.rect.x, cy - hit.rect.y), |node| {
            CanvasView::for_node(node, &self.runtime.host.state, hit.rect).to_view(cx, cy)
        })
    }

    fn canvas_action(&self, hit: &HitRegion, event: &str) -> Option<String> {
        self.node_of(hit).and_then(|n| canvas_handler(n, event))
    }

    fn on_canvas_cursor_moved(&mut self) {
        let (cx, cy) = self.cursor_pos;
        let Some(hit) = self.canvas_drag.as_ref().map(|d| d.hit.clone()) else {
            return;
        };
        let p = self.canvas_point(&hit, cx, cy);
        if let Some(drag) = self.canvas_drag.as_mut() {
            drag.pending.0 += p.0 - drag.last.0;
            drag.pending.1 += p.1 - drag.last.1;
            drag.last = p;
            let (px, py) = drag.press_screen;
            if (cx - px).abs() + (cy - py).abs() > 3.0 {
                drag.moved = true;
            }
        }
        self.request_redraw();
    }

    fn on_left_release(&mut self) {
        self.dragging_slider = None;
        self.text_drag = false;
        if let Some((name, _)) = self.shader_drag.take() {
            if let Some(p) = self.runtime.host.chrome.shader_pointer.get_mut(&name) {
                p.pressed = false;
            }
        }
        self.flush_canvas_input();
        let Some(drag) = self.canvas_drag.take() else {
            return;
        };
        if drag.moved {
            return;
        }
        if let Some(action_name) = self.canvas_action(&drag.hit, "click") {
            let (x, y) = drag.last;
            self.dispatch(UiEvent::ActionInvoked {
                action_name,
                args: serde_json::json!({ "x": x, "y": y }),
            });
        }
    }

    /// Wheel and pinch over a canvas with an `on_wheel` action. `delta` > 0 means zoom in.
    /// Returns false when the canvas leaves the wheel to the page: a page that scrolls keeps the
    /// wheel until the user clicks in the canvas. A pinch (`force`) always goes to the canvas.
    fn on_canvas_wheel(&mut self, delta: f32, force: bool) -> bool {
        let (cx, cy) = self.cursor_pos;
        let hit = self.renderer.as_ref().and_then(|r| {
            r.layout
                .hit_regions
                .iter()
                .rev()
                .find(|h| h.kind == WidgetKind::Canvas2D && h.rect.contains(cx, cy))
                .cloned()
        });
        let Some(hit) = hit else {
            return false;
        };
        if self.canvas_action(&hit, "wheel").is_none() {
            return false;
        }
        if !force && self.page_overflow() > 0.0 && self.canvas_engaged != Some(hit.node_id) {
            return false;
        }
        let (x, y) = self.canvas_point(&hit, cx, cy);
        let sum = self.pending_wheel.take().map_or(0.0, |w| w.3) + delta;
        self.pending_wheel = Some((hit, x, y, sum));
        self.request_redraw();
        true
    }

    fn page_overflow(&self) -> f32 {
        self.renderer.as_ref().map_or(0.0, |r| r.layout.overflow())
    }

    /// Scrolls the workspace by `dy` pixels (positive: towards the top of the page).
    fn scroll_page(&mut self, dy: f32) -> bool {
        let max = self.page_overflow();
        let chrome = &mut self.runtime.host.chrome;
        let next = (chrome.scroll_y - dy).clamp(0.0, max);
        if (next - chrome.scroll_y).abs() < 0.01 {
            return false;
        }
        chrome.scroll_y = next;
        self.request_redraw();
        true
    }

    /// Sends the drag and wheel movement gathered since the last frame, as one action call each.
    fn flush_canvas_input(&mut self) {
        let drag = self.canvas_drag.as_mut().and_then(|d| {
            let (dx, dy) = std::mem::take(&mut d.pending);
            (dx != 0.0 || dy != 0.0).then(|| (d.hit.clone(), d.last, dx, dy))
        });
        if let Some((hit, (x, y), dx, dy)) = drag {
            if let Some(name) = self.canvas_action(&hit, "drag") {
                let args = serde_json::json!({ "x": x, "y": y, "dx": dx, "dy": dy });
                self.run_transient(&name, &args);
            }
        }
        if let Some((hit, x, y, delta)) = self.pending_wheel.take() {
            if let Some(name) = self.canvas_action(&hit, "wheel") {
                let args = serde_json::json!({ "x": x, "y": y, "delta": delta });
                self.run_transient(&name, &args);
            }
        }
    }

    /// Runs a drag, wheel or timer action without an undo step; an error goes to the status line.
    fn run_transient(&mut self, name: &str, args: &Value) -> bool {
        match self.runtime.run_transient_action(name, args) {
            Ok(_) => true,
            Err(e) => {
                eprintln!("SLIVER desktop: action {name} failed: {e:#}");
                self.set_alert(format!("Action {name} failed: {e}"), 2);
                false
            }
        }
    }

    /// Runs the `@every` timers that are due and returns when the next one is.
    fn run_due_timers(&mut self) -> Option<Instant> {
        let timers = self.runtime.host.arena().timers.clone();
        self.timer_due.retain(|name, _| timers.contains_key(name));
        if timers.is_empty() || self.window.is_none() || self.runtime.host.chrome.pending_modal.is_some() {
            return None;
        }
        let now = Instant::now();
        let mut fired = false;
        let mut next: Option<Instant> = None;
        for (name, &ms) in &timers {
            if self.timer_failed.contains(name) {
                continue;
            }
            let period = Duration::from_millis(ms);
            // A new timer runs at once: a clock shows the time from the first frame, not 1970.
            let due = *self.timer_due.entry(name.clone()).or_insert(now);
            let due = if due <= now {
                let args = serde_json::json!({
                    "dt": ms as f64 / 1000.0,
                    "t": self.opened_at.elapsed().as_secs_f64(),
                });
                if !self.run_transient(name, &args) {
                    self.timer_failed.insert(name.clone());
                    continue;
                }
                fired = true;
                // Skip the missed runs after a stall instead of running them back to back.
                let after = (due + period).max(now + period / 2);
                self.timer_due.insert(name.clone(), after);
                after
            } else {
                due
            };
            next = Some(next.map_or(due, |n| n.min(due)));
        }
        if fired {
            self.request_redraw();
        }
        next
    }

    /// Runs the `on_select` action of a `List` with the clicked item, using the row geometry the
    /// scene draws (first row at `y + 8`, rows 28 px high).
    fn select_list_item(&mut self, hit: &HitRegion, cy: f32) {
        let Some(action_name) = hit.action_name.clone() else {
            return;
        };
        let rel = cy - hit.rect.y - 8.0;
        if rel < 0.0 {
            return;
        }
        let index = (rel / 28.0).floor() as usize;
        let item = self
            .node_of(hit)
            .and_then(|n| n.args.first())
            .map(|p| self.runtime.host.state.resolve_prop(p))
            .and_then(|items| items.as_array().and_then(|a| a.get(index)).cloned());
        if let Some(item) = item {
            self.dispatch(UiEvent::ActionInvoked {
                action_name,
                args: item,
            });
        }
    }

    /// Sets the slider value from the cursor x, with the track geometry and range the scene draws.
    fn apply_slider(&mut self, hit: &HitRegion, cx: f32) {
        let Some(pointer) = hit.bound_pointer.clone() else {
            return;
        };
        let Some(node) = self.node_of(hit) else {
            return;
        };
        let value = slider_value_at(node, hit, cx);
        self.dispatch(UiEvent::SliderChanged { pointer, value });
    }

    /// A click on a `Select` moves to its next option, and wraps after the last one.
    fn cycle_select(&mut self, hit: &HitRegion) {
        let Some(pointer) = hit.bound_pointer.clone() else {
            return;
        };
        // Options may be a literal list or a `$pointer` to one (`options: $filters`).
        let options: Vec<String> = match self
            .node_of(hit)
            .and_then(|n| n.args.get(1))
            .map(|p| self.runtime.host.state.resolve_prop(p))
        {
            Some(Value::Array(items)) => items
                .iter()
                .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string))
                .collect(),
            _ => Vec::new(),
        };
        if options.is_empty() {
            return;
        }
        let current = self.state_text(&pointer);
        let next = options
            .iter()
            .position(|o| *o == current)
            .map_or(0, |i| (i + 1) % options.len());
        self.dispatch(UiEvent::SelectChanged {
            pointer,
            selected: options[next].clone(),
        });
    }

    /// A click in the tab header row selects the tab under the cursor, as the scene lays them out.
    fn select_tab(&mut self, hit: &HitRegion, cx: f32, cy: f32) {
        if cy > hit.rect.y + 34.0 {
            return;
        }
        let Some(node) = self.node_of(hit) else {
            return;
        };
        let labels = match node.args.first() {
            Some(PropValue::List(labels)) if !labels.is_empty() => labels.clone(),
            _ => return,
        };
        let tab_w = (hit.rect.width - 8.0) / labels.len() as f32;
        let index = (((cx - hit.rect.x - 4.0) / tab_w).floor().max(0.0) as usize).min(labels.len() - 1);
        let Some(pointer) = node
            .named_or_arg("active", 2)
            .and_then(PropValue::as_state_pointer)
            .map(str::to_string)
        else {
            // Without an `active: $ptr` binding the tab bar has no state to change.
            return;
        };
        // Keep the type the state already uses: a label stays a label, an index stays an index.
        if matches!(self.runtime.host.state.get(&pointer), Some(Value::String(_))) {
            let label = self.runtime.host.state.resolve_text(&labels[index]);
            self.dispatch(UiEvent::SelectChanged {
                pointer,
                selected: label,
            });
        } else {
            self.dispatch(UiEvent::TabSelected {
                node_id: Some(hit.node_id),
                tab_index: index,
                pointer: Some(pointer),
            });
        }
    }

    // ------------------------------------------------------------- keyboard

    fn focus_command_bar(&mut self) {
        let before = self.focused_field();
        let chrome = &mut self.runtime.host.chrome;
        chrome.focused_pointer = None;
        chrome.setup.focused = None;
        chrome.command_focused = true;
        if before != Some(FieldRef::Command) {
            self.field_focused();
        }
        self.request_redraw();
    }

    fn on_key(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) {
        self.last_key = Some(Instant::now());
        let command = self.modifiers.super_key() || self.modifiers.control_key();
        let shift = self.modifiers.shift_key();

        if command {
            if let Key::Character(c) = &event.logical_key {
                match c.to_lowercase().as_str() {
                    "k" => self.focus_command_bar(),
                    "q" | "w" => {
                        println!("SLIVER desktop: closed with Cmd+{}", c.to_uppercase());
                        event_loop.exit();
                    }
                    "s" => self.save_workspace(),
                    "a" | "c" | "x" | "v" | "z" if self.text_focused() => {
                        if let Some(op) = text_edit::key_op(&event.logical_key, None, true, false, shift) {
                            self.apply_edit(op);
                        }
                    }
                    "z" => self.dispatch(if shift { UiEvent::Redo } else { UiEvent::Undo }),
                    // Versions: previous, next, and the history column.
                    "[" => self.step_version(-1),
                    "]" => self.step_version(1),
                    "y" => self.toggle_history(),
                    _ => {}
                }
                return;
            }
            // Cmd+Option+Left/Right: the same as Cmd+[ and Cmd+], for keyboards without brackets.
            if self.modifiers.alt_key() {
                match &event.logical_key {
                    Key::Named(NamedKey::ArrowLeft) => return self.step_version(-1),
                    Key::Named(NamedKey::ArrowRight) => return self.step_version(1),
                    _ => {}
                }
            }
        }

        match &event.logical_key {
            Key::Named(key @ (NamedKey::PageDown | NamedKey::PageUp | NamedKey::Home | NamedKey::End))
                if !self.text_focused() =>
            {
                let page = (self.logical_viewport().1 - TRUSTED_CHROME_HEIGHT).max(100.0) * 0.85;
                let dy = match key {
                    NamedKey::PageDown => -page,
                    NamedKey::PageUp => page,
                    NamedKey::Home => f32::MAX / 4.0,
                    _ => -f32::MAX / 4.0,
                };
                self.scroll_page(dy);
            }
            Key::Named(NamedKey::Escape) => {
                if self.runtime.host.chrome.stream_active {
                    if let Some(b) = self.build.as_mut().filter(|b| b.round < b.cap) {
                        b.stop();
                        eprintln!("SLIVER build: Esc, no round after this one");
                        self.set_status("Stopping after this round".to_string());
                    }
                }
                if let Some(request_id) = self
                    .runtime
                    .host
                    .chrome
                    .pending_modal
                    .as_ref()
                    .map(|m| m.request_id)
                {
                    self.decide_gate(request_id, false);
                } else {
                    if std::mem::take(&mut self.next_new) {
                        self.refresh_target_label();
                    }
                    self.unfocus();
                    self.request_redraw();
                }
            }
            Key::Named(NamedKey::Enter) => {
                if self.runtime.host.chrome.setup.focused.is_some() {
                    self.submit_setup();
                } else if self.runtime.host.chrome.command_focused {
                    // Enter evolves the workspace on screen; Cmd+Enter starts a new one.
                    self.submit_prompt(!command);
                } else {
                    self.unfocus();
                    self.request_redraw();
                }
            }
            Key::Named(NamedKey::Tab) => {
                let setup = &mut self.runtime.host.chrome.setup;
                match setup.focused {
                    Some(i) if !setup.fields.is_empty() => {
                        let n = setup.fields.len();
                        setup.focused = Some(if shift { (i + n - 1) % n } else { (i + 1) % n });
                    }
                    _ => self.unfocus(),
                }
                if self.text_focused() {
                    self.field_focused();
                }
                self.request_redraw();
            }
            key => {
                if self.text_focused() {
                    let text = event.text.as_ref().map(|t| t.as_str());
                    if let Some(op) = text_edit::key_op(key, text, command, self.modifiers.alt_key(), shift) {
                        self.apply_edit(op);
                    }
                }
            }
        }
    }

    /// Keys the workspace reads through `$keys`: held while down, cleared on focus loss.
    fn track_game_key(&mut self, event: &KeyEvent) {
        let pressed = event.state == ElementState::Pressed;
        let command = self.modifiers.super_key() || self.modifiers.control_key();
        if pressed && (self.text_focused() || command || event.repeat) {
            return;
        }
        if self.held_keys.is_empty() && !self.runtime.host.arena().statements.iter().any(|s| s.contains("$keys")) {
            return;
        }
        let Some(name) = game_key_name(&event.logical_key) else {
            return;
        };
        let changed = if pressed { self.held_keys.insert(name) } else { self.held_keys.remove(&name) };
        if changed {
            self.push_keys();
        }
    }

    fn push_keys(&mut self) {
        let held: serde_json::Map<String, Value> = self.held_keys.iter().map(|k| (k.clone(), Value::Bool(true))).collect();
        let mut m = serde_json::Map::new();
        m.insert("keys".to_string(), Value::Object(held));
        self.runtime.set_host_values(m);
        self.request_redraw();
    }

    fn text_focused(&self) -> bool {
        let chrome = &self.runtime.host.chrome;
        chrome.command_focused || chrome.focused_pointer.is_some() || chrome.setup.focused.is_some()
    }


    // ------------------------------------------------------------ AI stream

    /// Sends the command bar text to the model in a background task. With `evolve`, the model
    /// receives the workspace on screen and changes it; otherwise it starts a new workspace.
    fn submit_prompt(&mut self, evolve: bool) {
        if self.runtime.host.chrome.stream_active {
            return;
        }
        let prompt = self.runtime.host.chrome.command_input.trim().to_string();
        if prompt.is_empty() {
            return;
        }
        // A prompt taken from a "New" card starts a new workspace, as Cmd+Enter does.
        let force_new = std::mem::take(&mut self.next_new);
        let has_root = self.runtime.host.arena().root.is_some();
        if has_root && (!evolve || force_new) {
            let why = if force_new { "prompt taken from a New card" } else { "Cmd or Ctrl held with Enter" };
            println!("SLIVER desktop: new workspace ({why})");
        }
        let evolve = evolve && !force_new && has_root;
        self.repairing = None;
        self.bar_prompt_pending = true;
        self.turn = Some(PendingTurn {
            prompt: prompt.clone(),
            mode: if evolve { TurnMode::Edit } else { TurnMode::New },
            parent: if evolve { self.history.current().map(|v| v.n) } else { None },
            before: self.history.current,
            started: Instant::now(),
            repairs: 0,
        });
        let deep = self.runtime.ai.auto_tier(&self.runtime.host, &prompt, evolve) == ModelTier::Deep;
        let lp = crate::build::BuildLoop::new(&prompt, deep);
        self.stream_tier = lp.first_tier();
        let first = lp.first_prompt();
        if lp.in_draft() {
            println!("SLIVER desktop: deep request: a fast draft first, then the full version");
        }
        self.build = Some(lp);
        let chrome = &mut self.runtime.host.chrome;
        chrome.suggestions.clear();
        chrome.ask.clear();
        // a turn that does not re-emit `@meta` must not show the follow-ups of the version before
        let meta = &mut self.runtime.host.parser.arena.meta;
        meta.next.clear();
        meta.ask = None;
        self.start_stream(first, evolve);
    }

    /// The follow-ups and the question of the version on screen, from its `@meta`.
    fn refresh_suggestions(&mut self) {
        let meta = self.runtime.host.arena().meta.clone();
        let chrome = &mut self.runtime.host.chrome;
        chrome.suggestions = meta.next;
        chrome.ask = meta.ask.unwrap_or_default();
    }

    /// A follow-up button in the bar: sent as an edit of the version on screen.
    fn send_suggestion(&mut self, index: usize) {
        let Some(text) = self.runtime.host.chrome.suggestions.get(index).cloned() else {
            return;
        };
        println!("SLIVER desktop: follow-up chosen: {text}");
        self.runtime.host.chrome.command_input = text;
        self.submit_prompt(true);
    }

    fn start_stream(&mut self, prompt: String, evolve: bool) {
        let Some(proxy) = self.proxy.clone() else {
            return;
        };

        if !evolve {
            self.runtime.host.chrome.scroll_y = 0.0;
            self.canvas_engaged = None;
            // An empty document drops the current tree, so the router sees no workspace to evolve.
            self.runtime.host.state = sliver_host_core::ReactiveStateStore::new();
            self.runtime.load_openui_document("");
            self.history.detach();
            self.refresh_history();
        }

        // an automatic round leaves the field the user types in alone
        if self.repairing.is_none() {
            self.unfocus();
        }
        let chrome = &mut self.runtime.host.chrome;
        chrome.stream_lines = 0;
        chrome.command_status.clear();
        chrome.status_alert = 0;

        let (gw, gh) = self.guest_viewport();
        let screen = (evolve && self.runtime.host.arena().root.is_some()).then(|| self.runtime.screen_digest(gw, gh).text());
        let mut job = self
            .runtime
            .ai
            .prepare_stream(&mut self.runtime.host, &prompt, std::mem::take(&mut self.stream_tier));
        let image = self.runtime.next_image.take();
        if job.existing_dsl.is_some() {
            job.screen = screen;
            job.image = image;
        }
        self.stream_route = format!("{} :: {}", job.route.provider.name(), job.route.model_id);
        self.stream_started = Some(Instant::now());
        self.first_line_seen = false;
        self.runtime.host.chrome.stream_secs = 0.0;
        self.runtime.host.chrome.stream_thought.clear();
        self.runtime.host.chrome.stream_round = match (&self.repairing, &self.build) {
            (_, Some(b)) if self.repairing.is_some() || b.in_draft() => b.label(),
            (Some(_), None) => "Repair".to_string(),
            _ => String::new(),
        };
        match (self.repairing, self.runtime.host.chrome.stream_round.as_str()) {
            (Some(_), round) if !round.is_empty() && round != "Repair" => {
                println!("SLIVER desktop: {round} with {}", self.stream_route)
            }
            (Some(n), _) => println!("SLIVER desktop: repair round for {n} problem(s) with {}", self.stream_route),
            (None, _) => println!("SLIVER desktop: streaming \"{prompt}\" with {}", self.stream_route),
        }

        self.tokio.spawn(async move {
            let (tx, mut rx) = mpsc::channel::<AiStreamPacket>(64);
            // The producer and the forwarder run together, so the bounded channel never stalls.
            // When the window closes, `send_event` fails, `rx` drops, and the producer stops.
            let forward = async {
                while let Some(pkt) = rx.recv().await {
                    if proxy.send_event(DesktopEvent::Stream(pkt)).is_err() {
                        break;
                    }
                }
            };
            let (result, ()) = tokio::join!(job.run(tx), forward);
            let _ = proxy.send_event(DesktopEvent::StreamDone(
                result.map_err(|e| format!("{e:#}")),
            ));
        });
        self.request_redraw();
    }

    fn on_stream_packet(&mut self, pkt: AiStreamPacket) {
        match &pkt {
            AiStreamPacket::Started { provider, model, .. } => {
                self.stream_route = format!("{provider} :: {model}");
            }
            AiStreamPacket::Retry { failed, reason, next } => {
                println!("SLIVER desktop: {failed} failed ({reason}), trying {next}");
                self.set_alert(format!("{failed}: {reason} · trying {next}"), 1);
                self.request_redraw();
            }
            AiStreamPacket::Thinking { chunk } => {
                let thought = &mut self.runtime.host.chrome.stream_thought;
                for c in chunk.chars() {
                    let c = if c.is_whitespace() { ' ' } else { c };
                    if !(c == ' ' && thought.ends_with(' ')) {
                        thought.push(c);
                    }
                }
                if thought.len() > 600 {
                    let cut = thought.char_indices().map(|(i, _)| i).find(|&i| i >= thought.len() - 400).unwrap_or(0);
                    thought.drain(..cut);
                }
                return;
            }
            _ => {}
        }
        let committed = AiBridge::apply_stream_packet(&mut self.runtime.host, pkt);
        // `Finished` clears `stream_active`; the bar keeps the progress until `StreamDone`.
        self.runtime.host.chrome.stream_active = true;
        if committed > 0 {
            if !std::mem::replace(&mut self.first_line_seen, true) {
                let secs = self.stream_started.map_or(0.0, |t| t.elapsed().as_secs_f64());
                println!("SLIVER desktop: first line on screen after {secs:.1} s");
            }
            self.runtime.ensure_host_keys();
            self.runtime.host.chrome.stream_lines += committed;
            self.runtime.sandbox.evaluate_all_computes(&mut self.runtime.host);
            self.request_redraw();
        }
    }

    fn on_stream_done(&mut self, result: std::result::Result<(), String>) {
        let tail = self.runtime.host.finalize_stream().len();
        self.runtime.host.chrome.stream_lines += tail;
        self.runtime.heal_state_lines();
        self.runtime.ensure_host_keys();
        self.runtime.sandbox.evaluate_all_computes(&mut self.runtime.host);
        self.runtime.host.chrome.stream_active = false;
        self.timer_failed.clear();
        self.timer_due.clear();
        self.sources.reset_runs();

        let lines = self.runtime.host.chrome.stream_lines;
        let secs = self
            .stream_started
            .take()
            .map_or(0.0, |t| t.elapsed().as_secs_f64());
        let done_said = std::mem::take(&mut self.runtime.host.parser.arena.done_said);
        if result.is_ok() && (lines > 0 || self.repairing.is_some() || done_said) {
            if let Some(prompt) = self.next_build_round(done_said) {
                if let Some(turn) = &mut self.turn {
                    turn.repairs += 1;
                }
                let label = self.build.as_ref().map_or_else(|| "Round 1".to_string(), |b| b.label());
                self.set_status(format!("{label}: improving with what the host saw (Esc stops after it)…"));
                self.start_stream(prompt, true);
                return;
            }
        }
        match result {
            Ok(()) if lines > 0 || self.repairing.is_some() || done_said => {
                println!("SLIVER desktop: {lines} lines in {secs:.1} s with {}", self.stream_route);
                self.repairing = None;
                // Every generation is kept: the file holds the latest version of the workspace.
                let saved = match self.runtime.save_workspace() {
                    Ok(path) => {
                        println!("SLIVER desktop: saved {}", path.display());
                        format!(" · saved to {}", path.display())
                    }
                    Err(e) => format!(" · save failed: {e}"),
                };
                self.set_status(format!(
                    "Done: {lines} lines in {secs:.1} s with {}{saved}",
                    self.stream_route
                ));
                // Only a prompt typed in the bar is used up; an automatic repair leaves the bar alone.
                if std::mem::take(&mut self.bar_prompt_pending) {
                    self.runtime.host.chrome.command_input.clear();
                }
                self.record_turn_end();
            }
            Ok(()) => {
                let from_bar = std::mem::take(&mut self.bar_prompt_pending);
                self.set_alert(
                    format!("The model answered without OpenUI lines ({})", self.stream_route),
                    2,
                );
                self.turn_failed(false);
                if from_bar {
                    self.focus_command_bar();
                }
            }
            Err(e) => {
                let from_bar = std::mem::take(&mut self.bar_prompt_pending);
                eprintln!("SLIVER desktop: AI stream failed: {e}");
                self.set_alert(format!("AI error: {e}"), 2);
                let was_repair = self.repairing.take().is_some();
                // a round cut in the middle: the best complete version comes back
                if let Some(src) = self.build.take().filter(|_| was_repair).and_then(|b| b.best_source().map(str::to_string)) {
                    self.runtime.host.state = sliver_host_core::ReactiveStateStore::new();
                    self.runtime.load_openui_document(&src);
                }
                if was_repair && self.turn.is_some() {
                    // The prompt's own answer arrived; only its repair failed: keep the answer.
                    self.record_turn_end();
                } else {
                    self.turn_failed(lines > 0);
                }
                // The prompt stays in the bar with the focus, so Enter sends it again.
                if from_bar && !was_repair {
                    self.focus_command_bar();
                }
            }
        }

        if let Some(w) = &self.window {
            w.set_title(&self.runtime.host.chrome.workspace_title);
        }
        self.request_redraw();
    }

    /// Plays the version on screen and decides on the next round. `None`: the request is finished.
    fn next_build_round(&mut self, done_said: bool) -> Option<String> {
        let mut lp = self.build.take()?;
        let (vw, vh) = self.logical_viewport();
        let pixels = match self.renderer.as_mut() {
            Some(r) => self.runtime.shader_probe(r, vw.max(1.0) as u32, vh.max(1.0) as u32),
            None => Some(Vec::new()),
        };
        let (gw, gh) = self.guest_viewport();
        let report = crate::build::report(&self.runtime, (gw, gh), pixels, |played| {
            self.renderer.as_mut().and_then(|r| played.shader_probe(r, vw.max(1.0) as u32, vh.max(1.0) as u32))
        });
        for p in report.play.failures.iter().chain(&report.problems) {
            println!("SLIVER desktop: problem: {p}");
        }
        let source = self.runtime.host.arena().canonical_source();
        let goals = self.runtime.host.arena().meta.goals.clone();
        match lp.after(&source, &goals, &report, done_said) {
            crate::build::Step::Round(prompt) => {
                // a shader that does not compile draws nothing worth a picture
                if self.runtime.image_allowed() && !report.problems.iter().any(|p| p.contains("does not compile")) {
                    let (w, h) = self.logical_viewport();
                    if let Some(r) = self.renderer.as_mut() {
                        self.runtime.next_image = self.runtime.snapshot_png(r, w.max(1.0) as u32, h.max(1.0) as u32);
                    }
                }
                self.repairing = Some(report.score());
                self.stream_tier = lp.next_tier;
                self.build = Some(lp);
                Some(prompt)
            }
            crate::build::Step::Finish { revert } => {
                if let Some(src) = revert {
                    eprintln!("SLIVER build: an earlier round scored better, it comes back");
                    self.runtime.host.state = sliver_host_core::ReactiveStateStore::new();
                    self.runtime.load_openui_document(&src);
                }
                None
            }
        }
    }

    // --------------------------------------------------------------- history

    /// A stream ended with OpenUI lines: a prompt adds a version, an automatic repair changes the
    /// version on screen.
    fn record_turn_end(&mut self) {
        self.refresh_suggestions();
        let state = self.runtime.host.arena().canonical_source();
        let title = self.runtime.host.chrome.workspace_title.clone();
        let model = self.stream_route.rsplit(":: ").next().unwrap_or_default().to_string();
        match self.turn.take() {
            Some(t) => {
                let secs = t.started.elapsed().as_secs_f64();
                self.history.push(t.mode, &t.prompt, t.parent, state, &title, &model, secs, t.repairs);
            }
            None => self.history.amend_current(state, &title),
        }
        self.save_history();
        self.refresh_history();
    }

    /// A prompt or a repair failed: the version that was on screen before it comes back, so a
    /// half-applied answer never stays. `applied`: lines of the failed answer reached the screen.
    fn turn_failed(&mut self, applied: bool) {
        self.repairing = None;
        self.sources.end_fixes();
        self.build = None;
        let (before, cleared) = match self.turn.take() {
            // A new workspace cleared the screen before its stream.
            Some(t) => (t.before, t.mode == TurnMode::New),
            None => (self.history.current, false),
        };
        match before {
            Some(i) if applied || cleared => self.show_version(i),
            Some(i) => {
                self.history.view(i);
            }
            None => {}
        }
        self.refresh_history();
    }

    fn save_history(&self) {
        if self.history.versions.is_empty() || std::env::var("SLIVER_HISTORY").is_ok_and(|v| v == "off") {
            return;
        }
        if let Err(e) = self.history.save() {
            eprintln!("SLIVER desktop: history not saved: {e}");
        }
    }

    /// Puts the version at `index` on screen. Its state starts from the values the workspace
    /// declares, as when the file is opened.
    fn show_version(&mut self, index: usize) {
        if self.runtime.host.chrome.stream_active {
            self.set_alert("Wait for the AI to finish before you change the version".to_string(), 1);
            self.request_redraw();
            return;
        }
        let Some(v) = self.history.view(index).cloned() else {
            return;
        };
        self.runtime.host.state = sliver_host_core::ReactiveStateStore::new();
        self.runtime.load_openui_document(&v.state);
        self.runtime.host.chrome.workspace_title = v.title.clone();
        self.refresh_suggestions();
        // What waited for the previous version does not apply to this one.
        self.timer_failed.clear();
        self.timer_due.clear();
        self.sources.reset_runs();
        self.source_repairs_waiting.clear();
        self.data_repair_waiting = false;
        self.dragging_slider = None;
        self.canvas_drag = None;
        self.pending_wheel = None;
        self.runtime.host.chrome.focused_pointer = None;
        if let Some(w) = &self.window {
            w.set_title(&v.title);
        }
        self.refresh_history();
        self.request_redraw();
    }

    fn step_version(&mut self, delta: isize) {
        let Some(last) = self.history.versions.len().checked_sub(1) else {
            return;
        };
        let at = self.history.current.unwrap_or(last) as isize + delta;
        if (0..=last as isize).contains(&at) {
            self.show_version(at as usize);
            let n = self.history.current().map_or(0, |v| v.n);
            self.set_status(format!("Showing v{n} of {}", last + 1));
        }
    }

    /// Adds the version on screen as the newest one: nothing is deleted.
    fn restore_version(&mut self) {
        if self.runtime.host.chrome.stream_active {
            return;
        }
        let Some(n) = self.history.current().map(|v| v.n) else {
            return;
        };
        if self.history.restore_current().is_some() {
            self.set_status(format!("Restored v{n} as v{}", self.history.versions.len()));
            self.save_history();
            self.refresh_history();
            self.request_redraw();
        }
    }

    /// Sends the prompt of card `index` again, from the same base version.
    fn rerun_version(&mut self, index: usize, edit_first: bool) {
        if self.runtime.host.chrome.stream_active {
            return;
        }
        let Some(v) = self.history.versions.get(index).cloned() else {
            return;
        };
        if !matches!(v.mode, TurnMode::New | TurnMode::Edit) || v.prompt.is_empty() {
            return;
        }
        // The base version goes on screen: Enter changes it, as the first time.
        match v.parent.and_then(|p| self.history.versions.iter().position(|x| x.n == p)) {
            Some(base) => self.show_version(base),
            None => self.next_new = v.mode == TurnMode::New,
        }
        if v.mode == TurnMode::New {
            self.next_new = true;
        }
        self.runtime.host.chrome.command_input = v.prompt.clone();
        if edit_first {
            self.focus_command_bar();
            self.field_focused();
            self.set_status(format!("Change the prompt of v{}, then press Enter", v.n));
        } else {
            self.submit_prompt(v.mode == TurnMode::Edit);
        }
        self.refresh_history();
        self.request_redraw();
    }

    /// Copies the history into the chrome (cards, older version banner, mode chip) and keeps the
    /// version on screen visible in the column.
    fn refresh_history(&mut self) {
        let (vw, vh) = self.logical_viewport();
        let cards = self.history.cards();
        let viewing_old = self.history.viewing_old();
        let current = self.history.current;
        let last = self.history.versions.len().checked_sub(1);
        let prompted = self
            .history
            .versions
            .iter()
            .any(|v| matches!(v.mode, TurnMode::New | TurnMode::Edit));
        let panel = &mut self.runtime.host.chrome.history;
        // The column opens with the first prompt, and stays closed once the user closes it.
        if prompted && !self.history_closed {
            panel.visible = true;
        }
        panel.cards = cards;
        panel.viewing_old = viewing_old;
        if current.is_none() || current == last {
            panel.first = history_first_for_latest(panel, vw, vh);
        } else if let Some(i) = current {
            let shown = history_geometry(panel, vw, vh)
                .is_some_and(|g| g.cards.iter().any(|c| c.index == i));
            if !shown {
                panel.first = i;
            }
        }
        self.refresh_target_label();
    }

    /// The chip at the left of the command bar says what Enter does.
    fn refresh_target_label(&mut self) {
        let command = self.modifiers.super_key() || self.modifiers.control_key();
        let label = if self.runtime.host.arena().root.is_none() || command || self.next_new {
            "New workspace".to_string()
        } else {
            let title = &self.runtime.host.chrome.workspace_title;
            let mut short: String = title.chars().take(26).collect();
            if short.len() < title.len() {
                short.push('…');
            }
            match self.history.current() {
                Some(v) => format!("Edit · {short} · v{}", v.n),
                None => format!("Edit · {short}"),
            }
        };
        self.runtime.host.chrome.target_label = label;
    }

    fn toggle_history(&mut self) {
        let panel = &mut self.runtime.host.chrome.history;
        panel.visible = !panel.visible;
        self.history_closed = !panel.visible;
        self.refresh_history();
        self.request_redraw();
    }

    /// A click in the history column. Returns false when the click is outside it.
    fn on_history_click(&mut self, cx: f32, cy: f32) -> bool {
        let (vw, vh) = self.logical_viewport();
        let Some(g) = history_geometry(&self.runtime.host.chrome.history, vw, vh) else {
            return false;
        };
        if !g.panel.contains(cx, cy) {
            return false;
        }
        if g.close.contains(cx, cy) {
            self.toggle_history();
        } else if g.restore.is_some_and(|b| b.contains(cx, cy)) {
            self.restore_version();
        } else if g.latest.is_some_and(|b| b.contains(cx, cy)) {
            if let Some(last) = self.history.versions.len().checked_sub(1) {
                self.show_version(last);
            }
        } else if let Some(c) = g.cards.iter().find(|c| c.card.contains(cx, cy)) {
            let prompt_card = matches!(
                self.history.versions.get(c.index).map(|v| v.mode),
                Some(TurnMode::New | TurnMode::Edit)
            );
            if prompt_card && c.rerun.contains(cx, cy) {
                self.rerun_version(c.index, false);
            } else if prompt_card && c.edit.contains(cx, cy) {
                self.rerun_version(c.index, true);
            } else {
                self.show_version(c.index);
            }
        }
        self.request_redraw();
        true
    }

    /// The wheel over the history column moves its cards. Returns false outside the column.
    fn on_history_wheel(&mut self, dy: f32) -> bool {
        let (vw, vh) = self.logical_viewport();
        let (cx, cy) = self.cursor_pos;
        let panel = &mut self.runtime.host.chrome.history;
        let w = history_width(panel, vw);
        if w <= 0.0 || cx < vw - w || cy < TRUSTED_CHROME_HEIGHT {
            return false;
        }
        let max_first = history_first_for_latest(panel, vw, vh);
        // A trackpad sends many small movements: one card per wheel notch (40 logical pixels).
        self.history_wheel += dy;
        while self.history_wheel.abs() >= 40.0 {
            if self.history_wheel > 0.0 {
                panel.first = panel.first.saturating_sub(1);
                self.history_wheel -= 40.0;
            } else {
                panel.first = (panel.first + 1).min(max_first);
                self.history_wheel += 40.0;
            }
        }
        self.request_redraw();
        true
    }

    // ------------------------------------------------------------- workspace

    /// Writes the OpenUI source on screen to `~/.sliver/workspaces/<title>.openui`.
    fn save_workspace(&mut self) {
        match self.runtime.save_workspace() {
            Ok(path) => {
                println!("SLIVER desktop: saved {}", path.display());
                self.set_status(format!("Saved to {}", path.display()));
            }
            Err(e) => self.set_alert(format!("Save failed: {e}"), 2),
        }
        self.request_redraw();
    }
}

/// Slider value under the cursor x: same track (2 px inset) and range as the scene draws.
fn slider_value_at(node: &UiNode, hit: &HitRegion, cx: f32) -> f64 {
    let min = node.args.get(1).and_then(PropValue::as_f64).unwrap_or(0.0);
    let max = node
        .args
        .get(2)
        .and_then(PropValue::as_f64)
        .unwrap_or(100.0)
        .max(min + 0.001);
    let track_x = hit.rect.x + 2.0;
    let track_w = (hit.rect.width - 4.0).max(12.0);
    let t = f64::from(((cx - track_x) / track_w).clamp(0.0, 1.0));
    let raw = min + t * (max - min);
    if max - min > 20.0 {
        raw.round()
    } else {
        (raw * 10.0).round() / 10.0
    }
}

/// `~/x` -> `$HOME/x`; surrounding quotes from a pasted path are dropped.
fn expand_home(raw: &str) -> PathBuf {
    let raw = raw.trim().trim_matches(['"', '\'']);
    match raw.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default()
            .join(rest),
        None => PathBuf::from(raw),
    }
}

/// File name from a workspace title: lowercase ASCII letters and digits, dashes elsewhere.
pub(crate) fn file_slug(title: &str) -> String {
    let mut slug = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-');
    if slug.is_empty() {
        "workspace".to_string()
    } else {
        slug.chars().take(64).collect()
    }
}

/// Clipboard text. macOS reads it with `pbpaste`; other systems have no clipboard here yet.
fn set_clipboard_text(text: &str) {
    #[cfg(target_os = "macos")]
    {
        use std::io::Write;
        if let Ok(mut child) = std::process::Command::new("pbcopy").stdin(std::process::Stdio::piped()).spawn() {
            if let Some(stdin) = child.stdin.as_mut() {
                let _ = stdin.write_all(text.as_bytes());
            }
            let _ = child.wait();
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = text;
}

fn clipboard_text() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("pbpaste").output().ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

impl ApplicationHandler<DesktopEvent> for DesktopKioskWindowApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let mut attrs = WindowAttributes::default()
            .with_title(self.runtime.host.chrome.workspace_title.clone())
            .with_inner_size(LogicalSize::new(1440.0, 900.0));
        if self.borderless_kiosk {
            attrs = attrs
                .with_decorations(false)
                .with_fullscreen(Some(Fullscreen::Borderless(None)));
        }
        let win = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                eprintln!("SLIVER desktop: cannot create the window: {e}");
                event_loop.exit();
                return;
            }
        };
        let size = win.inner_size();

        let renderer = match SliverFrameRenderer::new_blocking(wgpu::TextureFormat::Bgra8Unorm) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("SLIVER desktop: cannot start the GPU renderer: {e:#}");
                event_loop.exit();
                return;
            }
        };
        let surface = match renderer.gpu.instance.create_surface(Arc::clone(&win)) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("SLIVER desktop: cannot create the window surface: {e}");
                event_loop.exit();
                return;
            }
        };
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: wgpu::TextureFormat::Bgra8Unorm,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode: wgpu::CompositeAlphaMode::Auto,
            view_formats: vec![],
            desired_maximum_frame_latency: 1,
        };
        surface.configure(&renderer.gpu.device, &config);
        // Ask for the first frame: without it the window stays empty until the first click or resize.
        win.request_redraw();

        self.window = Some(win);
        self.surface = Some(surface);
        self.surface_config = Some(config);
        self.renderer = Some(renderer);

        // A workspace opened from a file or a preset is the first version.
        if self.history.versions.is_empty() && self.runtime.host.arena().root.is_some() {
            let state = self.runtime.host.arena().canonical_source();
            let title = self.runtime.host.chrome.workspace_title.clone();
            self.history.push(TurnMode::Opened, "", None, state, &title, "", 0.0, 0);
        }
        self.refresh_history();
        if let Some(prompt) = self.initial_prompt.take() {
            self.runtime.host.chrome.command_input = prompt;
            self.submit_prompt(true);
        } else if self.runtime.host.arena().root.is_none() {
            // Nothing to show yet: the command bar takes the keyboard at once.
            self.runtime.host.chrome.command_focused = true;
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let timers = self.run_due_timers();
        let sources = self.run_sources();
        let repairs = self.run_waiting_repairs();
        let shader = self.shader_animating.then(|| {
            let due = self.last_frame_at + Duration::from_millis(16);
            if Instant::now() >= due {
                self.request_redraw();
            }
            due.max(Instant::now() + Duration::from_millis(4))
        });
        let progress = self.runtime.host.chrome.stream_active.then(|| {
            let secs = self.stream_started.map_or(0.0, |t| t.elapsed().as_secs_f32());
            let chrome = &mut self.runtime.host.chrome;
            if (secs - chrome.stream_secs).abs() >= 0.2 {
                chrome.stream_secs = secs;
                self.request_redraw();
            }
            Instant::now() + Duration::from_millis(250)
        });
        let busy = self.runtime.host.chrome.setup.errors.iter().any(|e| e.busy).then(|| {
            self.request_redraw();
            Instant::now() + Duration::from_millis(33)
        });
        let next = [timers, sources, repairs, shader, progress, busy].into_iter().flatten().min();
        match next {
            Some(due) => event_loop.set_control_flow(ControlFlow::WaitUntil(due)),
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: DesktopEvent) {
        match event {
            DesktopEvent::Stream(pkt) => self.on_stream_packet(pkt),
            DesktopEvent::StreamDone(result) => self.on_stream_done(result),
            DesktopEvent::SourceDone {
                name,
                fingerprint,
                result,
            } => {
                // The first good read and a recovery are printed; a failure is printed by `on_result`.
                let logged = self.source_log.entry(name.clone()).or_default();
                if result.is_ok() && !logged.1 {
                    println!("SLIVER sources: {name} read");
                }
                logged.1 = result.is_ok();
                let failed = result.is_err();
                self.sources
                    .on_result(&mut self.runtime, &name, &fingerprint, result);
                if failed {
                    let _ = self.repair_source(&name);
                } else {
                    self.repair_with_data();
                }
                self.request_redraw();
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => {
                println!("SLIVER desktop: window closed");
                event_loop.exit();
            }
            WindowEvent::ModifiersChanged(m) => {
                self.modifiers = m.state();
                // The mode chip says "New workspace" while Cmd is held.
                let before = self.runtime.host.chrome.target_label.clone();
                self.refresh_target_label();
                if self.runtime.host.chrome.target_label != before {
                    self.request_redraw();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                // winit gives physical pixels; the hit regions are in logical pixels.
                let scale = self.scale_factor();
                self.cursor_pos = ((position.x / scale) as f32, (position.y / scale) as f32);
                self.runtime.host.chrome.pointer = Some(self.cursor_pos);
                self.update_hover();
                if let Some(hit) = self.dragging_slider.clone() {
                    self.apply_slider(&hit, self.cursor_pos.0);
                }
                if self.canvas_drag.is_some() {
                    self.on_canvas_cursor_moved();
                }
                if self.text_drag {
                    self.drag_in_field();
                }
                self.on_shader_cursor_moved();
                if let Some(id) = self.canvas_engaged {
                    let (cx, cy) = self.cursor_pos;
                    let inside = self.renderer.as_ref().is_some_and(|r| {
                        r.layout.hit_regions.iter().any(|h| h.node_id == id && h.rect.contains(cx, cy))
                    });
                    if !inside && self.canvas_drag.is_none() {
                        self.canvas_engaged = None;
                    }
                }
            }
            WindowEvent::CursorLeft { .. } => {
                self.runtime.host.chrome.pointer = None;
                self.update_hover();
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let dy = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y * 40.0,
                    MouseScrollDelta::PixelDelta(p) => (p.y / self.scale_factor()) as f32,
                };
                if !self.on_history_wheel(dy) && !self.on_canvas_wheel(dy, false) && !self.on_shader_wheel(dy, false) {
                    self.scroll_page(dy);
                }
            }
            WindowEvent::PinchGesture { delta, .. } => {
                if !self.on_canvas_wheel(delta as f32 * 300.0, true) {
                    self.on_shader_wheel(delta as f32 * 300.0, true);
                }
            }
            WindowEvent::DroppedFile(path) => self.on_file_dropped(path),
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => match state {
                ElementState::Pressed => {
                    self.runtime.host.chrome.pointer_down = Some(self.cursor_pos);
                    self.on_left_press();
                    self.request_redraw();
                }
                ElementState::Released => {
                    self.runtime.host.chrome.pointer_down = None;
                    self.on_left_release();
                    self.update_hover();
                    self.request_redraw();
                }
            },
            WindowEvent::KeyboardInput { event, .. } => {
                self.track_game_key(&event);
                if event.state == ElementState::Pressed {
                    self.on_key(&event, event_loop);
                }
            }
            WindowEvent::Focused(false) if !self.held_keys.is_empty() => {
                self.held_keys.clear();
                self.push_keys();
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                // Moved to a display with another density: `Resized` follows, then a redraw.
                self.request_redraw();
            }
            WindowEvent::Occluded(hidden) => {
                println!("SLIVER desktop: window {}", if hidden { "hidden" } else { "shown" });
                self.occluded = hidden;
                self.shader_slow_frames = 0;
                self.shader_frame_stats = (0, Duration::ZERO, Duration::ZERO, Instant::now());
                if !hidden {
                    self.request_redraw();
                }
            }
            WindowEvent::Resized(new_size) => {
                if let (Some(surface), Some(cfg), Some(renderer)) = (
                    &self.surface,
                    &mut self.surface_config,
                    &self.renderer,
                ) {
                    cfg.width = new_size.width.max(1);
                    cfg.height = new_size.height.max(1);
                    surface.configure(&renderer.gpu.device, cfg);
                }
                // The column holds another number of cards at this height.
                self.refresh_history();
                self.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                self.flush_canvas_input();
                self.sync_field_scroll();
                let scale = self.scale_factor() as f32;
                let frame_start = Instant::now();
                self.last_frame_at = frame_start;
                if !self.shader_paused {
                    self.runtime.host.chrome.shader_time = self.opened_at.elapsed().as_secs_f32();
                }
                self.runtime.host.chrome.ui_time = self.opened_at.elapsed().as_secs_f32();
                if let (Some(surface), Some(cfg), Some(renderer)) = (
                    &self.surface,
                    &self.surface_config,
                    &mut self.renderer,
                ) {
                    if let wgpu::CurrentSurfaceTexture::Success(frame)
                    | wgpu::CurrentSurfaceTexture::Suboptimal(frame) =
                        surface.get_current_texture()
                    {
                        let view = frame
                            .texture
                            .create_view(&wgpu::TextureViewDescriptor::default());
                        let _ = renderer.render_view_frame_scaled(
                            &mut self.runtime.host,
                            &view,
                            cfg.width,
                            cfg.height,
                            scale,
                        );
                        renderer.gpu.queue.present(frame);
                    }
                }
                self.after_frame(frame_start.elapsed());
                if std::mem::take(&mut self.probe_after_first_frame) && !self.runtime.host.chrome.stream_active {
                    for p in self.all_problems() {
                        println!("SLIVER desktop: problem in the opened workspace: {p}");
                    }
                }
            }
            _ => {}
        }
    }
}

/// Frame time seen by the dynamic shader resolution.
#[derive(Default)]
struct ShaderPace {
    /// smoothed frame time, in ms
    avg: f32,
    /// frames since the last change of resolution
    since: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_slug_keeps_ascii_words() {
        assert_eq!(file_slug("Pulse — Suivi des tâches d'équipe"), "pulse-suivi-des-t-ches-d-quipe");
        assert_eq!(file_slug("  "), "workspace");
        assert_eq!(file_slug("SLIVER // Quant Desk"), "sliver-quant-desk");
    }
}

fn game_key_name(key: &Key) -> Option<String> {
    match key {
        Key::Named(n) => Some(
            match n {
                NamedKey::ArrowLeft => "ArrowLeft",
                NamedKey::ArrowRight => "ArrowRight",
                NamedKey::ArrowUp => "ArrowUp",
                NamedKey::ArrowDown => "ArrowDown",
                NamedKey::Space => "Space",
                NamedKey::Enter => "Enter",
                NamedKey::Shift => "Shift",
                _ => return None,
            }
            .to_string(),
        ),
        Key::Character(c) if c.as_str() == " " => Some("Space".to_string()),
        Key::Character(c) if c.chars().count() == 1 => Some(c.to_lowercase()),
        _ => None,
    }
}
