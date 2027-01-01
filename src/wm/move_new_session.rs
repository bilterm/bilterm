//! The move picker's "+ New session..." row: a name prompt, then the ordinary move into that name.
//! Nothing is created until the name is confirmed, so `Esc` at either step leaves no trace.

use crate::wm::session_tree::SessionNodeKind;
use crate::secure_fs::validate_safe_name;
use crate::wm::WindowManager;
use crate::wm::rename_dialog::{RenameDialogKind, RenameDialogState};
use crate::wm::window_manage::{BulkWindowOp, WindowManageOp};

impl WindowManager {
    /// Replaces the picker with the name prompt, prefilled with what was typed into the filter.
    pub(super) fn open_new_session_prompt(&mut self, picker: RenameDialogState) {
        let current_input = picker.current_input.trim().to_string();
        self.window_manage.rename_dialog = Some(RenameDialogState {
            title: "NEW SESSION".to_string(),
            subtitle: "Name for the new session (letters, digits, - and _):".to_string(),
            cursor: current_input.chars().count(),
            current_input,
            kind: RenameDialogKind::NewSession { then: Box::new(picker.kind) },
            choices: Vec::new(),
            selected: 0,
        });
    }

    /// Commits the name prompt. A refused name keeps the prompt open for correction.
    pub(super) fn commit_new_session_prompt(&mut self, prompt: RenameDialogState) -> Result<String, String> {
        let RenameDialogKind::NewSession { then } = &prompt.kind else {
            return Err("Not a new-session prompt".to_string());
        };
        let res = self.move_into_new_session(prompt.current_input.trim(), then);
        let message = match &res {
            Ok(msg) | Err(msg) => msg.clone(),
        };
        if res.is_err() {
            self.window_manage.rename_dialog = Some(prompt);
        }
        self.active_pane_mut().set_status_message(Some(message));
        res
    }

    fn move_into_new_session(&mut self, name: &str, then: &RenameDialogKind) -> Result<String, String> {
        validate_safe_name(name).map_err(|e| format!("Invalid session name: {e}"))?;
        if self.session_exists(name) {
            return Err(format!("Session '{name}' already exists"));
        }
        let target_session = name.to_string();
        let cur = self.config.history_session.trim().to_string();
        let (from_sess, windows, op) = match then {
            RenameDialogKind::MoveWindow { pane_id, switch, from, .. } => (
                from.as_str(),
                vec![*pane_id],
                WindowManageOp::Move {
                    window_id: Some(*pane_id),
                    from_session: (from != &cur).then(|| from.clone()),
                    target_session,
                    switch: *switch,
                },
            ),
            RenameDialogKind::BulkMove { .. } => (
                cur.as_str(),
                self.window_manage.selected_windows.iter().copied().collect(),
                WindowManageOp::Bulk(BulkWindowOp::Move { target_session }),
            ),
            _ => return Err("Nothing to move".to_string()),
        };
        // A saved-only source is restored first, so its window can be found.
        if from_sess != cur {
            self.hydrate_saved_session(from_sess)?;
        }
        // Checked before the name is registered, so a move that cannot happen creates nothing.
        let exists_in_source = if from_sess == cur {
            !windows.is_empty() && windows.iter().all(|id| self.panes.contains_key(id))
        } else {
            !windows.is_empty()
                && self
                    .window_manage
                    .background_sessions
                    .get(from_sess)
                    .is_some_and(|bg| windows.iter().all(|id| bg.panes.contains_key(id)))
        };
        if !exists_in_source {
            return Err("No window of this session to move".to_string());
        }
        self.daemon_state.session_tree.upsert_session(name, SessionNodeKind::Rooted, None);
        let mut order = self.ordered_sessions_with_active();
        if !order.iter().any(|s| s == name) {
            order.push(name.to_string());
        }
        self.save_session_order(order);
        self.window_manage_apply(&op)
    }
}
