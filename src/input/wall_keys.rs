//! Keys of the Wall window while it holds the keyboard.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::AppAction;
use crate::action::Action;
use crate::wm::WindowManager;
use crate::wm::wall::{CursorMove, WallFocus, WallOp, WindowOp};

/// The operation `key` means in the window; `None` leaves it to the global bindings.
pub fn wall_window_op(key: KeyEvent, focus: WallFocus, confirming: bool) -> Option<WindowOp> {
    use KeyCode as K;
    use WindowOp as W;
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let shift = key.modifiers.contains(KeyModifiers::SHIFT);
    if confirming {
        return match key.code {
            K::Char('y' | 'Y') if !ctrl => Some(W::Confirm(true)),
            K::Char('n' | 'N') if !ctrl => Some(W::Confirm(false)),
            K::Esc => Some(W::Confirm(false)),
            // Any other plain key is dropped rather than read as a list command.
            _ if !ctrl && !alt => Some(W::Open),
            _ => None,
        };
    }
    if alt && !ctrl {
        return match key.code {
            K::Enter => Some(W::Insert("\n".into())),
            K::Char('p') => Some(W::Pin(None)),
            K::Char('d') => Some(W::Dock(None)),
            K::Char('s') => Some(W::CycleScope),
            K::Left => Some(W::Resize { dw: -2, dh: 0 }),
            K::Right => Some(W::Resize { dw: 2, dh: 0 }),
            K::Up => Some(W::Resize { dw: 0, dh: -1 }),
            K::Down => Some(W::Resize { dw: 0, dh: 1 }),
            _ => None,
        };
    }
    if shift && !ctrl {
        match key.code {
            K::Left => return Some(W::Move { dx: -2, dy: 0 }),
            K::Right => return Some(W::Move { dx: 2, dy: 0 }),
            K::Up => return Some(W::Move { dx: 0, dy: -1 }),
            K::Down => return Some(W::Move { dx: 0, dy: 1 }),
            K::Enter => return Some(W::Insert("\n".into())),
            _ => {}
        }
    }
    // AltGr arrives as Ctrl+Alt and types a character.
    if ctrl && !alt {
        return match key.code {
            K::Char('u') => Some(W::ClearText),
            K::Char('j') => Some(W::Insert("\n".into())),
            _ => None,
        };
    }
    match (key.code, focus) {
        (K::Esc, _) => Some(W::Dismiss),
        (K::Tab | K::BackTab, _) => Some(W::CycleFocus),
        (K::Char(c), WallFocus::Input | WallFocus::Search) => Some(W::Insert(c.to_string())),
        (K::Backspace, WallFocus::Input | WallFocus::Search) => Some(W::Backspace),
        (K::Enter, WallFocus::Input) => Some(W::Submit),
        (K::Delete, WallFocus::Input) => Some(W::DeleteForward),
        (K::Left, WallFocus::Input) => Some(W::Cursor(CursorMove::Left)),
        (K::Right, WallFocus::Input) => Some(W::Cursor(CursorMove::Right)),
        (K::Up, WallFocus::Input) => Some(W::Cursor(CursorMove::Up)),
        (K::Down, WallFocus::Input) => Some(W::Cursor(CursorMove::Down)),
        (K::Home, WallFocus::Input) => Some(W::Cursor(CursorMove::Home)),
        (K::End, WallFocus::Input) => Some(W::Cursor(CursorMove::End)),
        (K::Enter, WallFocus::Search) => Some(W::Focus(WallFocus::List)),
        (K::Up, _) | (K::Char('k'), WallFocus::List) => Some(W::Step(-1)),
        (K::Down, _) | (K::Char('j'), WallFocus::List) => Some(W::Step(1)),
        (K::PageUp, _) => Some(W::Page(-1)),
        (K::PageDown, _) => Some(W::Page(1)),
        (K::Home | K::Char('g'), WallFocus::List) => Some(W::First),
        (K::End | K::Char('G'), WallFocus::List) => Some(W::Last),
        (K::Enter, WallFocus::List) => Some(W::Details),
        (K::Char('y'), _) => Some(W::CopySelected),
        (K::Char('e'), _) => Some(W::ReuseSelected),
        (K::Char('r'), _) => Some(W::AskResend),
        (K::Char('c'), _) => Some(W::CancelSelected),
        (K::Char('R'), _) => Some(W::RetrySelected),
        (K::Char('x'), _) | (K::Delete, _) => Some(W::DeleteSelected),
        (K::Char('/'), _) => Some(W::Focus(WallFocus::Search)),
        (K::Char('i'), _) => Some(W::Focus(WallFocus::Input)),
        (K::Char('s'), _) => Some(W::CycleScope),
        (K::Char('p'), _) => Some(W::Pin(None)),
        (K::Char('d'), _) => Some(W::Dock(None)),
        (K::Char('q'), _) => Some(W::Dismiss),
        _ => None,
    }
}

pub(super) fn handle_wall_window_key(wm: &mut WindowManager, key: KeyEvent) -> Option<AppAction> {
    if matches!(wm.keymap().global_action(key, false), Some(Action::PasteClipboard)) {
        paste(wm, crate::clipboard::get_system_clipboard().unwrap_or_default());
        return Some(AppAction::Handled);
    }
    let state = wm.wall_window();
    let op = wall_window_op(key, state.focus, state.confirm.is_some())?;
    // `Open` on a focused window changes nothing: it is how a dropped key is answered.
    Some(wm.apply(Action::Wall(WallOp::Window(op))).unwrap_or(AppAction::Handled))
}

/// Pasted text goes into the box that has the focus, never to a pane.
pub(super) fn paste(wm: &mut WindowManager, text: String) {
    if wm.wall_window().focus != WallFocus::List && !text.is_empty() {
        let _ = wm.apply(Action::Wall(WallOp::Window(WindowOp::Insert(text))));
    }
}
