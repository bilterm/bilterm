//! How a workspace starts: the prompt mode of new windows and whether the drawer is open
//! (`default_prompt_mode`, `[drawer] open`). Applied by the interactive UI and the session host
//! only; saved layouts restore over them.

use super::{DrawerVisibilityMode, WindowManager};
use crate::config::BiltermConfig;
use crate::pane::{CompositePane, PromptAnchor, PromptMode};

impl BiltermConfig {
    /// `default_prompt_mode`; anything unrecognised is the normal (shell) prompt.
    pub fn resolved_prompt_mode(&self) -> PromptMode {
        match self.default_prompt_mode.trim().to_ascii_lowercase().as_str() {
            "float" | "floating" | "3270" => PromptMode::Floating,
            "fixed" | "split" => PromptMode::Fixed,
            _ => PromptMode::RegularTerminal,
        }
    }

    /// `[drawer] open`; unset means open, except under `visibility = "auto-hide"`.
    pub fn drawer_opens_at_start(&self) -> bool {
        self.drawer.open.unwrap_or(self.drawer.visibility != DrawerVisibilityMode::AutoHide)
    }
}

impl WindowManager {
    /// Turns the configured start-up defaults on and applies them to the windows that exist.
    pub fn apply_startup_ui_defaults(&mut self) {
        self.ui_policy.startup_defaults = true;
        let mode = self.config.resolved_prompt_mode();
        for pane in self.panes.values_mut() {
            apply_prompt_mode(pane, mode);
        }
        apply_prompt_mode(&mut self.quick_terminal.pane, mode);
        if self.config.drawer_opens_at_start() {
            self.drawer.open = true;
            self.reflow_default_viewport();
        }
    }

    /// Gives a newly created (or adopted) window the configured prompt mode.
    pub(super) fn init_pane_prompt_mode(&self, pane: &mut CompositePane) {
        if let Some(mode) = self.startup_prompt_mode() {
            apply_prompt_mode(pane, mode);
        }
    }

    /// The configured mode, when start-up defaults apply to this workspace.
    pub(super) fn startup_prompt_mode(&self) -> Option<PromptMode> {
        self.ui_policy.startup_defaults.then(|| self.config.resolved_prompt_mode())
    }
}

/// [`CompositePane::set_prompt_mode`] without the status-line announcement.
fn apply_prompt_mode(pane: &mut CompositePane, mode: PromptMode) {
    let prompt = pane.prompt_mut();
    prompt.manual_raw_override = mode == PromptMode::RegularTerminal;
    prompt.force_command_prompt = mode == PromptMode::Fixed;
    if mode == PromptMode::Fixed && !prompt.anchor.is_split() {
        prompt.anchor = match prompt.anchor {
            PromptAnchor::Bottom => PromptAnchor::SplitBottom,
            _ => PromptAnchor::SplitTop,
        };
    }
}

#[cfg(test)]
#[path = "startup_defaults_tests.rs"]
mod tests;
