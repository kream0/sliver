//! Build rounds for a request with goals: the host plays each version and tells the model what it
//! saw, until the goals are met, nothing changes, or the round cap is reached.

use crate::SliverRuntime;
use crate::playtest::{PlayReport, playtest};

pub const MAX_ROUNDS: u32 = 4;

#[derive(Debug, Default, Clone)]
pub struct BuildReport {
    pub problems: Vec<String>,
    pub play: PlayReport,
    /// `false` when the shader pixels could not be checked
    pub pixels_known: bool,
}

impl BuildReport {
    pub fn score(&self) -> usize {
        self.problems.len() + self.play.failures.len()
    }
}

/// `pixels`: the shader probe result, `None` when it failed
pub fn report(rt: &SliverRuntime, pixels: Option<Vec<String>>) -> BuildReport {
    let mut problems = rt.workspace_problems();
    let pixels_known = pixels.is_some();
    problems.extend(pixels.unwrap_or_default());
    let play = match playtest(&rt.host.arena().canonical_source()) {
        Ok((play, _)) => play,
        Err(e) => {
            eprintln!("SLIVER build: playtest failed: {e:#}");
            PlayReport::default()
        }
    };
    BuildReport { problems, play, pixels_known }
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
}

impl BuildLoop {
    pub fn new(prompt: &str) -> Self {
        let cap = std::env::var("SLIVER_BUILD_ROUNDS").ok().and_then(|v| v.parse().ok()).unwrap_or(MAX_ROUNDS);
        Self { prompt: prompt.to_string(), round: 0, cap, best: None, last_source: String::new() }
    }

    pub fn best_source(&self) -> Option<&str> {
        self.best.as_ref().map(|(_, s)| s.as_str())
    }

    /// Esc: no new round after the one running
    pub fn stop(&mut self) {
        self.cap = self.round;
    }

    pub fn after(&mut self, source: &str, goals: &[String], report: &BuildReport, done_said: bool) -> Step {
        let score = report.score();
        if self.best.as_ref().is_none_or(|(s, _)| score <= *s) {
            self.best = Some((score, source.to_string()));
        }
        let changed = source != self.last_source;
        self.last_source = source.to_string();
        // a game without goals that fails its playtest still gets the rounds
        let goals: Vec<String> = if report.play.offline {
            // the host cannot play it: rounds would be blind
            Vec::new()
        } else if goals.is_empty() && report.play.game && !report.play.failures.is_empty() {
            vec![self.prompt.clone()]
        } else {
            goals.to_vec()
        };
        let cap = if goals.is_empty() { self.cap.min(1) } else { self.cap };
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
            let mut all = report.problems.clone();
            all.extend(report.play.failures.iter().cloned());
            return Step::Round(crate::repair_prompt(&all));
        }
        Step::Round(round_prompt(&self.prompt, &goals, report, self.round, cap))
    }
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
complete lines with the same names; a changed `@shader` block is sent whole. When every goal is met and nothing is \
left to fix, reply with the single line `@done`.\n",
    );
    out
}
