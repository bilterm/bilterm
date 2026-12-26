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
    assert_eq!(d.highlighted(), None, "no session is preselected");
    assert_eq!(d.current_input, "", "typing filters from an empty field");
}

fn assert_bulk_picker(wm: &WindowManager) {
    let d = wm.rename_dialog().expect("dialog open");
    assert!(matches!(d.kind, RenameDialogKind::BulkMove { .. }), "{:?}", d.kind);
    assert_eq!(d.matches().len(), 3);
}

fn select_row(wm: &mut WindowManager, want: impl Fn(&DrawerRowKind) -> bool) {
    wm.set_drawer_style(Some(DrawerStyle::Navigator));
    wm.focus_drawer();
    // Pane ids repeat across sessions: take the row of the active one.
    let active = wm.config().history_session.clone();
    let i = wm
        .drawer_rows()
        .iter()
        .position(|r| want(&r.kind) && r.navigator.as_ref().and_then(|m| m.session_name.as_ref()).is_none_or(|s| *s == active))
        .expect("row");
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
fn drawer_window_of_another_session_opens_picker_for_that_session() {
    let mut wm = wm("foreign");
    let home_before = wm.ordered_pane_ids();
    wm.set_drawer_style(Some(DrawerStyle::Navigator));
    wm.focus_drawer();
    wm.apply(Action::DrawerNav(DrawerNavOp::ExpandAll)).unwrap();
    let rows = wm.drawer_rows();
    let header = rows.iter().position(|r| r.kind == DrawerRowKind::SessionHeader("beta".into())).unwrap();
    let row = header + rows[header..].iter().position(|r| matches!(r.kind, DrawerRowKind::Pane(_))).expect("beta window row");
    wm.drawer_mut().selected_index = row;
    press(&mut wm, KeyCode::Char('m'));
    let dlg = wm.rename_dialog().expect("move picker opens for parked window");
    assert!(dlg.subtitle.contains("beta"), "{}", dlg.subtitle);
    assert_eq!(wm.ordered_pane_ids(), home_before);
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
    assert!(wm.rename_dialog().unwrap().on_new_session_row(), "the new-session row follows the matches");
    press(&mut wm, KeyCode::Down);
    assert_eq!(highlighted_name(&wm).unwrap(), first, "wraps");
    press(&mut wm, KeyCode::Up);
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

fn window_count(wm: &mut WindowManager, session: &str) -> usize {
    wm.switch_to_session_preserving_panes(session).unwrap()
}

#[test]
fn unmatched_name_offers_to_create_it_and_moves_the_window() {
    let mut wm = open("create");
    let home = wm.config().history_session.clone();
    wm.cancel_rename_dialog();
    let id = wm.split_focused(crate::wm::SplitDirection::Horizontal).unwrap();
    wm.open_window_move_dialog(Some(id), false);
    type_str(&mut wm, "zzz");
    press(&mut wm, KeyCode::Enter);
    let prompt = wm.rename_dialog().expect("name prompt");
    assert!(matches!(prompt.kind, RenameDialogKind::NewSession { .. }));
    assert_eq!(prompt.current_input, "zzz");
    assert!(!wm.session_exists("zzz"), "nothing created before the name is confirmed");
    press(&mut wm, KeyCode::Enter);
    assert!(wm.rename_dialog().is_none());
    assert_eq!(wm.config().history_session, home);
    assert!(!wm.ordered_pane_ids().contains(&id));
    assert!(wm.ordered_sessions_with_active().iter().any(|s| s == "zzz"));
    assert_eq!(window_count(&mut wm, "zzz"), 1, "only the moved window");
}

#[test]
fn cancelling_either_step_creates_nothing() {
    for at_prompt in [false, true] {
        let mut wm = open(if at_prompt { "cancel2" } else { "cancel1" });
        let sessions = wm.ordered_sessions_with_active();
        let panes = wm.ordered_pane_ids();
        type_str(&mut wm, "zzz");
        if at_prompt {
            press(&mut wm, KeyCode::Enter);
        }
        press(&mut wm, KeyCode::Esc);
        assert!(wm.rename_dialog().is_none());
        assert!(!wm.session_exists("zzz"));
        assert_eq!(wm.ordered_sessions_with_active(), sessions);
        assert_eq!(wm.ordered_pane_ids(), panes);
    }
}

#[test]
fn invalid_and_duplicate_names_keep_the_prompt_open() {
    let home = WindowManager::new_headless(30, 100).config().history_session.clone();
    for (name, want) in [
        ("", "Invalid session name"),
        ("a b", "Invalid session name"),
        ("../x", "Invalid session name"),
        ("CON", "Invalid session name"),
        ("beta", "already exists"),
        (home.as_str(), "already exists"),
    ] {
        let mut wm = open("badname");
        let sessions = wm.ordered_sessions_with_active();
        let panes = wm.ordered_pane_ids();
        press(&mut wm, KeyCode::Up); // wraps to the new-session row
        press(&mut wm, KeyCode::Enter);
        type_str(&mut wm, name);
        let err = wm.commit_rename_dialog().unwrap_err();
        assert!(err.contains(want), "{name:?}: {err}");
        assert!(wm.rename_dialog().is_some(), "{name:?}: prompt stays open");
        assert_eq!(wm.ordered_sessions_with_active(), sessions, "{name:?}");
        assert_eq!(wm.ordered_pane_ids(), panes, "{name:?}");
    }
}

#[test]
fn bulk_move_into_a_new_session() {
    let mut wm = wm("bulknew");
    let a = wm.split_focused(crate::wm::SplitDirection::Horizontal).unwrap();
    let b = wm.split_focused(crate::wm::SplitDirection::Horizontal).unwrap();
    for id in [a, b] {
        wm.select_window(&crate::wm::window_manage::WindowSelectTarget::Toggle(id)).unwrap();
    }
    wm.open_bulk_move_dialog();
    press(&mut wm, KeyCode::Up);
    press(&mut wm, KeyCode::Enter);
    type_str(&mut wm, "fresh");
    press(&mut wm, KeyCode::Enter);
    assert_eq!(wm.ordered_pane_ids().len(), 1);
    assert_eq!(window_count(&mut wm, "fresh"), 2);
}

#[test]
fn picker_without_other_sessions_still_offers_a_new_one() {
    let mut wm = WindowManager::new_headless(30, 100);
    let dir = std::env::temp_dir().join(format!("bilterm_pick_lonely_{}", std::process::id()));
    wm.config_mut().session_dir = Some(dir.to_string_lossy().into_owned());
    wm.open_window_move_dialog(None, false);
    assert_eq!(wm.rename_dialog().unwrap().highlighted(), None);
    let area = Rect::new(0, 0, 100, 30);
    let mut buf = ratatui::buffer::Buffer::empty(area);
    crate::ui::rename_dialog_ui::render_rename_dialog(&wm, area, &mut buf);
    let text: String = buf.content.iter().map(|c| c.symbol()).collect();
    assert!(text.contains("+ New session..."), "{text}");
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
fn unaddressed_move_on_foreign_drawer_row_targets_that_parked_session() {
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
                let op = WindowManageOp::Move {
                    window_id: None,
                    from_session: None,
                    target_session: String::new(),
                    switch: false,
                };
                let msg = wm.window_manage_apply(&op).expect("picker opens");
                assert!(msg.contains("opened"), "{msg}");
            }
        }
        let dlg = wm.rename_dialog().expect("move picker opens for parked row");
        assert!(dlg.subtitle.contains("beta"), "{path}: {}", dlg.subtitle);
        assert!(!dlg.choices.iter().any(|c| c == "beta"), "{path}: beta excluded from targets");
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
        press(&mut wm, KeyCode::Down);
        wm.switch_to_session_preserving_panes("beta").unwrap();
        let before = wm.ordered_pane_ids();
        let err = wm.commit_rename_dialog().unwrap_err();
        assert!(err.contains("Active session changed"), "{err}");
        assert_eq!(wm.ordered_pane_ids(), before);
    }
}

#[test]
fn enter_with_nothing_picked_moves_nothing_and_keeps_the_picker() {
    let mut wm = open("nopick");
    let panes = wm.ordered_pane_ids();
    press(&mut wm, KeyCode::Enter);
    assert!(wm.rename_dialog().is_some());
    assert_eq!(wm.ordered_pane_ids(), panes);
    // Erasing the filter returns to no selection.
    type_str(&mut wm, "b");
    assert!(highlighted_name(&wm).is_some());
    press(&mut wm, KeyCode::Backspace);
    assert_eq!(wm.rename_dialog().unwrap().highlighted(), None);
}

#[test]
fn a_parked_sessions_window_moves_through_the_picker() {
    for new_session in [false, true] {
        let mut wm = wm(if new_session { "parked_new" } else { "parked_pick" });
        let home = wm.config().history_session.clone();
        let home_panes = wm.ordered_pane_ids();
        let id = wm.window_manage().background_sessions["beta"].panes.keys().next().copied().unwrap();
        wm.open_window_move_dialog_from(Some(id), Some("beta"), false);
        if new_session {
            type_str(&mut wm, "zzz");
            press(&mut wm, KeyCode::Enter);
        } else {
            type_str(&mut wm, "alpha");
        }
        press(&mut wm, KeyCode::Enter);
        let target = if new_session { "zzz" } else { "alpha" };
        let msg = wm.active_pane().status_message().unwrap_or("").to_string();
        assert!(msg.contains(&format!("to session '{target}'")), "{msg}");
        assert_eq!(wm.config().history_session, home);
        assert_eq!(wm.ordered_pane_ids(), home_panes);
        assert_eq!(window_count(&mut wm, target), if new_session { 1 } else { 2 });
    }
}
