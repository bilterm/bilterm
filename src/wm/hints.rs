//! Entry into hints mode through the `WindowManager` (`LINK-03`): the config default and the link
//! menu's existence rule.

use crate::action::Action;
use crate::config::links::HintsDefault;
use crate::pane::HintsMode;
use crate::wm::WindowManager;

impl WindowManager {
    /// Executor for `Action::HintsToggle` and `Action::HintsSet`. Never quits.
    pub(crate) fn apply_hints(&mut self, action: &Action) -> bool {
        let source = self.link_source_pane_id();
        let Some(active) = self.source_pane(source).map(|p| p.hints_mode().active) else { return false };
        match *action {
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
    pub(crate) fn enter_hints(&mut self, mode: Option<HintsMode>) {
        let source = self.link_source_pane_id();
        let mode = mode.unwrap_or(match self.config().links.hints_default {
            HintsDefault::Open => HintsMode::Open,
            HintsDefault::Insert => HintsMode::Insert,
        });
        let Some(pane) = self.source_pane(source) else { return };
        let spans = pane.vt().visible_link_spans(&self.link_exists_rule(source, pane));
        if let Some(pane) = self.source_pane_mut(source) {
            pane.enter_hints_with(spans, mode);
        }
    }
}
