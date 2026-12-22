//! Keys while the minimize tray owns the keyboard (`TR1`). Table driven; every row lowers to a
//! [`TrayOp`] run through `WindowManager::apply`.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::AppAction;
use crate::action::Action;
use crate::wm::WindowManager;
use crate::wm::tray::TrayOp as Op;

const N: KeyModifiers = KeyModifiers::NONE;
const S: KeyModifiers = KeyModifiers::SHIFT;

/// Fixed rows; digits `1`-`9` (restore that item) and `Shift+Left/Right` (reorder the cursor item)
/// are built from the cursor in [`tray_action`].
pub const TRAY_BINDINGS: &[(KeyModifiers, KeyCode, Op)] = &[
    (N, KeyCode::Left, Op::Prev),
    (N, KeyCode::Char('h'), Op::Prev),
    (N, KeyCode::Right, Op::Next),
    (N, KeyCode::Char('l'), Op::Next),
    (N, KeyCode::Home, Op::First),
    (N, KeyCode::End, Op::Last),
    (N, KeyCode::Enter, Op::Restore { item: None, target: None }),
    (N, KeyCode::Char('+'), Op::RestoreLast),
    (N, KeyCode::Char('x'), Op::Close { item: None }),
    (N, KeyCode::Esc, Op::Blur),
];

/// Pure key-to-action translation while the tray captures input.
pub fn tray_action(wm: &WindowManager, key: KeyEvent) -> Option<Action> {
    if wm.tray().menu.is_some() && key.code == KeyCode::Esc {
        return Some(Action::Tray(Op::MenuClose));
    }
    let len = wm.tray().items.len();
    let cursor = wm.tray().cursor;
    let mods = match key.code {
        KeyCode::Char(_) => key.modifiers - KeyModifiers::SHIFT,
        _ => key.modifiers,
    };
    if let (KeyCode::Char(c @ '1'..='9'), true) = (key.code, mods == N) {
        return Some(Action::Tray(Op::Restore { item: Some(usize::from(c as u8 - b'1')), target: None }));
    }
    if key.modifiers == S && len > 1 {
        match key.code {
            KeyCode::Left if cursor > 0 => return Some(Action::Tray(Op::Reorder { item: cursor, to: cursor - 1 })),
            KeyCode::Right if cursor + 1 < len => {
                return Some(Action::Tray(Op::Reorder { item: cursor, to: cursor + 1 }));
            }
            _ => {}
        }
    }
    TRAY_BINDINGS
        .iter()
        .find(|(m, c, _)| *m == mods && *c == key.code)
        .map(|(_, _, op)| Action::Tray(op.clone()))
}

/// Applies `key` to `wm` when the tray captures input.
pub(super) fn handle_tray_key(wm: &mut WindowManager, key: KeyEvent) -> Option<AppAction> {
    let action = tray_action(wm, key)?;
    Some(wm.apply(action).unwrap_or(AppAction::Handled))
}
