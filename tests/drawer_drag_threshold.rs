//! Navigator drawer: a press becomes a drag only after 2 cells of movement, and the drop is resolved
//! by identity at the release cell (STAB-02).

use bilterm::colon_command::parse_colon_command;
use bilterm::input::handle_wm_mouse_event;
use bilterm::ui::drawer::navigator::navigator_row_at;
use bilterm::wm::{DrawerEdge, DrawerRowKind, SplitDirection, WindowManager};
use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

const AREA: Rect = Rect::new(0, 0, 100, 30);

fn isolate_xdg() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let dir = std::env::temp_dir().join(format!("bilterm-drag-threshold-{}", std::process::id()));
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

/// Three windows in a left-docked navigator with one-line rows.
fn fixture() -> WindowManager {
    isolate_xdg();
    let mut wm = WindowManager::new_headless(100, 200);
    wm.split_focused(SplitDirection::Vertical).unwrap();
    wm.split_focused(SplitDirection::Horizontal).unwrap();
    colon(&mut wm, ":set drawer.style navigator");
    colon(&mut wm, ":drawer rows 1");
    wm.set_drawer_edge(Some(DrawerEdge::Left));
    wm.resize_all(AREA).unwrap();
    wm.toggle_drawer();
    wm.focus_drawer();
    wm
}

fn column(wm: &WindowManager) -> u16 {
    wm.drawer_rect(AREA).unwrap().x + 8
}

/// Screen line of window `id`'s row.
fn line(wm: &WindowManager, id: usize) -> u16 {
    let rows = wm.drawer_rows();
    (0..AREA.height)
        .find(|&y| {
            navigator_row_at(wm, AREA, column(wm), y).is_some_and(|i| rows[i].kind == DrawerRowKind::Pane(id))
        })
        .unwrap_or_else(|| panic!("#{id} not on screen"))
}

fn order(wm: &WindowManager) -> Vec<usize> {
    wm.drawer_rows()
        .iter()
        .filter_map(|r| if let DrawerRowKind::Pane(p) = r.kind { Some(p) } else { None })
        .collect()
}

fn mouse(wm: &mut WindowManager, kind: MouseEventKind, column: u16, row: u16) {
    let ev = MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE };
    handle_wm_mouse_event(wm, ev, AREA).unwrap();
}

const DOWN: MouseEventKind = MouseEventKind::Down(MouseButton::Left);
const DRAG: MouseEventKind = MouseEventKind::Drag(MouseButton::Left);
const UP: MouseEventKind = MouseEventKind::Up(MouseButton::Left);

#[test]
fn one_cell_of_movement_is_a_click() {
    let mut wm = fixture();
    let before = order(&wm);
    let (x, y) = (column(&wm), line(&wm, before[0]));
    for (dx, dy) in [(1, 0), (0, 1), (1, 1)] {
        mouse(&mut wm, DOWN, x, y);
        mouse(&mut wm, DRAG, x + dx, y + dy);
        assert!(!wm.drawer_drag_active(), "({dx},{dy}) armed a drag");
        mouse(&mut wm, UP, x + dx, y + dy);
        assert_eq!(order(&wm), before);
    }
}

#[test]
fn two_cells_start_a_drag_and_the_release_cell_decides() {
    let mut wm = fixture();
    let before = order(&wm);
    let x = column(&wm);
    let (from, mid, to) = (line(&wm, before[0]), line(&wm, before[1]), line(&wm, before[2]));
    mouse(&mut wm, DOWN, x, from);
    mouse(&mut wm, DRAG, x, from + 2);
    assert!(wm.drawer_drag_active());
    mouse(&mut wm, DRAG, x, mid);
    // No motion report reaches the last row before the release.
    mouse(&mut wm, UP, x, to);
    assert_eq!(order(&wm), [before[1], before[2], before[0]]);
}

#[test]
fn release_outside_the_drawer_cancels() {
    let mut wm = fixture();
    let before = order(&wm);
    let x = column(&wm);
    let (from, to) = (line(&wm, before[0]), line(&wm, before[2]));
    mouse(&mut wm, DOWN, x, from);
    mouse(&mut wm, DRAG, x, to);
    let outside = wm.drawer_rect(AREA).unwrap().right() + 5;
    mouse(&mut wm, UP, outside, to);
    assert_eq!(order(&wm), before);
    assert!(!wm.drawer_drag_active());
}

#[test]
fn a_window_that_closes_mid_drag_moves_nothing() {
    let mut wm = fixture();
    let before = order(&wm);
    let x = column(&wm);
    let (from, to) = (line(&wm, before[0]), line(&wm, before[2]));
    mouse(&mut wm, DOWN, x, from);
    mouse(&mut wm, DRAG, x, to);
    wm.remove_pane(before[0]);
    let left = order(&wm);
    let y = line(&wm, left[1]);
    mouse(&mut wm, UP, x, y);
    assert_eq!(order(&wm), left);
}
