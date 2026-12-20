//! Keyboard and mouse input handlers for the Session List popup modal (`Modal::SessionList`).

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use super::AppAction;
use crate::error::Result;
use crate::ui::session_list_ui::{SessionListHit, hit_test_session_list, session_list_layout};
use crate::wm::{WindowManager, inset_window_frame};

const PAGE_STEP: usize = 5;

fn move_selection(wm: &mut WindowManager, delta: isize) {
    let Some((query, selected)) = wm.session_list_state() else {
        return;
    };
    let count = wm.filtered_session_list(query).len();
    if count == 0 {
        if let Some((_, sel)) = wm.session_list_mut_state() {
            *sel = 0;
        }
        return;
    }
    let next = (selected.min(count - 1) as isize + delta).clamp(0, (count - 1) as isize) as usize;
    if let Some((_, sel)) = wm.session_list_mut_state() {
        *sel = next;
    }
}

fn switch_selected(wm: &mut WindowManager) {
    let Some((query, selected)) = wm.session_list_state() else {
        return;
    };
    let entries = wm.filtered_session_list(query);
    let target = entries
        .get(selected.min(entries.len().saturating_sub(1)))
        .map(|e| e.name.clone());
    if let Some(name) = target {
        let _ = wm.session_list_select_and_switch(&name);
    } else {
        wm.close_modal();
    }
}

/// Handles `key` while `Modal::SessionList` is open; swallows all keys so none leak to the pane.
pub fn handle_session_list_key(wm: &mut WindowManager, key: KeyEvent) -> Result<Option<AppAction>> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    match key.code {
        KeyCode::Esc => wm.close_modal(),
        KeyCode::Char('c' | 'C' | 'g' | 'G') if ctrl => wm.close_modal(),
        KeyCode::Enter => switch_selected(wm),
        KeyCode::Up => move_selection(wm, -1),
        KeyCode::Down => move_selection(wm, 1),
        KeyCode::Char('p' | 'P') if ctrl => move_selection(wm, -1),
        KeyCode::Char('n' | 'N') if ctrl => move_selection(wm, 1),
        KeyCode::PageUp => move_selection(wm, -(PAGE_STEP as isize)),
        KeyCode::PageDown => move_selection(wm, PAGE_STEP as isize),
        KeyCode::Home => {
            if let Some((_, sel)) = wm.session_list_mut_state() {
                *sel = 0;
            }
        }
        KeyCode::End => {
            if let Some((query, _)) = wm.session_list_state() {
                let last = wm.filtered_session_list(query).len().saturating_sub(1);
                if let Some((_, sel)) = wm.session_list_mut_state() {
                    *sel = last;
                }
            }
        }
        KeyCode::Backspace => {
            if let Some((query, sel)) = wm.session_list_mut_state() {
                query.pop();
                *sel = 0;
            }
        }
        KeyCode::Char('u' | 'U') if ctrl => {
            if let Some((query, sel)) = wm.session_list_mut_state() {
                query.clear();
                *sel = 0;
            }
        }
        KeyCode::Char(c) if !ctrl && !alt => {
            if let Some((query, sel)) = wm.session_list_mut_state() {
                query.push(c);
                *sel = 0;
            }
        }
        _ => {}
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
    let entries = wm.filtered_session_list(query);
    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            let hit = hit_test_session_list(&layout, mouse.column, mouse.row, entries.len(), selected)?;
            match hit {
                SessionListHit::Clear => {
                    if let Some((q, sel)) = wm.session_list_mut_state() {
                        q.clear();
                        *sel = 0;
                    }
                }
                SessionListHit::Close => wm.close_modal(),
                SessionListHit::Switch => switch_selected(wm),
                SessionListHit::Row(idx) => {
                    if let Some(entry) = entries.get(idx) {
                        let name = entry.name.clone();
                        let _ = wm.session_list_select_and_switch(&name);
                    }
                }
                SessionListHit::EmptyList | SessionListHit::Query | SessionListHit::Footer => {}
            }
            Some(AppAction::Handled)
        }
        MouseEventKind::ScrollUp => {
            move_selection(wm, -1);
            Some(AppAction::Handled)
        }
        MouseEventKind::ScrollDown => {
            move_selection(wm, 1);
            Some(AppAction::Handled)
        }
        _ => None,
    }
}
