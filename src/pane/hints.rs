//! QuickSelect 3270 Field Hints (`Alt+F` / `:hints`, `ECO-01`, `LINK-03`).
//!
//! A pane cannot open a menu, so picking a link leaves a [`HintPick`] that the window manager takes
//! right after the key (`wm/hints.rs`).

use crate::links::HintsDefault;
use crate::pane::CompositePane;
use crate::vt::CanvasHint;

/// What the window manager is asked to do with a picked hint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HintAction {
    /// Show the link menu for it.
    Open,
    /// Copy its target.
    Copy,
}

/// A picked hint that waits for the window manager.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HintPick {
    pub action: HintAction,
    pub hint: CanvasHint,
}

/// Keyboard-driven hints overlay state.
#[derive(Clone, Debug, Default)]
pub struct HintsModeState {
    pub active: bool,
    pub hints: Vec<CanvasHint>,
    pub typed_prefix: String,
    pub selected: usize,
    /// What a label does while the overlay shows; `Tab` toggles it.
    pub mode: HintsDefault,
    /// `[links] hints_default`, handed down by the window manager.
    pub(crate) default_mode: HintsDefault,
    /// `Shift` was held on a letter of the label being typed.
    shifted: bool,
    pick: Option<HintPick>,
}

impl CompositePane {
    /// Scans the visible `OutputCanvas` and shows the hints in the configured mode.
    pub fn enter_hints_mode(&mut self) {
        self.enter_hints_mode_as(self.hints_mode.default_mode);
    }

    /// Shows the hints in `mode`; when they already show, only the mode changes.
    pub fn enter_hints_mode_as(&mut self, mode: HintsDefault) {
        self.hints_mode.mode = mode;
        if self.hints_mode.active {
            self.show_hints_status();
            return;
        }
        let hints = self.vt.detect_visible_hints();
        self.clear_hint_input();
        self.hints_mode.pick = None;
        self.hints_mode.active = !hints.is_empty();
        self.hints_mode.hints = hints;
        self.hints_mode.selected = 0;
        if self.hints_mode.active {
            self.show_hints_status();
        } else {
            self.status_message = Some("No actionable field hints found on canvas".to_string());
        }
    }

    fn show_hints_status(&mut self) {
        let count = self.hints_mode.hints.len();
        let (name, verb, other) = match self.hints_mode.mode {
            HintsDefault::Open => ("OPEN", "opens", "insert"),
            HintsDefault::Insert => ("INSERT", "inserts+yanks", "open"),
        };
        self.status_message = Some(format!(
            "3270 FIELD HINTS [{name}]: {count} token(s), label {verb}, Shift+label copies, Tab: {other} mode, Esc cancels"
        ));
    }

    /// `Tab`: switches between open and insert.
    pub(crate) fn toggle_hints_action(&mut self) {
        self.hints_mode.mode = match self.hints_mode.mode {
            HintsDefault::Open => HintsDefault::Insert,
            HintsDefault::Insert => HintsDefault::Open,
        };
        self.show_hints_status();
    }

    /// Forgets the label typed so far.
    fn clear_hint_input(&mut self) {
        self.hints_mode.typed_prefix.clear();
        self.hints_mode.shifted = false;
    }

    /// `Backspace` on a partly typed label.
    pub(crate) fn pop_hint_char(&mut self) {
        self.hints_mode.typed_prefix.pop();
        if self.hints_mode.typed_prefix.is_empty() {
            self.hints_mode.shifted = false;
        }
    }

    /// Exits QuickSelect 3270 Field Hints mode (`ECO-01`).
    pub fn exit_hints_mode(&mut self) {
        self.hints_mode.active = false;
        self.clear_hint_input();
        self.status_message = Some("Exited 3270 Field Hints".to_string());
    }

    /// Picks the hint at `idx`: copy when `Shift` was used, else by the mode. A hint without a link
    /// target is inserted in both modes. Returns the hint's text.
    pub fn accept_hint_index(&mut self, idx: usize) -> Option<String> {
        let hint = self.hints_mode.hints.get(idx)?.clone();
        let copy = self.hints_mode.shifted;
        self.hints_mode.active = false;
        self.clear_hint_input();
        let text = hint.text.clone();
        let action = if copy {
            Some(HintAction::Copy)
        } else {
            (self.hints_mode.mode == HintsDefault::Open && hint.target.is_some()).then_some(HintAction::Open)
        };
        match action {
            Some(action) => self.hints_mode.pick = Some(HintPick { action, hint }),
            None => {
                self.record_yank(&hint.text);
                if !self.read_only {
                    self.prompt.insert_str(&hint.text);
                }
                self.status_message = Some(format!("Selected hint [{}]: {}", hint.label, hint.text));
            }
        }
        Some(text)
    }

    /// The pick not yet run, if any.
    pub(crate) fn take_hint_pick(&mut self) -> Option<HintPick> {
        self.hints_mode.pick.take()
    }

    /// Processes a typed label character, accepting on an unambiguous match. An uppercase letter
    /// means `Shift`.
    pub fn push_hint_char(&mut self, ch: char) -> Option<String> {
        let lower = ch.to_ascii_lowercase();
        if !lower.is_ascii_lowercase() {
            return None;
        }
        self.hints_mode.shifted |= ch.is_ascii_uppercase();
        self.hints_mode.typed_prefix.push(lower);
        let prefix = self.hints_mode.typed_prefix.as_str();
        let matching: Vec<usize> = self
            .hints_mode
            .hints
            .iter()
            .enumerate()
            .filter(|(_, h)| h.label.starts_with(prefix))
            .map(|(i, _)| i)
            .collect();
        let Some(&first) = matching.first() else {
            self.clear_hint_input();
            return None;
        };
        self.hints_mode.selected = first;
        if matching.len() == 1 && self.hints_mode.hints[first].label == prefix {
            return self.accept_hint_index(first);
        }
        None
    }
}
