//! Editing of a single-line text field: caret, selection, words, clipboard and undo. The window
//! maps keys to an [`EditOp`] with [`key_op`] and applies it to the focused field's value.

use sliver_host_core::TextCursor;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    Home,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Char,
    Word,
    Line,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditOp {
    Move(Motion, bool),
    SelectAll,
    Insert(String),
    DeleteBack(Unit),
    DeleteForward(Unit),
    Copy,
    Cut,
    Paste,
    Undo,
    Redo,
}

/// A key press in a focused field. `command`: Cmd (or Ctrl), `alt`: Option.
pub fn key_op(key: &winit::keyboard::Key, text: Option<&str>, command: bool, alt: bool, shift: bool) -> Option<EditOp> {
    use winit::keyboard::{Key, NamedKey};
    let motion = |plain, word, line| {
        Some(EditOp::Move(if command { line } else if alt { word } else { plain }, shift))
    };
    match key {
        Key::Named(NamedKey::ArrowLeft) => motion(Motion::Left, Motion::WordLeft, Motion::Home),
        Key::Named(NamedKey::ArrowRight) => motion(Motion::Right, Motion::WordRight, Motion::End),
        Key::Named(NamedKey::ArrowUp) | Key::Named(NamedKey::Home) => Some(EditOp::Move(Motion::Home, shift)),
        Key::Named(NamedKey::ArrowDown) | Key::Named(NamedKey::End) => Some(EditOp::Move(Motion::End, shift)),
        Key::Named(NamedKey::Backspace) => Some(EditOp::DeleteBack(unit(command, alt))),
        Key::Named(NamedKey::Delete) => Some(EditOp::DeleteForward(unit(command, alt))),
        Key::Character(c) if command => match c.to_lowercase().as_str() {
            "a" => Some(EditOp::SelectAll),
            "c" => Some(EditOp::Copy),
            "x" => Some(EditOp::Cut),
            "v" => Some(EditOp::Paste),
            "z" if shift => Some(EditOp::Redo),
            "z" => Some(EditOp::Undo),
            _ => None,
        },
        _ if !command => text.filter(|t| !t.is_empty()).map(|t| EditOp::Insert(t.to_string())),
        _ => None,
    }
}

fn unit(command: bool, alt: bool) -> Unit {
    if command {
        Unit::Line
    } else if alt {
        Unit::Word
    } else {
        Unit::Char
    }
}

/// What applying an op did. `copied`: text for the clipboard; `changed`: the value changed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub changed: bool,
    pub copied: Option<String>,
}

/// Snapshots of the field before each change, for Cmd+Z and Cmd+Shift+Z.
#[derive(Debug, Default)]
pub struct UndoStack {
    past: Vec<(String, TextCursor)>,
    future: Vec<(String, TextCursor)>,
    typing: bool,
}

impl UndoStack {
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// Line breaks and tabs become spaces, other control characters go: the fields are single lines.
pub fn clean_input(text: &str) -> String {
    text.chars()
        .map(|c| if matches!(c, '\n' | '\r' | '\t') { ' ' } else { c })
        .filter(|c| !c.is_control())
        .collect()
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn word_left(chars: &[char], from: usize) -> usize {
    let mut i = from;
    while i > 0 && !is_word(chars[i - 1]) {
        i -= 1;
    }
    while i > 0 && is_word(chars[i - 1]) {
        i -= 1;
    }
    i
}

fn word_right(chars: &[char], from: usize) -> usize {
    let mut i = from;
    while i < chars.len() && !is_word(chars[i]) {
        i += 1;
    }
    while i < chars.len() && is_word(chars[i]) {
        i += 1;
    }
    i
}

/// The word around `index`, for a double click: a run of word characters, or of other characters.
pub fn word_at(value: &str, index: usize) -> std::ops::Range<usize> {
    let chars: Vec<char> = value.chars().collect();
    if chars.is_empty() {
        return 0..0;
    }
    let i = index.min(chars.len() - 1);
    let kind = is_word(chars[i]);
    let mut start = i;
    while start > 0 && is_word(chars[start - 1]) == kind {
        start -= 1;
    }
    let mut end = i + 1;
    while end < chars.len() && is_word(chars[end]) == kind {
        end += 1;
    }
    start..end
}

/// Applies `op` to `value` and `cur`. `clipboard` is the text Paste inserts; `secret` refuses
/// Copy and Cut, so a secret never reaches the clipboard. Caret and anchor are clamped first: an
/// action or a stream may have changed the value under the field.
pub fn apply(
    value: &mut String,
    cur: &mut TextCursor,
    op: &EditOp,
    undo: &mut UndoStack,
    clipboard: Option<String>,
    secret: bool,
) -> Outcome {
    let mut chars: Vec<char> = value.chars().collect();
    let n = chars.len();
    cur.caret = cur.caret.min(n);
    cur.anchor = cur.anchor.min(n);
    let sel = cur.selection();
    let has_sel = !sel.is_empty();
    let selected = || chars[sel.clone()].iter().collect::<String>();

    let mut out = Outcome::default();
    let replace = |chars: &mut Vec<char>, range: std::ops::Range<usize>, with: &str| -> usize {
        let ins: Vec<char> = with.chars().collect();
        let end = range.start + ins.len();
        chars.splice(range, ins);
        end
    };

    match op {
        EditOp::Move(m, extend) => {
            let caret = match m {
                Motion::Left if has_sel && !extend => sel.start,
                Motion::Right if has_sel && !extend => sel.end,
                Motion::Left => cur.caret.saturating_sub(1),
                Motion::Right => (cur.caret + 1).min(n),
                Motion::WordLeft => word_left(&chars, cur.caret),
                Motion::WordRight => word_right(&chars, cur.caret),
                Motion::Home => 0,
                Motion::End => n,
            };
            cur.caret = caret;
            if !extend {
                cur.anchor = caret;
            }
            undo.typing = false;
            return out;
        }
        EditOp::SelectAll => {
            cur.anchor = 0;
            cur.caret = n;
            return out;
        }
        EditOp::Copy => {
            if has_sel && !secret {
                out.copied = Some(selected());
            }
            return out;
        }
        EditOp::Undo | EditOp::Redo => {
            let (from, to) = if *op == EditOp::Undo {
                (&mut undo.past, &mut undo.future)
            } else {
                (&mut undo.future, &mut undo.past)
            };
            if let Some((v, c)) = from.pop() {
                to.push((value.clone(), *cur));
                *value = v;
                *cur = c;
                out.changed = true;
            }
            undo.typing = false;
            return out;
        }
        _ => {}
    }

    let (range, insert): (std::ops::Range<usize>, String) = match op {
        EditOp::Insert(t) => (sel.clone(), clean_input(t)),
        EditOp::Paste => match clipboard.map(|t| clean_input(&t)) {
            Some(t) if !t.is_empty() => (sel.clone(), t),
            _ => return out,
        },
        EditOp::Cut => {
            if !has_sel || secret {
                return out;
            }
            out.copied = Some(selected());
            (sel.clone(), String::new())
        }
        EditOp::DeleteBack(u) => {
            if has_sel {
                (sel.clone(), String::new())
            } else {
                let start = match u {
                    Unit::Char => cur.caret.saturating_sub(1),
                    Unit::Word => word_left(&chars, cur.caret),
                    Unit::Line => 0,
                };
                (start..cur.caret, String::new())
            }
        }
        EditOp::DeleteForward(u) => {
            if has_sel {
                (sel.clone(), String::new())
            } else {
                let end = match u {
                    Unit::Char => (cur.caret + 1).min(n),
                    Unit::Word => word_right(&chars, cur.caret),
                    Unit::Line => n,
                };
                (cur.caret..end, String::new())
            }
        }
        _ => return out,
    };
    if range.is_empty() && insert.is_empty() {
        return out;
    }

    let typing = matches!(op, EditOp::Insert(t) if t.chars().count() == 1 && !t.starts_with(' ')) && !has_sel;
    if !(typing && undo.typing) {
        undo.past.push((value.clone(), *cur));
        if undo.past.len() > 200 {
            undo.past.remove(0);
        }
    }
    undo.future.clear();
    undo.typing = typing;

    let caret = replace(&mut chars, range, &insert);
    *value = chars.into_iter().collect();
    *cur = TextCursor { caret, anchor: caret, first: cur.first };
    out.changed = true;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(value: &str, cur: TextCursor, ops: &[EditOp]) -> (String, TextCursor, Option<String>) {
        let mut v = value.to_string();
        let mut c = cur;
        let mut undo = UndoStack::default();
        let mut copied = None;
        for op in ops {
            let o = apply(&mut v, &mut c, op, &mut undo, Some("pasted".into()), false);
            copied = o.copied.or(copied);
        }
        (v, c, copied)
    }

    #[test]
    fn select_all_then_type_replaces_the_whole_value() {
        let (v, c, _) = run("hello world", TextCursor::at(3), &[EditOp::SelectAll, EditOp::Insert("x".into())]);
        assert_eq!((v.as_str(), c.caret, c.anchor), ("x", 1, 1));
    }

    #[test]
    fn shift_moves_extend_the_selection_and_copy_cut_paste_use_it() {
        let ops = [
            EditOp::Move(Motion::Home, false),
            EditOp::Move(Motion::WordRight, true),
            EditOp::Cut,
        ];
        let (v, c, copied) = run("hello world", TextCursor::at(11), &ops);
        assert_eq!((v.as_str(), c.caret, copied.as_deref()), (" world", 0, Some("hello")));
        let (v, _, _) = run("hello world", TextCursor::at(5), &[EditOp::Paste]);
        assert_eq!(v, "hellopasted world");
    }

    #[test]
    fn option_and_command_delete_a_word_or_the_line_start() {
        let (v, c, _) = run("make me a cube", TextCursor::at(14), &[EditOp::DeleteBack(Unit::Word)]);
        assert_eq!((v.as_str(), c.caret), ("make me a ", 10));
        let (v, _, _) = run("make me a cube", TextCursor::at(7), &[EditOp::DeleteBack(Unit::Line)]);
        assert_eq!(v, " a cube");
    }

    #[test]
    fn undo_restores_a_typed_word_at_once_and_redo_brings_it_back() {
        let mut v = String::from("a");
        let mut c = TextCursor::at(1);
        let mut undo = UndoStack::default();
        for ch in ["b", "c", "d"] {
            apply(&mut v, &mut c, &EditOp::Insert(ch.into()), &mut undo, None, false);
        }
        assert_eq!(v, "abcd");
        apply(&mut v, &mut c, &EditOp::Undo, &mut undo, None, false);
        assert_eq!((v.as_str(), c.caret), ("a", 1));
        apply(&mut v, &mut c, &EditOp::Redo, &mut undo, None, false);
        assert_eq!(v, "abcd");
    }

    #[test]
    fn a_secret_never_reaches_the_clipboard_and_a_stale_caret_is_clamped() {
        let mut v = String::from("s3cret");
        let mut c = TextCursor { caret: 6, anchor: 0, first: 0 };
        let mut undo = UndoStack::default();
        assert_eq!(apply(&mut v, &mut c, &EditOp::Copy, &mut undo, None, true).copied, None);
        assert_eq!(apply(&mut v, &mut c, &EditOp::Cut, &mut undo, None, true), Outcome::default());
        let mut c = TextCursor { caret: 40, anchor: 40, first: 0 };
        apply(&mut v, &mut c, &EditOp::Insert("!".into()), &mut undo, None, false);
        assert_eq!(v, "s3cret!");
    }

    #[test]
    fn word_at_selects_the_run_under_a_double_click() {
        assert_eq!(word_at("cpu usage, memory", 6), 4..9);
        assert_eq!(word_at("cpu usage, memory", 9), 9..11);
    }

    #[test]
    fn keys_map_to_the_macos_text_shortcuts() {
        use winit::keyboard::{Key, NamedKey, SmolStr};
        let a = Key::Character(SmolStr::new("a"));
        assert_eq!(key_op(&a, Some("a"), true, false, false), Some(EditOp::SelectAll));
        assert_eq!(key_op(&a, Some("a"), false, false, false), Some(EditOp::Insert("a".into())));
        let left = Key::Named(NamedKey::ArrowLeft);
        assert_eq!(key_op(&left, None, false, true, true), Some(EditOp::Move(Motion::WordLeft, true)));
        assert_eq!(key_op(&left, None, true, false, false), Some(EditOp::Move(Motion::Home, false)));
        let bs = Key::Named(NamedKey::Backspace);
        assert_eq!(key_op(&bs, None, false, true, false), Some(EditOp::DeleteBack(Unit::Word)));
    }
}
