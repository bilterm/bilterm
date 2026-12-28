use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use crate::ui::typography::PanelTarget;
use ratatui::layout::Rect;

use crate::error::Result;
use crate::input::AppAction;
use crate::wm::split_tree::SplitDirection;
use crate::wm::{
    DrawerEdge, WindowManager, WindowResizeEdge, WmMouseDrag, WorkspaceLayoutMode, rect_contains,
};

pub(super) fn detect_title_bar_badge_click(wm: &WindowManager, outer: Rect, col: u16) -> Option<u8> {
    if outer.width < 24 {
        return None;
    }
    let glyphs = wm.config().glyph_set();
    let min_len = glyphs.minimize_badge.chars().count() as u16;
    let zoom_len = glyphs.zoom_badge.chars().count() as u16;
    let close_len = glyphs.close_badge.chars().count() as u16;
    let start_x = (outer.x + outer.width).saturating_sub(min_len + zoom_len + close_len + 2);
    if col >= start_x && col < start_x + min_len {
        Some(0)
    } else if col >= start_x + min_len && col < start_x + min_len + zoom_len {
        Some(1)
    } else if col >= start_x + min_len + zoom_len && col < start_x + min_len + zoom_len + close_len {
        Some(2)
    } else {
        None
    }
}

pub(super) fn detect_border_resize_edge(outer: Rect, col: u16, row: u16) -> Option<WindowResizeEdge> {
    let right_x = outer.x + outer.width.saturating_sub(1);
    let bottom_y = outer.y + outer.height.saturating_sub(1);
    if (row == bottom_y && col >= right_x.saturating_sub(1)) || (col == right_x && row >= bottom_y.saturating_sub(1)) {
        Some(WindowResizeEdge::BottomRight)
    } else if (row == bottom_y && col <= outer.x + 1) || (col == outer.x && row >= bottom_y.saturating_sub(1)) {
        Some(WindowResizeEdge::BottomLeft)
    } else if (row == outer.y && col >= right_x.saturating_sub(1)) || (col == right_x && row <= outer.y + 1) {
        Some(WindowResizeEdge::TopRight)
    } else if (row == outer.y && col <= outer.x + 1) || (col == outer.x && row <= outer.y + 1) {
        Some(WindowResizeEdge::TopLeft)
    } else if row == bottom_y {
        Some(WindowResizeEdge::Bottom)
    } else if row == outer.y {
        Some(WindowResizeEdge::Top)
    } else if col == outer.x {
        Some(WindowResizeEdge::Left)
    } else if col == right_x {
        Some(WindowResizeEdge::Right)
    } else {
        None
    }
}

pub(super) fn apply_rect_edge_resize(
    initial: Rect,
    edge: WindowResizeEdge,
    col: u16,
    row: u16,
    bounds: Rect,
) -> Rect {
    let (mut new_x, mut new_y, mut new_w, mut new_h) =
        (initial.x, initial.y, initial.width, initial.height);
    let (right_edge, bottom_edge) = (initial.x + initial.width, initial.y + initial.height);
    if matches!(
        edge,
        WindowResizeEdge::Right | WindowResizeEdge::TopRight | WindowResizeEdge::BottomRight
    ) {
        new_w = col.saturating_sub(initial.x).saturating_add(1);
    }
    if matches!(
        edge,
        WindowResizeEdge::Left | WindowResizeEdge::TopLeft | WindowResizeEdge::BottomLeft
    ) {
        new_x = col.clamp(bounds.x, right_edge.saturating_sub(16).max(bounds.x));
        new_w = right_edge.saturating_sub(new_x);
    }
    if matches!(
        edge,
        WindowResizeEdge::Bottom | WindowResizeEdge::BottomLeft | WindowResizeEdge::BottomRight
    ) {
        new_h = row.saturating_sub(initial.y).saturating_add(1);
    }
    if matches!(
        edge,
        WindowResizeEdge::Top | WindowResizeEdge::TopLeft | WindowResizeEdge::TopRight
    ) {
        new_y = row.clamp(bounds.y, bottom_edge.saturating_sub(5).max(bounds.y));
        new_h = bottom_edge.saturating_sub(new_y);
    }
    Rect::new(new_x, new_y, new_w, new_h)
}

/// Ctrl + wheel over a drawer/MCP panel steps its GUI text scale by 10% (`None` for any other event).
pub(super) fn ctrl_wheel_scale_delta(mouse: &MouseEvent) -> Option<i16> {
    if !mouse.modifiers.contains(crossterm::event::KeyModifiers::CONTROL) {
        return None;
    }
    match mouse.kind {
        MouseEventKind::ScrollUp => Some(10),
        MouseEventKind::ScrollDown => Some(-10),
        _ => None,
    }
}

pub(super) fn handle_modal_mouse_event(
    wm: &mut WindowManager,
    mouse: MouseEvent,
    workspace_area: Rect,
) -> Option<AppAction> {
    let (pm, pws) = wm.panel_space(mouse, workspace_area, PanelTarget::Mcp);
    // A pinned MCP window gives the keyboard back to the panes when the user clicks anywhere else.
    if wm.mcp_console().pinned
        && matches!(pm.kind, MouseEventKind::Down(_))
        && wm.mcp_console().panel_rect(pws).is_none_or(|r| !rect_contains(r, pm.column, pm.row))
    {
        wm.mcp_console_mut().focused = false;
    }
    if let Some(mcp_rect) = wm.mcp_console().panel_rect(pws)
        && rect_contains(mcp_rect, pm.column, pm.row)
    {
        if matches!(pm.kind, MouseEventKind::Down(_)) && wm.mcp_console().pinned {
            wm.mcp_console_mut().focused = true;
        }
        if let Some(delta) = ctrl_wheel_scale_delta(&pm) {
            wm.step_scale(PanelTarget::Mcp, delta);
            return Some(AppAction::Handled);
        }
        match pm.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let rel_col = pm.column.saturating_sub(mcp_rect.x);
                if pm.row == mcp_rect.y {
                    let (_, pin_start, pin_end) = crate::ui::mcp_ui::mcp_modern_title(wm.config(), wm.mcp_console());
                    if wm.config().is_modern() && (pin_start..pin_end).contains(&rel_col) {
                        let pin = !wm.mcp_console().pinned;
                        wm.mcp_console_mut().set_pinned(pin);
                    } else if rel_col >= mcp_rect.width.saturating_sub(6) {
                        wm.mcp_console_mut().close_root_terminal();
                    } else if rel_col >= mcp_rect.width / 2 {
                        wm.mcp_console_mut().toggle_layout_mode();
                    }
                    wm.reflow_default_viewport();
                } else if pm.row == mcp_rect.y + mcp_rect.height.saturating_sub(1) {
                    if (16..31).contains(&rel_col) {
                        wm.mcp_console_mut().toggle_layout_mode();
                    } else if (31..40).contains(&rel_col) {
                        wm.mcp_console_mut().cycle_edge();
                    } else if (40..55).contains(&rel_col) {
                        wm.mcp_console_mut().close_root_terminal();
                    }
                    wm.reflow_default_viewport();
                } else {
                    let (hdr_rows, ftr_rows) = crate::ui::mcp_ui::mcp_console_layout_metrics(wm.config(), mcp_rect.height);
                    let list_start_y = mcp_rect.y + 1 + hdr_rows;
                    let list_end_y = mcp_rect.y + mcp_rect.height.saturating_sub(1 + ftr_rows);
                    if hdr_rows >= 2 && pm.row == mcp_rect.y + 1 {
                        if rel_col < 38 {
                            wm.mcp_console_mut().toggle_layout_mode();
                        } else if rel_col < 58 {
                            wm.mcp_console_mut().cycle_edge();
                        } else if rel_col >= 72 {
                            wm.mcp_console_mut().close_root_terminal();
                        }
                        wm.reflow_default_viewport();
                    } else if pm.row >= list_start_y && pm.row < list_end_y {
                        let line_idx = wm.mcp_console().scroll_offset + usize::from(pm.row - list_start_y);
                        wm.mcp_console_mut().select_row_at(line_idx);
                        wm.activate_selected_mcp_row();
                    }
                }
            }
            MouseEventKind::ScrollUp => wm.mcp_console_mut().scroll_up(2),
            MouseEventKind::ScrollDown => wm.mcp_console_mut().scroll_down(2),
            MouseEventKind::ScrollLeft => wm.mcp_console_mut().scroll_left(6),
            MouseEventKind::ScrollRight => wm.mcp_console_mut().scroll_right(6),
            _ => {}
        }
        return Some(AppAction::Handled);
    }

    if let Some((cat, _)) = wm.menubar_state() {
        let dropdown = crate::ui::modals::menubar_dropdown_rect(cat, workspace_area);
        let inner = crate::wm::inset_window_frame(dropdown);
        let item_count = crate::ui::modals::menubar_category_item_count(cat);
        if rect_contains(dropdown, mouse.column, mouse.row) {
            let hovered = (rect_contains(inner, mouse.column, mouse.row) && item_count > 0)
                .then(|| usize::from(mouse.row - inner.y).min(item_count - 1));
            match mouse.kind {
                MouseEventKind::Moved | MouseEventKind::Drag(MouseButton::Left) => {
                    if let Some(item) = hovered {
                        *wm.modal_mut() = crate::wm::Modal::Menubar { category: cat, item };
                    }
                }
                MouseEventKind::Down(MouseButton::Left) | MouseEventKind::Up(MouseButton::Left) => {
                    if let Some(item) = hovered {
                        *wm.modal_mut() = crate::wm::Modal::Menubar { category: cat, item };
                        let action = crate::input::modal::execute_menubar_selection(wm, cat, item).unwrap_or(AppAction::Handled);
                        wm.reflow_default_viewport();
                        return Some(action);
                    }
                }
                _ => {}
            }
            return Some(AppAction::Handled);
        } else if matches!(mouse.kind, MouseEventKind::Down(_)) {
            wm.set_menubar_open_category(None);
            return Some(AppAction::Handled);
        }
    }

    let modal_outer = wm.active_modal_rect(workspace_area)?;
    if matches!(wm.modal(), crate::wm::Modal::PromptPopup)
        && let Some(a) = crate::input::prompt_popup::handle_mouse(wm, mouse, modal_outer)
    {
        return Some(a);
    }
    if !rect_contains(modal_outer, mouse.column, mouse.row) {
        if matches!(wm.modal(), crate::wm::Modal::TmuxManager { .. })
            && matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left))
        {
            let close = crate::action::Action::RemoteTmux(crate::wm::tmux_manage_cmd::RemoteTmuxOp::Close);
            let _ = wm.apply(close);
            return Some(AppAction::Handled);
        }
        if matches!(wm.modal(), crate::wm::Modal::SessionList { .. })
            && matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left))
        {
            wm.close_modal();
            return Some(AppAction::Handled);
        }
        return None;
    }
    if matches!(wm.modal(), crate::wm::Modal::Find { .. })
        && let Some(a) = crate::input::find_modal::handle_find_modal_mouse(wm, mouse, modal_outer, workspace_area)
    {
        return Some(a);
    }
    if matches!(wm.modal(), crate::wm::Modal::SessionList { .. })
        && let Some(a) = crate::input::session_list_modal::handle_session_list_mouse(wm, mouse, modal_outer)
    {
        return Some(a);
    }
    if matches!(wm.modal(), crate::wm::Modal::TmuxManager { .. })
        && let Some(a) = crate::input::tmux_manager_keys::handle_tmux_manager_mouse(wm, mouse, modal_outer)
    {
        return Some(a);
    }
    if matches!(wm.modal(), crate::wm::Modal::DirectorConsole)
        && let Some(a) = crate::input::director_console::handle_director_console_mouse(wm, mouse, modal_outer)
    {
        return Some(a);
    }
    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            if mouse.row == modal_outer.y {
                let badge = if matches!(wm.modal(), crate::wm::Modal::DirectorConsole) {
                    // DirectorConsole renders a plain double-line header without window badges.
                    None
                } else {
                    detect_title_bar_badge_click(wm, modal_outer, mouse.column)
                };
                match badge {
                    Some(0 | 2) => wm.close_modal(),
                    Some(1) => wm.toggle_maximize_modal(),
                    _ => wm.set_wm_mouse_drag(Some(WmMouseDrag::MoveModal {
                        grab_dx: mouse.column.saturating_sub(modal_outer.x),
                        grab_dy: 0,
                    })),
                }
            } else if let Some(edge) =
                detect_border_resize_edge(modal_outer, mouse.column, mouse.row)
            {
                wm.set_wm_mouse_drag(Some(WmMouseDrag::ResizeModal {
                    edge,
                    initial_rect: modal_outer,
                }));
            } else {
                let inner = crate::wm::inset_window_frame(modal_outer);
                if rect_contains(inner, mouse.column, mouse.row)
                    && let Some(action) =
                        handle_modal_inner_left_click(wm, inner, mouse.row, workspace_area)
                {
                    return Some(action);
                }
            }
            Some(AppAction::Handled)
        }
        MouseEventKind::Moved => {
            let inner = crate::wm::inset_window_frame(modal_outer);
            let hdr_rows = crate::ui::modals::palette_header_rows(wm.config(), inner.height);
            if rect_contains(inner, mouse.column, mouse.row)
                && mouse.row >= inner.y + hdr_rows
                && let crate::wm::Modal::Palette { selected, .. } = wm.modal()
            {
                let items_len = wm.filtered_palette_items().len();
                let list_rows = usize::from(inner.height.saturating_sub(hdr_rows)).max(1);
                let sel = (*selected).min(items_len.saturating_sub(1));
                let start = sel.saturating_sub(list_rows.saturating_sub(1));
                if start == 0 {
                    let hovered = usize::from(mouse.row - inner.y - hdr_rows);
                    if hovered < items_len
                        && let crate::wm::Modal::Palette { selected, .. } = wm.modal_mut()
                    {
                        *selected = hovered;
                    }
                }
            }
            Some(AppAction::Handled)
        }
        MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
            let up = matches!(mouse.kind, MouseEventKind::ScrollUp);
            match wm.modal_mut() {
                crate::wm::Modal::Help { scroll } | crate::wm::Modal::Inspector { scroll } | crate::wm::Modal::Version { scroll } => {
                    *scroll = if up { scroll.saturating_sub(2) } else { scroll.saturating_add(2) };
                }
                crate::wm::Modal::Palette { selected, .. } => {
                    *selected = if up { selected.saturating_sub(1) } else { selected.saturating_add(1) };
                }
                _ => {}
            }
            Some(AppAction::Handled)
        }
        _ => Some(AppAction::Handled),
    }
}

fn handle_modal_inner_left_click(
    wm: &mut WindowManager,
    inner: Rect,
    row: u16,
    workspace_area: Rect,
) -> Option<AppAction> {
    let hdr_rows = crate::ui::modals::palette_header_rows(wm.config(), inner.height);
    let cmd_str = match wm.modal().clone() {
        crate::wm::Modal::Palette { selected, .. } if row >= inner.y + hdr_rows => {
            let items = wm.filtered_palette_items();
            let list_rows = usize::from(inner.height.saturating_sub(hdr_rows)).max(1);
            let sel = selected.min(items.len().saturating_sub(1));
            let start = sel.saturating_sub(list_rows.saturating_sub(1));
            let &(c, _, _) = items.get(start + usize::from(row - inner.y - hdr_rows))?;
            c
        }
        crate::wm::Modal::Help { scroll } => {
            let max_s = crate::ui::modals::HELP_LINES
                .len()
                .saturating_sub(usize::from(inner.height));
            let &(lhs, rhs) = crate::ui::modals::HELP_LINES
                .get(scroll.min(max_s) + usize::from(row - inner.y))?;
            if rhs.is_empty() {
                return None;
            }
            lhs.split(['/', '|'])
                .map(|s| s.trim().trim_matches(['(', ')']).trim())
                .find(|s| s.starts_with(':'))?
                .split(['[', '<'])
                .next()?
                .trim()
        }
        _ => return None,
    };
    if cmd_str == ":help" {
        wm.toggle_help();
        return Some(AppAction::Handled);
    }
    let Ok(cmd) = crate::colon_command::parse_colon_command(cmd_str)? else {
        return None;
    };
    wm.close_modal();
    // A refusal or failure shows in the status line; the click is consumed either way.
    let applied = wm.apply(cmd);
    let _ = wm.resize_all(workspace_area);
    Some(applied.unwrap_or(AppAction::Handled))
}

pub(super) fn handle_quick_terminal_border_mouse_down(
    wm: &mut WindowManager,
    outer: Rect,
    mouse: MouseEvent,
    workspace_area: Rect,
) -> Result<Option<AppAction>> {
    if mouse.row == outer.y {
        use crate::action::Action;
        use crate::wm::quick_terminal::{QuickOp, QuickPreset};
        let badges = crate::ui::quick_terminal_ui::badge_cols(&wm.config().glyph_set());
        let op = crate::ui::quick_terminal_ui::chip_hit(outer, badges, mouse.column, mouse.row).or_else(|| {
            match detect_title_bar_badge_click(wm, outer, mouse.column) {
                Some(0) => Some(QuickOp::Minimize),
                Some(2) => Some(QuickOp::Hide),
                // Zoom badge: full workspace, or back to the drop-down.
                Some(1) => Some(QuickOp::Size(if wm.quick_terminal().preset == QuickPreset::Full {
                    QuickPreset::Drop
                } else {
                    QuickPreset::Full
                })),
                _ => None,
            }
        });
        if let Some(op) = op {
            wm.apply(Action::QuickTerminal(op))?;
            wm.resize_all(workspace_area)?;
        }
        return Ok(Some(AppAction::Handled));
    }
    if wm.quick_terminal().preset == crate::wm::quick_terminal::QuickPreset::Drop
        && detect_border_resize_edge(outer, mouse.column, mouse.row).is_some()
    {
        wm.set_wm_mouse_drag(Some(WmMouseDrag::ResizeQuickTerminal));
        return Ok(Some(AppAction::Handled));
    }
    Ok(None)
}

pub(super) fn handle_wm_frame_border_mouse_down(
    wm: &mut WindowManager,
    hit_id: crate::pane::PaneId,
    outer: Rect,
    mouse: MouseEvent,
    _workspace_area: Rect,
) -> Result<Option<AppAction>> {
    let (col, row) = (mouse.column, mouse.row);
    if row == outer.y {
        match detect_title_bar_badge_click(wm, outer, col) {
            Some(0) => {
                let target = Some(crate::wm::tray::TrayTarget::Window(hit_id));
                let op = if wm.tray_enabled() {
                    crate::wm::tray::TrayOp::Minimize { target }
                } else {
                    crate::wm::tray::TrayOp::Shade { target }
                };
                let _ = wm.apply(crate::action::Action::Tray(op));
                return Ok(Some(AppAction::Handled));
            }
            Some(1) => {
                if wm.z_stack().is_minimized(hit_id) {
                    let target = Some(crate::wm::tray::TrayTarget::Window(hit_id));
                    let _ = wm.apply(crate::action::Action::Tray(crate::wm::tray::TrayOp::Shade { target }));
                } else {
                    wm.focus_and_raise(hit_id);
                    wm.toggle_zoom();
                }
                return Ok(Some(AppAction::Handled));
            }
            Some(2) => {
                let _ = wm.remove_pane(hit_id);
                return Ok(Some(AppAction::Handled));
            }
            _ => {
                let on_title_grip = col > outer.x + 1 && col < outer.x + 18;
                let on_drag_grip = crate::wm::window_drag::grip_hit_span(outer).is_some_and(|(a, b)| (a..=b).contains(&col));
                if mouse.modifiers.contains(KeyModifiers::ALT)
                    || (wm.layout_mode() == WorkspaceLayoutMode::Stacked && on_title_grip)
                    || (wm.layout_mode() == WorkspaceLayoutMode::Tiled && wm.is_floated(hit_id) && on_title_grip)
                    || on_drag_grip
                {
                    wm.set_wm_mouse_drag(Some(WmMouseDrag::MoveWindow {
                        pane_id: hit_id,
                        grab_dx: col.saturating_sub(outer.x),
                        grab_dy: 0,
                    }));
                    return Ok(Some(AppAction::Handled));
                }
            }
        }
    }
    if let Some(edge) = detect_border_resize_edge(outer, col, row) {
        wm.set_wm_mouse_drag(Some(WmMouseDrag::ResizeWindow {
            pane_id: hit_id,
            edge,
            initial_rect: outer,
        }));
        return Ok(Some(AppAction::Handled));
    }
    Ok(None)
}

pub(super) fn handle_wm_window_drag_event(
    wm: &mut WindowManager,
    mouse: MouseEvent,
    workspace_area: Rect,
) -> Result<Option<AppAction>> {
    let Some(drag) = wm.wm_mouse_drag() else {
        return Ok(None);
    };
    if let WmMouseDrag::Scrollbar { pane_id, grab } = drag {
        return Ok(match mouse.kind {
            MouseEventKind::Drag(MouseButton::Left) => {
                Some(super::scrollbar_mouse::handle_scrollbar_drag(wm, pane_id, grab, mouse, workspace_area))
            }
            MouseEventKind::Up(MouseButton::Left) => {
                wm.set_wm_mouse_drag(None);
                Some(AppAction::Handled)
            }
            _ => None,
        });
    }

    match mouse.kind {
        MouseEventKind::Drag(MouseButton::Left) => {
            let eff_area = wm.effective_workspace_area(workspace_area);
            match drag {
                WmMouseDrag::MoveWindow {
                    pane_id,
                    grab_dx,
                    grab_dy,
                } => {
                    if !wm.window_drag_uses_zones() || wm.is_floated(pane_id) || mouse.modifiers.contains(KeyModifiers::ALT) {
                        let is_single_float = wm.layout_mode() == WorkspaceLayoutMode::Tiled && wm.is_floated(pane_id);
                        if !is_single_float && wm.layout_mode() == WorkspaceLayoutMode::Tiled {
                            if wm.config().effective_float_mode() == crate::config::FloatMode::Window {
                                let _ = wm.float_window(pane_id);
                            } else {
                                wm.set_layout_mode(WorkspaceLayoutMode::Stacked);
                            }
                        }
                        let cur = if wm.layout_mode() == WorkspaceLayoutMode::Tiled && wm.is_floated(pane_id) {
                            wm.float_rect_for(pane_id, eff_area).unwrap_or(eff_area)
                        } else {
                            wm.z_stack()
                                .prepare_movable_rect(pane_id, eff_area)
                                .unwrap_or(eff_area)
                        };
                        let new_x = mouse.column.saturating_sub(grab_dx).max(eff_area.x);
                        let new_y = mouse.row.saturating_sub(grab_dy).max(eff_area.y);
                        let updated = wm.z_stack_mut().set_window_rect(
                            pane_id,
                            Rect::new(new_x, new_y, cur.width, cur.height),
                            eff_area,
                        );
                        wm.resize_all(workspace_area)?;
                        wm.active_pane_mut().set_status_message(Some(format!(
                            "Window #{pane_id} moved to ({},{}) [{}x{}]",
                            updated.x, updated.y, updated.width, updated.height
                        )));
                    } else {
                        // Tiled: only the pointer is tracked; the drop zones outline where a release lands.
                        let (pm, pws) = wm.panel_space(mouse, workspace_area, PanelTarget::Drawer);
                        let drawer_row = super::drawer_hover::drawer_row_at(wm, pws, pm.column, pm.row);
                        wm.window_drag_update(pane_id, mouse.column, mouse.row, workspace_area, drawer_row);
                    }
                    Ok(Some(AppAction::Handled))
                }
                WmMouseDrag::ResizeWindow {
                    pane_id,
                    edge,
                    initial_rect,
                } => {
                    if wm.layout_mode() == WorkspaceLayoutMode::Stacked || wm.pane_count() == 1 || wm.is_floated(pane_id) {
                        if wm.layout_mode() == WorkspaceLayoutMode::Tiled && !wm.is_floated(pane_id) {
                            if wm.config().effective_float_mode() == crate::config::FloatMode::Window {
                                let _ = wm.float_window(pane_id);
                            } else {
                                wm.set_layout_mode(WorkspaceLayoutMode::Stacked);
                            }
                        }
                        let resized = apply_rect_edge_resize(
                            initial_rect,
                            edge,
                            mouse.column,
                            mouse.row,
                            eff_area,
                        );
                        let updated = wm.z_stack_mut().set_window_rect(pane_id, resized, eff_area);
                        wm.resize_all(workspace_area)?;
                        wm.active_pane_mut().set_status_message(Some(format!(
                            "Window #{pane_id} resized to {}x{} @ ({},{})",
                            updated.width, updated.height, updated.x, updated.y
                        )));
                    } else {
                        let mut changed = false;
                        let (init_r, init_b) = (
                            initial_rect.x + initial_rect.width.saturating_sub(1),
                            initial_rect.y + initial_rect.height.saturating_sub(1),
                        );
                        let clamp_c = |v: i32| {
                            v.clamp(
                                i32::from(eff_area.x),
                                i32::from(eff_area.x + eff_area.width.saturating_sub(1)),
                            ) as u16
                        };
                        let clamp_r = |v: i32| {
                            v.clamp(
                                i32::from(eff_area.y),
                                i32::from(eff_area.y + eff_area.height.saturating_sub(1)),
                            ) as u16
                        };
                        if matches!(
                            edge,
                            WindowResizeEdge::Left
                                | WindowResizeEdge::TopLeft
                                | WindowResizeEdge::BottomLeft
                        ) {
                            if wm.split_tree_mut().set_split_ratio_for_border(
                                pane_id,
                                SplitDirection::Vertical,
                                true,
                                mouse.column,
                                mouse.row,
                                eff_area,
                            ) {
                                changed = true;
                            } else if mouse.column != initial_rect.x {
                                let vc = clamp_c(
                                    i32::from(init_r)
                                        - (i32::from(mouse.column) - i32::from(initial_rect.x)),
                                );
                                changed |= wm.split_tree_mut().set_split_ratio_for_border(
                                    pane_id,
                                    SplitDirection::Vertical,
                                    false,
                                    vc,
                                    mouse.row,
                                    eff_area,
                                );
                            }
                        }
                        if matches!(
                            edge,
                            WindowResizeEdge::Right
                                | WindowResizeEdge::TopRight
                                | WindowResizeEdge::BottomRight
                        ) {
                            if wm.split_tree_mut().set_split_ratio_for_border(
                                pane_id,
                                SplitDirection::Vertical,
                                false,
                                mouse.column,
                                mouse.row,
                                eff_area,
                            ) {
                                changed = true;
                            } else if mouse.column != init_r {
                                let vc = clamp_c(
                                    i32::from(initial_rect.x)
                                        - (i32::from(mouse.column) - i32::from(init_r)),
                                );
                                changed |= wm.split_tree_mut().set_split_ratio_for_border(
                                    pane_id,
                                    SplitDirection::Vertical,
                                    true,
                                    vc,
                                    mouse.row,
                                    eff_area,
                                );
                            }
                        }
                        if matches!(
                            edge,
                            WindowResizeEdge::Top
                                | WindowResizeEdge::TopLeft
                                | WindowResizeEdge::TopRight
                        ) {
                            if wm.split_tree_mut().set_split_ratio_for_border(
                                pane_id,
                                SplitDirection::Horizontal,
                                true,
                                mouse.column,
                                mouse.row,
                                eff_area,
                            ) {
                                changed = true;
                            } else if mouse.row != initial_rect.y {
                                let vr = clamp_r(
                                    i32::from(init_b)
                                        - (i32::from(mouse.row) - i32::from(initial_rect.y)),
                                );
                                changed |= wm.split_tree_mut().set_split_ratio_for_border(
                                    pane_id,
                                    SplitDirection::Horizontal,
                                    false,
                                    mouse.column,
                                    vr,
                                    eff_area,
                                );
                            }
                        }
                        if matches!(
                            edge,
                            WindowResizeEdge::Bottom
                                | WindowResizeEdge::BottomLeft
                                | WindowResizeEdge::BottomRight
                        ) {
                            if wm.split_tree_mut().set_split_ratio_for_border(
                                pane_id,
                                SplitDirection::Horizontal,
                                false,
                                mouse.column,
                                mouse.row,
                                eff_area,
                            ) {
                                changed = true;
                            } else if mouse.row != init_b {
                                let vr = clamp_r(
                                    i32::from(initial_rect.y)
                                        - (i32::from(mouse.row) - i32::from(init_b)),
                                );
                                changed |= wm.split_tree_mut().set_split_ratio_for_border(
                                    pane_id,
                                    SplitDirection::Horizontal,
                                    true,
                                    mouse.column,
                                    vr,
                                    eff_area,
                                );
                            }
                        }
                        if changed {
                            wm.resize_all(workspace_area)?;
                        }
                    }
                    Ok(Some(AppAction::Handled))
                }
                WmMouseDrag::MoveModal { grab_dx, grab_dy } => {
                    if let Some(cur) = wm.active_modal_rect(workspace_area) {
                        let new_x = mouse.column.saturating_sub(grab_dx).max(workspace_area.x);
                        let new_y = mouse.row.saturating_sub(grab_dy).max(workspace_area.y);
                        wm.set_modal_rect(
                            Rect::new(new_x, new_y, cur.width, cur.height),
                            workspace_area,
                        );
                    }
                    Ok(Some(AppAction::Handled))
                }
                WmMouseDrag::ResizeModal { edge, initial_rect } => {
                    let resized = apply_rect_edge_resize(
                        initial_rect,
                        edge,
                        mouse.column,
                        mouse.row,
                        workspace_area,
                    );
                    wm.set_modal_rect(resized, workspace_area);
                    Ok(Some(AppAction::Handled))
                }
                WmMouseDrag::ResizeQuickTerminal => {
                    let rel_h = mouse.row.saturating_sub(workspace_area.y).saturating_add(1);
                    let pct = ((u32::from(rel_h) * 100) / u32::from(workspace_area.height.max(1)))
                        .clamp(15, 95) as u16;
                    wm.apply(crate::action::Action::QuickTerminal(crate::wm::quick_terminal::QuickOp::DropHeight(pct)))?;
                    wm.resize_all(workspace_area)?;
                    Ok(Some(AppAction::Handled))
                }
                WmMouseDrag::Scrollbar { .. } => Ok(None), // handled above
            }
        }
        MouseEventKind::Up(MouseButton::Left) => {
            wm.set_wm_mouse_drag(None);
            if let Some(msg) = wm.window_drag_drop() {
                wm.resize_all(workspace_area)?;
                wm.active_pane_mut().set_status_message(Some(msg));
            }
            wm.maybe_autosave_layout();
            Ok(Some(AppAction::Handled))
        }
        _ => Ok(None),
    }
}

pub(super) fn handle_drawer_mouse_event(
    wm: &mut WindowManager,
    mouse: MouseEvent,
    workspace_area: Rect,
) -> Option<AppAction> {
    if let Some(pr) = wm.drawer_preview_rect(workspace_area)
        && rect_contains(pr, mouse.column, mouse.row)
    {
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                if wm.drawer_preview_close_hit(workspace_area, mouse.column, mouse.row) {
                    let _ = wm.apply(crate::action::Action::DrawerPreview(
                        crate::action::DrawerPreviewOp::Off,
                    ));
                } else {
                    let _ = wm.apply(crate::action::Action::DrawerPreview(
                        crate::action::DrawerPreviewOp::Commit,
                    ));
                }
                return Some(AppAction::Handled);
            }
            MouseEventKind::ScrollUp => {
                wm.drawer_select_prev();
                return Some(AppAction::Handled);
            }
            MouseEventKind::ScrollDown => {
                wm.drawer_select_next();
                return Some(AppAction::Handled);
            }
            MouseEventKind::Moved => return None,
            _ => return Some(AppAction::Handled),
        }
    }
    // GUI panel scale (46-04d): work in the panel's own coordinate space; identity at 100%.
    let (mouse, workspace_area) = wm.panel_space(mouse, workspace_area, PanelTarget::Drawer);
    if let Some(delta) = ctrl_wheel_scale_delta(&mouse)
        && wm.drawer_rect(workspace_area).is_some_and(|r| rect_contains(r, mouse.column, mouse.row))
    {
        wm.step_scale(PanelTarget::Drawer, delta);
        return Some(AppAction::Handled);
    }
    if let Some(a) = super::drawer_drag::handle_drawer_row_drag(wm, &mouse, workspace_area) {
        return Some(a);
    }
    match mouse.kind {
        MouseEventKind::Moved => {
            let row_changed = super::drawer_hover::apply_drawer_hover(wm, workspace_area, mouse.column, mouse.row);
            if wm.update_drawer_hover(mouse.column, mouse.row, workspace_area) || row_changed {
                return Some(AppAction::Handled);
            }
            return None;
        }
        MouseEventKind::Drag(MouseButton::Left) if wm.drawer().resizing_drag => {
            let new_size = match wm.drawer_config().edge {
                DrawerEdge::Left => mouse.column.saturating_sub(workspace_area.x) + 1,
                DrawerEdge::Right => workspace_area
                    .x
                    .saturating_add(workspace_area.width)
                    .saturating_sub(mouse.column),
                DrawerEdge::Top => mouse.row.saturating_sub(workspace_area.y) + 1,
                DrawerEdge::Bottom => workspace_area
                    .y
                    .saturating_add(workspace_area.height)
                    .saturating_sub(mouse.row),
            };
            if wm.drawer_config().style == crate::wm::drawer::DrawerStyle::Navigator {
                return super::drawer_navigator::navigator_drag_resize(wm, new_size);
            }
            wm.resize_drawer(new_size);
            let _ = wm.resize_all(workspace_area);
            return Some(AppAction::Handled);
        }
        MouseEventKind::Up(MouseButton::Left) if wm.drawer().resizing_drag => {
            wm.drawer_mut().resizing_drag = false;
            return Some(AppAction::Handled);
        }
        _ => {}
    }

    if !wm.is_drawer_effectively_visible()
        && matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left))
        && crate::ui::attention_ui::left_attention_beacon_rect(wm, workspace_area)
            .is_some_and(|r| rect_contains(r, mouse.column, mouse.row))
    {
        wm.toggle_drawer();
        let _ = wm.jump_next_attention();
        let _ = wm.resize_all(workspace_area);
        return Some(AppAction::Handled);
    }

    let dr = wm.drawer_rect(workspace_area)?;
    super::drawer_navigator::navigator_menu_click_away(wm, &mouse, dr);
    if !rect_contains(dr, mouse.column, mouse.row) {
        if matches!(mouse.kind, MouseEventKind::Down(_)) {
            if wm.drawer().preview.active {
                let _ = wm.apply(crate::action::Action::DrawerPreview(
                    crate::action::DrawerPreviewOp::Off,
                ));
            }
            if wm.drawer().focused {
                wm.release_keyboard();
            }
        }
        return None;
    }
    if wm.drawer_config().style == crate::wm::drawer::DrawerStyle::Navigator {
        return super::drawer_navigator::handle_navigator_drawer_mouse(wm, mouse, dr, workspace_area);
    }

    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            if mouse.row == dr.y
                && let Some(badge) = detect_title_bar_badge_click(wm, dr, mouse.column)
            {
                match badge {
                    0 => { let _ = wm.apply(crate::action::Action::DrawerSize(0)); }
                    1 => { let _ = wm.apply(crate::action::Action::DrawerSize(u16::MAX)); }
                    _ => {
                        wm.drawer_config_mut().visibility = crate::wm::DrawerVisibilityMode::OnDemand;
                        wm.close_drawer();
                    }
                }
                return Some(AppAction::Handled);
            }
            let edge = wm.drawer_config().edge;
            let on_resize_border = match edge {
                DrawerEdge::Left => mouse.column == dr.x + dr.width.saturating_sub(1),
                DrawerEdge::Right => mouse.column == dr.x,
                DrawerEdge::Top => mouse.row == dr.y + dr.height.saturating_sub(1),
                DrawerEdge::Bottom => mouse.row == dr.y,
            };
            if on_resize_border {
                wm.drawer_mut().resizing_drag = true;
                return Some(AppAction::Handled);
            }

            if mouse.row == dr.y || (edge.is_vertical() && mouse.row == dr.y + 1) {
                let rel_x = mouse.column.saturating_sub(dr.x);
                let title_row = mouse.row == dr.y;
                let chips = crate::ui::drawer::classic_header_chips(
                    wm,
                    dr.width,
                    dr.height.saturating_sub(2),
                    title_row,
                );
                let hit = chips
                    .iter()
                    .find(|(_, range, _)| range.contains(&rel_x))
                    .map(|(_, _, kind)| *kind)
                    .unwrap_or(crate::ui::drawer::ClassicHeaderChipKind::Visibility);
                wm.take_keyboard_for_drawer_press();
                match hit {
                    crate::ui::drawer::ClassicHeaderChipKind::RowLines(n) => {
                        let next = if n == 2 { 1 } else { 2 };
                        let _ = wm.apply(crate::action::Action::DrawerRows(next));
                    }
                    crate::ui::drawer::ClassicHeaderChipKind::NewSession => {
                        if let Ok(name) = wm.create_new_session(None, false) {
                            wm.sync_drawer_selection_to_active_pane();
                            wm.active_pane_mut()
                                .set_status_message(Some(format!("Created new session '{name}'")));
                        }
                    }
                    crate::ui::drawer::ClassicHeaderChipKind::NewWindow => {
                        if let Ok(id) = wm.split_focused(SplitDirection::Horizontal) {
                            wm.sync_drawer_selection_to_active_pane();
                            wm.active_pane_mut()
                                .set_status_message(Some(format!("Created new window #{id}")));
                        }
                    }
                    crate::ui::drawer::ClassicHeaderChipKind::DockEdge => {
                        wm.set_drawer_edge(None);
                    }
                    crate::ui::drawer::ClassicHeaderChipKind::LayoutMode => {
                        wm.set_drawer_layout(None);
                    }
                    crate::ui::drawer::ClassicHeaderChipKind::Visibility => {
                        let next_vis = if wm.drawer_config().visibility == crate::wm::DrawerVisibilityMode::Fixed {
                            crate::wm::DrawerVisibilityMode::OnDemand
                        } else {
                            crate::wm::DrawerVisibilityMode::Fixed
                        };
                        wm.set_drawer_visibility(Some(next_vis));
                        wm.drawer_mut().open = true;
                    }
                }
                wm.reflow_default_viewport();
                return Some(AppAction::Handled);
            }
            if edge.is_vertical() && dr.height >= 5 && mouse.row == dr.y + dr.height.saturating_sub(2) {
                let rel_x = mouse.column.saturating_sub(dr.x + 1);
                let is_mod = wm.config().is_modern();
                let win_end = if is_mod { 7 } else { 6 };
                let sess_end = if is_mod { 15 } else { 13 };
                let move_end = if is_mod { 24 } else { 21 };
                let par_end = if is_mod { 32 } else { 28 };
                wm.take_keyboard_for_drawer_press();
                if rel_x < win_end {
                    if let Ok(id) = wm.split_focused(SplitDirection::Horizontal) {
                        wm.sync_drawer_selection_to_active_pane();
                        wm.active_pane_mut()
                            .set_status_message(Some(format!("Created new window #{id}")));
                    }
                } else if rel_x < sess_end {
                    if let Ok(name) = wm.create_new_session(None, false) {
                        wm.sync_drawer_selection_to_active_pane();
                        wm.active_pane_mut()
                            .set_status_message(Some(format!("Created new session '{name}'")));
                    }
                } else if rel_x < move_end {
                    wm.drawer_move_selected_session(false);
                } else if rel_x < par_end {
                    wm.drawer_reparent_selected_session(true);
                } else {
                    wm.close_drawer();
                }
                return Some(AppAction::Handled);
            }

            // A press on the body takes the keyboard; a press on a jump row hands it to that pane.
            wm.take_keyboard_for_drawer_press();
            if edge.is_vertical() {
                let inner_h = dr.height.saturating_sub(2);
                let rows_len = wm.drawer_rows().len();
                let (hdr_h, ftr_h, row_step) =
                    crate::ui::drawer::drawer_vertical_layout_metrics(wm.config(), inner_h, rows_len);
                let list_start_y = dr.y + 1 + hdr_h;
                let list_end_y = dr.y + dr.height.saturating_sub(1 + ftr_h);
                if mouse.row >= list_start_y && mouse.row < list_end_y {
                    let list_rows_px = usize::from(inner_h.saturating_sub(hdr_h + ftr_h)).max(1);
                    let list_items_cap = (list_rows_px / row_step).max(1);
                    let selected = wm.drawer().selected_index.min(rows_len.saturating_sub(1));
                    let scroll = wm.drawer().effective_scroll(selected, list_items_cap, rows_len);
                    let row_idx = scroll + (usize::from(mouse.row.saturating_sub(list_start_y)) / row_step);
                    if row_idx < rows_len {
                        wm.drawer_mut().selected_index = row_idx;
                        wm.drawer_mut().scroll_offset = scroll;
                        wm.drawer_jump_to_selected();
                    }
                }
            } else {
                wm.drawer_select_next();
                wm.drawer_jump_to_selected();
            }
            Some(AppAction::Handled)
        }
        MouseEventKind::Down(MouseButton::Right) => {
            if wm.drawer_config().edge.is_vertical() {
                let inner_h = dr.height.saturating_sub(2);
                let rows_len = wm.drawer_rows().len();
                let (hdr_h, ftr_h, row_step) =
                    crate::ui::drawer::drawer_vertical_layout_metrics(wm.config(), inner_h, rows_len);
                let list_start_y = dr.y + 1 + hdr_h;
                let list_end_y = dr.y + dr.height.saturating_sub(1 + ftr_h);
                if mouse.row >= list_start_y && mouse.row < list_end_y {
                    let list_rows_px = usize::from(inner_h.saturating_sub(hdr_h + ftr_h)).max(1);
                    let list_items_cap = (list_rows_px / row_step).max(1);
                    let selected = wm.drawer().selected_index.min(rows_len.saturating_sub(1));
                    let scroll = wm.drawer().effective_scroll(selected, list_items_cap, rows_len);
                    let row_idx = scroll + (usize::from(mouse.row.saturating_sub(list_start_y)) / row_step);
                    if row_idx < rows_len {
                        wm.drawer_mut().selected_index = row_idx;
                        wm.drawer_mut().scroll_offset = scroll;
                    }
                }
            }
            wm.open_context_menu_at(mouse.column, mouse.row);
            Some(AppAction::Handled)
        }
        MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
            let delta: isize = if matches!(mouse.kind, MouseEventKind::ScrollUp) { -3 } else { 3 };
            if mouse.modifiers.contains(crossterm::event::KeyModifiers::SHIFT) {
                wm.drawer_hscroll_by(delta * 2);
            } else if wm.drawer().preview.active || wm.drawer().preview.auto_preview_on_scroll {
                if delta < 0 {
                    wm.drawer_select_prev();
                } else {
                    wm.drawer_select_next();
                }
            } else if wm.drawer_config().edge.is_vertical() {
                let inner_h = dr.height.saturating_sub(2);
                let rows_len = wm.drawer_rows().len();
                let (hdr_h, ftr_h, row_step) =
                    crate::ui::drawer::drawer_vertical_layout_metrics(wm.config(), inner_h, rows_len);
                let cap = (usize::from(inner_h.saturating_sub(hdr_h + ftr_h)).max(1) / row_step).max(1);
                let selected = wm.drawer().selected_index.min(rows_len.saturating_sub(1));
                wm.drawer_mut().wheel_scroll(selected, cap, rows_len, delta);
            } else if delta < 0 {
                wm.drawer_select_prev();
            } else {
                wm.drawer_select_next();
            }
            Some(AppAction::Handled)
        }
        MouseEventKind::Drag(MouseButton::Left) => {
            if wm.drawer_config().edge.is_vertical() {
                let inner_h = dr.height.saturating_sub(2);
                let rows_len = wm.drawer_rows().len();
                let (hdr_h, ftr_h, row_step) =
                    crate::ui::drawer::drawer_vertical_layout_metrics(wm.config(), inner_h, rows_len);
                let list_start_y = dr.y + 1 + hdr_h;
                let list_end_y = dr.y + dr.height.saturating_sub(1 + ftr_h);
                if mouse.row >= list_start_y && mouse.row < list_end_y {
                    let list_rows_px = usize::from(inner_h.saturating_sub(hdr_h + ftr_h)).max(1);
                    let list_items_cap = (list_rows_px / row_step).max(1);
                    let selected = wm.drawer().selected_index.min(rows_len.saturating_sub(1));
                    let scroll = wm.drawer().effective_scroll(selected, list_items_cap, rows_len);
                    let row_idx = scroll + (usize::from(mouse.row.saturating_sub(list_start_y)) / row_step);
                    if row_idx < rows_len && row_idx != selected {
                        wm.drawer_move_selected_session(row_idx < selected);
                    }
                }
            }
            Some(AppAction::Handled)
        }
        MouseEventKind::ScrollLeft => { wm.drawer_hscroll_by(-6); Some(AppAction::Handled) }
        MouseEventKind::ScrollRight => { wm.drawer_hscroll_by(6); Some(AppAction::Handled) }
        _ => Some(AppAction::Handled),
    }
}
