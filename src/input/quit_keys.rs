//! Keys and clicks of the quit confirmation dialog, and the `Cmd+Q` chord.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use crate::input::AppAction;
use crate::wm::{QuitIntent, WindowManager};

/// While the dialog is open it has every key. Otherwise only `Cmd+Q` / `Super+Q` is taken: the
/// window layer's quit, which a thin GUI also sends for its close button.
pub(super) fn intercept(wm: &mut WindowManager, key: KeyEvent) -> Option<AppAction> {
    let Some(state) = wm.quit_confirm() else {
        if key.modifiers != KeyModifiers::SUPER || !matches!(key.code, KeyCode::Char('q' | 'Q')) {
            return None;
        }
        return Some(if wm.hold_for_quit_confirm(QuitIntent::Quit) { AppAction::Handled } else { AppAction::Quit });
    };
    if key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER) {
        return Some(AppAction::Handled);
    }
    let answer = match key.code {
        KeyCode::Char('y' | 'Y') => Some(true),
        KeyCode::Char('n' | 'N') | KeyCode::Esc => Some(false),
        KeyCode::Enter => Some(state.yes),
        KeyCode::Left | KeyCode::Right | KeyCode::Tab | KeyCode::BackTab => {
            wm.toggle_quit_confirm_choice();
            None
        }
        _ => None,
    };
    Some(finish(wm, answer))
}

/// A left click on a button answers; every other mouse event stays in the dialog.
pub(super) fn mouse(wm: &mut WindowManager, event: MouseEvent, screen: Rect) -> AppAction {
    let buttons = crate::ui::quit_confirm_ui::layout(screen);
    let at = ratatui::layout::Position::new(event.column, event.row);
    let answer = match event.kind {
        MouseEventKind::Down(MouseButton::Left) if buttons.yes.contains(at) => Some(true),
        MouseEventKind::Down(MouseButton::Left) if buttons.no.contains(at) => Some(false),
        _ => None,
    };
    finish(wm, answer)
}

fn finish(wm: &mut WindowManager, answer: Option<bool>) -> AppAction {
    if answer.is_some_and(|yes| wm.answer_quit_confirm(yes)) { AppAction::Quit } else { AppAction::Handled }
}
