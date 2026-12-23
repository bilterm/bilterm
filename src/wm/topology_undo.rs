//! `:window undo` / `:session undo`: reverting a topology change without ending a program.
//!
//! Dropping a pane kills its program, so an undo never rebuilds a window that still exists. The
//! undo entry records which pane was which window; a window that moved since is moved back, and a
//! running window the old layout has no place for is kept in `<session>-kept` (`pane_rebind`).

use std::collections::{BTreeMap, BTreeSet};

use crate::pane::{CompositePane, PaneId};
use crate::wm::pane_rebind::is_live;
use crate::wm::{SavedWorkspaceSession, WindowManager};

/// Window number to the spawn generation of the pane that had it.
type Windows = BTreeMap<PaneId, u64>;

fn identities(panes: &BTreeMap<PaneId, CompositePane>) -> Windows {
    panes.iter().filter(|(_, p)| !p.empty_placeholder).map(|(&id, p)| (id, p.spawn_generation())).collect()
}

fn number_of(panes: &BTreeMap<PaneId, CompositePane>, generation: u64) -> Option<PaneId> {
    panes.iter().find(|(_, p)| p.spawn_generation() == generation).map(|(&id, _)| id)
}

impl WindowManager {
    /// The windows of the active session and of the `affected` parked ones.
    pub(super) fn window_identities(&self, affected: &[String]) -> BTreeMap<String, Windows> {
        let mut out: BTreeMap<String, Windows> = affected
            .iter()
            .filter_map(|s| Some((s.clone(), identities(&self.window_manage.background_sessions.get(s)?.panes))))
            .collect();
        out.insert(self.config.history_session.clone(), identities(&self.panes));
        out
    }

    /// Reverts the last window or session management operation (`SES-04`).
    pub fn undo_topology(&mut self) -> Result<String, String> {
        let Some(entry) = self.window_manage.undo_stack.pop() else {
            return Err("No operations to undo".to_string());
        };
        let returned = self.return_moved_windows(&entry.windows);

        for (sess_name, snap) in entry.snapshot_before {
            let windows = entry.windows.get(&sess_name);
            if sess_name == self.config.history_session {
                self.relayout_for_undo(&snap, windows, &returned, true);
                continue;
            }
            self.layout_profiles_mem.insert(sess_name.clone(), snap.clone());
            if self.window_manage.background_sessions.contains_key(&sess_name) {
                self.with_session_active(&sess_name, |wm| {
                    wm.relayout_for_undo(&snap, windows, &returned, false);
                });
            }
        }

        self.window_manage.selected_windows = entry.selection_before;
        if entry.active_session != self.config.history_session {
            let _ = self.switch_to_session_preserving_panes(&entry.active_session);
        }

        self.maybe_autosave_layout();
        self.drawer.invalidate_saved_sessions();
        Ok(format!("Undid: {}", entry.description))
    }

    /// Runs `f` with the parked session `name` active, then puts the active session back.
    fn with_session_active(&mut self, name: &str, f: impl FnOnce(&mut Self)) {
        if name == self.config.history_session {
            return f(self);
        }
        let cur = self.config.history_session.clone();
        let cur_profile = self.config.active_layout_profile.clone();
        self.park_active_session();
        if self.activate_parked_session(name) {
            self.window_manage.borrowed_active = true;
            f(self);
            self.window_manage.borrowed_active = false;
            self.park_active_session();
        }
        let _ = self.activate_parked_session(&cur);
        self.config.active_layout_profile = cur_profile;
    }

    /// Moves every recorded window that is now in another session back to its own; returns the
    /// spawn generations of those moved. A session that is gone (ended, renamed) gets nothing back.
    fn return_moved_windows(&mut self, recorded: &BTreeMap<String, Windows>) -> BTreeSet<u64> {
        let mut returned = BTreeSet::new();
        for (home, windows) in recorded {
            if *home != self.config.history_session && !self.window_manage.background_sessions.contains_key(home) {
                continue;
            }
            for (&id, &generation) in windows {
                let here = number_of(&self.panes, generation).map(|n| (self.config.history_session.clone(), n));
                let found = here.or_else(|| {
                    self.window_manage
                        .background_sessions
                        .iter()
                        .find_map(|(s, bg)| number_of(&bg.panes, generation).map(|n| (s.clone(), n)))
                });
                let Some((at, now)) = found.filter(|(at, _)| at != home) else { continue };
                self.with_session_active(&at, |wm| {
                    if wm.is_minimized(now) {
                        let _ = wm.tray_restore_quiet(now);
                    }
                    let _ = wm.move_active_window_into_bg(now, id, home, false);
                });
                returned.insert(generation);
            }
        }
        returned
    }

    /// Applies `saved` to the active session around the panes that exist: every recorded window
    /// takes its old number and slot, running windows the layout does not know are parked. In the
    /// front session a recorded window without a program is rebuilt, which reverts its settings.
    fn relayout_for_undo(
        &mut self,
        saved: &SavedWorkspaceSession,
        recorded: Option<&Windows>,
        returned: &BTreeSet<u64>,
        front: bool,
    ) {
        let numbers: BTreeMap<u64, PaneId> =
            recorded.into_iter().flatten().map(|(&id, &generation)| (generation, id)).collect();
        let named: BTreeSet<PaneId> = saved.panes.iter().map(|p| p.id).collect();
        self.sync_pane_names();

        // A newer window sitting on an old number steps aside, then old windows take theirs.
        let newer: Vec<PaneId> = self
            .panes
            .iter()
            .filter(|(id, p)| named.contains(id) && is_live(p) && !numbers.contains_key(&p.spawn_generation()))
            .map(|(&id, _)| id)
            .collect();
        let mut free = self.panes.keys().chain(&named).max().map_or(1, |max| max + 1);
        for id in newer {
            self.renumber_window(id, free);
            free += 1;
        }
        for (&generation, &id) in &numbers {
            if let Some(now) = number_of(&self.panes, generation)
                && now != id
                && !self.panes.contains_key(&id)
            {
                self.renumber_window(now, id);
            }
        }

        let mut reuse = BTreeMap::new();
        let mut spare = BTreeMap::new();
        for (id, pane) in std::mem::take(&mut self.panes) {
            let generation = pane.spawn_generation();
            if named.contains(&id) && (!front || is_live(&pane) || returned.contains(&generation)) {
                reuse.insert(id, pane);
            } else if is_live(&pane) {
                self.agent_mail.forget_pane(id);
                spare.insert(id, pane);
            } else {
                // Dropped with the rest of the old state when the layout replaces `self.panes`.
                self.panes.insert(id, pane);
            }
        }
        let note = self.park_unmatched_live_panes(spare);
        self.apply_saved_session_snapshot_with(saved, &mut reuse);
        if let Some(msg) = note {
            self.active_pane_mut().set_status_message(Some(msg));
        }
    }

    /// Gives window `old` of the active session the free number `new`. The layout is not touched:
    /// the caller replaces it.
    fn renumber_window(&mut self, old: PaneId, new: PaneId) {
        let Some(mut pane) = self.panes.remove(&old) else { return };
        pane.set_id(new);
        let key = crate::wm::pane_key::format_pane_key(new, pane.spawn_generation());
        self.panes.insert(new, pane);
        let session = self.config.history_session.clone();
        self.dispatch.move_pane((&session, old), (&session, new), Some(key));
        self.restore_move_pane((&session, old), (&session, new));
        let mut prompts = crate::wm::prompt_queue::PromptQueue::default();
        self.prompt_queue.move_pane(old, &mut prompts, new);
        prompts.move_pane(new, &mut self.prompt_queue, new);
        let mut mail = crate::wm::pane_mail::PaneMailTracker::default();
        self.pane_mail.move_pane(old, &mut mail, new);
        mail.move_pane(new, &mut self.pane_mail, new);
        self.agent_mail.forget_pane(old);
    }
}
