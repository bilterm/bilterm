//! Navigator drawer: the list keeps its scroll position. Clicking a visible row never moves rows; the
//! view moves only for the wheel, or minimally to show a newly selected row.

use bilterm::colon_command::parse_colon_command;
use bilterm::input::{handle_wm_key_event, handle_wm_mouse_event};
use bilterm::ui::WorkspaceWidget;
use bilterm::ui::drawer::navigator::navigator_row_at;
use bilterm::wm::{DrawerEdge, DrawerRowKind, SplitDirection, WindowManager};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::widgets::Widget;

const PANES: usize = 20;
/// Enough windows to overflow the tallest area the resize test uses, even after some are removed.
const MANY: usize = 40;
const AREA: Rect = Rect::new(0, 0, 100, 20);

fn isolate_xdg() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let dir = std::env::temp_dir().join(format!("bilterm-click-stability-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // SAFETY: runs once, before any test in this file builds a WindowManager.
        unsafe {
            std::env::set_var("XDG_CONFIG_HOME", dir.join("config"));
            std::env::set_var("XDG_STATE_HOME", dir.join("state"));
            std::env::set_var("XDG_DATA_HOME", dir.join("data"));
        }
    });
}

fn colon(wm: &mut WindowManager, cmd: &str) {
    let action = parse_colon_command(cmd).unwrap().unwrap();
    wm.apply(action).unwrap();
}

/// Left-docked navigator with `PANES` windows titled p1.., more than fit; selection on the first row.
fn fixture(row_lines: u8) -> WindowManager {
    fixture_with(row_lines, PANES)
}

fn fixture_with(row_lines: u8, panes: usize) -> WindowManager {
    isolate_xdg();
    let mut wm = WindowManager::new_headless(200, 400);
    while wm.pane_count() < panes {
        let dir = if wm.pane_count().is_multiple_of(2) { SplitDirection::Vertical } else { SplitDirection::Horizontal };
        wm.split_focused(dir).unwrap();
    }
    for id in 1..=panes {
        wm.pane_mut(id).unwrap().process_pty_output(format!("\x1b]2;p{id}.\x07").as_bytes());
    }
    colon(&mut wm, ":set drawer.style navigator");
    colon(&mut wm, &format!(":drawer rows {row_lines}"));
    wm.set_drawer_edge(Some(DrawerEdge::Left));
    wm.resize_all(AREA).unwrap();
    wm.toggle_drawer();
    wm.focus_drawer();
    wm.drawer_mut().selected_index = 0;
    wm
}

/// Screen text of the drawer columns, one string per line; rendering is also what a real frame does.
fn screen(wm: &WindowManager, area: Rect) -> Vec<String> {
    let mut buf = Buffer::empty(area);
    WorkspaceWidget::new(wm).render(area, &mut buf);
    let dr = wm.drawer_rect(area).unwrap();
    (dr.y..dr.y + dr.height)
        .map(|y| (dr.x..dr.x + dr.width).map(|x| buf[(x, y)].symbol().to_string()).collect())
        .collect()
}

/// `(window id, screen line)` of every window row on screen, checked against the hit-test.
fn visible(wm: &WindowManager, area: Rect) -> Vec<(usize, u16)> {
    let ls = screen(wm, area);
    let rows = wm.drawer_rows();
    let col = wm.drawer_rect(area).unwrap().x + 8;
    let mut out = Vec::new();
    for (y, line) in ls.iter().enumerate() {
        for id in 1..=MANY {
            if line.contains(&format!("#{id} ")) {
                let y = wm.drawer_rect(area).unwrap().y + y as u16;
                let hit = navigator_row_at(wm, area, col, y).map(|i| rows[i].kind.clone());
                assert_eq!(hit, Some(DrawerRowKind::Pane(id)), "render and hit-test disagree at line {y}");
                out.push((id, y));
            }
        }
    }
    out
}

fn line_of(v: &[(usize, u16)], id: usize) -> u16 {
    v.iter().find(|r| r.0 == id).unwrap_or_else(|| panic!("#{id} not visible in {v:?}")).1
}

fn mouse(wm: &mut WindowManager, kind: MouseEventKind, row: u16) {
    let column = wm.drawer_rect(AREA).unwrap().x + 8;
    let ev = MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE };
    handle_wm_mouse_event(wm, ev, AREA).unwrap();
}

fn click(wm: &mut WindowManager, row: u16) {
    mouse(wm, MouseEventKind::Down(MouseButton::Left), row);
    mouse(wm, MouseEventKind::Up(MouseButton::Left), row);
}

/// Focuses the drawer only when needed: `focus_drawer` resets the selection to the active window.
fn key(wm: &mut WindowManager, code: KeyCode) {
    if !wm.drawer().focused {
        wm.focus_drawer();
    }
    handle_wm_key_event(wm, KeyEvent::new(code, KeyModifiers::NONE)).unwrap();
}

fn selected_pane(wm: &WindowManager) -> Option<usize> {
    wm.selected_drawer_pane_id()
}

/// Presses `Down` until window `id` is selected, drawing a frame after each press like the app does.
fn walk_to(wm: &mut WindowManager, id: usize, code: KeyCode) {
    for _ in 0..PANES + 4 {
        if selected_pane(wm) == Some(id) {
            return;
        }
        key(wm, code);
        screen(wm, AREA);
    }
    panic!("never reached #{id}");
}

fn click_keeps_rows(row_lines: u8) {
    let mut wm = fixture(row_lines);
    screen(&wm, AREA);
    walk_to(&mut wm, 19, KeyCode::Down);
    assert!(!visible(&wm, AREA).iter().any(|r| r.0 == 1), "the view is scrolled");
    let before = visible(&wm, AREA);
    assert!(before.len() >= 4, "{before:?}");
    for idx in [before.len() / 2, 0, before.len() - 1, 1] {
        let (id, y) = before[idx];
        click(&mut wm, y);
        assert_eq!(selected_pane(&wm), Some(id));
        assert_eq!(visible(&wm, AREA), before, "rows moved on click of #{id}");
    }
}

#[test]
fn click_after_scrolling_moves_no_row_one_line() {
    click_keeps_rows(1);
}

#[test]
fn click_after_scrolling_moves_no_row_two_lines() {
    click_keeps_rows(2);
}

fn wheel_then_click(row_lines: u8) {
    let mut wm = fixture(row_lines);
    let start = visible(&wm, AREA);
    for _ in 0..6 {
        mouse(&mut wm, MouseEventKind::ScrollDown, 5);
        screen(&wm, AREA);
    }
    let scrolled = visible(&wm, AREA);
    assert_ne!(scrolled, start, "wheel moves the view");
    // A notch back keeps the selection on screen, so no row moves.
    mouse(&mut wm, MouseEventKind::ScrollUp, 5);
    assert_eq!(visible(&wm, AREA), scrolled, "wheel back inside the view");
    let (id, y) = scrolled[scrolled.len() / 2];
    click(&mut wm, y);
    assert_eq!(selected_pane(&wm), Some(id));
    assert_eq!(visible(&wm, AREA), scrolled);
    key(&mut wm, KeyCode::Down);
    assert_eq!(visible(&wm, AREA), scrolled, "a visible selection change keeps the view");
}

#[test]
fn wheel_position_survives_click_one_line() {
    wheel_then_click(1);
}

#[test]
fn wheel_position_survives_click_two_lines() {
    wheel_then_click(2);
}

fn keyboard_scrolls_minimally(row_lines: u8) {
    let mut wm = fixture(row_lines);
    let first = visible(&wm, AREA);
    // The last row shown in full: a two-line row may be clipped by the footer.
    let footer_y = AREA.height - 2;
    let (last_id, bottom) = *first.iter().rev().find(|r| r.1 + u16::from(row_lines) <= footer_y).unwrap();
    walk_to(&mut wm, last_id, KeyCode::Down);
    assert_eq!(visible(&wm, AREA), first, "no scroll while the selection fits");
    key(&mut wm, KeyCode::Down);
    let next = visible(&wm, AREA);
    let y = line_of(&next, last_id + 1);
    assert!(y >= bottom && y <= bottom + 1, "new row lands at the bottom: {next:?}");
    assert!(line_of(&next, last_id) < bottom, "scrolled up by one row: {next:?}");
    assert!(line_of(&next, last_id) + u16::from(row_lines) >= y, "no further than needed: {next:?}");

    // Up inside the view keeps it; Up above the top scrolls one row.
    walk_to(&mut wm, last_id + 4, KeyCode::Down);
    let next = visible(&wm, AREA);
    assert!(next[0].0 > 1, "windows above the view: {next:?}");
    let top_id = next[0].0;
    walk_to(&mut wm, top_id, KeyCode::Up);
    assert_eq!(visible(&wm, AREA), next);
    key(&mut wm, KeyCode::Up);
    let up = visible(&wm, AREA);
    assert_eq!(up[0].0, top_id - 1, "one row scrolled into view: {up:?}");
    assert_eq!(line_of(&up, top_id), up[0].1 + u16::from(row_lines));
}

#[test]
fn keyboard_scrolls_by_the_needed_amount_one_line() {
    keyboard_scrolls_minimally(1);
}

#[test]
fn keyboard_scrolls_by_the_needed_amount_two_lines() {
    keyboard_scrolls_minimally(2);
}

fn bottom_reachable_without_gap(row_lines: u8) {
    let mut wm = fixture_with(row_lines, MANY);
    screen(&wm, AREA);
    for _ in 0..MANY {
        mouse(&mut wm, MouseEventKind::ScrollDown, 5);
    }
    // Rows scroll whole, so the lines left blank must be too few for one more row.
    let filled = |v: &[(usize, u16)], area: Rect| v.last().unwrap().1 + 2 * u16::from(row_lines) > area.height - 2;
    let end = visible(&wm, AREA);
    assert_eq!(end.last().unwrap().0, MANY, "last row reachable: {end:?}");
    assert!(filled(&end, AREA), "no blank gap: {end:?}");

    // A taller drawer re-clamps: still no gap at the end.
    let tall = Rect::new(0, 0, 100, 30);
    let grown = visible(&wm, tall);
    assert_eq!(grown.last().unwrap().0, MANY);
    assert!(filled(&grown, tall), "gap after resize: {grown:?}");

    // Removing rows re-clamps too.
    for id in (MANY - 5)..=MANY {
        wm.remove_pane(id);
    }
    let shrunk = visible(&wm, tall);
    assert_eq!(shrunk.last().unwrap().0, MANY - 6);
    assert!(filled(&shrunk, tall), "gap after removal: {shrunk:?}");
}

#[test]
fn view_is_clamped_to_the_rows_one_line() {
    bottom_reachable_without_gap(1);
}

#[test]
fn view_is_clamped_to_the_rows_two_lines() {
    bottom_reachable_without_gap(2);
}

fn click_keeps_rows_on(edge: DrawerEdge) {
    for row_lines in [1, 2] {
        let mut wm = fixture_with(row_lines, MANY);
        wm.set_drawer_edge(Some(edge));
        wm.resize_all(AREA).unwrap();
        screen(&wm, AREA);
        // Jump near the end so the view is scrolled.
        for _ in 0..MANY {
            key(&mut wm, KeyCode::Down);
            screen(&wm, AREA);
            if selected_pane(&wm) == Some(MANY - 2) {
                break;
            }
        }
        assert_eq!(selected_pane(&wm), Some(MANY - 2), "{edge:?}");
        let before = visible(&wm, AREA);
        assert!(!before.is_empty() && !before.iter().any(|r| r.0 == 1), "{edge:?}: {before:?}");
        for &(id, y) in &before {
            click(&mut wm, y);
            assert_eq!(selected_pane(&wm), Some(id), "{edge:?}");
            assert_eq!(visible(&wm, AREA), before, "{edge:?}, {row_lines} lines: rows moved on click of #{id}");
        }
    }
}

#[test]
fn click_moves_no_row_docked_right() {
    click_keeps_rows_on(DrawerEdge::Right);
}

#[test]
fn click_moves_no_row_docked_top() {
    click_keeps_rows_on(DrawerEdge::Top);
}

#[test]
fn click_moves_no_row_docked_bottom() {
    click_keeps_rows_on(DrawerEdge::Bottom);
}

#[test]
fn removing_a_row_above_keeps_the_selected_row_on_its_line() {
    let mut wm = fixture(1);
    screen(&wm, AREA);
    walk_to(&mut wm, 19, KeyCode::Down);
    assert!(!visible(&wm, AREA).iter().any(|r| r.0 == 1), "the view is scrolled");
    let before = visible(&wm, AREA);
    let (id, y) = before[before.len() / 2];
    click(&mut wm, y);
    screen(&wm, AREA);
    wm.remove_pane(1);
    wm.sync_drawer_selection_to_active_pane();
    assert_eq!(line_of(&visible(&wm, AREA), id), y);
}

#[test]
fn clicking_a_row_of_another_session_keeps_it_on_its_line() {
    for row_lines in [1, 2] {
        let mut wm = fixture(row_lines);
        screen(&wm, AREA);
        wm.create_new_session(Some("zzz"), false).unwrap();
        wm.sync_drawer_selection_to_active_pane();
        wm.focus_drawer();
        screen(&wm, AREA);
        // Wheel up one notch: the view stays at the bottom. Then click a first-session window there.
        mouse(&mut wm, MouseEventKind::ScrollUp, 5);
        let before = visible(&wm, AREA);
        let (id, y) = before[before.len() / 2];
        click(&mut wm, y);
        let after = screen(&wm, AREA);
        assert!(after[usize::from(y)].contains(&format!("#{id} ")), "row_lines {row_lines}:\n{}", after.join("\n"));
        assert_eq!(selected_pane(&wm), Some(id), "the highlight stays on the clicked row");
    }
}
