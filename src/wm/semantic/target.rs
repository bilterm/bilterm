//! `resolve_target`: the one seam that turns an `@phrase` into a pane id for every pane-target
//! argument (RPC `selector` / `pane_id`, CLI `--pane`, `:find ... --pane`).
//!
//! Unlike `:go`, which may take the top hit of an ambiguous result, anything that *acts* through
//! a target must never act on a guess: only `Unique` yields a pane. `Ambiguous` and `None` are
//! refused with an error that lists the candidates, so the caller can retry with a sharper phrase
//! or an explicit pane id.

use super::op::clean_phrase;
use super::{Facts, Outcome, concepts_file, resolve};
use crate::pane::PaneId;
use crate::vt::sanitize_display;
use crate::wm::WindowManager;

/// True when `raw` is an `@phrase` target (as opposed to an id, `p3`, `w1:p3` or an agent name).
pub fn is_semantic_target(raw: &str) -> bool {
    raw.trim_start().starts_with('@')
}

fn describe(facts: &[Facts], id: u64) -> String {
    let f = facts.iter().find(|f| f.id == id);
    let title = sanitize_display(f.map_or("", |f| f.title.as_str()), 24);
    match f.map(|f| f.alias.as_str()).filter(|a| !a.is_empty()) {
        Some(a) => format!("#{id} {title} [@{}]", sanitize_display(a, 24)),
        None => format!("#{id} {title}"),
    }
}

/// Pure decision: `Unique` gives the pane; `Ambiguous` and `None` are errors listing candidates.
pub fn target_from_outcome(
    phrase: &str,
    outcome: &Outcome,
    facts: &[Facts],
) -> Result<PaneId, String> {
    let shown = sanitize_display(phrase, 60);
    match outcome {
        Outcome::Unique(h) => Ok(h.id as PaneId),
        Outcome::Ambiguous(hits) => {
            let list: Vec<String> = hits.iter().take(5).map(|h| describe(facts, h.id)).collect();
            Err(format!(
                "@{shown} is ambiguous; refusing to guess. Candidates: {}. Use a sharper phrase, :alias, or a pane id",
                list.join(", ")
            ))
        }
        Outcome::None => Err(format!("@{shown} matches no pane")),
    }
}

impl WindowManager {
    /// Resolves `raw` (`@phrase`, the `@` optional here) to a live pane, skipping `exclude`
    /// (normally the caller's own pane, so an agent never targets itself).
    pub fn resolve_target(&self, raw: &str, exclude: Option<PaneId>) -> Result<PaneId, String> {
        let phrase = clean_phrase(raw)?;
        let facts: Vec<Facts> = self
            .semantic_facts()
            .into_iter()
            .filter(|f| Some(f.id as PaneId) != exclude)
            .collect();
        let concepts = concepts_file::current();
        let outcome = resolve(&facts, &phrase, &concepts);
        target_from_outcome(&phrase, &outcome, &facts)
    }
}
