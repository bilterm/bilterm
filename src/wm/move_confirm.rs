//! A drag that would move a window to another session asks first (STAB-03). `:window move` and
//! `window.move` are explicit requests and never come through here.

use crate::action::Action;
use crate::pane::PaneId;
use crate::wm::WindowManager;
use crate::wm::rename_dialog::{RenameDialogKind, RenameDialogState};
use crate::wm::window_manage::WindowManageOp;

impl WindowManager {
    /// Opens the confirmation when `action` (a drop) is a move across sessions; `false` leaves the
    /// caller to apply it at once.
    pub(in crate::wm) fn confirm_cross_session_move(&mut self, action: &Action) -> bool {
        let Action::WindowManage(WindowManageOp::Move { window_id: Some(pane_id), from_session, target_session, .. }) =
            action
        else {
            return false;
        };
        let pane_id = *pane_id;
        let from = from_session.clone().unwrap_or_else(|| self.config.history_session.clone());
        let (_, title) = self.resolve_pane_session_and_title(pane_id, Some(&from));
        let generation = self.window_generation(&from, pane_id);
        self.window_manage.inline_rename = None;
        self.window_manage.rename_dialog = Some(RenameDialogState {
            kind: RenameDialogKind::ConfirmMove { pane_id, generation, from, target: target_session.clone() },
            title: "MOVE TO SESSION?".to_string(),
            subtitle: format!("Move window #{pane_id} '{title}'"),
            current_input: String::new(),
            cursor: 0,
            choices: Vec::new(),
            selected: 0,
        });
        true
    }

    /// The confirmed move, refused if the window closed or was replaced while the dialog was open.
    pub(super) fn commit_move_confirm(
        &mut self,
        pane_id: PaneId,
        generation: Option<u64>,
        from: String,
        target: String,
    ) -> Result<String, String> {
        if generation.is_some() && self.window_generation(&from, pane_id) != generation {
            return Err(format!("Window #{pane_id} is gone; nothing was moved"));
        }
        let res = self.apply_window_manage(&WindowManageOp::Move {
            window_id: Some(pane_id),
            from_session: (from != self.config.history_session).then_some(from),
            target_session: target.clone(),
            switch: false,
        })?;
        // Keep the drawer selection on the window, under the number it landed on.
        if let Some((_, landed)) = self.window_manage.last_move {
            let rows = self.drawer_rows();
            let row = rows.iter().position(|r| {
                r.kind == crate::wm::drawer::DrawerRowKind::Pane(landed)
                    && r.navigator.as_ref().and_then(|m| m.session_name.as_deref()) == Some(target.as_str())
            });
            if let Some(row) = row {
                self.drawer.selected_index = row;
            }
        }
        Ok(res)
    }
}
