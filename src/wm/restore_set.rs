//! Every live session across restarts (R6). Child module of `resilience`.
//!
//! `<session_dir>/workspace.restore` lists every session of the run that owns it: the active one,
//! the ones parked in the background and the ones still waiting from an earlier run. The next
//! start brings up the session it starts in and keeps the others in `pending_restore`; each is
//! built (and its commands queued on the paced scheduler) when first focused, or one at a time
//! with `[restore] background = "trickle"`. A session that was ended is simply not listed.

use serde::{Deserialize, Serialize};

use super::restore_final::{keep_ended, still_held, CLEAN_QUIT};
use super::*;
use crate::config::restore::{RestoreBackground, RestoreMode};
use crate::wm::window_manage::BackgroundSessionState;

const FILE: &str = "workspace.restore";
/// Sessions read back from the file, at most.
const MAX_SESSIONS: usize = 128;
/// Prompt history entries kept per window.
const MAX_HISTORY: usize = 500;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(in crate::wm) struct RestoreSet {
    owner_pid: u32,
    /// Absent on checkpoints: the run that wrote them did not end cleanly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    quit_reason: Option<String>,
    /// The session that was in front.
    active: String,
    /// The session whose `.running` marker the owner holds.
    marker: String,
    #[serde(default)]
    sessions: Vec<SavedWorkspaceSession>,
}

/// The final set, kept so a quit hand-off can record which processes it kept.
pub(super) struct FinalSet {
    path: PathBuf,
    set: RestoreSet,
    pids: std::collections::BTreeMap<String, Vec<u32>>,
}

/// What a start found in the file.
#[derive(Default)]
pub(super) struct Found {
    /// The started session's entry and its age, when it was not the active one.
    pub(super) mine: Option<(SavedWorkspaceSession, Option<Duration>)>,
    /// The owner died, and held the marker of another session than the started one.
    pub(super) crashed: bool,
    /// Sessions now waiting for focus.
    pub(super) pending: usize,
    /// No other running instance owns the file.
    pub(super) ownable: bool,
}

pub(super) fn write_set(path: &Path, set: &RestoreSet) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        let _ = crate::secure_fs::create_private_dir_all(dir);
    }
    let text = toml::to_string(set).map_err(|e| e.to_string())?;
    write_private_file_durable(path, text.as_bytes()).map_err(|e| e.to_string())
}

fn running(bg: &BackgroundSessionState) -> bool {
    bg.panes.values().any(|p| !p.has_exited())
}

impl WindowManager {
    fn restore_set_path(&self) -> Option<PathBuf> {
        Some(self.resolve_session_dir().ok()?.join(FILE))
    }

    /// The file, if it parses and no other running instance owns it (`Err` when one does).
    fn read_restore_set(&self) -> Result<Option<(RestoreSet, Option<Duration>)>, ()> {
        let Some(path) = self.restore_set_path() else { return Ok(None) };
        let valid = |t: &str| toml::from_str::<RestoreSet>(t).is_ok();
        let Ok((text, _)) = read_with_backup(&path, &valid) else { return Ok(None) };
        let Ok(mut set) = toml::from_str::<RestoreSet>(&text) else { return Ok(None) };
        if marker_owner_alive(set.owner_pid) {
            return Err(());
        }
        set.sessions.truncate(MAX_SESSIONS);
        set.sessions.retain(|s| sanitize(&s.name) == s.name && (s.empty_session || !s.panes.is_empty()));
        let age = std::fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        Ok(Some((set, age)))
    }

    /// Snapshot of a session parked in the background.
    fn snapshot_parked(&self, name: &str, bg: &BackgroundSessionState) -> SavedWorkspaceSession {
        let panes: Vec<_> = bg
            .panes
            .values()
            .filter(|p| !p.empty_placeholder)
            .map(|p| {
                let chrome = bg.pane_chrome.get(&p.id()).cloned().unwrap_or_default();
                let mail = p.mail_name();
                self.saved_pane_state(p, chrome, mail.map(|m| m.name.clone()), mail.is_some_and(|m| m.auto))
            })
            .collect();
        let empty = panes.is_empty();
        let (split_tree, z) = {
            let mut full_tree = bg.split_tree.clone();
            for &id in bg.float_layer.order.iter().rev() {
                if bg.panes.contains_key(&id) && !full_tree.contains(id) {
                    let slot_hint = bg.float_layer.slots.get(&id).and_then(|s| s.as_ref());
                    let fallback = bg.z_stack.order().iter().rev().copied().find(|l| full_tree.contains(*l));
                    crate::wm::tray::slot::restore_leaf(&mut full_tree, id, slot_hint, fallback);
                }
            }
            if bg.tray.is_empty() {
                (full_tree, bg.z_stack.clone())
            } else {
                crate::wm::tray::persist::full_view(&full_tree, &bg.z_stack, &bg.tray)
            }
        };
        SavedWorkspaceSession {
            name: name.to_string(),
            format_version: crate::wm::session::SESSION_FORMAT_VERSION,
            layout_mode: bg.layout_mode,
            split_tree: if empty { crate::wm::split_tree::SplitTree::new(1) } else { split_tree },
            z_order: if empty { vec![1] } else { z.order().to_vec() },
            z_geometries: bg.z_stack.geometries().iter().map(|(k, v)| (k.to_string(), *v)).collect(),
            zoomed_pane: bg.zoomed_pane,
            detached: false,
            panes,
            selected_windows: bg.selected_windows.clone(),
            empty_session: empty,
            window_order: if empty { Vec::new() } else { bg.ordered_window_ids() },
            quick_terminal: bg.quick_terminal.as_ref().and_then(Self::saved_form_of_quick_terminal),
            tray: bg.tray.saved_items(),
            float_layer: if empty { Vec::new() } else { bg.float_layer.order.clone() },
            focus_window: bg.float_layer.focus,
            quit_reason: None,
            mid_wave: self.restore_launching(name),
            held_pids: Vec::new(),
            font: self.saved_font(),
        }
    }

    /// Every session but the active one: running background sessions and those still waiting.
    pub(in crate::wm) fn other_live_sessions(&self) -> Vec<SavedWorkspaceSession> {
        let active = &self.config.history_session;
        let mut out: Vec<SavedWorkspaceSession> = self
            .window_manage
            .background_sessions
            .iter()
            .filter(|(n, bg)| *n != active && running(bg))
            .map(|(n, bg)| self.snapshot_parked(n, bg))
            .collect();
        let waiting = self.window_manage.pending_restore.iter();
        let live: Vec<String> = out.iter().map(|s| s.name.clone()).collect();
        out.extend(waiting.filter(|(n, _)| *n != active && !live.contains(n)).map(|(_, s)| s.clone()));
        out
    }

    fn build_restore_set(&self, quit_reason: Option<String>) -> RestoreSet {
        let active = self.config.history_session.clone();
        let mut sessions = Vec::new();
        let ended = self.resilience.last_session_ended || (self.all_panes_exited() && !self.is_session_empty());
        if !ended {
            sessions.push(self.snapshot_session(&active));
        }
        sessions.extend(self.other_live_sessions());
        for p in sessions.iter_mut().flat_map(|s| &mut s.panes) {
            let skip = p.history.len().saturating_sub(MAX_HISTORY);
            p.history.drain(..skip);
            p.yank_history.clear();
        }
        let marker = self.resilience.marker_session.clone();
        RestoreSet { owner_pid: std::process::id(), quit_reason, active, marker, sessions }
    }

    /// The set a background checkpoint writes, when this run owns the file.
    pub(super) fn live_restore_set(&self) -> Option<(PathBuf, Box<RestoreSet>)> {
        if !self.resilience.owns_set {
            return None;
        }
        Some((self.restore_set_path()?, Box::new(self.build_restore_set(None))))
    }

    /// Writes the set of a clean quit, while every program is still alive.
    pub(super) fn write_final_restore_set(&mut self) {
        if !self.resilience.owns_set || self.config.restore.mode == RestoreMode::Off {
            return;
        }
        let Some(path) = self.restore_set_path() else { return };
        let previous = self.read_restore_set_text(&path);
        let mut set = self.build_restore_set(Some(CLEAN_QUIT.to_string()));
        let mut pids = std::collections::BTreeMap::new();
        for s in &mut set.sessions {
            s.mid_wave = false;
            let panes = if s.name == self.config.history_session {
                Some(&self.panes)
            } else {
                self.window_manage.background_sessions.get(&s.name).map(|b| &b.panes)
            };
            if let Some(panes) = panes {
                let old = previous.as_ref().and_then(|p| p.sessions.iter().find(|o| o.name == s.name));
                keep_ended(panes, s, old);
                pids.insert(s.name.clone(), panes.values().filter_map(|p| p.child_pid()).collect::<Vec<u32>>());
            }
        }
        if let Err(e) = write_set(&path, &set) {
            tracing::warn!(error = %e, "final session list write failed");
        }
        self.resilience.final_set = Some(FinalSet { path, set, pids });
    }

    fn read_restore_set_text(&self, path: &Path) -> Option<RestoreSet> {
        let valid = |t: &str| toml::from_str::<RestoreSet>(t).is_ok();
        toml::from_str(&read_with_backup(path, &valid).ok()?.0).ok()
    }

    /// Records the processes a quit hand-off kept running, so they are not started a second time.
    pub(super) fn restore_set_held(&mut self, held: &[u32]) {
        let Some(f) = self.resilience.final_set.as_mut() else { return };
        for s in &mut f.set.sessions {
            // A session whose process ids are unknown counts as held only when it was in front.
            s.held_pids = match f.pids.get(&s.name).filter(|p| !p.is_empty()) {
                Some(own) => own.iter().copied().filter(|p| held.contains(p)).collect(),
                None if s.name == f.set.active => held.to_vec(),
                None => Vec::new(),
            };
        }
        if let Err(e) = write_set(&f.path, &f.set) {
            tracing::warn!(error = %e, "final session list write failed");
        }
    }

    /// Queues the previous run's other sessions and picks out the started one's entry.
    pub(super) fn load_restore_set(&mut self, sess: &str) -> Found {
        let (set, age) = match self.read_restore_set() {
            Err(()) => return Found::default(),
            Ok(None) => return Found { ownable: true, ..Found::default() },
            Ok(Some(found)) => found,
        };
        let mut found = Found { ownable: true, ..Found::default() };
        if self.config.restore.mode == RestoreMode::Off {
            return found;
        }
        if set.quit_reason.is_none()
            && set.marker != sess
            && sanitize(&set.marker) == set.marker
            && let Some(path) = self.restore_set_path()
        {
            let marker = path.with_file_name(format!("{}.running", set.marker));
            let dead = std::fs::read_to_string(&marker).ok().and_then(|s| s.trim().parse::<u32>().ok());
            if dead.is_some_and(|pid| !marker_owner_alive(pid)) {
                found.crashed = std::fs::remove_file(&marker).is_ok();
            }
        }
        // Died while a restore was launching: everything comes back parked.
        let safe = set.quit_reason.is_none() && set.sessions.iter().any(|s| s.mid_wave);
        let mut others = Vec::new();
        for mut s in set.sessions {
            s.mid_wave = safe;
            if s.name != sess {
                if !still_held(&s, age) {
                    others.push(s);
                }
            } else if set.active != sess {
                found.mine = Some((s, age));
            }
        }
        found.pending = self.restore_adopt_pending(others);
        found
    }

    /// Adds `sessions` to the waiting list (skipping any already live); returns how many wait.
    pub fn restore_adopt_pending(&mut self, sessions: Vec<SavedWorkspaceSession>) -> usize {
        if self.config.restore.mode == RestoreMode::Off {
            return 0;
        }
        for s in sessions.into_iter().take(MAX_SESSIONS) {
            let name = s.name.clone();
            // The lists come from our own files, but ids size counters: reject absurd ones.
            if s.panes.len() > 256
                || s.panes.iter().any(|p| p.id == 0 || p.id >= 1 << 20)
                || name != sanitize(&name)
                || name == self.config.history_session
                || self.window_manage.background_sessions.contains_key(&name)
            {
                continue;
            }
            self.window_manage.pending_restore.insert(name.clone(), s);
            self.daemon_state.session_tree.upsert_session(&name, crate::wm::session_tree::SessionNodeKind::Rooted, None);
        }
        self.drawer.invalidate_saved_sessions();
        self.window_manage.pending_restore.len()
    }

    /// Whether `name` is waiting to be restored.
    pub fn restore_is_pending(&self, name: &str) -> bool {
        self.window_manage.pending_restore.contains_key(name)
    }

    /// Builds the waiting session `name` into the (emptied) active slot, which the caller has
    /// already renamed to it. Returns the window count.
    pub(in crate::wm) fn restore_materialize(&mut self, name: &str) -> usize {
        let Some(snap) = self.window_manage.pending_restore.remove(name) else { return 0 };
        if snap.mid_wave {
            self.restore_safe_mode_next();
        }
        let panes = self.apply_saved_session_snapshot(&snap);
        self.daemon_state.session_panes.insert(name.to_string(), panes);
        panes
    }

    /// `background = "trickle"`: once nothing is left to launch, bring up the next waiting
    /// session in the background.
    pub(in crate::wm) fn restore_trickle_next(&mut self) {
        if self.config.restore.background != RestoreBackground::Trickle || !self.restore_idle() {
            return;
        }
        let Some(name) = self.window_manage.pending_restore.keys().next().cloned() else { return };
        if let Err(e) = self.hydrate_saved_session(&name) {
            tracing::warn!(session = %name, error = %e, "background restore failed");
            self.window_manage.pending_restore.remove(&name);
        }
    }

    /// `name` was ended on purpose: nothing of it may come back.
    pub(in crate::wm) fn restore_forget_ended(&mut self, name: &str) {
        self.restore_drop_session(name);
        if let Ok(dir) = self.resolve_session_dir() {
            let ckpt = dir.join(format!("{}.ckpt", sanitize(name)));
            let _ = std::fs::remove_file(crate::secure_fs::backup_path(&ckpt));
            let _ = std::fs::remove_file(ckpt);
        }
    }

    /// The last session is being ended and bilterm quits: the quit saves nothing of it.
    pub(in crate::wm) fn restore_end_last_session(&mut self) {
        self.resilience.last_session_ended = true;
        let name = self.config.history_session.clone();
        self.restore_forget_ended(&name);
    }

    /// Restores the started session's entry after a clean quit.
    pub(super) fn resume_from_set(&mut self, sess: &str, (snap, age): (SavedWorkspaceSession, Option<Duration>)) -> Option<String> {
        if still_held(&snap, age) {
            return None;
        }
        let panes = self.apply_saved_session_snapshot(&snap);
        Some(format!("Resumed session '{sess}' from the last quit: {panes} pane(s) (:restore status)"))
    }

    /// Makes the session that was in front at the last quit or crash the current one. Call before
    /// [`Self::begin_run_resuming`], only when the user named no session.
    pub fn resume_last_active_session(&mut self) {
        if self.config.restore.mode == RestoreMode::Off {
            return;
        }
        let Ok(Some((set, age))) = self.read_restore_set() else { return };
        if set.sessions.iter().any(|s| s.name == set.active && !still_held(s, age)) {
            self.config.history_session = set.active.clone();
            self.config.active_layout_profile = set.active;
            self.sync_history_config();
        }
    }
}
