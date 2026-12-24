//! Mouse and key paths for clickable URLs (`URL-01`, `UNI-R01`).
//!
//! * Left click (press and release on the same cell, no drag) on a URL selects the URL's whole
//!   extent, wrapped rows included, and lowers to `Action::OpenUrl` when `[browser] url_click =
//!   "open"`. A drag that starts on a URL stays a drag selection. A double/triple click keeps its
//!   word/line meaning.
//! * Right click on a URL lowers to `Action::LinkMenu(Open)`: a browser chooser plus "Copy URL".
//! * While the menu is open, clicks and `Up`/`Down`/`Enter`/`Esc`/`1..9` drive it.
//!
//! These run only on the `Local` mouse route: when the program in the pane has mouse reporting
//! on, clicks go to it unless the user holds the selection-override modifier (`Shift` by
//! default), exactly like drag selection.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use super::AppAction;
use crate::action::Action;
use crate::config::browser::{BrowserConfig, UrlClick, UrlClickModifier};
use crate::input::mouse_select::MouseRoute;
use crate::pane::{CompositePane, CopyOrigin, CopySelectionKind};
use crate::wm::link_menu::LinkMenuOp;
use crate::wm::WindowManager;

/// `true` when URL clicks are enabled and the configured modifier is satisfied.
fn url_click_armed(cfg: &BrowserConfig, mods: KeyModifiers) -> bool {
    cfg.url_click != UrlClick::Off
        && (cfg.url_click_modifier == UrlClickModifier::None || mods.contains(KeyModifiers::SHIFT))
}

/// On a left release that did not drag: when the click was on a URL, selects the URL's full
/// extent (as a mouse stream selection) and returns `(url, open)`. `None` leaves the click alone.
pub(super) fn select_clicked_url(pane: &mut CompositePane, cfg: &BrowserConfig, mods: KeyModifiers) -> Option<(String, bool)> {
    if !url_click_armed(cfg, mods) || pane.last_click_count() > 1 {
        return None;
    }
    let (row, col) = pane.copy_mode().anchor?;
    let span = pane.vt().url_span_at(row, col)?;
    let top_abs = pane.vt_mut().viewport_top_abs();
    let copy = pane.copy_mode_mut();
    copy.begin_selection(span.start.0, span.start.1, CopySelectionKind::Char, top_abs);
    copy.cursor_row = span.end.0;
    copy.cursor_col = span.end.1;
    copy.active = true;
    copy.visual_lock = false;
    copy.origin = CopyOrigin::Mouse;
    let _ = pane.stage_mouse_canvas_selection();
    Some((span.url, cfg.url_click == UrlClick::Open))
}

/// A right press on a URL in the canvas (local route only): the URL to show the menu for.
pub(super) fn right_click_url(
    pane: &CompositePane,
    mouse: MouseEvent,
    pane_inner: Rect,
    route: MouseRoute,
    cfg: &BrowserConfig,
) -> Option<String> {
    if !matches!(mouse.kind, MouseEventKind::Down(MouseButton::Right))
        || !matches!(route, MouseRoute::Local(_))
        || !url_click_armed(cfg, mouse.modifiers)
        || pane.browser_canvas().is_some()
        || pane.video_canvas().is_some()
    {
        return None;
    }
    let canvas = pane.canvas_rect(pane_inner);
    if !crate::wm::rect_contains(canvas, mouse.column, mouse.row)
        || pane.is_prompt_visible() && crate::wm::rect_contains(pane.prompt_rect(pane_inner), mouse.column, mouse.row)
    {
        return None;
    }
    pane.vt().url_span_at(mouse.row - canvas.y, mouse.column - canvas.x).map(|s| s.url)
}

/// Mouse events while the link menu is open. A press on an item runs it; any other press closes
/// the menu (swallowed when inside it, passed on when outside). `None` when no menu is open.
pub(super) fn handle_link_menu_mouse(wm: &mut WindowManager, mouse: MouseEvent, screen: Rect) -> Option<AppAction> {
    let menu = wm.link_menu()?;
    let inside = crate::ui::link_menu_ui::link_menu_contains(menu, screen, mouse.column, mouse.row);
    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left | MouseButton::Right) => {
            let item = crate::ui::link_menu_ui::link_menu_item_at(menu, screen, mouse.column, mouse.row);
            let op = item.map_or(LinkMenuOp::Close, |i| LinkMenuOp::Pick(Some(i)));
            let _ = wm.apply(Action::LinkMenu(op));
            (inside || item.is_some()).then_some(AppAction::Handled)
        }
        _ if inside => Some(AppAction::Handled),
        _ => None,
    }
}

/// Keys while the link menu is open. Navigation keys drive it; any other key closes it and goes on.
pub(super) fn handle_link_menu_key(wm: &mut WindowManager, key: KeyEvent) -> Option<AppAction> {
    wm.link_menu()?;
    let op = match key.code {
        KeyCode::Down | KeyCode::Tab | KeyCode::Char('j') => LinkMenuOp::Next,
        KeyCode::Up | KeyCode::BackTab | KeyCode::Char('k') => LinkMenuOp::Prev,
        KeyCode::Enter => LinkMenuOp::Pick(None),
        KeyCode::Char(c @ '1'..='9') => LinkMenuOp::Pick(Some(usize::from(c as u8 - b'1'))),
        KeyCode::Esc | KeyCode::Char('q') => LinkMenuOp::Close,
        _ => {
            let _ = wm.apply(Action::LinkMenu(LinkMenuOp::Close));
            return None;
        }
    };
    let _ = wm.apply(Action::LinkMenu(op));
    Some(AppAction::Handled)
}

#[cfg(test)]
#[path = "url_mouse_tests.rs"]
mod tests;
