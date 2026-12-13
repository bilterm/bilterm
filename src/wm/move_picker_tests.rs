//! Every "move window to session" entry point opens the dialog with a selectable, filterable
//! session list.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use crate::action::Action;
use crate::input::handle_wm_key_event;
use crate::ui::rename_dialog_ui::rename_dialog_rect;
use crate::wm::command_window::CommandWindowOp;
use crate::wm::drawer::{DrawerNavOp, DrawerRowKind, DrawerStyle, NavigatorMenuEntry};
use crate::wm::window_manage::WindowManageOp;
use crate::wm::{RenameDialogKind, WindowManager};

/// Headless manager with background sessions `alpha`, `beta`, `alpha-2`.
fn wm(tag: &str) -> WindowManager {
    let mut wm = WindowManager::new_headless(30, 100);
    let dir = std::env::temp_dir().join(format!("bilterm_pick_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    wm.config_mut().session_dir = Some(dir.to_string_lossy().into_owned());
    let home = wm.config().history_session.clone();
    for n in ["alpha-2", "alpha", "beta"] {
        wm.create_new_session(Some(n), false).unwrap();
    }
    wm.switch_to_session_preserving_panes(&home).unwrap();
    wm
}

fn press(wm: &mut WindowManager, code: KeyCode) {
    handle_wm_key_event(wm, KeyEvent::new(code, KeyModifiers::NONE)).unwrap();
}

fn type_str(wm: &mut WindowManager, s: &str) {
    s.chars().for_each(|c| press(wm, KeyCode::Char(c)));
}

fn assert_move_picker(wm: &WindowManager) {
    let d = wm.rename_dialog().expect("dialog open");
    assert!(matches!(d.kind, RenameDialogKind::MoveWindow { .. }), "{:?}", d.kind);
    assert_eq!(d.matches().len(), 3, "all sessions listed");
    assert!(d.highlighted().is_some(), "a row is highlighted");
    assert_eq!(d.current_input, "", "typing filters from an empty field");
}

fn assert_bulk_picker(wm: &WindowManager) {
    let d = wm.rename_dialog().expect("dialog open");
    assert!(matches!(d.kind, RenameDialogKind::BulkMove { .. }), "{:?}", d.kind);
    assert_eq!(d.matches().len(), 3);
}

fn select_row(wm: &mut WindowManager, want: impl Fn(&DrawerRowKind) -> bool) {
    let i = wm.drawer_rows().iter().position(|r| want(&r.kind)).expect("row");
    wm.set_drawer_style(Some(DrawerStyle::Navigator));
    wm.focus_drawer();
    wm.drawer_mut().selected_index = i;
}

#[test]
fn drawer_m_key_opens_picker_for_the_selected_window() {
    let mut wm = wm("mkey");
    let id = wm.active_pane_id();
    select_row(&mut wm, |k| *k == DrawerRowKind::Pane(id));
    press(&mut wm, KeyCode::Char('m'));
    assert_move_picker(&wm);
}

#[test]
fn drawer_menu_entries_open_picker() {
    let mut wm = wm("menu");
    let id = wm.active_pane_id();
    select_row(&mut wm, |k| *k == DrawerRowKind::Pane(id));
    NavigatorMenuEntry::MoveWindow.apply(&mut wm);
    assert_move_picker(&wm);
    wm.cancel_rename_dialog();
    NavigatorMenuEntry::BulkMove.apply(&mut wm);
    assert_bulk_picker(&wm);
}

#[test]
fn drawer_window_of_another_session_is_refused_not_confused_with_the_active_one() {
    let mut wm = wm("foreign");
    wm.set_drawer_style(Some(DrawerStyle::Navigator));
    wm.focus_drawer();
    wm.apply(Action::DrawerNav(DrawerNavOp::ExpandAll)).unwrap();
    let rows = wm.drawer_rows();
    let header = rows.iter().position(|r| r.kind == DrawerRowKind::SessionHeader("beta".into())).unwrap();
    let row = header + rows[header..].iter().position(|r| matches!(r.kind, DrawerRowKind::Pane(_))).expect("beta window row");
    wm.drawer_mut().selected_index = row;
    press(&mut wm, KeyCode::Char('m'));
    assert!(wm.rename_dialog().is_none());
    assert!(wm.active_pane().status_message().unwrap_or("").contains("beta"));
}

#[test]
fn bare_colon_commands_open_picker() {
    for (cmd, bulk) in [(":window move", false), (":window bulk move", true)] {
        let mut wm = wm(if bulk { "colonb" } else { "colon" });
        wm.command_window_apply(&CommandWindowOp::ExecuteCommand(cmd.to_string()));
        if bulk { assert_bulk_picker(&wm) } else { assert_move_picker(&wm) }
    }
}

#[test]
fn command_window_prefill_with_trailing_space_opens_picker() {
    for (cmd, bulk) in [(":window move ", false), (":window bulk move ", true)] {
        let mut wm = wm(if bulk { "trailb" } else { "trail" });
        wm.command_window_apply(&CommandWindowOp::ExecuteCommand(cmd.to_string()));
        if bulk { assert_bulk_picker(&wm) } else { assert_move_picker(&wm) }
    }
}

#[test]
fn palette_entries_open_picker() {
    for (query, bulk) in [("window move", false), ("window bulk move", true)] {
        let mut wm = wm(if bulk { "palb" } else { "pal" });
        wm.toggle_palette();
        type_str(&mut wm, &format!(":{query}"));
        press(&mut wm, KeyCode::Enter);
        if bulk { assert_bulk_picker(&wm) } else { assert_move_picker(&wm) }
    }
}

fn open(tag: &str) -> WindowManager {
    let mut wm = wm(tag);
    wm.open_window_move_dialog(None, false);
    wm
}

fn highlighted_name(wm: &WindowManager) -> Option<String> {
    wm.rename_dialog().unwrap().highlighted_name().map(str::to_string)
}

#[test]
fn typing_filters_case_insensitive_and_arrows_stay_inside_the_matches() {
    let mut wm = open("filter");
    type_str(&mut wm, "PHA");
    let d = wm.rename_dialog().unwrap();
    assert_eq!(d.matches().len(), 2);
    assert!(d.matches().iter().all(|s| s.starts_with("alpha")));
    let first = highlighted_name(&wm).unwrap();
    press(&mut wm, KeyCode::Down);
    let second = highlighted_name(&wm).unwrap();
    assert_ne!(first, second);
    press(&mut wm, KeyCode::Down);
    assert_eq!(highlighted_name(&wm).unwrap(), first, "wraps within matches");
    press(&mut wm, KeyCode::Up);
    assert_eq!(highlighted_name(&wm).unwrap(), second);
    assert_eq!(wm.rename_dialog().unwrap().current_input, "PHA", "arrows keep the filter");
}

#[test]
fn exact_name_wins_over_an_earlier_substring_match() {
    let mut wm = open("exact");
    type_str(&mut wm, "alpha");
    assert_eq!(highlighted_name(&wm).as_deref(), Some("alpha"));
}

#[test]
fn enter_moves_to_the_highlighted_match() {
    let mut wm = open("enter");
    type_str(&mut wm, "bet");
    press(&mut wm, KeyCode::Enter);
    assert!(wm.rename_dialog().is_none());
    let msg = wm.active_pane().status_message().unwrap_or("").to_string();
    assert!(msg.contains("to session 'beta'"), "{msg}");
}

#[test]
fn unmatched_name_is_submitted_as_typed() {
    let mut wm = open("nomatch");
    type_str(&mut wm, "zzz");
    assert!(highlighted_name(&wm).is_none());
    press(&mut wm, KeyCode::Enter);
    let msg = wm.active_pane().status_message().unwrap_or("").to_string();
    assert!(msg.contains("'zzz' not found"), "{msg}");
}

#[test]
fn click_highlights_the_row_of_the_filtered_list() {
    let mut wm = open("click");
    type_str(&mut wm, "alpha");
    press(&mut wm, KeyCode::Home);
    let area = Rect::new(0, 0, 100, 30);
    let rect = rename_dialog_rect(area, wm.rename_dialog().unwrap());
    let want = wm.rename_dialog().unwrap().matches()[1].to_string();
    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: rect.x + 5,
        row: rect.y + 6 + 1,
        modifiers: KeyModifiers::NONE,
    };
    assert!(wm.handle_rename_dialog_mouse(click, area));
    assert_eq!(highlighted_name(&wm), Some(want));
}

#[test]
fn render_shows_only_matches_and_says_so_when_there_are_none() {
    let mut wm = open("render");
    let text = |wm: &WindowManager| {
        let area = Rect::new(0, 0, 100, 30);
        let mut buf = ratatui::buffer::Buffer::empty(area);
        crate::ui::rename_dialog_ui::render_rename_dialog(wm, area, &mut buf);
        buf.content.iter().map(|c| c.symbol()).collect::<String>()
    };
    type_str(&mut wm, "bet");
    let t = text(&wm);
    assert!(t.contains("Sessions (1/3):") && t.contains("> beta") && !t.contains("  alpha"), "{t}");
    type_str(&mut wm, "zz");
    assert!(text(&wm).contains("No match"));
}

#[test]
fn every_unaddressed_move_refuses_a_foreign_drawer_row() {
    // The palette calls `open_window_move_dialog(None, ..)` directly; the focused drawer owns the
    // keyboard, so it cannot be typed into from a test here.
    for path in ["palette", "colon", "rpc"] {
        let mut wm = wm(&format!("foreign_{path}"));
        wm.set_drawer_style(Some(DrawerStyle::Navigator));
        wm.focus_drawer();
        wm.apply(Action::DrawerNav(DrawerNavOp::ExpandAll)).unwrap();
        let rows = wm.drawer_rows();
        let header = rows.iter().position(|r| r.kind == DrawerRowKind::SessionHeader("beta".into())).unwrap();
        let row = header + rows[header..].iter().position(|r| matches!(r.kind, DrawerRowKind::Pane(_))).unwrap();
        wm.drawer_mut().selected_index = row;
        match path {
            "palette" => wm.open_window_move_dialog(None, false),
            "colon" => {
                wm.command_window_apply(&CommandWindowOp::ExecuteCommand(":window move".into()));
            }
            _ => {
                let op = WindowManageOp::Move { window_id: None, target_session: String::new(), switch: false };
                let err = wm.window_manage_apply(&op).expect_err("refused");
                assert!(err.contains("beta"), "{err}");
            }
        }
        assert!(wm.rename_dialog().is_none(), "{path}");
        let status = wm.active_pane().status_message().unwrap_or("").to_string();
        assert!(status.contains("beta"), "{path}: {status:?}");
    }
}

#[test]
fn typing_the_current_session_name_is_not_a_substring_match() {
    let mut wm = wm("self");
    let home = wm.config().history_session.clone();
    let longer = format!("{home}-2");
    wm.create_new_session(Some(&longer), false).unwrap();
    wm.switch_to_session_preserving_panes(&home).unwrap();
    wm.open_window_move_dialog(None, false);
    type_str(&mut wm, &home);
    assert_eq!(highlighted_name(&wm), None);
    let err = wm.commit_rename_dialog().unwrap_err();
    assert!(err.contains("already in session"), "{err}");

    // Arrows still pick a listed row.
    wm.open_window_move_dialog(None, false);
    type_str(&mut wm, &home);
    press(&mut wm, KeyCode::Down);
    assert_eq!(highlighted_name(&wm), Some(longer));
}

#[test]
fn commit_is_refused_when_the_active_session_changed() {
    for bulk in [false, true] {
        let mut wm = wm(if bulk { "swapb" } else { "swap" });
        if bulk { wm.open_bulk_move_dialog() } else { wm.open_window_move_dialog(None, false) }
        wm.switch_to_session_preserving_panes("beta").unwrap();
        let before = wm.ordered_pane_ids();
        let err = wm.commit_rename_dialog().unwrap_err();
        assert!(err.contains("Active session changed"), "{err}");
        assert_eq!(wm.ordered_pane_ids(), before);
    }
}
