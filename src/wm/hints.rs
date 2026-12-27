//! Entry into hints mode through the `WindowManager` (`LINK-03`): the config default and the link
//! menu's existence rule, and where a hint is on screen.

use ratatui::layout::Rect;

use crate::action::Action;
use crate::config::links::HintsDefault;
use crate::pane::HintsMode;
use crate::wm::link_menu::API_MENU_DISABLED;
use crate::wm::{WindowManager, inset_window_frame};

impl WindowManager {
    /// The part of the screen `area` the panes are laid out in.
    pub(crate) fn workspace_area(&self, area: Rect) -> Rect {
        let mut top = u16::from(self.config().show_top_menubar && area.y == 0 && area.height >= 4);
        if top == 0 && self.shows_pill_bar(area.height) {
            top = 1; // navigator pills (non-Legacy only; never true for Legacy)
        }
        let bottom = u16::from(self.config().show_dos_fkey_bar && area.height >= 4 + top);
        Rect::new(area.x, area.y + top, area.width, area.height.saturating_sub(top + bottom))
    }

    /// Executor for `Action::HintsToggle` and `Action::HintsSet`. Never quits.
    pub(crate) fn apply_hints(&mut self, action: &Action) -> bool {
        let source = self.link_source_pane_id();
        let Some(active) = self.source_pane(source).map(|p| p.hints_mode().active) else { return false };
        match *action {
            // The person's next keys would pick a label in a list this caller chose. Injected keys
            // and colon lines reach this without the RPC gate.
            Action::HintsSet(HintsMode::Open) if self.api_path_blind() => {
                self.record_automation_error(API_MENU_DISABLED.to_string());
                self.active_pane_mut().set_status_message(Some(API_MENU_DISABLED.to_string()));
            }
            Action::HintsToggle if active => {
                if let Some(pane) = self.source_pane_mut(source) {
                    pane.exit_hints_mode();
                }
            }
            Action::HintsToggle => self.enter_hints(None),
            Action::HintsSet(mode) if active => {
                if let Some(pane) = self.source_pane_mut(source) {
                    pane.set_hints_mode(mode);
                }
            }
            Action::HintsSet(mode) => self.enter_hints(Some(mode)),
            _ => {}
        }
        false
    }

    /// Scans the source pane and shows its hints in `mode` (default: `[links] hints_default`).
    /// An API caller without the write gate always gets `Insert`.
    pub(crate) fn enter_hints(&mut self, mode: Option<HintsMode>) {
        let source = self.link_source_pane_id();
        let mode = match mode.unwrap_or(match self.config().links.hints_default {
            HintsDefault::Open => HintsMode::Open,
            HintsDefault::Insert => HintsMode::Insert,
        }) {
            _ if self.api_path_blind() => HintsMode::Insert,
            mode => mode,
        };
        let Some(pane) = self.source_pane(source) else { return };
        let spans = pane.vt().visible_link_spans(&self.link_exists_rule(source, pane));
        if let Some(pane) = self.source_pane_mut(source) {
            pane.enter_hints_with(spans, mode);
        }
    }

    /// The screen cell `(column, row)` of canvas cell `(row, col)` of the pane hints are read from
    /// (`None` when the pane has no known area).
    pub(crate) fn hint_cell(&self, row: u16, col: u16) -> Option<(u16, u16)> {
        let id = self.link_source_pane_id();
        let (rows, cols) = self.default_size;
        let ws = self.workspace_area(Rect::new(0, 0, cols, rows));
        let inner = if id == 0 {
            inset_window_frame(self.quick_terminal.overlay_rect(ws))
        } else {
            let (_, outer) = self.compute_workspace_rects(ws).into_iter().find(|(pane, _)| *pane == id)?;
            if self.is_framed() { inset_window_frame(outer) } else { outer }
        };
        let canvas = self.source_pane(id)?.canvas_rect(inner);
        (row < canvas.height && col < canvas.width).then(|| (canvas.x + col, canvas.y + row))
    }
}
