//! Keyboard and mouse input handlers for the Session List popup modal (`Modal::SessionList`).
//!
//! Both handlers only look gestures up and lower them to `Action::SessionListOp`, executed
//! through `WindowManager::apply` (`ARCH-R01`); nothing here mutates `Modal::SessionList` directly.

use crossterm::event::{KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use super::AppAction;
use super::keymap::session_list_key_action;
use crate::action::Action;
use crate::error::Result;
use crate::ui::session_list_ui::{SessionListHit, hit_test_session_list, session_list_layout};
use crate::wm::session_list::SessionListOp;
use crate::wm::{WindowManager, inset_window_frame};

/// Handles `key` while `Modal::SessionList` is open; swallows all keys so none leak to the pane.
pub fn handle_session_list_key(wm: &mut WindowManager, key: KeyEvent) -> Result<Option<AppAction>> {
    if let Some(action) = session_list_key_action(key) {
        wm.apply(action)?;
    }
    Ok(Some(AppAction::Handled))
}

/// Handles `mouse` inside the Session List modal's outer rect.
/// Returns `None` for title bar drag / border resize so generic modal chrome keeps working.
pub fn handle_session_list_mouse(
    wm: &mut WindowManager,
    mouse: MouseEvent,
    outer: Rect,
) -> Option<AppAction> {
    let (query, selected) = wm.session_list_state()?;
    let layout = session_list_layout(inset_window_frame(outer), wm.config());
    let row_count = wm.filtered_session_list(query).len();
    let actions: Vec<Action> = match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            let hit = hit_test_session_list(&layout, mouse.column, mouse.row, row_count, selected)?;
            match hit {
                SessionListHit::Clear => vec![Action::SessionListOp(SessionListOp::ClearQuery)],
                SessionListHit::Close => vec![Action::SessionListOp(SessionListOp::Close)],
                SessionListHit::Switch => vec![Action::SessionListOp(SessionListOp::Activate)],
                SessionListHit::Row(idx) => vec![
                    Action::SessionListOp(SessionListOp::Select(idx)),
                    Action::SessionListOp(SessionListOp::Activate),
                ],
                SessionListHit::EmptyList | SessionListHit::Query | SessionListHit::Footer => {
                    Vec::new()
                }
            }
        }
        MouseEventKind::ScrollUp => vec![Action::SessionListOp(SessionListOp::Move(-1))],
        MouseEventKind::ScrollDown => vec![Action::SessionListOp(SessionListOp::Move(1))],
        _ => return None,
    };
    for action in actions {
        if wm.apply(action).is_err() {
            break;
        }
    }
    Some(AppAction::Handled)
}
