//! Versions of the workspace, one per turn, kept by the window.
//!
//! Undo, restore and re-run happen here, never in the model: a model cannot rebuild an old
//! state reliably. Nothing is deleted. Restoring adds a version equal to the chosen one; a
//! prompt sent from an older version adds a version whose base is that older version.
//! A version holds the folded workspace text and the prompt only: no runtime state, no loaded
//! data, no typed value.

use serde::{Deserialize, Serialize};
use sliver_host_core::HistoryCard;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TurnMode {
    New,
    Edit,
    Restore,
    Opened,
}

impl TurnMode {
    pub fn label(self) -> &'static str {
        match self {
            TurnMode::New => "New",
            TurnMode::Edit => "Edit",
            TurnMode::Restore => "Restore",
            TurnMode::Opened => "Opened",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Version {
    /// 1, 2, 3… in creation order.
    pub n: usize,
    pub mode: TurnMode,
    pub prompt: String,
    /// The version this one was made from (`None` for a new workspace).
    pub parent: Option<usize>,
    /// The folded workspace text.
    pub state: String,
    pub title: String,
    pub model: String,
    pub secs: f64,
    /// Repair rounds folded into this version.
    pub repairs: u32,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct History {
    pub id: String,
    pub versions: Vec<Version>,
    /// Index of the version on screen; `None` for an empty workspace.
    pub current: Option<usize>,
}

impl Default for History {
    fn default() -> Self {
        Self::new()
    }
}

/// "+1 ~2 −0 · scene, root": statements added, changed and removed against `base`.
pub fn change_summary(base: &str, new: &str) -> String {
    let old = sliver_ui_dsl::fold::named_statements(base);
    let now = sliver_ui_dsl::fold::named_statements(new);
    let added: Vec<&String> = now.keys().filter(|k| !old.contains_key(*k)).collect();
    let changed: Vec<&String> = now.iter().filter(|(k, v)| old.get(*k).is_some_and(|o| o != *v)).map(|(k, _)| k).collect();
    let removed = old.keys().filter(|k| !now.contains_key(*k)).count();
    if added.is_empty() && changed.is_empty() && removed == 0 {
        return "no change".to_string();
    }
    // Widget and compute names say more than `@meta` or `@state`: they come first.
    let mut names: Vec<&str> = changed.iter().chain(added.iter()).map(|s| s.as_str()).collect();
    names.sort_by_key(|n| n.starts_with('@'));
    let more = names.len().saturating_sub(3);
    names.truncate(3);
    let mut out = format!("+{} ~{} −{}", added.len(), changed.len(), removed);
    if !names.is_empty() {
        out.push_str(" · ");
        out.push_str(&names.join(", "));
        if more > 0 {
            out.push_str(&format!(" +{more}"));
        }
    }
    out
}

impl History {
    pub fn new() -> Self {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        Self { id: format!("session-{secs}"), versions: Vec::new(), current: None }
    }

    pub fn current(&self) -> Option<&Version> {
        self.current.and_then(|i| self.versions.get(i))
    }

    pub fn latest(&self) -> Option<&Version> {
        self.versions.last()
    }

    pub fn by_n(&self, n: usize) -> Option<&Version> {
        self.versions.iter().find(|v| v.n == n)
    }

    /// Adds a version and shows it.
    #[allow(clippy::too_many_arguments)]
    pub fn push(
        &mut self,
        mode: TurnMode,
        prompt: &str,
        parent: Option<usize>,
        state: String,
        title: &str,
        model: &str,
        secs: f64,
        repairs: u32,
    ) -> &Version {
        let base = parent.and_then(|p| self.by_n(p)).map(|v| v.state.clone()).unwrap_or_default();
        let summary = if mode == TurnMode::Restore {
            format!("same as v{}", parent.unwrap_or(0))
        } else {
            change_summary(&base, &state)
        };
        let n = self.versions.len() + 1;
        self.versions.push(Version {
            n,
            mode,
            prompt: prompt.trim().to_string(),
            parent,
            state,
            title: title.to_string(),
            model: model.to_string(),
            secs,
            repairs,
            summary,
        });
        self.current = Some(self.versions.len() - 1);
        self.versions.last().expect("just pushed")
    }

    /// An automatic repair changed the version on screen: it stays the same version.
    pub fn amend_current(&mut self, state: String, title: &str) {
        let Some(i) = self.current else { return };
        let base = self.versions[i]
            .parent
            .and_then(|p| self.by_n(p))
            .map(|v| v.state.clone())
            .unwrap_or_default();
        let v = &mut self.versions[i];
        if v.state == state {
            return;
        }
        v.summary = change_summary(&base, &state);
        v.state = state;
        v.title = title.to_string();
        v.repairs += 1;
    }

    /// Shows the version at `index`.
    pub fn view(&mut self, index: usize) -> Option<&Version> {
        if index < self.versions.len() {
            self.current = Some(index);
        }
        self.current()
    }

    /// Shows the previous (`-1`) or next (`+1`) version in creation order.
    pub fn step(&mut self, delta: isize) -> Option<&Version> {
        let last = self.versions.len().checked_sub(1)?;
        let at = self.current.unwrap_or(last) as isize + delta;
        if at < 0 || at > last as isize {
            return None;
        }
        self.view(at as usize)
    }

    /// No version on screen (an empty workspace before a new prompt).
    pub fn detach(&mut self) {
        self.current = None;
    }

    /// Adds a copy of the version on screen as the newest one.
    pub fn restore_current(&mut self) -> Option<&Version> {
        let v = self.current()?.clone();
        Some(self.push(TurnMode::Restore, &v.prompt, Some(v.n), v.state, &v.title, "", 0.0, 0))
    }

    /// (version on screen, latest version) when an older version is on screen.
    pub fn viewing_old(&self) -> Option<(usize, usize)> {
        let i = self.current?;
        let last = self.versions.len().checked_sub(1)?;
        (i != last).then(|| (self.versions[i].n, self.versions[last].n))
    }

    pub fn cards(&self) -> Vec<HistoryCard> {
        self.versions
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let prev = i.checked_sub(1).map(|p| self.versions[p].n);
                let mut detail = Vec::new();
                if v.mode == TurnMode::Edit && v.parent.is_some() && v.parent != prev {
                    detail.push(format!("from v{}", v.parent.unwrap_or(0)));
                }
                if !v.model.is_empty() {
                    detail.push(v.model.clone());
                }
                if v.secs > 0.0 {
                    detail.push(format!("{:.1} s", v.secs));
                }
                match v.repairs {
                    0 => {}
                    1 => detail.push("1 auto repair".to_string()),
                    r => detail.push(format!("{r} auto repairs")),
                }
                HistoryCard {
                    version: v.n,
                    mode: v.mode.label().to_string(),
                    prompt: if v.prompt.is_empty() { v.title.clone() } else { v.prompt.clone() },
                    summary: v.summary.clone(),
                    detail: detail.join(" · "),
                    current: self.current == Some(i),
                }
            })
            .collect()
    }

    /// Writes the history to `~/.sliver/history/<id>.json` (or `$SLIVER_HISTORY_DIR`). The file
    /// holds the prompts typed in the command bar and the workspace texts only.
    pub fn save(&self) -> std::io::Result<PathBuf> {
        let dir = match std::env::var_os("SLIVER_HISTORY_DIR") {
            Some(d) if !d.is_empty() => PathBuf::from(d),
            _ => std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".sliver")
                .join("history"),
        };
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(format!("{}.json", self.id));
        let json = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(&path, json)?;
        // The file holds the prompts the user typed: only the user's account reads it.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        }
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPHERE: &str = "@meta { title: \"Sphere\" }\n@compute scene = sphere()\nroot = Canvas2D(commands: $scene)\n";
    const CUBE: &str = "@meta { title: \"Cube\" }\n@compute scene = cube()\nroot = Canvas2D(commands: $scene)\n";

    #[test]
    fn versions_are_never_deleted_and_restore_adds_one() {
        let mut h = History::new();
        h.push(TurnMode::New, "3d sphere", None, SPHERE.into(), "Sphere", "m", 1.0, 0);
        h.push(TurnMode::Edit, "3d cube", Some(1), CUBE.into(), "Cube", "m", 1.0, 0);
        assert_eq!(h.versions[1].summary, "+0 ~2 −0 · scene, @meta");
        assert_eq!(h.step(-1).map(|v| v.n), Some(1));
        assert_eq!(h.viewing_old(), Some((1, 2)));
        assert_eq!(h.restore_current().map(|v| (v.n, v.parent)), Some((3, Some(1))));
        assert_eq!(h.versions.len(), 3);
        assert_eq!(h.viewing_old(), None);
        assert_eq!(h.current().map(|v| v.state.as_str()), Some(SPHERE));
        // A prompt from an older version gets that version as base; nothing after it is lost.
        h.step(-2);
        h.push(TurnMode::Edit, "make it red", Some(1), SPHERE.replace("sphere()", "sphere(\"red\")"), "Sphere", "m", 1.0, 0);
        let cards = h.cards();
        assert_eq!(cards.len(), 4);
        assert!(cards[3].detail.starts_with("from v1"), "{:?}", cards[3]);
        assert!(cards[3].current && !cards[1].current);
    }

    #[test]
    fn a_repair_amends_the_version_on_screen() {
        let mut h = History::new();
        h.push(TurnMode::New, "3d sphere", None, SPHERE.into(), "Sphere", "m", 1.0, 0);
        h.amend_current(CUBE.into(), "Cube");
        assert_eq!(h.versions.len(), 1);
        assert_eq!(h.versions[0].repairs, 1);
        assert_eq!(h.cards()[0].detail, "m · 1.0 s · 1 auto repair");
    }
}
