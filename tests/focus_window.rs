//! `:window popout` / `Ctrl+F5`: pop one window out centred at about 70%, move it, put it back.
#![cfg(unix)]

use bilterm::action::{Action, WindowModeOp};
use bilterm::colon_command::parse_colon_command;
use bilterm::input::{handle_wm_key_event, handle_wm_mouse_event};
use bilterm::pane::PaneId;
use bilterm::wm::focus_window::focus_rect;
use bilterm::wm::{SplitDirection, WindowManager, WorkspaceLayoutMode};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

const SCREEN: Rect = Rect { x: 0, y: 0, width: 160, height: 50 };

fn sandbox() -> (std::sync::MutexGuard<'static, ()>, tempfile::TempDir) {
    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let d = tempfile::tempdir().unwrap();
    // SAFETY: serialized by ENV_LOCK; every test calls sandbox() first.
    unsafe {
        for (k, v) in [("XDG_STATE_HOME", "state"), ("XDG_DATA_HOME", "data"), ("XDG_CONFIG_HOME", "config"), ("XDG_RUNTIME_DIR", "run"), ("HOME", "")] {
            std::env::set_var(k, d.path().join(v));
        }
    }
    (g, d)
}

fn three_panes() -> (WindowManager, [PaneId; 3]) {
    let mut wm = WindowManager::new_headless(SCREEN.height, SCREEN.width);
    let a = wm.active_pane_id();
    let b = wm.split_focused(SplitDirection::Vertical).unwrap();
    let c = wm.split_focused(SplitDirection::Horizontal).unwrap();
    wm.resize_all(SCREEN).unwrap();
    (wm, [a, b, c])
}

/// The screen without the menu bar and the function key bar.
fn workspace(wm: &WindowManager) -> Rect {
    let (top, bottom) = (u16::from(wm.config().show_top_menubar), u16::from(wm.config().show_dos_fkey_bar));
    wm.effective_workspace_area(Rect::new(0, top, SCREEN.width, SCREEN.height - top - bottom))
}

fn rects(wm: &WindowManager) -> Vec<(PaneId, Rect)> {
    let mut r = wm.compute_workspace_rects(workspace(wm));
    r.sort_by_key(|(id, _)| *id);
    r
}

fn rect_of(wm: &WindowManager, id: PaneId) -> Rect {
    rects(wm).into_iter().find(|(p, _)| *p == id).expect("window is shown").1
}

fn hotkey(wm: &mut WindowManager) {
    handle_wm_key_event(wm, KeyEvent::new(KeyCode::F(5), KeyModifiers::CONTROL)).unwrap();
}

fn colon(wm: &mut WindowManager, c: &str) -> Result<(), String> {
    wm.apply(parse_colon_command(c).unwrap()?).map(|_| ()).map_err(|e| e.to_string())
}

fn mouse(wm: &mut WindowManager, kind: MouseEventKind, column: u16, row: u16) {
    handle_wm_mouse_event(wm, MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE }, SCREEN).unwrap();
}

#[test]
fn starts_centred_at_seventy_percent_of_the_area() {
    for area in [Rect::new(0, 1, 160, 48), Rect::new(3, 2, 91, 31), Rect::new(0, 0, 250, 70)] {
        let r = focus_rect(area);
        let share = f64::from(r.area()) / f64::from(area.area());
        assert!((0.67..=0.73).contains(&share), "{area:?} -> {r:?} = {share}");
        let (l, rt) = (r.x - area.x, area.right() - r.right());
        let (t, b) = (r.y - area.y, area.bottom() - r.bottom());
        assert!(l.abs_diff(rt) <= 1 && t.abs_diff(b) <= 1, "{area:?} -> {r:?} is not centred");
    }
    for (w, h) in [(1, 1), (10, 3), (16, 5)] {
        let area = Rect::new(0, 0, w, h);
        assert_eq!(focus_rect(area).intersection(area), focus_rect(area), "stays inside a tiny screen");
    }
}

#[test]
fn the_same_key_pops_out_and_puts_back_in_every_layout() {
    let (_g, _d) = sandbox();
    for mode in [WorkspaceLayoutMode::Tiled, WorkspaceLayoutMode::Stacked, WorkspaceLayoutMode::Tabbed] {
        for zoomed in [false, true] {
            let (mut wm, [a, b, c]) = three_panes();
            for id in [a, b, c] {
                wm.set_layout_mode(mode);
                wm.focus_and_raise(id);
                if zoomed {
                    wm.apply(Action::ZoomToggle).unwrap();
                }
                let before = (rects(&wm), wm.split_tree().clone(), wm.zoomed_pane(), wm.z_stack().geometries().clone());

                hotkey(&mut wm);
                assert_eq!(wm.focus_window(), Some(id), "{mode:?}");
                assert_eq!(rect_of(&wm, id), focus_rect(workspace(&wm)), "{mode:?} zoomed={zoomed}");
                assert_eq!(wm.active_pane_id(), id);
                assert!(rects(&wm).len() == 3, "the others stay visible behind it");

                hotkey(&mut wm);
                assert_eq!(wm.focus_window(), None);
                assert_eq!(wm.layout_mode(), mode);
                let after = (rects(&wm), wm.split_tree().clone(), wm.zoomed_pane(), wm.z_stack().geometries().clone());
                assert_eq!(after, before, "{mode:?} zoomed={zoomed} window {id}");
                if zoomed {
                    wm.apply(Action::ZoomToggle).unwrap();
                }
            }
        }
    }
}

#[test]
fn drag_and_resize_with_the_mouse_then_back_in_place() {
    let (_g, _d) = sandbox();
    for mode in [WorkspaceLayoutMode::Tiled, WorkspaceLayoutMode::Stacked, WorkspaceLayoutMode::Tabbed] {
        let (mut wm, [_, b, _]) = three_panes();
        wm.set_layout_mode(mode);
        wm.focus_and_raise(b);
        let before = rects(&wm);
        hotkey(&mut wm);
        let r = rect_of(&wm, b);

        mouse(&mut wm, MouseEventKind::Down(MouseButton::Left), r.x + 5, r.y);
        mouse(&mut wm, MouseEventKind::Drag(MouseButton::Left), r.x + 11, r.y + 2);
        mouse(&mut wm, MouseEventKind::Up(MouseButton::Left), r.x + 11, r.y + 2);
        let moved = rect_of(&wm, b);
        assert_eq!(moved, Rect::new(r.x + 6, r.y + 2, r.width, r.height), "{mode:?} dragged");

        let (cx, cy) = (moved.right() - 1, moved.bottom() - 1);
        mouse(&mut wm, MouseEventKind::Down(MouseButton::Left), cx, cy);
        mouse(&mut wm, MouseEventKind::Drag(MouseButton::Left), cx - 20, cy - 6);
        mouse(&mut wm, MouseEventKind::Up(MouseButton::Left), cx - 20, cy - 6);
        let sized = rect_of(&wm, b);
        assert_eq!((sized.x, sized.y), (moved.x, moved.y), "{mode:?} resized in place");
        assert_eq!((sized.width, sized.height), (moved.width - 20, moved.height - 6), "{mode:?}");

        hotkey(&mut wm);
        assert_eq!(rects(&wm), before, "{mode:?} back in place");
    }
}

#[test]
fn key_reaches_bilterm_over_a_raw_program_and_with_another_window_focused() {
    let (_g, _d) = sandbox();
    let (mut wm, [a, b, _]) = three_panes();
    wm.focus_and_raise(b);
    wm.apply(Action::RawToggle).unwrap();
    let before = rects(&wm);
    hotkey(&mut wm);
    assert_eq!(wm.focus_window(), Some(b));
    // Holding the key does not flap the window in and out.
    let mut held = KeyEvent::new(KeyCode::F(5), KeyModifiers::CONTROL);
    held.kind = crossterm::event::KeyEventKind::Repeat;
    handle_wm_key_event(&mut wm, held).unwrap();
    assert_eq!(wm.focus_window(), Some(b));
    wm.focus_and_raise(a);
    hotkey(&mut wm);
    assert_eq!(wm.focus_window(), None);
    assert_eq!(rects(&wm), before);
    assert_eq!(wm.active_pane_id(), b);
}

#[test]
fn window_mode_key_and_commands_do_the_same() {
    let (_g, _d) = sandbox();
    let (mut wm, [a, b, c]) = three_panes();
    let before = rects(&wm);
    wm.apply(Action::WindowMode(WindowModeOp::Enter)).unwrap();
    handle_wm_key_event(&mut wm, KeyEvent::new(KeyCode::Char('F'), KeyModifiers::NONE)).unwrap();
    assert_eq!(wm.focus_window(), Some(c));
    // Naming another window swaps: the first goes back, the named one comes out.
    colon(&mut wm, &format!(":window popout {a}")).unwrap();
    assert_eq!(wm.focus_window(), Some(a));
    assert!(!wm.is_floated(c));
    assert!(wm.toggle_focus_window(Some(b), Some(false)).is_err(), "only the popped-out window can go back");
    assert_eq!(wm.focus_window(), Some(a));
    colon(&mut wm, ":window popout off").unwrap();
    assert_eq!(rects(&wm), before);
    assert!(wm.toggle_focus_window(None, Some(false)).is_err());
    assert!(wm.toggle_focus_window(Some(99), None).is_err());
    assert_eq!(rects(&wm), before, "a refused request changes nothing");
    assert!(colon(&mut wm, ":window popout sideways").unwrap_err().contains("Usage: :window popout"));
}

#[test]
fn closing_minimizing_or_unfloating_it_leaves_no_stale_state() {
    let (_g, _d) = sandbox();
    // Closed: the tabbed layout comes back and the key works on the next window.
    let (mut wm, [a, b, c]) = three_panes();
    wm.set_layout_mode(WorkspaceLayoutMode::Tabbed);
    wm.focus_and_raise(b);
    hotkey(&mut wm);
    assert!(wm.remove_pane(b));
    assert_eq!((wm.focus_window(), wm.layout_mode()), (None, WorkspaceLayoutMode::Tabbed));
    wm.focus_and_raise(c);
    hotkey(&mut wm);
    assert_eq!(wm.focus_window(), Some(c));
    hotkey(&mut wm);
    assert!(wm.split_tree().contains(a) && wm.split_tree().contains(c));

    // Minimized: the key brings it back into its place.
    let (mut wm, [_, b, _]) = three_panes();
    wm.config_mut().tray.enabled = Some(true);
    let before = rects(&wm);
    wm.focus_and_raise(b);
    hotkey(&mut wm);
    colon(&mut wm, ":window minimize").unwrap();
    assert!(wm.is_minimized(b));
    hotkey(&mut wm);
    assert!(!wm.is_minimized(b));
    assert_eq!(rects(&wm), before);

    // Unfloated by hand: done; the next press pops out again.
    hotkey(&mut wm);
    colon(&mut wm, ":window unfloat").unwrap();
    assert_eq!(wm.focus_window(), None);
    assert_eq!(rects(&wm), before);
    hotkey(&mut wm);
    assert_eq!(wm.focus_window(), Some(b));
}

#[test]
fn a_window_that_already_floated_returns_to_its_own_spot() {
    let (_g, _d) = sandbox();
    let (mut wm, [_, b, _]) = three_panes();
    wm.float_window(b).unwrap();
    let ws = workspace(&wm);
    wm.z_stack_mut().set_window_rect(b, Rect::new(7, 6, 50, 12), ws);
    let before = rects(&wm);
    hotkey(&mut wm);
    assert_ne!(rects(&wm), before);
    hotkey(&mut wm);
    assert!(wm.is_floated(b));
    assert_eq!(rects(&wm), before);
}

#[test]
fn it_goes_back_after_a_session_save_and_restore() {
    let (_g, _d) = sandbox();
    for mode in [WorkspaceLayoutMode::Tiled, WorkspaceLayoutMode::Tabbed] {
        let (mut wm, [_, b, _]) = three_panes();
        wm.set_layout_mode(mode);
        wm.focus_and_raise(b);
        let before = rects(&wm);
        hotkey(&mut wm);
        let saved = toml::to_string_pretty(&wm.snapshot_session("pop")).unwrap();

        let mut again = WindowManager::new_headless(SCREEN.height, SCREEN.width);
        again.apply_saved_session_snapshot(&toml::from_str(&saved).unwrap());
        again.resize_all(SCREEN).unwrap();
        assert_eq!(again.focus_window(), Some(b));
        assert_eq!(rect_of(&again, b), focus_rect(workspace(&again)));
        hotkey(&mut again);
        assert_eq!((rects(&again), again.layout_mode()), (before, mode));
    }
}
