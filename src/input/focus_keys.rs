//! Keyboard-ownership routing (`FOCUS-01`): the focus-cycle chord, the dispatch of a key to the
//! one side window that owns the keyboard, and the pointer-event wrapper that keeps the
//! single-owner invariant. The owner comes from [`WindowManager::keyboard_owner`].

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use super::AppAction;
use crate::action::Action;
use crate::error::Result;
use crate::wm::WindowManager;
use crate::wm::keyboard_focus::{FocusOp, KeyboardOwner};

/// The focus-cycle chord (`Ctrl+Alt+O` by default) is answered before any side window sees the
/// key and also over raw PTY passthrough, so it always moves the keyboard on, whichever window
/// holds it. With no side window open and the pane as owner there is nothing to cycle: the chord
/// is left to the normal routing (a full-screen program in the pane receives it).
pub(super) fn handle_focus_chord(wm: &mut WindowManager, key: KeyEvent) -> Option<AppAction> {
    if wm.is_leader_pending() {
        return None;
    }
    let action = match wm.keymap().global_action(key, false) {
        Some(action @ Action::KeyboardFocus(_)) => action,
        // `Ctrl+Tab` / `Ctrl+Shift+Tab` move between windows even while a side window holds the keys
        // (the window would otherwise read Tab as its own); the pane owner takes the normal route.
        Some(action @ (Action::DeckNext | Action::DeckPrev))
            if key.modifiers.contains(KeyModifiers::CONTROL)
                && matches!(key.code, KeyCode::Tab | KeyCode::BackTab)
                && !wm.keyboard_owner().is_pane() =>
        {
            return Some(wm.apply(action).unwrap_or(AppAction::Handled));
        }
        _ => return None,
    };
    let walks_panes = matches!(action, Action::KeyboardFocus(FocusOp::NextAll | FocusOp::PrevAll));
    if wm.keyboard_owner().is_pane() && wm.keyboard_focus_ring().is_empty() && !(walks_panes && wm.pane_count() > 1) {
        return None;
    }
    Some(wm.apply(action).unwrap_or(AppAction::Handled))
}

/// Offers `key` to the side window that owns the keyboard. `None` when the pane, the drawer or the
/// MCP console owns it (their handlers follow in `handle_wm_modal_key`) or the window declines the
/// key (the leader key, for instance).
pub(super) fn dispatch_side_window_key(wm: &mut WindowManager, key: KeyEvent) -> Option<AppAction> {
    if wm.is_leader_pending() {
        return None;
    }
    match wm.keyboard_owner() {
        KeyboardOwner::AgentsHud => super::agents_hud::handle_agents_hud_key(wm, key),
        KeyboardOwner::CommandWindow => super::command_window_keys::handle_command_window_key(wm, key),
        KeyboardOwner::Clipboard => super::clipboard_window_keys::handle_clipboard_window_key(wm, key),
        KeyboardOwner::Wall => super::wall_keys::handle_wall_window_key(wm, key),
        KeyboardOwner::TrafficMonitor => super::traffic_monitor_keys::handle_traffic_monitor_key(wm, key),
        KeyboardOwner::GroupView => super::group_view_keys::handle_group_view_key(wm, key),
        KeyboardOwner::Fonts => super::fonts_window_keys::handle_fonts_window_key(wm, key),
        KeyboardOwner::Daemon => wm.daemon_window_key(key).then_some(AppAction::Handled),
        KeyboardOwner::ScriptStudio => super::script_studio_keys::handle_script_studio_key(wm, key),
        KeyboardOwner::AgentsList => super::agents_list_keys::handle_agents_list_key(wm, key),
        KeyboardOwner::SessionMap => super::session_map_keys::handle_session_map_key(wm, key),
        KeyboardOwner::AgentsWindow => super::agents_window::handle_agents_window_key(wm, key),
        KeyboardOwner::Director => super::director_console::handle_director_console_key(wm, key).ok().flatten(),
        KeyboardOwner::Tray => super::tray_keys::handle_tray_key(wm, key),
        KeyboardOwner::Pane | KeyboardOwner::Drawer | KeyboardOwner::McpConsole => None,
    }
}

/// Routes one pointer event through the window manager, then settles keyboard ownership: a window
/// focused by the press becomes the only owner.
pub fn handle_wm_mouse_event(wm: &mut WindowManager, mouse: MouseEvent, screen_area: Rect) -> Result<AppAction> {
    if !wm.api_is_typing() {
        wm.settle_api_typed();
    }
    if wm.quit_confirm().is_some() {
        return Ok(super::quit_keys::mouse(wm, mouse, screen_area));
    }
    // The swallowed state lives for one press: a new press or its release ends it, whichever
    // handler claims them.
    if matches!(mouse.kind, MouseEventKind::Down(_)) {
        wm.set_press_swallowed(false);
    }
    let on_overlay = super::overlay_capture::press_on_overlay(wm, mouse, screen_area);
    let result = super::mouse::route_wm_mouse_event(wm, mouse, screen_area);
    if on_overlay {
        super::mouse_focus::mark_focus_click(wm);
    }
    if matches!(mouse.kind, MouseEventKind::Up(_)) {
        wm.set_press_swallowed(false);
    }
    wm.settle_keyboard_owner();
    if !wm.api_is_typing() {
        wm.settle_api_typed();
    }
    result
}
