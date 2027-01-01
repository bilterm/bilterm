//! Input containment (`INPUT-C1`): the one rule that stops an event aimed at a visible overlay from
//! falling through to a pane drawn below it. What counts as an overlay comes from the registry in
//! [`crate::wm::overlays`].
//!
//! Each overlay still has its own handler for the actions it owns (chips, rows, scroll). The handlers
//! are tried top-most first; an event that landed on an overlay and was not claimed is swallowed, and
//! so are the drag/release that follow a swallowed press.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use super::AppAction;
use crate::action::Action;
use crate::wm::overlays::Overlay;
use crate::wm::{WindowManager, rect_contains};

type MouseHandler = fn(&mut WindowManager, MouseEvent, Rect) -> Option<AppAction>;

/// The mouse handler of a floating utility window. `None` for overlays routed elsewhere: the
/// drawer, menus, modals, dialogs and the MCP console have their own places in the router.
fn window_handler(overlay: Overlay) -> Option<MouseHandler> {
    Some(match overlay {
        Overlay::TrayStrip => super::tray_mouse::handle_tray_mouse,
        Overlay::AgentsWindow => super::agents_window::handle_agents_window_mouse,
        Overlay::AgentsList => super::agents_list::handle_agents_list_mouse,
        Overlay::SessionMap => super::session_map::handle_session_map_mouse,
        Overlay::Fonts => super::fonts_window::handle_fonts_window_mouse,
        Overlay::Daemon => super::daemon_window::handle_daemon_window_mouse,
        Overlay::CommandWindow => super::command_window::handle_command_window_mouse,
        Overlay::Clipboard => super::clipboard_window::handle_clipboard_window_mouse,
        Overlay::Wall => super::wall::handle_wall_window_mouse,
        Overlay::WallNotice => super::wall::handle_wall_notice_mouse,
        Overlay::TrafficMonitor => super::traffic_monitor::handle_traffic_monitor_mouse,
        Overlay::GroupView => super::group_view_mouse::handle_group_view_mouse,
        Overlay::ScriptStudio => super::script_studio::handle_script_studio_mouse,
        Overlay::AgentsHud => super::agents_hud::handle_agents_hud_mouse,
        Overlay::Director => super::director_console::handle_director_window_mouse,
        Overlay::Drawer
        | Overlay::DrawerPreview
        | Overlay::QuickTerminal
        | Overlay::MenubarDropdown
        | Overlay::Modal
        | Overlay::WhichKey
        | Overlay::McpConsole
        | Overlay::ContextMenu
        | Overlay::RenameDialog
        | Overlay::LinkMenu => return None,
    })
}

/// Offers the event to the floating windows, top-most drawn first.
pub(super) fn route_window_mouse(wm: &mut WindowManager, mouse: MouseEvent, ws: Rect) -> Option<AppAction> {
    Overlay::ALL.iter().rev().filter_map(|&o| window_handler(o)).find_map(|handle| handle(wm, mouse, ws))
}

/// `true` when any overlay, the quick terminal included, covers the pointer: whatever a pane
/// draws there (restore chip, frame buttons, link banner) is hidden and must not act.
pub(super) fn pane_hidden_at(wm: &WindowManager, mouse: MouseEvent, screen: Rect) -> bool {
    Overlay::ALL
        .iter()
        .filter_map(|o| o.rect(wm, screen))
        .any(|r| rect_contains(r, mouse.column, mouse.row))
}

fn on_overlay(wm: &WindowManager, mouse: MouseEvent, screen: Rect) -> bool {
    Overlay::ALL
        .iter()
        .filter(|o| o.swallows_pointer())
        .filter_map(|o| o.rect(wm, screen))
        .any(|r| rect_contains(r, mouse.column, mouse.row))
}

/// `Some(Handled)` when the event belongs to an overlay no handler claimed, or is the drag/release
/// of a press that was consumed.
pub(super) fn swallow_unclaimed(wm: &mut WindowManager, mouse: MouseEvent, screen: Rect) -> Option<AppAction> {
    let held = matches!(mouse.kind, MouseEventKind::Drag(_) | MouseEventKind::Up(_));
    if held && wm.press_swallowed() {
        return Some(AppAction::Handled);
    }
    // A selection or prompt drag that began in the pane keeps its events, wherever it ends.
    if (held && wm.active_pane().mouse_drag().is_some()) || !on_overlay(wm, mouse, screen) {
        return None;
    }
    if matches!(mouse.kind, MouseEventKind::Down(_)) {
        wm.set_press_swallowed(true);
    }
    Some(AppAction::Handled)
}

/// `true` for a press that lands on an overlay. Measured before routing, because the press may close
/// the overlay (Help, Palette, Menubar); its drag and release still belong to it and must not reach a
/// pane (the caller marks them swallowed).
pub(super) fn press_on_overlay(wm: &WindowManager, mouse: MouseEvent, screen: Rect) -> bool {
    matches!(mouse.kind, MouseEventKind::Down(_)) && on_overlay(wm, mouse, screen)
}

/// Paste follows the keyboard: while a modal, the menubar or a side window holds it, text never lands
/// in a pane below (`Handled`). The quick terminal pastes into itself, never into the editor or
/// browser underneath it. `None` leaves the ordinary pane paste path.
pub(super) fn capture_paste(wm: &mut WindowManager, text: &str) -> Option<crate::error::Result<AppAction>> {
    use crate::wm::keyboard_focus::KeyboardOwner;
    let held = !matches!(wm.modal(), crate::wm::Modal::None)
        || wm.menubar_state().is_some()
        || wm.keyboard_owner() != KeyboardOwner::Pane;
    if matches!(wm.modal(), crate::wm::Modal::None) && wm.menubar_state().is_none() && wm.keyboard_owner() == KeyboardOwner::Wall {
        super::wall_keys::paste(wm, text.to_string());
        return Some(Ok(AppAction::Handled));
    }
    if held {
        return Some(Ok(AppAction::Handled));
    }
    if wm.is_quick_terminal_visible() {
        if !text.is_empty() {
            wm.active_pane_mut().record_clipboard_event(
                crate::wm::clipboard_registry::ClipboardSource::SystemPaste,
                text.to_string(),
            );
        }
        let res = super::handle_paste_event(wm.active_pane_mut(), text);
        wm.sync_clipboard_records();
        return Some(res);
    }
    None
}

/// What is decided before a key is routed anywhere. An API key is not handled at all while it
/// would land on a quick terminal the API may not write to; asked per key, since an earlier one
/// may have shown it.
pub(super) fn before_routing(wm: &mut WindowManager, key: KeyEvent) -> Option<AppAction> {
    if wm.api_write_barred() {
        wm.note_key_refused();
        return Some(AppAction::Handled);
    }
    if key.code == KeyCode::Esc && super::drawer_drag::cancel_drag_on_esc(wm) {
        return Some(AppAction::Handled);
    }
    super::quit_keys::intercept(wm, key)
}

/// The one key rule: while a window holds the keyboard no key reaches the pane, except F-keys and
/// Alt chords, which are pane-level shortcuts (F4 prompt mode, F3 hints) and not input.
pub(super) fn window_keeps_key(wm: &WindowManager, key: KeyEvent) -> bool {
    !wm.keyboard_owner().is_pane()
        && !matches!(key.code, KeyCode::F(_))
        && !key.modifiers.contains(KeyModifiers::ALT)
}

/// Stops the plain keys and paste chords a window keeps before the pane-bound handlers (paste, link
/// banner, exited shell) see them. Other Ctrl chords, Esc and a pending leader go on, so global
/// shortcuts and leader sequences keep working; what none of those takes is refused at the pane exit.
pub(super) fn swallow_held_plain_key(wm: &mut WindowManager, key: KeyEvent) -> Option<AppAction> {
    let plain = !key.modifiers.contains(KeyModifiers::CONTROL) && key.code != KeyCode::Esc;
    let pastes = matches!(wm.keymap().global_action(key, false), Some(Action::PasteClipboard));
    ((plain || pastes) && !wm.is_leader_pending() && window_keeps_key(wm, key)).then(|| {
        wm.note_key_refused();
        AppAction::Handled
    })
}
