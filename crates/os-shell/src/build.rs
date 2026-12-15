//! Build rounds for a request with goals: the host plays each version and tells the model what it
//! saw, until the goals are met, nothing changes, or the round cap is reached.

use crate::SliverRuntime;
use crate::playtest::{PlayReport, playtest};
use sliver_ai_bridge::TierChoice;

pub const MAX_ROUNDS: u32 = 4;

#[derive(Debug, Default, Clone)]
pub struct BuildReport {
    pub problems: Vec<String>,
    pub play: PlayReport,
    /// `false` when the shader pixels could not be checked
    pub pixels_known: bool,
    /// the workspace moves by itself or by keys: a shader, a canvas, or code that reads `$keys`
    pub moves: bool,
}

impl BuildReport {
    pub fn score(&self) -> usize {
        self.problems.len() + self.play.failures.len()
    }
}

use crate::SLOW_SHADER_MARK as SLOW_MARK;

/// `pixels`: the shader probe result, `None` when it failed. `probe`: the same probe, run again on
/// the workspace after its play, where a game draws more objects.
pub fn report(
    rt: &SliverRuntime,
    area: (u32, u32),
    pixels: Option<Vec<String>>,
    mut probe: impl FnMut(&mut SliverRuntime) -> Option<Vec<String>>,
) -> BuildReport {
    let mut problems = rt.workspace_problems();
    let screen = rt.screen_digest(area.0, area.1);
    problems.extend(screen.layout);
    problems.extend(screen.data);
    let pixels_known = pixels.is_some();
    problems.extend(pixels.unwrap_or_default());
    let play = match playtest(&rt.host.arena().canonical_source()) {
        Ok((play, mut played)) => {
            if played.has_shader() && !problems.iter().any(|p| p.contains(SLOW_MARK)) {
                played.host.chrome.shader_time = 3.0;
                problems.extend(probe(&mut played).unwrap_or_default().into_iter().filter(|p| p.contains(SLOW_MARK)));
            }
            play
        }
        Err(e) => {
            eprintln!("SLIVER build: playtest failed: {e:#}");
            PlayReport::default()
        }
    };
    let moves = play.game
        || rt
            .host
            .arena()
            .nodes
            .values()
            .any(|n| matches!(n.kind, sliver_ui_dsl::WidgetKind::Shader | sliver_ui_dsl::WidgetKind::Canvas2D));
    BuildReport { problems, play, pixels_known, moves }
}

pub enum Step {
    Round(String),
    /// `revert`: an earlier round scored better, its source comes back
    Finish { revert: Option<String> },
}

pub struct BuildLoop {
    pub prompt: String,
    pub round: u32,
    pub cap: u32,
    best: Option<(usize, String)>,
    last_source: String,
    /// the router gives the request to the deep tier: a fast draft comes first, then the full version
    deep: bool,
    /// tier of the round that `after` just asked for
    pub next_tier: TierChoice,
    /// rounds this request gets, as far as `after` knows
    pub planned: u32,
}

impl BuildLoop {
    pub fn new(prompt: &str, deep: bool) -> Self {
        let cap = std::env::var("SLIVER_BUILD_ROUNDS").ok().and_then(|v| v.parse().ok()).unwrap_or(MAX_ROUNDS);
        let planned = if deep { cap.min(2) } else { 0 };
        Self {
            prompt: prompt.to_string(),
            round: 0,
            cap,
            best: None,
            last_source: String::new(),
            deep,
            next_tier: TierChoice::Auto,
            planned,
        }
    }

    /// Tier of the first answer: a deep request starts with a draft that streams at once.
    pub fn first_tier(&self) -> TierChoice {
        if self.drafts() { TierChoice::Fast } else { TierChoice::Auto }
    }

    fn drafts(&self) -> bool {
        self.deep && self.cap > 0
    }

    /// The prompt of the first answer: a draft asks for a short version that shows at once.
    pub fn first_prompt(&self) -> String {
        if !self.drafts() {
            return self.prompt.clone();
        }
        format!(
            "{}\n\n(First a quick draft: a short version that shows the idea within seconds, `root` early. \
The next round writes the full version over it.)",
            self.prompt
        )
    }

    /// The first answer is a draft and is still streaming.
    pub fn in_draft(&self) -> bool {
        self.drafts() && self.round == 0
    }

    /// "Round 2 of 4" for the bar, "Full version" for the round after a draft.
    pub fn label(&self) -> String {
        if self.in_draft() {
            "Draft".to_string()
        } else if self.drafts() && self.round == 1 {
            format!("Full version (round 1 of {})", self.planned.max(1))
        } else {
            format!("Round {} of {}", self.round, self.planned.max(self.round))
        }
    }

    pub fn best_source(&self) -> Option<&str> {
        self.best.as_ref().map(|(_, s)| s.as_str())
    }

    /// Esc: no new round after the one running
    pub fn stop(&mut self) {
        self.cap = self.round;
    }

    pub fn after(&mut self, source: &str, goals: &[String], report: &BuildReport, done_said: bool) -> Step {
        // rounds are for games and simulations: goals on a workspace that does not move are ignored
        let goals: &[String] = if !goals.is_empty() && !report.moves {
            eprintln!("SLIVER build: goals ignored, nothing moves by itself or by keys");
            &[]
        } else {
            goals
        };
        let score = report.score();
        if self.best.as_ref().is_none_or(|(s, _)| score <= *s) {
            self.best = Some((score, source.to_string()));
        }
        let changed = source != self.last_source;
        self.last_source = source.to_string();
        if self.drafts() && self.round == 0 {
            // the draft is on screen: the deep tier now writes the real version over it
            self.round = 1;
            self.next_tier = TierChoice::Deep;
            self.planned = if goals.is_empty() { self.cap.min(2) } else { self.cap };
            eprintln!("SLIVER build: draft scored {score}, the full version follows");
            return Step::Round(full_version_prompt(&self.prompt, report, self.planned));
        }
        // a game without goals that fails its playtest still gets the rounds
        let goals: Vec<String> = if report.play.offline {
            // the host cannot play it: rounds would be blind
            Vec::new()
        } else if goals.is_empty() && report.play.game && !report.play.failures.is_empty() {
            vec![self.prompt.clone()]
        } else {
            goals.to_vec()
        };
        // without goals: one repair, two after a draft (the full version, then its repair)
        let cap = if goals.is_empty() { self.cap.min(if self.deep { 2 } else { 1 }) } else { self.cap };
        self.planned = cap;
        let stop = self.round >= cap
            || (self.round > 0 && !changed)
            || (goals.is_empty() && score == 0)
            || (done_said && score == 0);
        let why = if self.round >= cap {
            "round cap"
        } else if self.round > 0 && !changed {
            "no change"
        } else if score == 0 && (done_said || goals.is_empty()) {
            "clean"
        } else {
            ""
        };
        eprintln!(
            "SLIVER build: round {} scored {score} ({} problem(s), {} play failure(s)), goals {}, done said {done_said}, pixels {}{}",
            self.round,
            report.problems.len(),
            report.play.failures.len(),
            goals.len(),
            if report.pixels_known { "checked" } else { "unknown" },
            if stop { format!(", stop: {why}") } else { String::new() }
        );
        if stop {
            let revert = match &self.best {
                Some((best, src)) if *best < score => Some(src.clone()),
                _ => None,
            };
            return Step::Finish { revert };
        }
        self.round += 1;
        if goals.is_empty() {
            self.next_tier = TierChoice::Auto;
            let mut all = report.problems.clone();
            all.extend(report.play.failures.iter().cloned());
            return Step::Round(crate::repair_prompt(&all));
        }
        self.next_tier = TierChoice::Deep;
        Step::Round(round_prompt(&self.prompt, &goals, report, self.round, cap))
    }
}

/// The round after a draft: the deep tier rebuilds the request at full quality over the draft.
pub fn full_version_prompt(request: &str, report: &BuildReport, cap: u32) -> String {
    let mut out = format!(
        "Round 1 of {cap} for the request: \"{request}\".\n\
The workspace above is a quick draft, written in a few seconds so the user sees something at once. \
Now write the real version, the best you can make: complete features, real interactions, and visuals with \
depth and detail (see the Look rules). Keep the names that still fit: the screen changes statement by \
statement while you write, so the user watches it improve.\n"
    );
    if !report.play.facts.is_empty() {
        out.push_str("\nWhat the host saw when it played the draft:\n");
        for f in &report.play.facts {
            out.push_str(&format!("- {f}\n"));
        }
    }
    if report.score() > 0 {
        out.push_str("\nFix too:\n");
        for p in report.play.failures.iter().chain(&report.problems) {
            out.push_str(&format!("- {p}\n"));
        }
    }
    out.push_str(
        "\nRe-emit every statement you change or add, whole, in the usual order (`@meta`, `@state`, `root` and \
the layout, then computes, actions and timers, then the `@shader` blocks). Re-emit the whole `@meta` line with \
`goals` (games and simulations) and with `next` for this version.\n",
    );
    out
}

pub fn round_prompt(request: &str, goals: &[String], report: &BuildReport, round: u32, cap: u32) -> String {
    let mut out = format!(
        "Build round {round} of {cap} for the request: \"{request}\".\n\
The host played a copy of the workspace above: it ran the `@every` timers on a simulated clock, clicked each \
button and held each key the code reads. It reports state key names, never values.\n\nGoals:\n"
    );
    for g in goals {
        out.push_str(&format!("- {g}\n"));
    }
    if !report.play.facts.is_empty() {
        out.push_str("\nWhat the host saw:\n");
        for f in &report.play.facts {
            out.push_str(&format!("- {f}\n"));
        }
    }
    if report.score() > 0 {
        out.push_str("\nFix first:\n");
        for p in report.play.failures.iter().chain(&report.problems) {
            out.push_str(&format!("- {p}\n"));
        }
    }
    out.push_str(
        "\nThis round: fix everything under \"Fix first\". Then take the goal that is weakest on screen and make it \
clearly better (gameplay, motion, visuals, feedback), and keep what works. Emit only new or changed statements, as \
complete lines with the same names; a changed `@shader` block is sent whole. When `next` no longer fits the new \
version, re-emit the whole `@meta` line. When every goal is met and nothing is left to fix, reply with the single \
line `@done`.\n",
    );
    out
}
