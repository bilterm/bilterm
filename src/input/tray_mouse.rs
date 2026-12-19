//! Mouse handling for the minimize tray strip (`TR1`, `TR2`): a pure planner plus a thin applier that
//! only calls `WindowManager::apply`.

use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use super::AppAction;
use crate::action::Action;
use crate::wm::WindowManager;
use crate::wm::tray::geometry::TrayHit;
use crate::wm::tray::{TrayDrag, TrayOp as Op};

/// What a pointer event on the strip does.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct TrayMousePlan {
    pub actions: Vec<Action>,
}

fn slot_for_drag_col(wm: &WindowManager, ws: Rect, col: u16, fallback: usize) -> usize {
    let Some(layout) = wm.tray_layout(ws) else { return fallback };
    if let Some(c) = layout.chips.iter().find(|c| col >= c.rect.x && col < c.rect.x + c.rect.width) {
        return c.item;
    }
    if let Some(first) = layout.chips.first()
        && col < first.rect.x
    {
        return first.item;
    }
    if let Some(last) = layout.chips.last()
        && col >= last.rect.x + last.rect.width
    {
        return last.item;
    }
    fallback
}

/// `None` when the strip is not shown and no chip drag is in progress.
pub fn plan_tray_mouse(wm: &WindowManager, mouse: MouseEvent, ws: Rect) -> Option<TrayMousePlan> {
    let act = |op| vec![Action::Tray(op)];
    if let Some(drag) = wm.tray().drag {
        match mouse.kind {
            MouseEventKind::Drag(MouseButton::Left) => {
                let to = slot_for_drag_col(wm, ws, mouse.column, drag.item);
                let actions = if to != drag.item {
                    act(Op::Reorder { item: drag.item, to })
                } else {
                    Vec::new()
                };
                return Some(TrayMousePlan { actions });
            }
            MouseEventKind::Up(MouseButton::Left) => {
                let actions = if !drag.moved && wm.tray_hit(ws, mouse.column, mouse.row) == TrayHit::Chip(drag.item) {
                    act(Op::Restore { item: Some(drag.item), target: None })
                } else {
                    Vec::new()
                };
                return Some(TrayMousePlan { actions });
            }
            _ => {}
        }
    }

    let hit = wm.tray_hit(ws, mouse.column, mouse.row);
    if hit == TrayHit::Outside {
        return None;
    }
    let actions = match (mouse.kind, hit) {
        (MouseEventKind::Down(MouseButton::Left), TrayHit::Chip(_)) => Vec::new(),
        (MouseEventKind::Down(MouseButton::Right), TrayHit::Chip(i)) => {
            act(Op::MenuOpen { item: i, anchor: Some((mouse.column, mouse.row)) })
        }
        (MouseEventKind::Down(MouseButton::Left), TrayHit::Label) => act(Op::Focus),
        (MouseEventKind::Down(MouseButton::Left), TrayHit::Left) | (MouseEventKind::ScrollUp, _) => act(Op::Prev),
        (MouseEventKind::Down(MouseButton::Left), TrayHit::Right) | (MouseEventKind::ScrollDown, _) => act(Op::Next),
        _ => Vec::new(),
    };
    Some(TrayMousePlan { actions })
}

pub(super) fn handle_tray_mouse(wm: &mut WindowManager, mouse: MouseEvent, ws: Rect) -> Option<AppAction> {
    let was_drag = wm.tray().drag;
    let plan = plan_tray_mouse(wm, mouse, ws)?;
    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            if let TrayHit::Chip(i) = wm.tray_hit(ws, mouse.column, mouse.row) {
                wm.tray_mut().drag = Some(TrayDrag { item: i, moved: false });
            }
        }
        MouseEventKind::Drag(MouseButton::Left) if was_drag.is_some() => {
            if let Some(Action::Tray(Op::Reorder { to, .. })) = plan.actions.first() {
                wm.tray_mut().drag = Some(TrayDrag { item: *to, moved: true });
            }
        }
        MouseEventKind::Up(MouseButton::Left) if was_drag.is_some() => {
            wm.tray_mut().drag = None;
        }
        _ => {}
    }
    let mut last = None;
    for action in plan.actions {
        if let Ok(a) = wm.apply(action) {
            last = Some(a);
        }
    }
    Some(last.unwrap_or(AppAction::Handled))
}
