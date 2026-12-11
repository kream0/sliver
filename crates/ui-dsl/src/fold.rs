//! Folds the statement log of a workspace into its current state: one statement per name.
//!
//! The runtime applies statements by name, and a later statement replaces an earlier one. The
//! raw log of an edited workspace therefore holds every old version of each name. A model that
//! receives that log can rebuild from a stale version (it did: "add a cube on top of it" came
//! back as the first sphere). The folded text holds only what the runtime holds.

use std::collections::{BTreeMap, BTreeSet};

/// What a statement defines, so that a later statement with the same key replaces it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Meta,
    /// `@state { ... }` lines merge key by key; they are handled apart.
    State,
    Every(String),
    Source(String),
    Input(String),
    Shader(String),
    Compute(String),
    Action(String),
    Node(String),
    /// A bare `Widget(...)` line: the root when no root exists yet, else ignored.
    BareRoot,
}

impl Key {
    /// Statements that act without a reference (timers, sources, inputs, state, meta) stay.
    fn always_kept(&self) -> bool {
        matches!(self, Key::Meta | Key::State | Key::Every(_) | Key::Source(_) | Key::Input(_))
    }

    fn name(&self) -> Option<&str> {
        match self {
            Key::Compute(n) | Key::Action(n) | Key::Node(n) | Key::Shader(n) => Some(n),
            _ => None,
        }
    }
}

fn ident_prefix(s: &str) -> &str {
    let end = s
        .char_indices()
        .find(|(_, c)| !(c.is_ascii_alphanumeric() || *c == '_' || *c == '-'))
        .map(|(i, _)| i)
        .unwrap_or(s.len());
    &s[..end]
}

fn key_of(statement: &str) -> Option<Key> {
    let s = statement.trim();
    let directive = |prefix: &str| -> Option<String> {
        let rest = s.strip_prefix(prefix)?;
        if !rest.starts_with(|c: char| c.is_whitespace()) {
            return None;
        }
        let name = ident_prefix(rest.trim_start().trim_start_matches('$'));
        (!name.is_empty()).then(|| name.to_string())
    };
    if s.starts_with("@meta") {
        return Some(Key::Meta);
    }
    if s.starts_with("@state") {
        return Some(Key::State);
    }
    if let Some(rest) = s.strip_prefix("@every") {
        let digits: String = rest.trim_start().chars().take_while(char::is_ascii_digit).collect();
        return (!digits.is_empty()).then_some(Key::Every(digits));
    }
    if let Some(n) = directive("@source") {
        return Some(Key::Source(n));
    }
    if let Some(n) = directive("@input") {
        return Some(Key::Input(n));
    }
    if let Some(n) = directive("@compute") {
        return Some(Key::Compute(n));
    }
    if let Some(n) = directive("@shader") {
        return Some(Key::Shader(n));
    }
    if let Some(n) = directive("@action") {
        return Some(Key::Action(n));
    }
    if s.starts_with('@') {
        return None;
    }
    // A bare `Widget(...)` line is the root (the parser keeps it only while there is none).
    let head = ident_prefix(s);
    if !head.is_empty() && s[head.len()..].trim_start().starts_with('(') {
        return Some(Key::BareRoot);
    }
    // `name = Widget(...)`; a line without a name defines nothing.
    let (lhs, _) = s.split_once('=')?;
    let name = lhs.trim();
    let valid = !name.is_empty()
        && name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    valid.then(|| Key::Node(name.to_string()))
}

/// The top-level keys of `@state { a: 1, b: [..] }`, or `None` when the line cannot be read.
fn state_keys(statement: &str) -> Option<BTreeSet<String>> {
    let body = statement.trim().strip_prefix("@state")?.trim();
    let body = body.strip_prefix('{')?.strip_suffix('}')?;
    let mut keys = BTreeSet::new();
    let (mut depth, mut quote, mut start) = (0i32, None::<char>, 0usize);
    let mut prev = ' ';
    let mut parts = Vec::new();
    for (i, c) in body.char_indices() {
        match quote {
            Some(q) => {
                if c == q && prev != '\\' {
                    quote = None;
                }
            }
            None => match c {
                '"' | '\'' | '`' => quote = Some(c),
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth -= 1,
                ',' if depth == 0 => {
                    parts.push(&body[start..i]);
                    start = i + 1;
                }
                _ => {}
            },
        }
        prev = c;
    }
    parts.push(&body[start..]);
    for part in parts {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (k, _) = part.split_once(':')?;
        let k = k.trim().trim_matches(|c| c == '"' || c == '\'');
        if k.is_empty() {
            return None;
        }
        keys.insert(k.to_string());
    }
    Some(keys)
}

/// Every name-like word of `text`, and for `a_b` also `a` (a `$geo_h` read keeps `geo`, a
/// `$weather_status` read keeps `weather`).
fn words(text: &str, out: &mut BTreeSet<String>) {
    for word in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')) {
        if word.is_empty() || word.starts_with(|c: char| c.is_ascii_digit()) {
            continue;
        }
        out.insert(word.to_string());
        let mut at = 0;
        while let Some(i) = word[at..].find('_') {
            out.insert(word[..at + i].to_string());
            at += i + 1;
        }
    }
}

/// One statement per name, with its latest text, in the order of the latest definitions (the
/// order that keeps "a later statement wins"). `@state` lines whose keys all reappear later
/// go away. Widgets, computes and actions that nothing kept refers to go away too, unless the
/// workspace has no `root` yet (a repair round on a partial workspace).
pub fn fold_statements(statements: &[String]) -> String {
    let mut last: BTreeMap<Key, usize> = BTreeMap::new();
    let mut states: Vec<(usize, Option<BTreeSet<String>>)> = Vec::new();
    let root = Key::Node("root".to_string());
    for (i, s) in statements.iter().enumerate() {
        match key_of(s) {
            Some(Key::State) => states.push((i, state_keys(s))),
            Some(Key::BareRoot) => {
                if !last.contains_key(&root) {
                    last.insert(root.clone(), i);
                }
            }
            Some(k) => {
                last.insert(k, i);
            }
            None => {}
        }
    }

    let mut kept: BTreeMap<usize, Key> = BTreeMap::new();
    for (k, i) in &last {
        kept.insert(*i, k.clone());
    }
    for (n, (i, keys)) in states.iter().enumerate() {
        let shadowed = keys.as_ref().is_some_and(|ks| {
            let later: BTreeSet<&String> = states[n + 1..]
                .iter()
                .filter_map(|(_, k)| k.as_ref())
                .flatten()
                .collect();
            !ks.is_empty() && ks.iter().all(|k| later.contains(k))
        });
        if !shadowed {
            kept.insert(*i, Key::State);
        }
    }

    // Reachability from what acts by itself and from `root`.
    if last.contains_key(&Key::Node("root".to_string())) {
        let mut live: BTreeSet<usize> = kept
            .iter()
            .filter(|(_, k)| k.always_kept() || **k == Key::Node("root".to_string()))
            .map(|(i, _)| *i)
            .collect();
        loop {
            let mut seen = BTreeSet::new();
            for i in &live {
                words(&statements[*i], &mut seen);
            }
            let before = live.len();
            for (i, k) in &kept {
                if live.contains(i) {
                    continue;
                }
                if k.name().is_some_and(|n| seen.contains(n)) {
                    live.insert(*i);
                }
            }
            if live.len() == before {
                break;
            }
        }
        kept.retain(|i, _| live.contains(i));
    }

    let mut out = String::new();
    for i in kept.keys() {
        out.push_str(statements[*i].trim());
        out.push('\n');
    }
    out
}

/// The statements of a folded workspace by display name (`scene`, `root`, `@meta`, `@state`,
/// `@source orders`, `@every 1000`), for change summaries between two versions.
pub fn named_statements(text: &str) -> BTreeMap<String, String> {
    let mut parser = crate::StreamingParser::new();
    parser.parse_document(text);
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    for s in &parser.arena.statements {
        let name = match key_of(s) {
            Some(Key::Meta) => "@meta".to_string(),
            Some(Key::State) => {
                let entry = out.entry("@state".to_string()).or_default();
                entry.push_str(s.trim());
                entry.push('\n');
                continue;
            }
            Some(Key::Every(ms)) => format!("@every {ms}"),
            Some(Key::Source(n)) => format!("@source {n}"),
            Some(Key::Input(n)) => format!("@input {n}"),
            Some(Key::Shader(n)) => format!("@shader {n}"),
            Some(Key::Compute(n)) | Some(Key::Node(n)) => n,
            Some(Key::Action(n)) => format!("@{n}"),
            Some(Key::BareRoot) => "root".to_string(),
            None => continue,
        };
        out.insert(name, s.trim().to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::fold_statements;

    fn fold(text: &str) -> String {
        let mut parser = crate::StreamingParser::new();
        parser.parse_document(text);
        fold_statements(&parser.arena.statements)
    }

    #[test]
    fn the_latest_definition_of_each_name_is_the_only_one_left() {
        let log = "@meta { title: \"Sphere viewer\" }\n\
@state { rx: 0, zoom: 1 }\n\
@compute scene = sphere($rx)\n\
@action reset() = $rx = 0\n\
toolbar = Stack(children: [Button(\"Reset\", @reset)])\n\
root = Stack(children: [toolbar, Canvas2D(commands: $scene)])\n\
@meta { title: \"Pyramid viewer\" }\n\
@state { rx: 0, zoom: 1, spin: true }\n\
@compute scene = pyramid($rx)\n\
root = Stack(children: [Canvas2D(commands: $scene), Toggle(binding: $spin)])\n";
        let folded = fold(log);
        assert_eq!(folded.matches("@compute scene").count(), 1, "{folded}");
        assert!(folded.contains("pyramid($rx)") && !folded.contains("sphere("), "{folded}");
        assert!(folded.contains("Pyramid viewer") && !folded.contains("Sphere viewer"), "{folded}");
        assert_eq!(folded.matches("@state").count(), 1, "{folded}");
        // Nothing refers to the old toolbar and its action any more.
        assert!(!folded.contains("toolbar") && !folded.contains("@action reset"), "{folded}");
    }

    #[test]
    fn a_multi_line_compute_and_a_partial_state_stay() {
        let log = "@state { a: 1, b: 2 }\n\
@compute total = (() => {\n\
  const x = $a + $b;\n\
  return x;\n\
})()\n\
@every 1000 = $a = $a + 1\n\
@state { b: 3 }\n\
root = Text(text: $total)\n";
        let folded = fold(log);
        assert!(folded.contains("@state { a: 1, b: 2 }") && folded.contains("@state { b: 3 }"), "{folded}");
        assert!(folded.contains("return x;") && folded.contains("@every 1000"), "{folded}");
        let mut again = crate::StreamingParser::new();
        again.parse_document(&folded);
        assert!(again.arena.compute_by_target.contains_key("total"));
    }
}
