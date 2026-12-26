//! Interactive TUI Rename & Move Dialog state and input handlers (`SES-01..05`).

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use crate::pane::PaneId;
use crate::ui::rename_dialog_ui::{
    RenameDialogHit, choice_rows, choice_window_start, hit_test_rename_dialog, rename_dialog_rect,
};
use crate::wm::drawer::{DrawerRow, DrawerRowKind};
use crate::wm::window_manage::{
    BulkWindowOp, InlineRenameState, SessionManageOp, WindowManageOp,
};
use crate::wm::{ rect_contains, WindowManager};

/// Semantic operation performed when the interactive dialog is committed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenameDialogKind {
    /// Renames a window (optionally scoped to a specific session).
    Window {
        pane_id: PaneId,
        session: Option<String>,
    },
    /// Renames a session.
    Session {
        old_name: String,
    },
    /// Moves a window to a target session.
    MoveWindow {
        pane_id: PaneId,
        switch: bool,
        /// Session that holds the window; window ids are only unique inside it.
        from: String,
        /// Session that was active when the dialog opened.
        opened_in: String,
    },
    /// Moves all currently selected windows of session `from` to a target session.
    BulkMove { from: String },
    /// Prepends a prefix to all currently selected windows.
    BulkRenamePrefix,
    /// "Move this window to that session?" after a drag and drop. No text input.
    ConfirmMove { pane_id: PaneId, generation: Option<u64>, from: String, target: String },
    /// Name prompt behind the move picker's [`NEW_SESSION_LABEL`] row; `then` is the pending move.
    NewSession { then: Box<RenameDialogKind> },
}

/// Runtime state of the interactive TUI Rename / Move popup dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenameDialogState {
    pub kind: RenameDialogKind,
    pub title: String,
    pub subtitle: String,
    pub current_input: String,
    /// Character index of the editing caret (`0..=current_input.chars().count()`).
    pub cursor: usize,
    /// Existing sessions offered by the move dialogs (empty for rename dialogs). The input filters
    /// them; `Up`/`Down` and click move the highlight.
    pub choices: Vec<String>,
    /// Highlighted row, as an index into [`Self::matches`].
    pub selected: usize,
}

/// `selected` value meaning "no row": the typed name is used as it stands.
const NO_ROW: usize = usize::MAX;

/// Last row of the move pickers. Not a valid session name, so it cannot collide with one.
pub const NEW_SESSION_LABEL: &str = "+ New session...";

impl RenameDialogState {
    /// Choices containing the typed text (trimmed, case-insensitive), in drawer order.
    pub fn matches(&self) -> Vec<&str> {
        let q = self.current_input.trim().to_lowercase();
        self.choices.iter().filter(|c| c.to_lowercase().contains(&q)).map(String::as_str).collect()
    }

    /// Whether the list ends with the [`NEW_SESSION_LABEL`] row (move pickers only).
    pub fn offers_new_session(&self) -> bool {
        matches!(self.kind, RenameDialogKind::MoveWindow { .. } | RenameDialogKind::BulkMove { .. })
    }

    /// Selectable rows: the matches, then the new-session row.
    pub fn row_count(&self) -> usize {
        self.matches().len() + usize::from(self.offers_new_session())
    }

    /// Whether the new-session row is highlighted.
    pub fn on_new_session_row(&self) -> bool {
        self.offers_new_session() && self.highlighted() == Some(self.matches().len())
    }

    /// Index of the highlighted row (see [`Self::row_count`]), `None` when there is none.
    pub fn highlighted(&self) -> Option<usize> {
        let n = self.row_count();
        (n > 0 && self.selected != NO_ROW).then(|| self.selected.min(n - 1))
    }

    /// Name on the highlighted row.
    pub fn highlighted_name(&self) -> Option<&str> {
        self.highlighted().and_then(|i| self.matches().get(i).copied())
    }

    /// Moves the highlight by `delta` rows, wrapping within the matches.
    pub fn pick_choice(&mut self, delta: i32) {
        let n = self.row_count() as i64;
        if n > 0 {
            let from = self.highlighted().map_or(if delta > 0 { -1 } else { 0 }, |i| i as i64);
            self.selected = (from + i64::from(delta)).rem_euclid(n) as usize;
        }
    }

    /// Session a move dialog was opened in, `None` for rename dialogs.
    fn move_source(&self) -> Option<&str> {
        match &self.kind {
            RenameDialogKind::MoveWindow { from, .. } | RenameDialogKind::BulkMove { from } => Some(from),
            RenameDialogKind::NewSession { then } => match then.as_ref() {
                RenameDialogKind::MoveWindow { from, .. } | RenameDialogKind::BulkMove { from } => Some(from),
                _ => None,
            },
            _ => None,
        }
    }

    /// Session that was active when a move picker opened.
    fn opened_in(&self) -> Option<&str> {
        match &self.kind {
            RenameDialogKind::MoveWindow { opened_in, .. } => Some(opened_in),
            RenameDialogKind::NewSession { then } => match then.as_ref() {
                RenameDialogKind::MoveWindow { opened_in, .. } => Some(opened_in),
                _ => self.move_source(),
            },
            _ => self.move_source(),
        }
    }

    /// A yes-or-no dialog: typing does nothing.
    pub fn is_confirmation(&self) -> bool {
        matches!(self.kind, RenameDialogKind::ConfirmMove { .. })
    }

    /// Re-aims the highlight after the text changed: an exact name wins over an earlier substring hit,
    /// and the exact name of the source session highlights nothing (it is not a substring choice).
    fn refilter(&mut self) {
        let typed = self.current_input.trim();
        self.selected = if self.move_source() == Some(typed) || (self.offers_new_session() && typed.is_empty()) {
            NO_ROW
        } else {
            self.matches().iter().position(|c| *c == typed).unwrap_or(0)
        };
    }

    pub fn char_len(&self) -> usize {
        self.current_input.chars().count()
    }

    fn byte_index_of_char(&self, char_idx: usize) -> usize {
        self.current_input
            .char_indices()
            .nth(char_idx)
            .map(|(i, _)| i)
            .unwrap_or(self.current_input.len())
    }

    pub fn insert_char(&mut self, ch: char) {
        if self.char_len() >= 64 {
            return;
        }
        let cursor = self.cursor.min(self.char_len());
        let byte_idx = self.byte_index_of_char(cursor);
        self.current_input.insert(byte_idx, ch);
        self.cursor = cursor + 1;
        self.refilter();
    }

    pub fn backspace(&mut self) {
        let cursor = self.cursor.min(self.char_len());
        if cursor == 0 {
            return;
        }
        let start = self.byte_index_of_char(cursor - 1);
        let end = self.byte_index_of_char(cursor);
        self.current_input.replace_range(start..end, "");
        self.cursor = cursor - 1;
        self.refilter();
    }

    pub fn delete(&mut self) {
        let len = self.char_len();
        let cursor = self.cursor.min(len);
        if cursor >= len {
            return;
        }
        let start = self.byte_index_of_char(cursor);
        let end = self.byte_index_of_char(cursor + 1);
        self.current_input.replace_range(start..end, "");
        self.refilter();
    }

    pub fn move_left(&mut self) {
        self.cursor = self.cursor.min(self.char_len()).saturating_sub(1);
    }

    pub fn move_right(&mut self) {
        let len = self.char_len();
        self.cursor = (self.cursor + 1).min(len);
    }

    pub fn move_home(&mut self) {
        self.cursor = 0;
    }

    pub fn move_end(&mut self) {
        self.cursor = self.char_len();
    }

    pub fn clear(&mut self) {
        self.current_input.clear();
        self.cursor = 0;
        self.refilter();
    }

    pub fn delete_word(&mut self) {
        let cursor = self.cursor.min(self.char_len());
        if cursor == 0 {
            return;
        }
        let chars: Vec<char> = self.current_input.chars().collect();
        let mut new_cur = cursor;
        while new_cur > 0 && chars[new_cur - 1].is_whitespace() {
            new_cur -= 1;
        }
        while new_cur > 0 && !chars[new_cur - 1].is_whitespace() && chars[new_cur - 1] != '-' && chars[new_cur - 1] != '_' {
            new_cur -= 1;
        }
        if new_cur == cursor {
            new_cur = cursor.saturating_sub(1);
        }
        let start = self.byte_index_of_char(new_cur);
        let end = self.byte_index_of_char(cursor);
        self.current_input.replace_range(start..end, "");
        self.cursor = new_cur;
        self.refilter();
    }
}

impl WindowManager {
    /// Returns the active rename/move dialog state if open.
    pub fn rename_dialog(&self) -> Option<&RenameDialogState> {
        self.window_manage.rename_dialog.as_ref()
    }

    /// Returns a mutable reference to the active rename/move dialog state if open.
    pub fn rename_dialog_mut(&mut self) -> Option<&mut RenameDialogState> {
        self.window_manage.rename_dialog.as_mut()
    }

    /// Returns `true` when the interactive rename/move popup dialog is open.
    pub fn rename_dialog_open(&self) -> bool {
        self.window_manage.rename_dialog.is_some()
    }

    /// Resolves `(session_name, current_title)` for `target_id` across active, background, and saved sessions.
    pub(crate) fn resolve_pane_session_and_title(
        &self,
        target_id: PaneId,
        session_hint: Option<&str>,
    ) -> (Option<String>, String) {
        if let Some(hint) = session_hint {
            if hint == self.config.history_session
                && let Some(p) = self.panes.get(&target_id)
            {
                return (Some(hint.to_string()), p.title().to_string());
            }
            if let Some(bg) = self.window_manage.background_sessions.get(hint)
                && let Some(p) = bg.panes.get(&target_id)
            {
                return (Some(hint.to_string()), p.title().to_string());
            }
            if let Some(snap) = self.load_session_snapshot_any(hint)
                && let Some(p) = snap.panes.iter().find(|p| p.id == target_id)
            {
                let t = p.custom_name.clone().unwrap_or_else(|| p.title.clone());
                return (Some(hint.to_string()), t);
            }
        }

        if let Some(p) = self.panes.get(&target_id) {
            return (
                Some(self.config.history_session.clone()),
                p.title().to_string(),
            );
        }
        for (sess, bg) in &self.window_manage.background_sessions {
            if let Some(p) = bg.panes.get(&target_id) {
                return (Some(sess.clone()), p.title().to_string());
            }
        }
        for sess in self.list_sessions() {
            if let Some(snap) = self.load_session_snapshot_any(&sess)
                && let Some(p) = snap.panes.iter().find(|p| p.id == target_id)
            {
                let t = p.custom_name.clone().unwrap_or_else(|| p.title.clone());
                return (Some(sess), t);
            }
        }
        (session_hint.map(ToOwned::to_owned), format!("PANE #{target_id}"))
    }

    /// Opens the interactive Window Rename dialog for `pane_id` (defaulting to selected drawer pane or active pane).
    pub fn open_window_rename_dialog(&mut self, pane_id: Option<PaneId>) {
        let rows = self.drawer_rows();
        let drawer_pane = if self.drawer.focused || pane_id.is_some() {
            self.selected_drawer_pane_id()
        } else {
            None
        };
        let target_id = pane_id
            .or(drawer_pane)
            .unwrap_or_else(|| self.active_pane_id());
        let hint = if pane_id.is_none() || pane_id == drawer_pane {
            self.selected_navigator_session(&rows)
        } else {
            None
        };
        let (session, current_name) =
            self.resolve_pane_session_and_title(target_id, hint.as_deref());
        let cursor = current_name.chars().count();

        self.window_manage.inline_rename = Some(InlineRenameState {
            pane_id: target_id,
            original_name: current_name.clone(),
            current_input: current_name.clone(),
        });
        self.window_manage.rename_dialog = Some(RenameDialogState {
            kind: RenameDialogKind::Window {
                pane_id: target_id,
                session,
            },
            title: format!("RENAME WINDOW #{target_id}"),
            subtitle: format!("New name for Window #{target_id} (current: '{current_name}'):"),
            current_input: current_name,
            cursor,
            choices: Vec::new(),
            selected: 0,
        });
    }

    /// Opens the interactive Session Rename dialog for `session_name` (defaulting to selected drawer session or active session).
    pub fn open_session_rename_dialog(&mut self, session_name: Option<String>) {
        let old_name = session_name
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| self.selected_drawer_session_name());
        let cursor = old_name.chars().count();
        self.window_manage.inline_rename = None;
        self.window_manage.rename_dialog = Some(RenameDialogState {
            kind: RenameDialogKind::Session {
                old_name: old_name.clone(),
            },
            title: format!("RENAME SESSION [{old_name}]"),
            subtitle: format!("New name for session '{old_name}':"),
            current_input: old_name,
            cursor,
            choices: Vec::new(),
            selected: 0,
        });
    }

    /// Opens the interactive Move Window to Session dialog (active or parked session).
    pub fn open_window_move_dialog(&mut self, pane_id: Option<PaneId>, switch: bool) {
        self.open_window_move_dialog_from(pane_id, None, switch);
    }

    /// [`Self::open_window_move_dialog`] with an optional source session override (`DW2`).
    pub(crate) fn open_window_move_dialog_from(
        &mut self,
        pane_id: Option<PaneId>,
        from_session: Option<&str>,
        switch: bool,
    ) {
        let rows = self.drawer_rows();
        let drawer_pane = if self.drawer.focused { self.selected_drawer_pane_id() } else { None };
        let drawer_sess = if pane_id.is_none() && self.drawer.focused && drawer_pane.is_some() {
            self.selected_navigator_session(&rows)
        } else {
            None
        };
        let target_id = pane_id.or(drawer_pane).unwrap_or_else(|| self.active_pane_id());
        let from = from_session
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or(drawer_sess)
            .unwrap_or_else(|| self.config.history_session.clone());
        let subtitle = if from == self.config.history_session {
            format!("Target session for Window #{target_id} (type to filter):")
        } else {
            format!("Target session for Window #{target_id} in '{from}' (type to filter):")
        };
        self.open_move_picker(
            RenameDialogKind::MoveWindow {
                pane_id: target_id,
                switch,
                from,
                opened_in: self.config.history_session.clone(),
            },
            format!("MOVE WINDOW #{target_id} TO SESSION"),
            subtitle,
        );
    }

    /// Opens the move dialog for the drawer's selected window (menu entry and `m` key).
    pub fn open_drawer_move_dialog(&mut self) {
        let rows = self.drawer_rows();
        let pane_id = self.selected_drawer_pane_id().unwrap_or_else(|| self.active_pane_id());
        let from = if self.selected_drawer_pane_id().is_some() {
            self.selected_navigator_session(&rows)
        } else {
            None
        };
        self.release_keyboard();
        self.open_window_move_dialog_from(Some(pane_id), from.as_deref(), false);
    }

    /// Opens the interactive Bulk Move Windows dialog.
    pub fn open_bulk_move_dialog(&mut self) {
        let count = self.window_manage.selected_windows.len();
        self.open_move_picker(
            RenameDialogKind::BulkMove { from: self.config.history_session.clone() },
            format!("BULK MOVE ({count} SELECTED)"),
            "Target session for selected windows (type to filter):".to_string(),
        );
    }

    /// Shared body of the move dialogs: an empty filter field over the session list.
    fn open_move_picker(&mut self, kind: RenameDialogKind, title: String, subtitle: String) {
        let exclude = match &kind {
            RenameDialogKind::MoveWindow { from, .. } | RenameDialogKind::BulkMove { from } => from.as_str(),
            _ => self.config.history_session.trim(),
        };
        let choices = self.move_target_choices_excluding(exclude);
        self.window_manage.inline_rename = None;
        self.window_manage.rename_dialog = Some(RenameDialogState {
            kind,
            title,
            subtitle,
            current_input: String::new(),
            cursor: 0,
            choices,
            // Nothing is highlighted until the user picks or types.
            selected: NO_ROW,
        });
    }

    /// Opens the interactive Bulk Rename Prefix dialog.
    pub fn open_bulk_rename_prefix_dialog(&mut self) {
        let count = self.window_manage.selected_windows.len();
        self.window_manage.inline_rename = None;
        self.window_manage.rename_dialog = Some(RenameDialogState {
            kind: RenameDialogKind::BulkRenamePrefix,
            title: format!("BULK RENAME PREFIX ({count} SELECTED)"),
            subtitle: "Prefix to prepend to selected window names:".to_string(),
            current_input: String::new(),
            cursor: 0,
            choices: Vec::new(),
            selected: 0,
        });
    }

    /// Opens either the Window Rename dialog or Session Rename dialog depending on the selected Drawer row.
    pub fn open_drawer_rename_dialog(&mut self) {
        self.release_keyboard();
        let rows = self.drawer_rows();
        match rows.get(self.drawer.selected_index) {
            Some(DrawerRow {
                kind: DrawerRowKind::Pane(pane_id),
                ..
            }) => {
                self.open_window_rename_dialog(Some(*pane_id));
            }
            Some(DrawerRow {
                kind: DrawerRowKind::SessionHeader(s),
                ..
            }) => {
                self.open_session_rename_dialog(Some(s.clone()));
            }
            _ => {
                self.open_session_rename_dialog(None);
            }
        }
    }

    /// Sessions other than `exclude`, in drawer order, offered by the move dialogs.
    fn move_target_choices_excluding(&self, exclude: &str) -> Vec<String> {
        let cur = exclude.trim();
        self.ordered_sessions_with_active().into_iter().filter(|s| s != cur).collect()
    }

    fn clear_prefilled_rename_prompt(&mut self) {
        let text = self.active_pane().prompt().text();
        if text.starts_with(":drawer rename")
            || text.starts_with(":window rename")
            || text.starts_with(":session rename")
            || text.starts_with(":window move")
            || text.starts_with(":window bulk")
        {
            let prompt = self.active_pane_mut().prompt_mut();
            prompt.set_text("");
            prompt.force_command_prompt = false;
        }
    }

    /// Handles a key event while the rename/move dialog is open. Returns `true` if consumed.
    pub fn handle_rename_dialog_key(&mut self, key: KeyEvent) -> bool {
        if self.window_manage.rename_dialog.is_none() {
            return false;
        }
        let confirmation = self.rename_dialog().is_some_and(RenameDialogState::is_confirmation);
        let answers = matches!(key.code, KeyCode::Esc | KeyCode::Enter)
            || key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('c' | 'g'));
        if confirmation && !answers {
            return true;
        }
        match key.code {
            KeyCode::Esc => {
                self.cancel_rename_dialog();
                return true;
            }
            KeyCode::Enter => {
                let _ = self.commit_rename_dialog();
                return true;
            }
            KeyCode::Backspace => {
                if let Some(d) = self.window_manage.rename_dialog.as_mut() {
                    d.backspace();
                }
            }
            KeyCode::Delete => {
                if let Some(d) = self.window_manage.rename_dialog.as_mut() {
                    d.delete();
                }
            }
            KeyCode::Up | KeyCode::Down => {
                if let Some(d) = self.window_manage.rename_dialog.as_mut() {
                    d.pick_choice(if key.code == KeyCode::Up { -1 } else { 1 });
                }
            }
            KeyCode::Left => {
                if let Some(d) = self.window_manage.rename_dialog.as_mut() {
                    d.move_left();
                }
            }
            KeyCode::Right => {
                if let Some(d) = self.window_manage.rename_dialog.as_mut() {
                    d.move_right();
                }
            }
            KeyCode::Home => {
                if let Some(d) = self.window_manage.rename_dialog.as_mut() {
                    d.move_home();
                }
            }
            KeyCode::End => {
                if let Some(d) = self.window_manage.rename_dialog.as_mut() {
                    d.move_end();
                }
            }
            KeyCode::Char(c) if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some(d) = self.window_manage.rename_dialog.as_mut() {
                    match c.to_ascii_lowercase() {
                        'u' => d.clear(),
                        'w' => d.delete_word(),
                        'a' => d.move_home(),
                        'e' => d.move_end(),
                        'c' | 'g' => {
                            self.cancel_rename_dialog();
                            return true;
                        }
                        'v' => {
                            if let Some(clip) = crate::clipboard::get_system_clipboard() {
                                self.handle_rename_dialog_paste(&clip);
                            }
                        }
                        _ => {}
                    }
                }
            }
            KeyCode::Char(c)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                if let Some(d) = self.window_manage.rename_dialog.as_mut() {
                    d.insert_char(c);
                }
            }
            _ => {}
        }
        if let Some(new_input) = self
            .window_manage
            .rename_dialog
            .as_ref()
            .map(|d| d.current_input.clone())
            && let Some(ir) = self.window_manage.inline_rename.as_mut()
        {
            ir.current_input = new_input;
        }
        true
    }

    /// Inserts sanitized single-line pasted text into the open rename/move dialog. Returns `true` if open.
    pub fn handle_rename_dialog_paste(&mut self, pasted_text: &str) -> bool {
        let Some(d) = self.window_manage.rename_dialog.as_mut() else {
            return false;
        };
        if d.is_confirmation() {
            return true;
        }
        let clean: String = crate::vt::sanitize_paste_bytes(pasted_text)
            .chars()
            .filter(|c| !c.is_control())
            .collect();
        for ch in clean.chars() {
            d.insert_char(ch);
        }
        let new_input = d.current_input.clone();
        if let Some(ir) = self.window_manage.inline_rename.as_mut() {
            ir.current_input = new_input;
        }
        true
    }

    /// Handles a mouse event while the rename/move dialog is open. Returns `true` if consumed.
    pub fn handle_rename_dialog_mouse(&mut self, mouse: MouseEvent, area: Rect) -> bool {
        if self.window_manage.rename_dialog.is_none() {
            return false;
        }
        if let MouseEventKind::Down(MouseButton::Left) = mouse.kind {
            let Some(rect) = self.rename_dialog().map(|d| rename_dialog_rect(area, d)) else {
                return true;
            };
            if !rect_contains(rect, mouse.column, mouse.row) {
                self.cancel_rename_dialog();
                return true;
            }
            let confirmation = self.rename_dialog().is_some_and(RenameDialogState::is_confirmation);
            match hit_test_rename_dialog(rect, mouse.column, mouse.row) {
                Some(RenameDialogHit::Close) | Some(RenameDialogHit::CancelButton) => {
                    self.cancel_rename_dialog();
                }
                Some(RenameDialogHit::SaveButton) => {
                    let _ = self.commit_rename_dialog();
                }
                Some(RenameDialogHit::ClearButton) if !confirmation => {
                    if let Some(d) = self.window_manage.rename_dialog.as_mut() {
                        d.clear();
                    }
                    if let Some(ir) = self.window_manage.inline_rename.as_mut() {
                        ir.current_input.clear();
                    }
                }
                Some(RenameDialogHit::Choice(row)) => {
                    if let Some(d) = self.window_manage.rename_dialog.as_mut() {
                        let total = d.row_count();
                        let start = choice_window_start(d.highlighted(), total, choice_rows(rect));
                        if start + row < total {
                            d.selected = start + row;
                        }
                    }
                }
                Some(RenameDialogHit::InputField(col_offset)) => {
                    if let Some(d) = self.window_manage.rename_dialog.as_mut() {
                        d.cursor = col_offset.min(d.char_len());
                    }
                }
                Some(RenameDialogHit::ClearButton) | None => {}
            }
        }
        true
    }

    /// Commits the current input of the interactive rename/move dialog.
    pub fn commit_rename_dialog(&mut self) -> Result<String, String> {
        if self.rename_dialog().is_some_and(|d| {
            d.offers_new_session() && d.highlighted().is_none() && d.current_input.trim().is_empty()
        }) {
            let err = "Pick a session first".to_string();
            self.active_pane_mut().set_status_message(Some(err.clone()));
            return Err(err);
        }
        let Some(dialog) = self.window_manage.rename_dialog.take() else {
            return Err("No rename dialog open".to_string());
        };
        self.window_manage.inline_rename = None;
        self.clear_prefilled_rename_prompt();

        if dialog.opened_in().is_some_and(|active| active != self.config.history_session) {
            let err = "Active session changed; nothing was moved".to_string();
            self.active_pane_mut().set_status_message(Some(err.clone()));
            return Err(err);
        }
        if dialog.on_new_session_row() {
            self.open_new_session_prompt(dialog);
            return Ok("Name the new session".to_string());
        }
        if matches!(dialog.kind, RenameDialogKind::NewSession { .. }) {
            return self.commit_new_session_prompt(dialog);
        }

        if let RenameDialogKind::ConfirmMove { pane_id, generation, from, target } = dialog.kind {
            let res = self.commit_move_confirm(pane_id, generation, from, target);
            let (Ok(message) | Err(message)) = &res;
            self.active_pane_mut().set_status_message(Some(message.clone()));
            return res;
        }

        let input = dialog.highlighted_name().unwrap_or(dialog.current_input.trim()).to_string();
        if input.is_empty() {
            let err = "Input cannot be empty".to_string();
            self.active_pane_mut().set_status_message(Some(err.clone()));
            return Err(err);
        }

        let res = match dialog.kind {
            RenameDialogKind::Window { pane_id, session } => {
                self.rename_window_in_session(Some(pane_id), session.as_deref(), &input)
            }
            RenameDialogKind::Session { old_name } => self.session_manage_apply(
                &SessionManageOp::Rename {
                    old_name: Some(old_name),
                    new_name: input,
                },
            ),
            RenameDialogKind::MoveWindow { pane_id, switch, from, .. } => self.window_manage_apply(
                &WindowManageOp::Move {
                    window_id: Some(pane_id),
                    from_session: (from != self.config.history_session).then_some(from),
                    target_session: input,
                    switch,
                },
            ),
            RenameDialogKind::BulkMove { .. } => self.window_manage_apply(&WindowManageOp::Bulk(
                BulkWindowOp::Move {
                    target_session: input,
                },
            )),
            RenameDialogKind::BulkRenamePrefix => self.window_manage_apply(&WindowManageOp::Bulk(
                BulkWindowOp::RenamePrefix { prefix: input },
            )),
            RenameDialogKind::NewSession { .. } | RenameDialogKind::ConfirmMove { .. } => {
                Err("No name prompt".to_string())
            }
        };

        match &res {
            Ok(msg) => self.active_pane_mut().set_status_message(Some(msg.clone())),
            Err(err) => self.active_pane_mut().set_status_message(Some(err.clone())),
        }
        res
    }

    /// Cancels and closes the interactive rename/move dialog without mutating state.
    pub fn cancel_rename_dialog(&mut self) {
        self.window_manage.rename_dialog = None;
        self.window_manage.inline_rename = None;
        self.clear_prefilled_rename_prompt();
        self.active_pane_mut()
            .set_status_message(Some("Dialog canceled".to_string()));
    }
}

#[cfg(test)]
#[path = "move_picker_tests.rs"]
mod move_picker_tests;
