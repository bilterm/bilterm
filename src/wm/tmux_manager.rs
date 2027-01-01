//! Remote tmux manager window (`Modal::TmuxManager`): modal state and `RemoteTmuxOp` manager ops.
//!
//! Every surface (keys, mouse, colon, RPC) lowers to `Action::RemoteTmux(op)`; this file is the
//! only place that mutates the modal. Rows come from [`WindowManager::tmux_tree_rows`], so the
//! window always shows what `:tmux list` reports.

use crate::wm::tmux_manage_cmd::{RemoteRef, RemoteTmuxOp};
use crate::wm::tmux_tree::{RowKind, TreeRow};
use crate::wm::{Modal, WindowManager};

/// Status line when no remote is linked.
pub const NO_LINKS_MSG: &str = "No remote tmux links (use :ssh-tmux <dest> [session])";

impl WindowManager {
    /// Whether the remote tmux manager window is open.
    pub fn is_tmux_manager_visible(&self) -> bool {
        matches!(self.modal, Modal::TmuxManager { .. })
    }

    /// `(selected row, kill awaiting confirmation)` while the window is open; the selection is
    /// clamped to the current rows (they change as inventories arrive).
    pub fn tmux_manager_state(&self) -> Option<(usize, bool)> {
        let Modal::TmuxManager { selected, confirm_kill } = &self.modal else { return None };
        let n = self.tmux_tree_rows().len();
        Some(((*selected).min(n.saturating_sub(1)), *confirm_kill))
    }

    fn set_manager_state(&mut self, sel: usize, confirm: bool) {
        self.modal = Modal::TmuxManager { selected: sel, confirm_kill: confirm };
    }

    fn manager_status(&mut self, msg: impl Into<String>) {
        self.active_pane_mut().set_status_message(Some(msg.into()));
    }

    fn manager_error(&mut self, err: String) {
        self.record_automation_error(err.clone());
        self.manager_status(err);
    }

    /// Runs a direct op and reports its one-line result; `true` on success.
    fn manager_exec(&mut self, op: &RemoteTmuxOp) -> bool {
        match self.remote_tmux_exec(op) {
            Ok(m) => {
                self.manager_status(m);
                true
            }
            Err(e) => {
                self.manager_error(e);
                false
            }
        }
    }

    /// Closes any modal and leaves the active pane at a clean command prompt holding `text`.
    pub(crate) fn prefill_prompt_text(&mut self, text: &str, status: &str) {
        if self.refuse_api_prompt_fill() {
            return;
        }
        self.close_modal();
        let pane = self.active_pane_mut();
        if pane.copy_mode().active {
            pane.exit_copy_mode();
        }
        if pane.hints_mode().active {
            pane.exit_hints_mode();
        }
        pane.clear_canvas_search();
        pane.prompt_mut().cancel_fuzzy_search();
        pane.prompt_mut().history_popup_open = false;
        pane.set_link_raw_input(false);
        let prompt = pane.prompt_mut();
        prompt.manual_raw_override = false;
        prompt.force_command_prompt = true;
        prompt.set_text(text);
        pane.set_status_message(Some(status.to_string()));
    }

    fn open_tmux_manager(&mut self) {
        self.set_manager_state(0, false);
        self.request_tmux_inventory(None);
        if self.tmux_tree_rows().is_empty() {
            self.manager_status(NO_LINKS_MSG);
        }
    }

    /// Applies a manager-window operation (`RemoteTmuxOp::is_manager`).
    pub(crate) fn apply_tmux_manager_op(&mut self, op: &RemoteTmuxOp) {
        match op {
            RemoteTmuxOp::Open => return self.open_tmux_manager(),
            RemoteTmuxOp::Close => {
                if self.is_tmux_manager_visible() {
                    self.close_modal();
                }
                return;
            }
            RemoteTmuxOp::Toggle => {
                if self.is_tmux_manager_visible() {
                    self.close_modal();
                } else {
                    self.open_tmux_manager();
                }
                return;
            }
            _ => {}
        }
        let Some((sel, confirm)) = self.tmux_manager_state() else {
            self.manager_status("Remote tmux manager is not open (:tmux manager open)");
            return;
        };
        // Any op other than a second `x` cancels a pending kill confirmation.
        self.set_manager_state(sel, false);
        let rows = self.tmux_tree_rows();
        let last = rows.len().saturating_sub(1);
        match op {
            RemoteTmuxOp::Move(n) => {
                let to = match *n {
                    i16::MIN => 0,
                    i16::MAX => last,
                    n => (sel as i64 + i64::from(n)).clamp(0, last as i64) as usize,
                };
                self.set_manager_state(to, false);
            }
            RemoteTmuxOp::Select(i) => self.set_manager_state((*i).min(last), false),
            RemoteTmuxOp::RefreshSel => {
                self.request_tmux_inventory(None);
                let remote = rows.get(sel).map(|r| r.remote.clone());
                self.manager_exec(&RemoteTmuxOp::Refresh { remote });
            }
            _ => match rows.get(sel) {
                None => self.manager_status(NO_LINKS_MSG),
                Some(row) => self.manager_row_op(op, row, confirm),
            },
        }
    }

    fn manager_row_op(&mut self, op: &RemoteTmuxOp, row: &TreeRow, confirm: bool) {
        let at = RemoteRef::new(Some(&row.remote), row.session.as_deref());
        match op {
            RemoteTmuxOp::Activate => self.manager_activate(row),
            RemoteTmuxOp::NewWindowSel => {
                self.manager_exec(&RemoteTmuxOp::NewWindow { at, name: None });
            }
            RemoteTmuxOp::NewSessionSel => {
                let text = format!(":tmux new-session -r {} ", row.remote);
                self.prefill_prompt_text(&text, "Type the new session name and press Enter");
            }
            RemoteTmuxOp::DetachSel => self.manager_detach(row),
            RemoteTmuxOp::KillSel => self.manager_kill(row, confirm),
            RemoteTmuxOp::RenameSel => match (&row.kind, row.session.as_deref(), row.window) {
                (RowKind::Window { .. }, Some(s), Some(w)) => {
                    let text = format!(":tmux rename-window -r {} -s {s} -w @{w} ", row.remote);
                    self.prefill_prompt_text(&text, "Type the new window name and press Enter");
                }
                (RowKind::Session { .. }, Some(s), _) => {
                    let text = format!(":tmux rename-session -r {} -s {s} ", row.remote);
                    self.prefill_prompt_text(&text, "Type the new session name and press Enter");
                }
                _ => self.manager_error("Select a session or window to rename".to_string()),
            },
            _ => {}
        }
    }

    /// Primary pane of the link to `remote` (and `session` when given).
    fn manager_link_pane(&self, remote: &str, session: Option<&str>) -> Option<crate::pane::PaneId> {
        let tree = self.tmux_tree();
        let r = tree.remotes.iter().find(|r| r.remote == remote)?;
        r.links.iter().filter(|l| session.is_none_or(|s| l.session == s)).find_map(|l| l.primary_pane)
    }

    fn manager_activate(&mut self, row: &TreeRow) {
        match (&row.kind, row.session.clone(), row.window) {
            (RowKind::Remote, _, _) => match self.manager_link_pane(&row.remote, None) {
                Some(p) => {
                    self.focus_and_raise(p);
                    self.close_modal();
                }
                None => self.manager_error(format!("no pane for remote {}", row.remote)),
            },
            (RowKind::Session { .. }, Some(s), _) => match self.manager_link_pane(&row.remote, Some(&s)) {
                Some(p) => {
                    self.focus_and_raise(p);
                    self.close_modal();
                }
                None => {
                    let op = RemoteTmuxOp::Attach { remote: row.remote.clone(), session: Some(s) };
                    if self.manager_exec(&op) {
                        self.close_modal();
                    }
                }
            },
            (RowKind::Window { .. }, Some(s), Some(w)) => {
                let at = RemoteRef::new(Some(&row.remote), Some(&s));
                if self.manager_exec(&RemoteTmuxOp::SelectWindow { at, window: w }) {
                    self.close_modal();
                }
            }
            _ => {}
        }
    }

    fn manager_detach(&mut self, row: &TreeRow) {
        let sessions: Vec<String> = match &row.session {
            Some(s) => vec![s.clone()],
            None => self
                .tmux_tree()
                .remotes
                .iter()
                .filter(|r| r.remote == row.remote)
                .flat_map(|r| r.links.iter().map(|l| l.session.clone()))
                .collect(),
        };
        if sessions.is_empty() {
            self.manager_error(format!("no link to {}", row.remote));
        }
        for s in sessions {
            let at = RemoteRef::new(Some(&row.remote), Some(&s));
            self.manager_exec(&RemoteTmuxOp::Detach { at });
        }
    }

    fn manager_kill(&mut self, row: &TreeRow, confirm: bool) {
        let at = RemoteRef::new(Some(&row.remote), row.session.as_deref());
        let op = match (&row.kind, row.window) {
            (RowKind::Remote, _) => {
                self.manager_error("Cannot kill a remote; press d to detach it".to_string());
                return;
            }
            (RowKind::Session { .. }, _) => RemoteTmuxOp::KillSession { at },
            (RowKind::Window { .. }, Some(w)) => RemoteTmuxOp::KillWindow { at, window: w },
            _ => return,
        };
        if !confirm {
            let (sel, _) = self.tmux_manager_state().unwrap_or((0, false));
            self.set_manager_state(sel, true);
            self.manager_status(format!("Press x again to kill {}", row.label));
            return;
        }
        self.manager_exec(&op);
    }
}

#[cfg(test)]
#[path = "tmux_manager_tests.rs"]
mod tests;
