//! State keyed by window number, which is only unique inside one session.
//!
//! Queued prompts and pane mail are parked and activated with their session ([`PaneState`]), and
//! a window moved to another session takes them to the number it lands under.

use crate::pane::PaneId;
use crate::wm::WindowManager;
use crate::wm::pane_mail::PaneMailTracker;
use crate::wm::prompt_queue::PromptQueue;

/// The per-window state of a parked session.
#[derive(Debug, Default)]
pub struct PaneState {
    pub(crate) prompts: PromptQueue,
    pub(crate) mail: PaneMailTracker,
}

impl WindowManager {
    /// Takes the outgoing session's per-window state. Agent names travel on the panes themselves,
    /// so the number index is emptied and `sync_pane_names` rebuilds it for the next session.
    pub(crate) fn park_pane_state(&mut self) -> PaneState {
        self.sync_pane_names();
        for id in self.agent_mail.indexed_panes() {
            self.agent_mail.forget_pane(id);
        }
        PaneState {
            prompts: std::mem::take(&mut self.prompt_queue),
            mail: std::mem::take(&mut self.pane_mail),
        }
    }

    pub(crate) fn activate_pane_state(&mut self, state: PaneState) {
        self.prompt_queue = state.prompts;
        self.pane_mail = state.mail;
        self.sync_pane_names();
    }

    /// Source side of a move: hands window `id`'s state from the active session to `to`, where it
    /// is now window `new_id`, and ends everything that only named it by number.
    pub(crate) fn move_pane_state(&mut self, id: PaneId, to: &str, new_id: PaneId) {
        let from = self.config.history_session.clone();
        let pane_key = self
            .window_manage
            .background_sessions
            .get(to)
            .and_then(|bg| bg.panes.get(&new_id))
            .map(|p| crate::wm::pane_key::format_pane_key(new_id, p.spawn_generation()));
        self.dispatch.move_pane((&from, id), (to, new_id), pane_key);
        if let Some(bg) = self.window_manage.background_sessions.get_mut(to) {
            self.prompt_queue.move_pane(id, &mut bg.pane_state.prompts, new_id);
            self.pane_mail.move_pane(id, &mut bg.pane_state.mail, new_id);
        }
        self.restore_move_pane((&from, id), (to, new_id));
        self.agent_mail.forget_pane(id);
        self.director_on_pane_removed(id);
        if !self.window_manage.borrowed_active {
            self.fleet.remove_pane_references(id);
            self.explorer.revoke_pane(id);
            if self.artifact_studio_pane == Some(id) {
                self.artifact_studio_pane = None;
                self.artifact_studio_server = None;
            }
        }
        for pane in self.panes.values_mut() {
            if let Some(ed) = pane.editor_mut()
                && ed.preview_pane == Some(id)
            {
                ed.preview_pane = None;
                ed.preview_server = None;
            }
        }
        // The moved window's own preview pane stayed behind.
        if let Some(ed) = self
            .window_manage
            .background_sessions
            .get_mut(to)
            .and_then(|bg| bg.panes.get_mut(&new_id))
            .and_then(|p| p.editor_mut())
        {
            ed.preview_pane = None;
            ed.preview_server = None;
        }
    }
}
