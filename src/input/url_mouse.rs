//! Mouse and key paths for clickable URLs and local paths (`URL-01`, `LINK-02`, `UNI-R01`).
//!
//! * Left click (press and release on the same cell, no drag) on a link selects its whole extent,
//!   wrapped rows included. A URL then lowers to `Action::OpenUrl` when `[browser] url_click =
//!   "open"`, a path to `Action::OpenPath` when `[links] path_click = "open"`. A drag that starts
//!   on a link stays a drag selection. A double/triple click keeps its word/line meaning.
//! * Right click on a link lowers to `Action::LinkMenu(Open)` and highlights its whole extent
//!   while the menu is open.
//! * While the menu is open, clicks and `Up`/`Down`/`Enter`/`Esc`/`1..9` drive it.
//!
//! A path is a link only when it exists, so a local pane looks up at most the one under the cell.
//! A remote pane's paths are never looked up here.
//!
//! These run only on the `Local` mouse route: when the program in the pane has mouse reporting
//! on, clicks go to it unless the user holds the selection-override modifier (`Shift` by
//! default), exactly like drag selection.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use super::AppAction;
use crate::action::Action;
use crate::config::browser::{BrowserConfig, UrlClick, UrlClickModifier};
use crate::config::links::PathClick;
use crate::input::mouse_select::MouseRoute;
use crate::links::path::{PathRef, resolve};
use crate::links::{LinkSpan, LinkTarget, OpenHow};
use crate::pane::CompositePane;
use crate::wm::link_menu::{LinkMenuOp, select_span};
use crate::wm::open_path::home_dir;
use crate::wm::{Focus, WindowManager};

/// What a click on a pane's text needs to know, read before the pane is borrowed.
pub(super) struct LinkClick {
    browser: BrowserConfig,
    path_click: PathClick,
    remote: bool,
}

/// `raw` as a full local path, seen from `pane`.
fn local_path(pane: &CompositePane, raw: &str) -> Option<String> {
    resolve(raw, pane.known_cwd().as_deref(), home_dir().as_deref()).ok()?.into_os_string().into_string().ok()
}

impl LinkClick {
    pub(super) fn of(wm: &WindowManager, hit: Focus) -> Self {
        let remote = wm.link_source_is_remote() || matches!(hit, Focus::Pane(id) if wm.pane_origin(id).is_remote());
        Self { browser: wm.config().browser.clone(), path_click: wm.config().links.path_click, remote }
    }

    /// `[browser] url_click_modifier` applies to paths too.
    fn modifier_held(&self, mods: KeyModifiers) -> bool {
        self.browser.url_click_modifier == UrlClickModifier::None || mods.contains(KeyModifiers::SHIFT)
    }

    /// The link under `(row, col)` that this configuration reacts to.
    fn span_at(&self, pane: &CompositePane, row: u16, col: u16) -> Option<LinkSpan> {
        let exists = |p: &PathRef| self.path_click != PathClick::Off && (self.remote || local_path(pane, &p.raw).is_some());
        let span = pane.vt().link_span_at(row, col, &exists)?;
        let off = matches!(span.target, LinkTarget::Url(_) | LinkTarget::Osc8 { .. })
            && self.browser.url_click == UrlClick::Off;
        (!off).then_some(span)
    }

    /// The action a left click on `target` runs, if it runs any.
    fn open_action(&self, pane: &CompositePane, target: LinkTarget, at: (u16, u16)) -> Option<Action> {
        match target {
            LinkTarget::Url(url) => {
                (self.browser.url_click == UrlClick::Open).then(|| Action::OpenUrl { url: Some(url), browser: self.browser.click_browser() })
            }
            LinkTarget::Osc8 { uri, text } => {
                if self.browser.url_click != UrlClick::Open {
                    return None;
                }
                // Anti-spoofing: never silently navigate when visible text differs from real URI.
                if !crate::links::osc8_text_matches_uri(&text, &uri) {
                    return Some(Action::LinkMenu(LinkMenuOp::OpenOsc8 { uri, text, at: Some(at) }));
                }
                Some(Action::OpenUrl { url: Some(uri), browser: self.browser.click_browser() })
            }
            LinkTarget::Path { raw, line, col } if self.path_click == PathClick::Open => {
                // Resolved against the clicked pane's directory, so the action carries a full path.
                let path = if self.remote { raw } else { local_path(pane, &raw)? };
                Some(Action::OpenPath { path, line, col, how: OpenHow::Default })
            }
            LinkTarget::Path { .. } => None,
        }
    }
}

/// On a left release that did not drag: when the click was on a link, selects its full extent (as
/// a mouse stream selection) and returns what to run. `None` leaves the click alone.
pub(super) fn select_clicked_link(pane: &mut CompositePane, cfg: &LinkClick, mods: KeyModifiers, at: (u16, u16)) -> Option<Option<Action>> {
    if !cfg.modifier_held(mods) || pane.last_click_count() > 1 {
        return None;
    }
    let (row, col) = pane.copy_mode().anchor?;
    let span = cfg.span_at(pane, row, col)?;
    select_span(pane, &span);
    let action = cfg.open_action(pane, span.target, at);
    let _ = pane.stage_mouse_canvas_selection();
    Some(action)
}

/// A right press on a link in the canvas (local route only): how to open the menu at `at`, and
/// the link to highlight.
pub(super) fn right_click_link(
    pane: &CompositePane,
    mouse: MouseEvent,
    pane_inner: Rect,
    route: MouseRoute,
    cfg: &LinkClick,
    at: (u16, u16),
) -> Option<(LinkMenuOp, LinkSpan)> {
    if !matches!(mouse.kind, MouseEventKind::Down(MouseButton::Right))
        || !matches!(route, MouseRoute::Local(_))
        || !cfg.modifier_held(mouse.modifiers)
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
    let span = cfg.span_at(pane, mouse.row - canvas.y, mouse.column - canvas.x)?;
    let op = match span.target.clone() {
        LinkTarget::Url(url) => LinkMenuOp::Open { target: Some(url), at: Some(at) },
        LinkTarget::Path { raw, line, col } => LinkMenuOp::OpenFound { path: PathRef { raw, line, col }, at: Some(at) },
        LinkTarget::Osc8 { uri, text } => LinkMenuOp::OpenOsc8 { uri, text, at: Some(at) },
    };
    Some((op, span))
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
