//! Keys, paste and mouse of the popup prompt editor (`Modal::PromptPopup`). Every command lowers
//! to `Action::PromptPopup`; editing keys go to the shared editor model.
//!
//! The popup owns the keyboard, except the leader (so `Ctrl+X End` can hide it) and `Ctrl+Q`.

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use super::AppAction;
use super::keymap::is_leader_key_with_tmux;
use super::keyprofile::user_bound_command;
use crate::action::Action;
use crate::colon_command::parse_colon_command;
use crate::error::Result;
use crate::wm::prompt_popup::PromptPopupOp;
use crate::wm::{WindowManager, rect_contains};

/// Footer chips of the editor view: label and the op a click runs.
pub const EDIT_CHIPS: [(&str, PromptPopupOp); 4] = [
    ("[^S Paste]", PromptPopupOp::Send),
    ("[Alt+Enter Paste+Enter]", PromptPopupOp::Submit),
    ("[^R History]", PromptPopupOp::History),
    ("[Esc Hide]", PromptPopupOp::Hide),
];

/// Text of the history view's footer.
pub const HISTORY_FOOTER: &str = "[Enter load]  [Del forget]  [Esc back]";

/// Editor body (or history list) and footer row of the popup whose outer frame is `outer`.
pub fn popup_areas(outer: Rect) -> (Rect, Rect) {
    let inner = crate::wm::inset_window_frame(outer);
    let footer_h = u16::from(inner.height > 2);
    let body = Rect::new(inner.x, inner.y, inner.width, inner.height - footer_h);
    (body, Rect::new(inner.x, inner.y + body.height, inner.width, footer_h))
}

/// First history row shown when `selected` of the list must be visible in `rows`.
pub fn history_first_row(selected: usize, rows: u16) -> usize {
    selected.saturating_sub(usize::from(rows.max(1)) - 1)
}

fn apply(wm: &mut WindowManager, op: PromptPopupOp) -> Result<AppAction> {
    wm.apply(Action::PromptPopup(op))
}

/// Pastes `text` into the draft (bracketed paste, `Ctrl+Shift+V`, leader paste).
pub(crate) fn paste(wm: &mut WindowManager, text: &str) {
    paste_with_author(wm, text, false);
}

fn paste_with_author(wm: &mut WindowManager, text: &str, api_typed: bool) {
    *wm.prompt_popup_history_mut() = None;
    let caller = if wm.api_is_typing() {
        crate::editor::Caller::Api { files: wm.config().api.allow_config_write }
    } else {
        wm.editor_caller()
    };
    if let Some(ed) = wm.prompt_popup_editor_mut() {
        ed.caller = caller;
        // A control byte (NUL above all) would make the saved draft unreadable as text.
        let clean: String = text.chars().filter(|c| matches!(c, '\n' | '\r' | '\t') || !c.is_control()).collect();
        ed.paste_with_author(&clean, api_typed);
    }
    wm.settle_api_typed();
}

pub(crate) fn paste_clipboard(wm: &mut WindowManager) {
    match crate::clipboard::get_system_clipboard_with_author().filter(|(s, _)| !s.is_empty()) {
        Some((text, api_typed)) => paste_with_author(wm, &text, api_typed),
        None => {
            if let Some(ed) = wm.prompt_popup_editor_mut() {
                ed.message = Some("clipboard is empty".into());
            }
        }
    }
}

/// `None` leaves the key to the leader / pending-prefix handlers.
pub(super) fn handle_key(wm: &mut WindowManager, key: KeyEvent) -> Result<Option<AppAction>> {
    if wm.is_leader_pending() {
        return Ok(None);
    }
    if key.kind == KeyEventKind::Release {
        return Ok(Some(AppAction::Handled));
    }
    let km = wm.keymap();
    if let Some(Ok(action @ Action::PromptPopup(_))) =
        user_bound_command(wm.config(), key, &km.env()).and_then(|c| parse_colon_command(&c))
    {
        return wm.apply(action).map(Some);
    }
    if is_leader_key_with_tmux(key, &wm.config().leader_key, crate::tmux::TmuxEnv::detect().is_some()) {
        return Ok(None);
    }
    match km.primary_action(key).or_else(|| km.global_action(key, false)) {
        Some(a @ (Action::PromptPopup(_) | Action::FontZoomIn | Action::FontZoomOut | Action::FontZoomReset)) => {
            return wm.apply(a).map(Some);
        }
        Some(Action::PasteClipboard) => {
            paste_clipboard(wm);
            return Ok(Some(AppAction::Handled));
        }
        _ => {}
    }
    if wm.prompt_popup_history().is_some() {
        return history_key(wm, key).map(Some);
    }
    editor_key(wm, key).map(Some)
}

fn editor_key(wm: &mut WindowManager, key: KeyEvent) -> Result<AppAction> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let letter = match key.code {
        KeyCode::Char(c) if ctrl && !alt => Some(c.to_ascii_lowercase()),
        _ => None,
    };
    if letter == Some('s') {
        return apply(wm, PromptPopupOp::Send);
    }
    if letter == Some('r') {
        return apply(wm, PromptPopupOp::History);
    }
    if letter == Some('v') {
        paste_clipboard(wm);
        return Ok(AppAction::Handled);
    }
    if alt && !ctrl && key.code == KeyCode::Enter {
        return apply(wm, PromptPopupOp::Submit);
    }
    let caller = if wm.api_is_typing() {
        crate::editor::Caller::Api { files: wm.config().api.allow_config_write }
    } else {
        wm.editor_caller()
    };
    let Some(ed) = wm.prompt_popup_editor_mut() else {
        return apply(wm, PromptPopupOp::Hide);
    };
    ed.caller = caller;
    let plain_edit = ed.mode == crate::editor::Mode::Edit && !ed.render_mode && ed.buf.selection().is_none();
    if key.code == KeyCode::Esc && plain_edit {
        return apply(wm, PromptPopupOp::Hide);
    }
    // Save-as would turn the draft into a file buffer.
    if letter != Some('o') {
        ed.handle_key(key);
    }
    Ok(AppAction::Handled)
}

fn history_key(wm: &mut WindowManager, key: KeyEvent) -> Result<AppAction> {
    let Some(view) = wm.prompt_popup_history_mut() else { return Ok(AppAction::Handled) };
    let last = view.entries.len().saturating_sub(1);
    match key.code {
        KeyCode::Up | KeyCode::Char('k') => view.selected = view.selected.saturating_sub(1),
        KeyCode::Down | KeyCode::Char('j') => view.selected = (view.selected + 1).min(last),
        KeyCode::PageUp => view.selected = view.selected.saturating_sub(10),
        KeyCode::PageDown => view.selected = (view.selected + 10).min(last),
        KeyCode::Home => view.selected = 0,
        KeyCode::End => view.selected = last,
        KeyCode::Enter | KeyCode::Delete if !view.entries.is_empty() => {
            let n = view.selected + 1;
            let op = if key.code == KeyCode::Enter { PromptPopupOp::Recall(n) } else { PromptPopupOp::Forget(n) };
            return apply(wm, op);
        }
        KeyCode::Esc | KeyCode::Char('q') => *wm.prompt_popup_history_mut() = None,
        _ => {}
    }
    Ok(AppAction::Handled)
}

/// Mouse while the popup is open. `None` leaves the frame (title badges, move, resize) to the
/// generic modal handling; nothing ever reaches a pane below.
pub(super) fn handle_mouse(wm: &mut WindowManager, mouse: MouseEvent, outer: Rect) -> Option<AppAction> {
    if !rect_contains(outer, mouse.column, mouse.row) {
        return Some(AppAction::Handled);
    }
    let (body, footer) = popup_areas(outer);
    let left = mouse.kind == MouseEventKind::Down(MouseButton::Left);
    if footer.height > 0 && rect_contains(footer, mouse.column, mouse.row) {
        if left && wm.prompt_popup_history().is_none() {
            let mut x = footer.x;
            for (label, op) in EDIT_CHIPS {
                let w = label.chars().count() as u16;
                if mouse.column >= x && mouse.column < x + w {
                    return Some(apply(wm, op).unwrap_or(AppAction::Handled));
                }
                x += w + 1;
            }
        }
        return Some(AppAction::Handled);
    }
    if !rect_contains(body, mouse.column, mouse.row) {
        return None;
    }
    let (row, col) = (mouse.row - body.y, mouse.column - body.x);
    if let Some(view) = wm.prompt_popup_history_mut() {
        let last = view.entries.len().saturating_sub(1);
        match mouse.kind {
            MouseEventKind::ScrollUp => view.selected = view.selected.saturating_sub(1),
            MouseEventKind::ScrollDown => view.selected = (view.selected + 1).min(last),
            MouseEventKind::Down(MouseButton::Left) => {
                let index = history_first_row(view.selected, body.height) + usize::from(row);
                if index < view.entries.len() {
                    return Some(apply(wm, PromptPopupOp::Recall(index + 1)).unwrap_or(AppAction::Handled));
                }
            }
            _ => {}
        }
        return Some(AppAction::Handled);
    }
    let Some(ed) = wm.prompt_popup_editor_mut() else { return Some(AppAction::Handled) };
    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) => ed.click(row, col),
        MouseEventKind::Drag(MouseButton::Left) => ed.drag(row, col),
        MouseEventKind::ScrollUp => ed.scroll(-3),
        MouseEventKind::ScrollDown => ed.scroll(3),
        _ => {}
    }
    Some(AppAction::Handled)
}
