//! Host feature parity (thin-client plan PR 4, `docs/plans/thin-client-host-parity.md`).
//!
//! The session host is a headless `WindowManager` that owns real PTYs and renders for thin clients,
//! so features that the in-process UI gates on "not headless" must run there too. Every helper here
//! is host-only: for the in-process UI and for model-only daemons the answers are unchanged.

use std::path::PathBuf;
use std::time::Instant;

use super::WindowManager;
use crate::config::BiltermConfig;
use crate::vt::scrollback::{ScrollbackGovernor, SystemMemoryProbe};

impl WindowManager {
    /// True when UI-side effects (cursor blink, light-cycle, link jitter) must run: an
    /// interactive UI, or a host that composes frames for thin clients.
    pub(super) fn runs_ui_effects(&self) -> bool {
        !self.headless_mode || self.host_ptys
    }

    /// True when long-running `:daemon` / `:dos` commands should run on a worker and report back
    /// through the status line (UI, or a host serving an interactive client) instead of blocking.
    /// API/RPC-originated commands on a host stay synchronous so callers get the result.
    pub fn runs_background_jobs(&self) -> bool {
        !self.headless_mode || (self.host_ptys && !self.api_origin)
    }

    /// Replaces the model-only pieces `from_initial_pane(.., true)` installs with real ones: the
    /// scrollback governor reads real memory pressure. The quake shell spawns lazily on the first
    /// toggle of each session (`QT1`), so a host no longer holds one idle shell per session.
    pub(super) fn apply_host_parity_defaults(&mut self, _rows: u16, _cols: u16) {
        self.scrollback = ScrollbackGovernor::new(Box::new(SystemMemoryProbe));
    }

    /// Applies the user's config to a host at startup. The host keeps its own key profile and
    /// `session_on_empty` (per-client key handling is thin-client PR 3, lifecycle is PR 6). Disk persistence of
    /// sessions stays opt-in via `session_dir` (journal-backed recovery is PR 8; ending a session
    /// with persistence on changes what a transfer can pull).
    pub fn apply_host_config(&mut self, cfg: BiltermConfig) {
        self.apply_host_config_with(cfg, false);
    }

    /// [`Self::apply_host_config`]; `took_over` says the sessions came from a live transfer, so
    /// their layout (stacked, tabbed, ...) is kept instead of being reset to `default_layout_mode`.
    pub fn apply_host_config_with(&mut self, mut cfg: BiltermConfig, took_over: bool) {
        cfg.keys.profile = self.config.keys.profile;
        cfg.session_on_empty = self.config.session_on_empty;
        // A `--takeover` host already activated the sender's active session; loading the host
        // config must never overwrite `history_session` back to `"default"`.
        if took_over {
            cfg.history_session = self.config.history_session.clone();
        }
        self.apply_config(cfg);
        if !took_over {
            self.apply_default_layout_mode();
        }
        self.apply_startup_ui_defaults();
    }

    /// The per-tick UI housekeeping the in-process loop runs beside `poll_all_ptys`
    /// (`app.rs::run_loop`): speech events, find flash, pane mail, attention, origin badges.
    /// Returns true when the composed frame changed.
    pub fn ui_housekeeping_tick(&mut self, now: Instant) -> bool {
        self.drain_stt_events();
        self.find_flash_tick() | self.pane_mail_tick(now) | self.attention_tick(now) | self.sync_origin_badges()
    }
}

/// Loads the host's config the way the interactive start does (`-c <file>` or the default path).
/// A missing file yields the fresh-install defaults; an invalid one yields defaults and a message.
pub fn load_host_config(explicit: Option<PathBuf>) -> (BiltermConfig, Option<String>) {
    if let Some(path) = &explicit {
        crate::config::protected::note_config_path(path);
    }
    let Some(path) = explicit.or_else(BiltermConfig::default_path) else {
        return (BiltermConfig::default(), None);
    };
    match BiltermConfig::load(&path) {
        Ok(Some(cfg)) => (cfg, None),
        Ok(None) => (BiltermConfig::fresh_install(), None),
        Err(msg) => (BiltermConfig::default(), Some(format!("config error: {msg} (using defaults)"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wm::SplitDirection;

    #[test]
    fn predicates_separate_host_from_model_only_and_ui() {
        let model = WindowManager::new_headless(24, 80);
        assert!(!model.runs_ui_effects() && !model.runs_background_jobs());
        let host = WindowManager::new_host(24, 80).unwrap();
        assert!(host.runs_ui_effects() && host.runs_background_jobs() && !host.model_only_panes());
        let mut api = WindowManager::new_host(24, 80).unwrap();
        api.set_api_origin(true);
        assert!(!api.runs_background_jobs(), "RPC callers keep synchronous results");
    }

    #[test]
    fn remote_pane_split_never_spawns_a_local_shell_in_a_host() {
        let mut host = WindowManager::new_host(24, 80).unwrap();
        let id = host.split_focused_remote_pane(SplitDirection::Vertical).unwrap();
        assert!(host.panes()[&id].child_pid().is_none());
        assert!(host.is_host(), "host flag restored");
        let live = host.split_focused(SplitDirection::Vertical).unwrap();
        assert!(host.panes()[&live].child_pid().is_some());
    }

    #[test]
    fn host_link_state_marker_is_a_nonce_but_model_only_stays_fixed() {
        let mut host = WindowManager::new_host(24, 80).unwrap();
        assert_ne!(host.link_state_marker(), crate::tmux::pane_state::STATE_MARKER);
        let mut model = WindowManager::new_headless(24, 80);
        assert_eq!(model.link_state_marker(), crate::tmux::pane_state::STATE_MARKER);
    }

    #[test]
    fn housekeeping_tick_is_safe_on_an_idle_host() {
        let mut host = WindowManager::new_host(24, 80).unwrap();
        let _ = host.ui_housekeeping_tick(Instant::now());
    }
}
