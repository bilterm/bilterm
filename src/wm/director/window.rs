//! Floating mode of the Director console: the same console, drawn as a non-modal side window that
//! stays above the panes (and across session switches) like the agents window.
//!
//! State is only `active` + `focused`; the console content lives in [`super::DirectorConsoleState`]
//! and is drawn and driven by the modal's code (`ui::director_console`, `input::director_console`).
//! Everything is reachable as [`super::op::DirectorOp::Float`] / `Unfloat` / `Close` / `Toggle`.

use ratatui::layout::Rect;

use crate::wm::WindowManager;

/// Floating console state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DirectorWindowState {
    /// The window is open (drawn above the panes).
    pub active: bool,
    /// The window owns the keyboard.
    pub focused: bool,
}

impl DirectorWindowState {
    /// `true` when key input should be routed to the window.
    pub fn captures_input(&self) -> bool {
        self.active && self.focused
    }

    pub fn blur(&mut self) {
        self.focused = false;
    }
}

/// Smallest workspace in which the window is laid out.
const MIN_WS: (u16, u16) = (40, 10);

impl WindowManager {
    pub fn director_window(&self) -> &DirectorWindowState {
        &self.director.window
    }

    /// `true` while the console is open as the floating window.
    pub fn is_director_window_open(&self) -> bool {
        self.director.window.active
    }

    /// Where the floating console is drawn: right-anchored in the workspace; `None` while closed
    /// or when the workspace is too small.
    pub fn director_window_rect(&self, ws: Rect) -> Option<Rect> {
        if !self.director.window.active || ws.width < MIN_WS.0 || ws.height < MIN_WS.1 {
            return None;
        }
        let w = ws.width.saturating_sub(4).clamp(60, 100).min(ws.width);
        let h = ws.height.saturating_sub(2).clamp(12, 30).min(ws.height);
        Some(Rect::new(ws.right() - w, ws.y + (ws.height - h) / 2, w, h))
    }

    /// Where the console is drawn right now: the floating window, else the modal.
    pub fn director_console_rect(&self, ws: Rect) -> Option<Rect> {
        if self.director.window.active {
            self.director_window_rect(ws)
        } else if matches!(self.modal, crate::wm::Modal::DirectorConsole) {
            self.active_modal_rect(ws)
        } else {
            None
        }
    }

    /// Moves the console out of the modal into the floating window and gives it the keyboard.
    pub(crate) fn open_director_window(&mut self) {
        if matches!(self.modal, crate::wm::Modal::DirectorConsole) {
            self.modal = crate::wm::Modal::None;
        }
        self.director.window = DirectorWindowState { active: true, focused: true };
    }

    /// Closes the floating window (the keyboard goes back to the pane).
    pub(crate) fn close_director_window(&mut self) {
        self.director.window = DirectorWindowState::default();
    }
}
