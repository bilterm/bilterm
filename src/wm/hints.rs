//! The window manager's side of hints mode (`LINK-03`): the configured default, and running what a
//! pane picked. Opening goes through `Action::LinkMenu`, so it has the link menu's write gate.

use crate::action::Action;
use crate::links::LinkTarget;
use crate::links::path::PathRef;
use crate::pane::{HintAction, HintPick};
use crate::wm::WindowManager;
use crate::wm::link_menu::LinkMenuOp;

impl WindowManager {
    /// Gives the focused pane `[links] hints_default`, for the keys it handles itself.
    pub(crate) fn hand_down_hints_default(&mut self) {
        let mode = self.config().links.hints_default;
        self.active_pane_mut().hints_mode_mut().default_mode = mode;
    }

    /// `execute_wm` entry point for `:hints` and `:hints open|insert`. Never quits.
    pub(crate) fn apply_hints(&mut self, action: Action) -> bool {
        self.hand_down_hints_default();
        crate::colon_command::execute::execute_colon_command(self.active_pane_mut(), action)
    }

    /// Runs the hint the focused pane picked with the last key, if any.
    pub(crate) fn run_hint_pick(&mut self) {
        let Some(HintPick { action, hint }) = self.active_pane_mut().take_hint_pick() else { return };
        match action {
            HintAction::Copy => self.copy_hint(hint.target, &hint.text),
            HintAction::Open => {
                let at = self.hint_anchor(hint.row, hint.start_col);
                let op = match hint.target {
                    Some(LinkTarget::Url(url)) => LinkMenuOp::Open { target: Some(url), at },
                    Some(LinkTarget::Path { raw, line, col }) => LinkMenuOp::OpenFound { path: PathRef { raw, line, col }, at },
                    None => return,
                };
                // A refusal is already in the status line.
                let _ = self.apply(Action::LinkMenu(op));
            }
        }
    }

    /// Screen cell of viewport cell `(row, col)` in the focused window (`None`: not placed).
    fn hint_anchor(&self, row: u16, col: u16) -> Option<(u16, u16)> {
        let (rows, cols) = self.default_size;
        let workspace = self.shell_layout(ratatui::layout::Rect::new(0, 0, cols, rows)).workspace;
        let inner = if self.is_quick_terminal_visible() {
            crate::wm::inset_window_frame(self.quick_terminal().overlay_rect(workspace))
        } else {
            let id = self.active_pane_id();
            let (_, outer) = self.compute_workspace_rects(workspace).into_iter().find(|(pane, _)| *pane == id)?;
            if self.is_framed() { crate::wm::inset_window_frame(outer) } else { outer }
        };
        let canvas = self.active_pane().canvas_rect(inner);
        Some((canvas.x.saturating_add(col), canvas.y.saturating_add(row)))
    }
}
