//! Mouse handling for the Wall window and its notice.

use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use super::AppAction;
use super::mouse_wm::apply_rect_edge_resize;
use crate::action::Action;
use crate::wm::WindowManager;
use crate::wm::agents_list::ListDrag;
use crate::wm::wall::layout::WallChip;
use crate::wm::wall::window::{NoticeHit, WallHit};
use crate::wm::wall::{WallFocus, WallOp, WindowOp};

const WHEEL_ROWS: i32 = 3;

fn apply(wm: &mut WindowManager, op: WindowOp) -> AppAction {
    wm.apply(Action::Wall(WallOp::Window(op))).unwrap_or(AppAction::Handled)
}

fn chip_op(chip: WallChip) -> WindowOp {
    match chip {
        WallChip::Send => WindowOp::Submit,
        WallChip::Copy => WindowOp::CopySelected,
        WallChip::Reuse => WindowOp::ReuseSelected,
        WallChip::Resend => WindowOp::AskResend,
        WallChip::Cancel => WindowOp::CancelSelected,
        WallChip::Retry => WindowOp::RetrySelected,
        WallChip::Delete => WindowOp::DeleteSelected,
        WallChip::Search => WindowOp::Focus(WallFocus::Search),
        WallChip::Yes => WindowOp::Confirm(true),
        WallChip::No => WindowOp::Confirm(false),
    }
}

/// Move and resize drags keep their events wherever the pointer goes.
fn drag(wm: &mut WindowManager, mouse: MouseEvent, ws: Rect) -> Option<AppAction> {
    let drag = wm.wall_window().drag.clone()?;
    match mouse.kind {
        MouseEventKind::Drag(MouseButton::Left) => {
            let cur = wm.wall_window_rect(ws)?;
            let r = match drag {
                ListDrag::Move { grab_dx, grab_dy } => Rect::new(
                    mouse.column.saturating_sub(grab_dx),
                    mouse.row.saturating_sub(grab_dy),
                    cur.width,
                    cur.height,
                ),
                ListDrag::Resize { edge, initial } => apply_rect_edge_resize(initial, edge, mouse.column, mouse.row, ws),
            };
            Some(apply(wm, WindowOp::SetRect { x: r.x, y: r.y, w: r.width, h: r.height }))
        }
        MouseEventKind::Up(MouseButton::Left) => {
            wm.wall_window_mut().drag = None;
            Some(AppAction::Handled)
        }
        _ => None,
    }
}

pub(super) fn handle_wall_window_mouse(wm: &mut WindowManager, mouse: MouseEvent, ws: Rect) -> Option<AppAction> {
    let outer = wm.wall_window_rect(ws)?;
    if let Some(done) = drag(wm, mouse, ws) {
        return Some(done);
    }
    let hit = wm.wall_window_hit(ws, mouse.column, mouse.row);
    if hit == WallHit::Outside {
        if wm.wall_window().focused && matches!(mouse.kind, MouseEventKind::Down(_)) {
            apply(wm, WindowOp::Blur);
        }
        return None;
    }
    let button = match mouse.kind {
        MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
            let by = if mouse.kind == MouseEventKind::ScrollUp { -WHEEL_ROWS } else { WHEEL_ROWS };
            let op = if hit == WallHit::Details { WindowOp::DetailScroll(by) } else { WindowOp::Scroll(by.signum()) };
            return Some(apply(wm, op));
        }
        MouseEventKind::Down(button) => button,
        _ => return Some(AppAction::Handled),
    };
    if hit == WallHit::Close {
        return Some(apply(wm, WindowOp::Close));
    }
    if !wm.wall_window().focused {
        apply(wm, WindowOp::Open);
    }
    if button != MouseButton::Left {
        return Some(AppAction::Handled);
    }
    Some(match hit {
        WallHit::Pin => apply(wm, WindowOp::Pin(None)),
        WallHit::Dock => apply(wm, WindowOp::Dock(None)),
        WallHit::Title => {
            let grab = ListDrag::Move { grab_dx: mouse.column - outer.x, grab_dy: mouse.row - outer.y };
            wm.wall_window_mut().drag = Some(grab);
            AppAction::Handled
        }
        WallHit::Border(edge) => {
            wm.wall_window_mut().drag = Some(ListDrag::Resize { edge, initial: outer });
            AppAction::Handled
        }
        WallHit::Scope(scope) => apply(wm, WindowOp::Scope(scope)),
        WallHit::Input => apply(wm, WindowOp::Focus(WallFocus::Input)),
        WallHit::Search => apply(wm, WindowOp::Focus(WallFocus::Search)),
        WallHit::Row(i) => {
            // A second click on the selected message shows or hides its details.
            let again = i == wm.wall_window().selected && wm.wall_window().focus == WallFocus::List;
            apply(wm, if again { WindowOp::Details } else { WindowOp::Select(i) })
        }
        WallHit::Chip(chip) => apply(wm, chip_op(chip)),
        _ => AppAction::Handled,
    })
}

pub(super) fn handle_wall_notice_mouse(wm: &mut WindowManager, mouse: MouseEvent, ws: Rect) -> Option<AppAction> {
    let hit = wm.wall_notice_hit(ws, mouse.column, mouse.row);
    if hit == NoticeHit::Outside {
        return None;
    }
    // Only a left press acts; nothing here takes the keyboard unless it opens the window.
    if mouse.kind != MouseEventKind::Down(MouseButton::Left) {
        return Some(AppAction::Handled);
    }
    Some(match hit {
        NoticeHit::Dismiss => apply(wm, WindowOp::DismissNotice),
        NoticeHit::Open => apply(wm, WindowOp::Open),
        _ => AppAction::Handled,
    })
}
