use crate::layout::LayoutBox;
use crate::scene::{GpuInstance, emit_caret, emit_text};
use crate::text::{FontFamily, GlyphAtlas};
use sliver_host_core::{TextCursor, TrustedHostChromeState};

/// Text size and family of the command bar, the setup fields and the workspace inputs.
pub const BAR_TEXT_SIZE: f32 = 13.0;
pub const SETUP_TEXT_SIZE: f32 = 13.0;
pub const INPUT_TEXT_SIZE: f32 = 13.5;
pub const FIELD_FAMILY: FontFamily = FontFamily::SansRegular;

const SELECTION: [f32; 4] = [0.22, 0.45, 0.85, 0.45];

/// Left edge and width of the typed text in the command bar: after the mode chip when it shows.
pub fn command_bar_text_box(chrome: &TrustedHostChromeState, atlas: &mut GlyphAtlas, bar: LayoutBox) -> (f32, f32) {
    let mut x = bar.x + 12.0;
    if let Some(lw) = mode_chip_width(chrome, atlas, bar) {
        x = bar.x + lw + 42.0;
    }
    (x, bar.x + bar.width - 12.0 - x)
}

/// Width of the "Edit · title · vN" chip text, when the chip shows.
pub(crate) fn mode_chip_width(chrome: &TrustedHostChromeState, atlas: &mut GlyphAtlas, bar: LayoutBox) -> Option<f32> {
    // the idle bar with follow-ups gives the chip's room to the buttons
    (!chrome.stream_active && !chrome.target_label.is_empty() && bar.width > 420.0 && !suggestions_visible(chrome)).then(|| {
        atlas
            .measure_width(&chrome.target_label, 11.5, FontFamily::SansSemiBold)
            .min(bar.width * 0.4)
    })
}

pub const CHIP_TEXT_SIZE: f32 = 12.0;

/// The model's question and follow-ups in the idle command bar.
pub struct BarSuggestions {
    pub label: String,
    pub label_x: f32,
    pub label_w: f32,
    /// one button per follow-up that fits, with its index in `chrome.suggestions`
    pub chips: Vec<(LayoutBox, usize)>,
}

fn suggestions_visible(chrome: &TrustedHostChromeState) -> bool {
    !chrome.stream_active
        && !chrome.command_focused
        && chrome.command_input.is_empty()
        && chrome.status_alert == 0
        && !(chrome.suggestions.is_empty() && chrome.ask.is_empty())
}

/// `None` while the bar is busy (focused, typed in, streaming) or shows an alert.
pub fn bar_suggestions(chrome: &TrustedHostChromeState, atlas: &mut GlyphAtlas, bar: LayoutBox) -> Option<BarSuggestions> {
    if !suggestions_visible(chrome) {
        return None;
    }
    let (text_x, text_w) = command_bar_text_box(chrome, atlas, bar);
    // the buttons come first: the question gets the room they leave, at least 140 px
    let widths: Vec<f32> = chrome
        .suggestions
        .iter()
        .map(|s| (atlas.measure_width(s, CHIP_TEXT_SIZE, FontFamily::SansSemiBold) + 24.0).min(280.0))
        .collect();
    let mut shown = widths.len();
    let total = |n: usize| widths[..n].iter().sum::<f32>() + 8.0 * n.saturating_sub(1) as f32;
    while shown > 1 && total(shown) + 154.0 > text_w {
        shown -= 1;
    }
    let label = if chrome.ask.is_empty() { "Next:".to_string() } else { chrome.ask.clone() };
    let room = if shown == 0 { text_w } else { (text_w - total(shown) - 14.0).max(0.0) };
    let label = fit_with_ellipsis(atlas, &label, room);
    let label_w = atlas.measure_width(&label, BAR_TEXT_SIZE, FIELD_FAMILY).min(room);
    let mut x = text_x + label_w + 14.0;
    let chips = widths[..shown]
        .iter()
        .enumerate()
        .map(|(i, &w)| {
            let b = LayoutBox { x, y: bar.y + 5.0, width: w, height: bar.height - 10.0 };
            x += w + 8.0;
            (b, i)
        })
        .collect();
    Some(BarSuggestions { label, label_x: text_x, label_w, chips })
}

fn fit_with_ellipsis(atlas: &mut GlyphAtlas, text: &str, room: f32) -> String {
    fit_text(atlas, text, BAR_TEXT_SIZE, room, FIELD_FAMILY)
}

/// `text` cut with "…" so that it fits in `room` pixels.
pub fn fit_text(atlas: &mut GlyphAtlas, text: &str, size: f32, room: f32, family: crate::text::FontFamily) -> String {
    if atlas.measure_width(text, size, family) <= room {
        return text.to_string();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let t = format!("{}…", chars.iter().collect::<String>().trim_end());
        if atlas.measure_width(&t, size, family) <= room {
            return t;
        }
    }
    String::new()
}

pub fn setup_field_text_box(b: LayoutBox) -> (f32, f32) {
    (b.x + 10.0, b.width - 20.0)
}

pub fn input_text_box(b: LayoutBox) -> (f32, f32) {
    (b.x + 12.0, b.width - 72.0)
}

fn width_of(atlas: &mut GlyphAtlas, chars: &[char], size: f32) -> f32 {
    if chars.is_empty() {
        return 0.0;
    }
    atlas.measure_width(&chars.iter().collect::<String>(), size, FIELD_FAMILY)
}

/// The first character to show so the caret stays in a field `width` wide; it moves as little
/// as it can from `first`, and comes back left when the end of the text has room.
pub fn scroll_to_caret(atlas: &mut GlyphAtlas, text: &str, caret: usize, first: usize, size: f32, width: f32) -> usize {
    let chars: Vec<char> = text.chars().collect();
    let caret = caret.min(chars.len());
    let room = (width - 4.0).max(8.0);
    let mut first = first.min(caret);
    while first < caret && width_of(atlas, &chars[first..caret], size) > room {
        first += 1;
    }
    while first > 0 && width_of(atlas, &chars[first - 1..], size) <= room {
        first -= 1;
    }
    first
}

/// The character boundary nearest to `dx`, measured from the left edge of the shown text.
pub fn char_index_at(atlas: &mut GlyphAtlas, text: &str, first: usize, size: f32, dx: f32) -> usize {
    let chars: Vec<char> = text.chars().collect();
    let first = first.min(chars.len());
    let mut x = 0.0;
    for (i, c) in chars[first..].iter().enumerate() {
        let w = atlas.measure_width(&c.to_string(), size, FIELD_FAMILY);
        if dx < x + w * 0.5 {
            return first + i;
        }
        x += w;
    }
    chars.len()
}

/// A field's text from its first shown character, with the selection and the caret when it
/// has the focus. `shown` has one character per character of the value (a secret shows dots).
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_field_text(
    out: &mut Vec<GpuInstance>,
    atlas: &mut GlyphAtlas,
    shown: &str,
    cursor: Option<&TextCursor>,
    x: f32,
    y: f32,
    caret_y: f32,
    width: f32,
    size: f32,
    color: [f32; 4],
) {
    let chars: Vec<char> = shown.chars().collect();
    let Some(cur) = cursor else {
        emit_text(out, atlas, shown, x, y, size, width, FIELD_FAMILY, color);
        return;
    };
    let n = chars.len();
    let first = cur.first.min(n);
    let sel = cur.selection();
    let (s, e) = (sel.start.clamp(first, n), sel.end.min(n));
    if e > s {
        let x0 = x + width_of(atlas, &chars[first..s], size);
        let x1 = (x + width_of(atlas, &chars[first..e], size)).min(x + width);
        if x1 > x0 {
            out.push(GpuInstance::solid_rect(x0, caret_y, x1 - x0, 18.0, 2.0, SELECTION));
        }
    }
    let visible: String = chars[first..].iter().collect();
    emit_text(out, atlas, &visible, x, y, size, width, FIELD_FAMILY, color);
    let caret = cur.caret.clamp(first, n);
    let cx = x + width_of(atlas, &chars[first..caret], size);
    emit_caret(out, cx.min(x + width), caret_y, 18.0);
}
