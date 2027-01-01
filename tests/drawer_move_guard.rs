//! A drag that moves a window to another session asks first (STAB-03), and undoing that move brings
//! the same programs back (STAB-05). Real PTY shells.
#![cfg(unix)]

use bilterm::colon_command::parse_colon_command;
use bilterm::input::{handle_wm_key_event, handle_wm_mouse_event};
use bilterm::ui::WorkspaceWidget;
use bilterm::ui::drawer::navigator::navigator_row_at;
use bilterm::ui::rename_dialog_ui::{rename_dialog_button_rects, rename_dialog_rect};
use bilterm::wm::drawer::nav::DrawerNavOp;
use bilterm::wm::window_drag::grip_glyph_x;
use bilterm::wm::{DrawerEdge, DrawerRowKind, RenameDialogKind, SplitDirection, WindowManager};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::widgets::Widget;

const AREA: Rect = Rect::new(0, 0, 120, 40);
const DOWN: MouseEventKind = MouseEventKind::Down(MouseButton::Left);
const DRAG: MouseEventKind = MouseEventKind::Drag(MouseButton::Left);
const UP: MouseEventKind = MouseEventKind::Up(MouseButton::Left);

/// Kills the shells a test started, however it ends.
struct Reap(Vec<u32>);

impl Drop for Reap {
    fn drop(&mut self) {
        for &pid in &self.0 {
            unsafe { libc::kill(pid as i32, libc::SIGKILL) };
        }
    }
}

fn isolate_xdg() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let dir = std::env::temp_dir().join(format!("bilterm-move-guard-{}", std::process::id()));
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
    wm.apply(parse_colon_command(cmd).unwrap().unwrap()).unwrap();
}

fn pid(wm: &WindowManager, session: &str, id: usize) -> Option<u32> {
    if session == wm.config().history_session {
        wm.pane(id)?.child_pid()
    } else {
        wm.window_manage().background_sessions.get(session)?.panes.get(&id)?.child_pid()
    }
}

/// Every running program in any session.
fn programs(wm: &WindowManager) -> Vec<u32> {
    let parked = wm.window_manage().background_sessions.values().flat_map(|s| s.panes.values());
    let mut out: Vec<u32> = parked.chain(wm.panes().values()).filter_map(|p| p.child_pid()).collect();
    out.sort_unstable();
    out
}

/// Active "default" (windows 1, 2) and parked "b" (window 1), navigator docked left.
fn fixture() -> (WindowManager, tempfile::TempDir, Reap) {
    isolate_xdg();
    let dir = tempfile::tempdir().unwrap();
    let mut wm = WindowManager::spawn_default(40, 120).expect("workspace");
    wm.config_mut().session_dir = Some(dir.path().to_string_lossy().into_owned());
    wm.split_focused(SplitDirection::Vertical).unwrap();
    wm.create_new_session(Some("b"), false).unwrap();
    wm.switch_to_session_preserving_panes("default").unwrap();
    colon(&mut wm, ":set drawer.style navigator");
    colon(&mut wm, ":drawer rows 1");
    wm.set_drawer_edge(Some(DrawerEdge::Left));
    wm.resize_all(AREA).unwrap();
    wm.toggle_drawer();
    wm.focus_drawer();
    wm.apply(bilterm::action::Action::DrawerNav(DrawerNavOp::ExpandAll)).unwrap();
    let reap = Reap(programs(&wm));
    assert_eq!(reap.0.len(), 3);
    (wm, dir, reap)
}

fn mouse(wm: &mut WindowManager, kind: MouseEventKind, column: u16, row: u16) {
    let ev = MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE };
    handle_wm_mouse_event(wm, ev, AREA).unwrap();
}

fn key(wm: &mut WindowManager, code: KeyCode) {
    handle_wm_key_event(wm, KeyEvent::new(code, KeyModifiers::NONE)).unwrap();
}

/// Screen cell of the first drawer row matching `kind`.
fn cell(wm: &WindowManager, kind: &DrawerRowKind) -> (u16, u16) {
    let x = wm.drawer_rect(AREA).unwrap().x + 8;
    let rows = wm.drawer_rows();
    let y = (0..AREA.height)
        .find(|&y| navigator_row_at(wm, AREA, x, y).is_some_and(|i| rows[i].kind == *kind))
        .unwrap_or_else(|| panic!("{kind:?} not on screen"));
    (x, y)
}

fn drag_row_to_session(wm: &mut WindowManager, id: usize, session: &str) {
    let (x, from) = cell(wm, &DrawerRowKind::Pane(id));
    mouse(wm, DOWN, x, from);
    let (x, to) = cell(wm, &DrawerRowKind::SessionHeader(session.into()));
    mouse(wm, DRAG, x, to);
    mouse(wm, UP, x, to);
}

fn drag_grip_to_session(wm: &mut WindowManager, id: usize, session: &str) {
    let outer = wm.compute_workspace_rects(AREA).into_iter().find(|(p, _)| *p == id).unwrap().1;
    mouse(wm, DOWN, grip_glyph_x(outer).unwrap(), outer.y);
    let (x, to) = cell(wm, &DrawerRowKind::SessionHeader(session.into()));
    mouse(wm, DRAG, x, to);
    mouse(wm, UP, x, to);
}

fn screen(wm: &WindowManager) -> String {
    let mut buf = Buffer::empty(AREA);
    WorkspaceWidget::new(wm).render(AREA, &mut buf);
    buf.content.iter().map(|c| c.symbol()).collect()
}

fn assert_asking(wm: &WindowManager, id: usize) {
    let d = wm.rename_dialog().expect("confirmation open");
    assert!(matches!(&d.kind, RenameDialogKind::ConfirmMove { pane_id, target, .. } if *pane_id == id && target == "b"));
    let text = screen(wm);
    for want in [format!("Move window #{id} '"), "to session 'b'?".to_string(), "[ Enter: Move ]".to_string()] {
        assert!(text.contains(&want), "missing {want:?}");
    }
    assert!(!text.contains("Ctrl+U: Clear"));
    assert_eq!(wm.pane_count(), 2, "nothing moves before the answer");
}

#[test]
fn both_drags_ask_and_escape_or_cancel_keeps_the_window() {
    let (mut wm, _d, _r) = fixture();
    let before = programs(&wm);
    for grip in [false, true] {
        for by_click in [false, true] {
            if grip {
                drag_grip_to_session(&mut wm, 2, "b");
            } else {
                drag_row_to_session(&mut wm, 2, "b");
            }
            assert_asking(&wm, 2);
            key(&mut wm, KeyCode::Char('y'));
            assert_asking(&wm, 2);
            if by_click {
                let rect = rename_dialog_rect(AREA, wm.rename_dialog().unwrap());
                let cancel = rename_dialog_button_rects(rect).1;
                mouse(&mut wm, DOWN, cancel.x + 1, cancel.y);
                mouse(&mut wm, UP, cancel.x + 1, cancel.y);
            } else {
                key(&mut wm, KeyCode::Esc);
            }
            assert!(wm.rename_dialog().is_none());
            assert_eq!(wm.pane_count(), 2);
            assert_eq!(programs(&wm), before);
        }
    }
}

#[test]
fn enter_or_click_moves_and_undo_returns_the_same_programs() {
    for (grip, by_click) in [(false, false), (true, true)] {
        let (mut wm, _d, _r) = fixture();
        let before = programs(&wm);
        let moved = pid(&wm, "default", 2).unwrap();
        if grip {
            drag_grip_to_session(&mut wm, 2, "b");
        } else {
            drag_row_to_session(&mut wm, 2, "b");
        }
        if by_click {
            let rect = rename_dialog_rect(AREA, wm.rename_dialog().unwrap());
            let ok = rename_dialog_button_rects(rect).0;
            mouse(&mut wm, DOWN, ok.x + 1, ok.y);
            mouse(&mut wm, UP, ok.x + 1, ok.y);
        } else {
            key(&mut wm, KeyCode::Enter);
        }
        assert_eq!(wm.pane_count(), 1);
        assert_eq!(pid(&wm, "b", 2), Some(moved));
        colon(&mut wm, ":window undo");
        assert_eq!(pid(&wm, "default", 2), Some(moved));
        assert_eq!(programs(&wm), before, "a program was respawned or ended");
    }
}

#[test]
fn a_window_closed_while_asking_is_not_replaced() {
    let (mut wm, _d, _r) = fixture();
    drag_row_to_session(&mut wm, 2, "b");
    assert!(wm.remove_pane(2));
    key(&mut wm, KeyCode::Enter);
    assert!(wm.window_manage().background_sessions["b"].panes.len() == 1);
    assert!(wm.active_pane().status_message().unwrap_or("").contains("nothing was moved"));
}

/// The move leaves a session with a fresh shell; undo must end neither it nor the returned program.
#[test]
fn undo_after_moving_a_sessions_only_window_ends_nothing() {
    let (mut wm, _d, mut r) = fixture();
    let only = pid(&wm, "b", 1).unwrap();
    colon(&mut wm, ":window move 1 default --from b");
    let after_move = programs(&wm);
    r.0.extend(&after_move);
    colon(&mut wm, ":window undo");
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert_eq!(pid(&wm, "b", 1), Some(only));
    assert_eq!(programs(&wm), after_move, "undo respawned or ended a program");
    assert!(after_move.iter().all(|&p| unsafe { libc::kill(p as i32, 0) } == 0));
}

#[test]
fn undo_between_two_parked_sessions_returns_the_same_program() {
    let (mut wm, _d, mut r) = fixture();
    wm.create_new_session(Some("c"), false).unwrap();
    wm.switch_to_session_preserving_panes("default").unwrap();
    r.0.extend(programs(&wm));
    let moved = pid(&wm, "b", 1).unwrap();
    colon(&mut wm, ":window move 1 c --from b");
    r.0.extend(programs(&wm));
    let after_move = programs(&wm);
    colon(&mut wm, ":window undo");
    assert_eq!(wm.config().history_session, "default");
    assert_eq!(pid(&wm, "b", 1), Some(moved));
    assert_eq!(programs(&wm), after_move);
}
