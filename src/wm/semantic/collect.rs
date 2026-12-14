//! Facts collector: builds [`Facts`] from live panes. Reads only titles, the session name, the
//! working directory, the foreground program names and the typed command; never screen text.
//! A secret-looking command line (`pane::redact::classify`) is dropped entirely, so it can
//! neither match nor be echoed. Every string is `sanitize_display`-ed and capped.

use super::{Facts, MAX_TARGETS};
use crate::pane::PaneId;
use crate::pane::redact::classify;
use crate::vt::sanitize_display;
use crate::wm::WindowManager;
use crate::wm::pane_names::{KindSignals, detect_agent, head_word};
use std::path::Path;

/// Cap on any one fact string.
const FIELD_CAP: usize = 64;
/// Path segments and command words kept per target.
const LIST_CAP: usize = 12;

/// Raw inputs for one target (pure, so tests need no PTY).
#[derive(Default)]
pub struct RawFacts<'a> {
    pub id: PaneId,
    pub title: &'a str,
    pub session: &'a str,
    pub cwd: Option<&'a Path>,
    /// The command the user typed, if any.
    pub running: Option<&'a str>,
    /// Foreground program names (already program names, not command lines).
    pub foreground: &'a [String],
    pub profiles: &'a [String],
    /// User alias (`:alias`), already validated; empty or absent when unset.
    pub alias: Option<&'a str>,
}

fn clean(s: &str) -> String {
    sanitize_display(s, FIELD_CAP)
}

/// One target's facts. Tags stay empty (reserved).
pub fn facts_from(raw: &RawFacts<'_>) -> Facts {
    let running = raw
        .running
        .map(str::trim)
        .filter(|c| !c.is_empty() && classify(c).is_none());
    // a program-set title can carry a secret (`mysql -pSECRET`): keep only its head word
    let title: &str = if classify(raw.title).is_some() {
        head_word(raw.title)
    } else {
        raw.title
    };
    let mut argv: Vec<String> = raw.foreground.iter().map(|n| clean(head_word(n))).collect();
    if let Some(cmd) = running {
        argv.extend(
            cmd.split_whitespace()
                .enumerate()
                .map(|(i, w)| clean(if i == 0 { head_word(w) } else { w })),
        );
    }
    argv.retain(|w| !w.is_empty());
    argv.truncate(LIST_CAP);
    let cwd = raw
        .cwd
        .map(|p| {
            p.components()
                .filter_map(|c| match c {
                    std::path::Component::Normal(s) => Some(clean(&s.to_string_lossy())),
                    _ => None,
                })
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    // keep the deepest segments: they name the project
    let skip = cwd.len().saturating_sub(LIST_CAP);
    let agent = detect_agent(
        &KindSignals {
            foreground: raw.foreground,
            running_command: running,
            title,
            ..Default::default()
        },
        raw.profiles,
    )
    .unwrap_or_default();
    Facts {
        id: raw.id as u64,
        alias: raw.alias.map(clean).unwrap_or_default(),
        tags: Vec::new(),
        title: clean(title),
        session: clean(raw.session),
        cwd: cwd.into_iter().skip(skip).collect(),
        argv,
        agent: clean(&agent),
    }
}

/// Clears the session fact when every target carries the same one: it cannot tell panes apart
/// and would only tie them all.
pub fn drop_uniform_session(facts: &mut [Facts]) {
    if facts.windows(2).all(|w| w[0].session == w[1].session) {
        for f in facts {
            f.session.clear();
        }
    }
}

impl WindowManager {
    /// Facts of every window pane, lowest id first, at most [`MAX_TARGETS`].
    pub fn semantic_facts(&self) -> Vec<Facts> {
        let profiles = self.agent_profile_kinds();
        let mut ids: Vec<PaneId> = self.window_panes().map(|(id, _)| *id).collect();
        ids.sort_unstable();
        ids.truncate(MAX_TARGETS);
        let mut facts: Vec<Facts> = ids
            .into_iter()
            .filter_map(|id| {
                let pane = self.pane(id)?;
                let fg = crate::wm::fg_probe::probe_foreground(pane);
                let cwd = pane
                    .vt()
                    .reported_cwd()
                    .or_else(|| pane.tracked_cwd())
                    .map(|p| p.to_string_lossy().into_owned());
                let running = pane.resolve_running_command();
                Some(facts_from(&RawFacts {
                    id,
                    title: pane.title(),
                    session: &self.config.history_session,
                    cwd: cwd.as_deref().map(Path::new),
                    running: running.as_deref(),
                    foreground: &fg.names,
                    profiles: &profiles,
                    alias: pane.alias(),
                }))
            })
            .collect();
        drop_uniform_session(&mut facts);
        facts
    }
}
