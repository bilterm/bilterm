use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::widgets::Widget;

use super::*;
use crate::wm::wall::{MAX_TEXT_BYTES, WallOp, WallSend};
use crate::wm::wall::layout::WallChip;
use crate::action::Action;
use crate::input::{handle_wm_key_event, handle_wm_mouse_event};
use crate::wm::keyboard_focus::KeyboardOwner;

const SCREEN: Rect = Rect::new(0, 0, 120, 40);

fn workspace() -> WindowManager {
    let mut wm = WindowManager::new_headless(40, 120);
    wm.resize_all(SCREEN).unwrap();
    wm
}

fn ws(wm: &WindowManager) -> Rect {
    wm.shell_layout(SCREEN).workspace
}

fn win(wm: &mut WindowManager, op: WindowOp) {
    wm.apply(Action::Wall(WallOp::Window(op))).unwrap();
}

fn key(wm: &mut WindowManager, code: KeyCode, mods: KeyModifiers) {
    handle_wm_key_event(wm, KeyEvent::new(code, mods)).unwrap();
}

fn plain(wm: &mut WindowManager, code: KeyCode) {
    key(wm, code, KeyModifiers::NONE);
}

fn typed(wm: &mut WindowManager, text: &str) {
    for c in text.chars() {
        plain(wm, KeyCode::Char(c));
    }
}

fn mouse(wm: &mut WindowManager, kind: MouseEventKind, col: u16, row: u16) {
    handle_wm_mouse_event(wm, MouseEvent { kind, column: col, row, modifiers: KeyModifiers::NONE }, SCREEN).unwrap();
}

fn click(wm: &mut WindowManager, col: u16, row: u16) {
    mouse(wm, MouseEventKind::Down(MouseButton::Left), col, row);
    mouse(wm, MouseEventKind::Up(MouseButton::Left), col, row);
}

fn drawn(wm: &WindowManager) -> String {
    let mut buf = Buffer::empty(SCREEN);
    crate::ui::WorkspaceWidget::new(wm).render(SCREEN, &mut buf);
    (0..SCREEN.height)
        .map(|y| (0..SCREEN.width).map(|x| buf[(x, y)].symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

fn send(wm: &mut WindowManager, text: &str) {
    wm.apply(Action::Wall(WallOp::Send(WallSend::new(WallScope::Everyone, text)))).unwrap();
}

#[test]
fn ctrl_f11_opens_and_typing_sends_without_reaching_the_pane() {
    let mut wm = workspace();
    key(&mut wm, KeyCode::F(11), KeyModifiers::CONTROL);
    assert_eq!(wm.keyboard_owner(), KeyboardOwner::Wall);
    typed(&mut wm, "reboot in 5");
    key(&mut wm, KeyCode::Enter, KeyModifiers::ALT);
    typed(&mut wm, "save now");
    assert_eq!(wm.wall_window().input, "reboot in 5\nsave now");
    assert!(drawn(&wm).contains("save now"));
    plain(&mut wm, KeyCode::Enter);
    assert_eq!(wm.wall_history()[0].text, "reboot in 5\nsave now");
    assert!(wm.wall_window().input.is_empty());
    assert!(wm.pane(1).unwrap().last_pty_write().is_empty());
    let screen = drawn(&wm);
    assert!(screen.contains("History (1)") && screen.contains("1 noticed"), "{screen}");
    plain(&mut wm, KeyCode::Esc);
    assert!(!wm.wall_window().active);
}

#[test]
fn editing_moves_and_paste_stays_in_the_box() {
    let mut wm = workspace();
    win(&mut wm, WindowOp::Open);
    typed(&mut wm, "ab");
    plain(&mut wm, KeyCode::Left);
    typed(&mut wm, "é");
    plain(&mut wm, KeyCode::Delete);
    assert_eq!(wm.wall_window().input, "aé");
    plain(&mut wm, KeyCode::Backspace);
    assert_eq!(wm.wall_window().input, "a");
    crate::input::handle_wm_paste_event(&mut wm, " one\x1b[31m\ntwo").unwrap();
    assert_eq!(wm.wall_window().input, "a one\ntwo");
    assert!(wm.pane(1).unwrap().last_pty_write().is_empty());
    win(&mut wm, WindowOp::Insert("x".repeat(MAX_TEXT_BYTES)));
    assert!(wm.wall_window().input.len() < MAX_TEXT_BYTES && wm.wall_window().error.is_some());
}

#[test]
fn search_selection_scrolling_and_the_list_keys() {
    let mut wm = workspace();
    for i in 0..30 {
        send(&mut wm, &format!("message number {i}"));
    }
    send(&mut wm, "the deploy\nis frozen");
    win(&mut wm, WindowOp::Open);
    plain(&mut wm, KeyCode::Tab);
    plain(&mut wm, KeyCode::End);
    let rows = usize::from(wm.wall_layout(wm.dock_base_area()).unwrap().list.height);
    assert_eq!(wm.wall_window().selected, 30);
    assert_eq!(wm.wall_window().scroll, 31 - rows);
    assert!(drawn(&wm).contains("message number 0"));
    plain(&mut wm, KeyCode::Char('g'));
    assert_eq!((wm.wall_window().selected, wm.wall_window().scroll), (0, 0));
    plain(&mut wm, KeyCode::Char('/'));
    typed(&mut wm, "DEPLOY");
    assert_eq!(wm.wall_shown().len(), 1);
    plain(&mut wm, KeyCode::Enter);
    plain(&mut wm, KeyCode::Enter);
    let screen = drawn(&wm);
    assert!(screen.contains("is frozen") && screen.contains("noticed"), "{screen}");
    plain(&mut wm, KeyCode::Char('e'));
    assert_eq!(wm.wall_window().input, "the deploy\nis frozen");
    plain(&mut wm, KeyCode::Tab);
    plain(&mut wm, KeyCode::Char('r'));
    assert!(drawn(&wm).contains("again to everyone?"));
    plain(&mut wm, KeyCode::Char('n'));
    assert_eq!(wm.wall_history().len(), 31, "resend asks first");
    plain(&mut wm, KeyCode::Char('r'));
    plain(&mut wm, KeyCode::Char('y'));
    assert_eq!(wm.wall_history().len(), 32);
    plain(&mut wm, KeyCode::Char('x'));
    assert_eq!(wm.wall_history().len(), 31);
}

#[test]
fn mouse_hits_chips_rows_badges_and_drags() {
    let mut wm = workspace();
    send(&mut wm, "first");
    send(&mut wm, "second");
    win(&mut wm, WindowOp::Open);
    let area = ws(&wm);
    let l = wm.wall_layout(area).unwrap();
    let (_, agents) = l.scopes[1];
    click(&mut wm, agents.x + 1, agents.y);
    assert_eq!(wm.wall_window().scope, WallScope::Agents);
    click(&mut wm, l.list.x + 3, l.list.y + 1);
    assert_eq!((wm.wall_window().selected, wm.wall_window().focus), (1, WallFocus::List));
    click(&mut wm, l.list.x + 3, l.list.y + 1);
    assert!(wm.wall_window().details);
    mouse(&mut wm, MouseEventKind::ScrollUp, l.list.x + 3, l.list.y);
    assert_eq!(wm.wall_window().selected, 0);
    let l = wm.wall_layout(area).unwrap();
    let (_, reuse) = *l.chips.iter().find(|(c, _)| *c == WallChip::Reuse).unwrap();
    click(&mut wm, reuse.x + 1, reuse.y);
    assert_eq!(wm.wall_window().input, "second");

    let before = wm.wall_window_rect(area).unwrap();
    mouse(&mut wm, MouseEventKind::Down(MouseButton::Left), before.x + 3, before.y);
    mouse(&mut wm, MouseEventKind::Drag(MouseButton::Left), before.x + 8, before.y + 2);
    mouse(&mut wm, MouseEventKind::Up(MouseButton::Left), before.x + 8, before.y + 2);
    let moved = wm.wall_window_rect(area).unwrap();
    assert_eq!((moved.x, moved.y), (before.x + 5, before.y + 2));
    click(&mut wm, moved.right() - 11, moved.y);
    assert!(wm.wall_window().pinned);
    let bottom = ws(&wm).bottom();
    click(&mut wm, 0, bottom - 1);
    assert_eq!(wm.keyboard_owner(), KeyboardOwner::Pane, "not modal");
    click(&mut wm, moved.right() - 3, moved.y);
    assert!(!wm.wall_window().active);
}

#[test]
fn a_message_that_arrives_is_announced_without_taking_the_keyboard() {
    let mut wm = workspace();
    wm.config_mut().api.allow_config_write = true;
    wm.apply_automation(
        Action::Wall(WallOp::Send(WallSend::new(WallScope::Everyone, "build is red"))),
        Some(std::path::Path::new("/nonexistent")),
    )
    .unwrap();
    assert!(drawn(&wm).contains("[Dismiss]") && drawn(&wm).contains("build is red"));
    assert_eq!(wm.keyboard_owner(), KeyboardOwner::Pane);
    plain(&mut wm, KeyCode::Char('z'));
    assert_eq!(wm.pane(1).unwrap().prompt().text(), "z", "typing still reaches the pane");
    assert!(wm.wall_notice().is_some(), "it stays until dismissed");
    let r = wm.wall_notice_rect(ws(&wm)).unwrap();
    let (dismiss, _) = crate::wm::wall::layout::notice_buttons(r);
    click(&mut wm, dismiss.x + 1, dismiss.y);
    assert!(wm.wall_notice().is_none());
    // The operator's own message raises none.
    send(&mut wm, "mine");
    assert!(wm.wall_notice().is_none());
}

#[test]
fn keys_injected_without_the_gate_cannot_type_into_the_window() {
    let mut wm = workspace();
    wm.set_api_origin(true);
    win(&mut wm, WindowOp::Open);
    assert_eq!(wm.keyboard_owner(), KeyboardOwner::Pane, "does not take the keyboard");
    win(&mut wm, WindowOp::Insert("rm -rf".into()));
    win(&mut wm, WindowOp::Scope(WallScope::Terminals));
    assert!(wm.wall_window().input.is_empty());
    assert_eq!(wm.wall_window().scope, WallScope::Everyone);
    wm.set_api_origin(false);
    typed_into(&mut wm);
}

fn typed_into(wm: &mut WindowManager) {
    win(wm, WindowOp::Open);
    win(wm, WindowOp::Insert("ok".into()));
    wm.set_api_origin(true);
    win(wm, WindowOp::Submit);
    wm.set_api_origin(false);
    assert!(wm.wall_history().is_empty(), "nor submit what a person typed");
}

#[test]
fn docking_carves_a_strip_and_float_restores() {
    let mut wm = workspace();
    win(&mut wm, WindowOp::Dock(Some(true)));
    let area = ws(&wm);
    let slot = wm.wall_window_rect(area).unwrap();
    assert_eq!(slot.right(), area.right());
    win(&mut wm, WindowOp::Dock(Some(false)));
    assert_ne!(wm.wall_window_rect(area).unwrap(), slot);
}
