//! Per-pane activity: which agent CLI (if any) and which foreground program a pane runs, and the
//! badge (`<glyph> <label>`) every surface shows for it (drawer, tray, pane title bar, RPC).
//!
//! The probe runs on the throttled tick in `pane_names::upgrade_auto_pane_names` for every pane,
//! not only automatically named ones. Detection is the pure [`detect_activity`] over the same
//! [`KindSignals`] automatic names use; the registry of agents is `agent_registry`.

use std::collections::HashMap;

use crate::api::JsonValue;
use crate::config::agents::AgentProfile;
use crate::pane::{PaneActivity, PaneId};
use crate::ui::glyphs::GlyphPack;
use crate::vt::sanitize_display;
use crate::wm::WindowManager;
use crate::wm::agent_registry::{self, Badge};
use crate::wm::agent_ident;
use crate::wm::agent_ident::IdSource;
use crate::wm::agent_profile;
use crate::wm::agent_scrape::{self, Claimant};
use crate::wm::fg_probe::start_unix_ms;
use crate::wm::fg_probe::{Foreground, LABEL_CAP, probe_foreground};
use crate::wm::pane_names::{KindSignals, detect_agent, head_word, slug};

/// Activity from the pane's signals: the agent (none in an editor window) and the foreground
/// program (the probed label, else the running command's program, else empty).
pub fn detect_activity(s: &KindSignals<'_>, profiles: &[String]) -> PaneActivity {
    let agent = if s.editor { None } else { detect_agent(s, profiles) };
    let process = if !s.process.is_empty() {
        s.process.to_string()
    } else {
        sanitize_display(s.running_command.map(head_word).unwrap_or(""), LABEL_CAP)
    };
    PaneActivity { agent, process }
}

impl WindowManager {
    /// Probes every window pane and stores its activity; returns the foreground probes for the
    /// automatic-name upgrade that runs in the same tick.
    pub(crate) fn refresh_pane_activity(&mut self, profiles: &[String]) -> HashMap<PaneId, Foreground> {
        let mut fgs = HashMap::new();
        let mut updates = Vec::new();
        let now = std::time::Instant::now();
        let home = self.restore_run.agent_home();
        let mut due = false;
        for (&id, pane) in self.window_panes() {
            let fg = probe_foreground(pane);
            let running = pane.resolve_running_command();
            let activity = detect_activity(
                &KindSignals {
                    editor: pane.editor().is_some(),
                    origin: None,
                    foreground: &fg.names,
                    running_command: running.as_deref(),
                    title: pane.title(),
                    process: &fg.process,
                },
                profiles,
            );
            // Conversation identity: at most once per `IDENT_EVERY` per agent pane; cleared when
            // the agent is gone. The checkpoint reads the cached value, never the disk.
            let ident = match &activity.agent {
                Some(agent) if pane.agent_ident_due(now) => {
                    due = true;
                    let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
                    let prev = pane.saved_agent();
                    Some(home.as_deref().map_or_else(
                        || prev.cloned(),
                        |h| Some(agent_ident::capture(agent, &fg, running.as_deref(), prev, h, unix)),
                    ))
                }
                None if pane.saved_agent().is_some() => Some(None),
                _ => None,
            };
            updates.push((id, activity, ident));
            fgs.insert(id, fg);
        }
        for (id, activity, ident) in updates {
            if let Some(p) = self.panes.get_mut(&id) {
                p.set_activity(activity);
                if let Some(saved) = ident {
                    p.set_saved_agent(saved, now);
                }
            }
        }
        if due && let Some(home) = home.as_deref() {
            self.scrape_agent_ids(home, &fgs, now);
        }
        fgs
    }

    /// Scrape fallback (`agent_scrape`) for the panes no better source could name.
    /// The directory walk runs on one background thread; this tick only collects claimants
    /// and applies a result that has already arrived.
    fn scrape_agent_ids(&mut self, home: &std::path::Path, fgs: &HashMap<PaneId, Foreground>, now: std::time::Instant) {
        if let Some(found) = self.restore_run.take_scrape() {
            for (id, session_id) in found {
                if let Some(p) = self.panes.get_mut(&id)
                    && let Some(mut saved) = p.saved_agent().cloned()
                    && saved.session_id.is_none()
                {
                    saved.session_id = Some(session_id);
                    saved.id_source = IdSource::Scrape;
                    p.set_saved_agent(Some(saved), now);
                }
            }
        }
        if self.restore_run.scrape_inflight() {
            return;
        }
        let mut claimants = Vec::new();
        let mut taken = std::collections::BTreeSet::new();
        for (&id, pane) in &self.panes {
            let Some(saved) = pane.saved_agent() else { continue };
            // Any id already held, including one scraped earlier, is kept. Never overwritten.
            if saved.session_id.is_some() {
                taken.extend(saved.session_id.clone());
                continue;
            }
            let started = fgs
                .get(&id)
                .filter(|f| !f.shell)
                .and_then(|f| saved.fg_pid_start.or(f.start))
                .and_then(start_unix_ms);
            if let Some(started_ms) = started
                && agent_scrape::supports(&saved.agent)
            {
                let cwd = pane.resolve_cwd().to_string_lossy().into_owned();
                let root = agent_profile::usable(&saved.agent, saved.profile.as_ref()).map(|p| std::path::PathBuf::from(&p.dir));
                claimants.push(Claimant { pane: id, agent: saved.agent.clone(), cwd, started_ms, root });
            }
        }
        self.restore_run.begin_scrape(home.to_path_buf(), claimants, taken);
    }

    /// Profile name of the pane's agent (`claude-ultra`), when not the default one.
    pub fn agent_profile_name(&self, id: PaneId) -> Option<String> {
        let saved = self.panes.get(&id)?.saved_agent()?;
        agent_profile::shown_name(&saved.agent, saved.profile.as_ref())
    }

    /// `name` of an agent row with the profile shown in its place or after it.
    pub(crate) fn agent_row_name(&self, id: PaneId, name: &str) -> String {
        let Some(profile) = self.agent_profile_name(id) else { return name.to_string() };
        let is_agent = self.panes.get(&id).and_then(|p| p.saved_agent()).is_some_and(|a| a.agent == name);
        if is_agent || name == profile { profile } else { format!("{name} ({profile})") }
    }

    fn badge_ascii(&self) -> bool {
        matches!(self.config.glyphs, GlyphPack::Ascii | GlyphPack::Cp437)
    }

    fn profile_for(&self, id: &str) -> Option<&AgentProfile> {
        self.config.agents.profiles.iter().find(|(k, _)| slug(k, 32) == id).map(|(_, v)| v)
    }

    /// The badge of a pane regardless of the `[agents.badges]` toggle (RPC data).
    pub fn pane_badge_data(&self, id: PaneId) -> Option<Badge> {
        let act = self.panes.get(&id)?.activity();
        let ascii = self.badge_ascii();
        match (&act.agent, act.process.as_str()) {
            (Some(agent), _) => Some(agent_registry::agent_badge(agent, self.profile_for(agent), ascii)),
            (None, p) if !p.is_empty() => Some(agent_registry::process_badge(p, ascii)),
            _ => None,
        }
    }

    /// The badge drawn on TUI/GUI surfaces; `None` when hidden by `[agents.badges] enabled = false`.
    pub fn pane_badge(&self, id: PaneId) -> Option<Badge> {
        if !self.config.agents.badges.enabled {
            return None;
        }
        self.pane_badge_data(id)
    }

    /// `<glyph> <label>` of the pane's badge, if shown.
    pub fn pane_badge_text(&self, id: PaneId) -> Option<String> {
        self.pane_badge(id).map(|b| b.text())
    }

    /// `activity` object of RPC / MCP pane listings: `agent` (id or null), `process`, `label`,
    /// `icon` (the glyph), `color` (`#rrggbb`), `badge` (`<icon> <label>`) and `agent_profile`
    /// (the configuration profile name, or null). Additive; present
    /// whatever the badge toggle says.
    pub fn pane_activity_json(&self, id: PaneId) -> JsonValue {
        let act = self.panes.get(&id).map(|p| p.activity().clone()).unwrap_or_default();
        let badge = self.pane_badge_data(id);
        let text = |s: Option<String>| s.map_or(JsonValue::Null, JsonValue::String);
        JsonValue::obj([
            ("agent", text(act.agent.clone())),
            ("process", JsonValue::String(act.process.clone())),
            ("label", text(badge.as_ref().map(|b| b.label.clone()))),
            ("icon", text(badge.as_ref().map(|b| b.glyph.clone()))),
            (
                "color",
                text(badge.as_ref().map(|b| format!("#{:02x}{:02x}{:02x}", b.color.0, b.color.1, b.color.2))),
            ),
            ("badge", text(badge.as_ref().map(Badge::text))),
            ("agent_profile", text(self.agent_profile_name(id))),
        ])
    }
}

#[cfg(test)]
#[path = "pane_activity_tests.rs"]
mod tests;
