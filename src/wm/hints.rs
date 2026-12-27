//! Entry into hints mode through the `WindowManager` (`LINK-03`): the config default and the link
//! menu's existence rule, and where a hint is on screen.

use ratatui::layout::Rect;

use crate::action::Action;
use crate::config::links::HintsDefault;
use crate::pane::HintsMode;
use crate::pane::PaneId;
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

    /// The pane hints act on: for a key, the pane it is handled on; for a command from the
    /// automation plane, the source pane.
    pub(crate) fn hints_pane_id(&self) -> PaneId {
        match self.automation_confine_dir {
            Some(_) => self.link_source_pane_id(),
            None if self.quick_terminal.visible => 0,
            None => self.active_pane_id(),
        }
    }

    pub(crate) fn refuse_hints(&mut self) {
        self.record_automation_error(API_MENU_DISABLED.to_string());
        self.active_pane_mut().set_status_message(Some(API_MENU_DISABLED.to_string()));
    }

    /// Executor for `Action::HintsToggle` and `Action::HintsSet`. Never quits.
    pub(crate) fn apply_hints(&mut self, action: &Action) -> bool {
        let source = self.hints_pane_id();
        let Some(active) = self.source_pane(source).map(|p| p.hints_mode().active) else { return false };
        match *action {
            // The person's next keys would pick a label in a list this caller chose. Injected keys
            // and colon lines reach this without the RPC gate.
            Action::HintsSet(HintsMode::Open) if self.api_path_blind() => self.refuse_hints(),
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

    /// Scans the hints pane and shows its hints in `mode` (default: `[links] hints_default`).
    pub(crate) fn enter_hints(&mut self, mode: Option<HintsMode>) {
        self.enter_hints_in(self.hints_pane_id(), mode);
    }

    /// An API caller without the write gate always gets a blind list, in `Insert` mode.
    fn enter_hints_in(&mut self, id: PaneId, mode: Option<HintsMode>) {
        let blind = self.api_path_blind();
        let default = match self.config().links.hints_default {
            HintsDefault::Open => HintsMode::Open,
            HintsDefault::Insert => HintsMode::Insert,
        };
        let mode = if blind { HintsMode::Insert } else { mode.unwrap_or(default) };
        let Some(pane) = self.source_pane(id) else { return };
        let spans = pane.vt().visible_link_spans(&self.link_exists_rule(id, pane));
        if let Some(pane) = self.source_pane_mut(id) {
            pane.enter_hints_with(spans, mode);
            if blind {
                pane.mark_hints_blind();
            }
        }
    }

    /// After pane `id` handled a key on its own: hints it was asked for there are scanned again
    /// here, with what only the workspace knows.
    pub(crate) fn settle_key_hints(&mut self, id: PaneId) {
        if self.source_pane_mut(id).is_some_and(|p| std::mem::take(&mut p.hints_mode_mut().requested)) {
            self.enter_hints_in(id, None);
        }
    }

    /// The screen cell `(column, row)` of canvas cell `(row, col)` of the pane hints are read from
    /// (`None` when the pane has no known area).
    pub(crate) fn hint_cell(&self, row: u16, col: u16) -> Option<(u16, u16)> {
        let id = self.hints_pane_id();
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
