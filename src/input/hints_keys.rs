//! Keys in hints mode (`ECO-01`, `LINK-03`). With the workspace, a label on a link hint lowers to
//! `Action::LinkMenu`; a pane on its own can only insert or copy.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::action::Action;
use crate::error::Result;
use crate::input::AppAction;
use crate::links::LinkTarget;
use crate::links::path::PathRef;
use crate::pane::{CompositePane, HintsMode};
use crate::wm::WindowManager;
use crate::wm::link_menu::LinkMenuOp;

/// What a key asks for beyond moving the selection or typing part of a label.
enum Step {
    Pick { idx: usize, copy: bool },
    Mode(HintsMode),
}

/// Whether `key` is one that turns hints on and off.
fn toggles(pane: &CompositePane, key: KeyEvent) -> bool {
    let alt_f = key.modifiers.contains(KeyModifiers::ALT)
        && !key.modifiers.contains(KeyModifiers::CONTROL)
        && matches!(key.code, KeyCode::Char('f' | 'F'));
    let bound = |a: Option<Action>| a == Some(Action::HintsToggle);
    alt_f || bound(pane.keymap().pane_action(key)) || bound(pane.keymap().global_action(key, false))
}

fn step(pane: &mut CompositePane, key: KeyEvent) -> Option<Step> {
    let len = pane.hints_mode().hints.len();
    if len == 0 {
        pane.exit_hints_mode();
        return None;
    }
    let state = pane.hints_mode();
    let (selected, copy, mode) = (state.selected, state.copy, state.mode);
    if toggles(pane, key) {
        pane.exit_hints_mode();
        return None;
    }
    match key.code {
        KeyCode::Esc => pane.exit_hints_mode(),
        KeyCode::Char('c' | 'g') if key.modifiers == KeyModifiers::CONTROL => pane.exit_hints_mode(),
        // Only a plain or Shift-modified character is a label.
        KeyCode::Char(_) if !key.modifiers.difference(KeyModifiers::SHIFT).is_empty() => {}
        KeyCode::Enter => return Some(Step::Pick { idx: selected.min(len - 1), copy }),
        KeyCode::Tab | KeyCode::BackTab => {
            let other = match mode {
                HintsMode::Open => HintsMode::Insert,
                HintsMode::Insert => HintsMode::Open,
            };
            return Some(Step::Mode(other));
        }
        KeyCode::Down => pane.move_hint_selection(1),
        KeyCode::Up => pane.move_hint_selection(-1),
        KeyCode::Backspace => pane.pop_hint_char(),
        KeyCode::Char(ch) => {
            // Terminals report Shift as an uppercase letter, a modifier, or both.
            let ch = if key.modifiers.contains(KeyModifiers::SHIFT) { ch.to_ascii_uppercase() } else { ch };
            let idx = pane.push_hint_char(ch)?;
            return Some(Step::Pick { idx, copy: pane.hints_mode().copy });
        }
        _ => {}
    }
    None
}

/// A key for a pane on its own: links cannot be opened, so a label inserts or copies.
pub(super) fn handle_pane_key(pane: &mut CompositePane, key: KeyEvent) -> Result<AppAction> {
    match step(pane, key) {
        Some(Step::Pick { idx, copy: true }) => drop(pane.yank_hint(idx)),
        Some(Step::Pick { idx, copy: false }) => drop(pane.accept_hint_index(idx)),
        Some(Step::Mode(mode)) => pane.set_hints_mode(mode),
        None => {}
    }
    Ok(AppAction::Handled)
}

/// Whether hints mode gets `key` (same precedence as `handle_key_event`).
pub(super) fn takes_key(pane: &CompositePane, key: KeyEvent) -> bool {
    let quit = key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('q');
    pane.hints_mode().active && !pane.copy_mode().active && pane.pending_unsafe_paste().is_none() && !quit
}

/// A key for the active pane's hints, with what only the workspace can do.
pub(super) fn handle_wm_key(wm: &mut WindowManager, key: KeyEvent) -> Result<AppAction> {
    // A caller without the write gate drives only a list it made; on any other it can only leave.
    let leaves = key.code == KeyCode::Esc || toggles(wm.active_pane(), key);
    if wm.api_path_blind() && !wm.active_pane().hints_mode().blind() && !leaves {
        wm.refuse_hints();
        return Ok(AppAction::Handled);
    }
    let pane = wm.active_pane_mut();
    let action = match step(pane, key) {
        None => return Ok(AppAction::Handled),
        Some(Step::Mode(mode)) => Action::HintsSet(mode),
        Some(Step::Pick { idx, copy }) => {
            let Some(hint) = pane.hints_mode().hints.get(idx).cloned() else { return Ok(AppAction::Handled) };
            let open = pane.hints_mode().mode == HintsMode::Open;
            match hint.link {
                Some(target) if copy => {
                    pane.exit_hints_mode();
                    Action::LinkMenu(LinkMenuOp::CopyFound { target })
                }
                Some(target) if open => {
                    pane.exit_hints_mode();
                    let at = wm.hint_cell(hint.row, hint.start_col);
                    Action::LinkMenu(match target {
                        LinkTarget::Url(url) => LinkMenuOp::Open { target: Some(url), at },
                        LinkTarget::Path { raw, line, col } => LinkMenuOp::OpenFound { path: PathRef { raw, line, col }, at },
                        LinkTarget::Osc8 { uri, text } => LinkMenuOp::OpenOsc8 { uri, text, at },
                    })
                }
                _ => {
                    match copy {
                        true => drop(pane.yank_hint(idx)),
                        false => drop(pane.accept_hint_index(idx)),
                    }
                    return Ok(AppAction::Handled);
                }
            }
        }
    };
    wm.apply(action)?;
    Ok(AppAction::Handled)
}
