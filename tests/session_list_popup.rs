//! Integration tests for `:session list` selectable popup modal and related switching fixes.

use bilterm::api::JsonValue;
use bilterm::colon_command::{execute_wm_colon_command, parse_colon_command};
use bilterm::input::{handle_wm_key_event, handle_wm_mouse_event, handle_wm_paste_event};
use bilterm::ui::glyphs::GlyphPack;
use bilterm::ui::session_list_ui::session_list_layout;
use bilterm::ui::{WorkspaceWidget, buffer_to_snapshot_string};
use bilterm::wm::{WindowManager, inset_window_frame};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;

fn run_cmd(wm: &mut WindowManager, cmd: &str) {
    let action = parse_colon_command(cmd)
        .unwrap_or_else(|| panic!("unknown command: {cmd}"))
        .unwrap_or_else(|e| panic!("failed to parse {cmd}: {e}"));
    execute_wm_colon_command(wm, action);
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn ctrl(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
}

fn click(col: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: col,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

fn make_wm() -> (WindowManager, tempfile::TempDir) {
    let tmp = tempfile::tempdir().unwrap();
    let mut wm = WindowManager::new_headless(24, 80);
    wm.config_mut().session_dir = Some(tmp.path().to_string_lossy().into_owned());
    wm.config_mut().show_top_menubar = true;
    wm.config_mut().show_dos_fkey_bar = true;
    (wm, tmp)
}

#[test]
fn session_list_commands_and_bare_switch_open_popup_with_json_data() {
    let (mut wm, _tmp) = make_wm();
    for cmd in [":session list", ":session ls", ":session", ":sessions", ":session switch"] {
        wm.close_modal();
        run_cmd(&mut wm, cmd);
        assert!(wm.is_session_list_visible(), "{cmd} should open Modal::SessionList");
        let raw = wm.take_command_data().expect("command_data JSON must be populated");
        let parsed = JsonValue::parse(&raw).expect("valid JSON");
        assert_eq!(parsed.get("active").and_then(JsonValue::as_str), Some("default"));
        let arr = match parsed.get("sessions") {
            Some(JsonValue::Array(a)) => a,
            other => panic!("expected sessions array for {cmd}, got {other:?}"),
        };
        assert!(!arr.is_empty());
        assert_eq!(arr[0].get("name").and_then(JsonValue::as_str), Some("default"));
        assert_eq!(arr[0].get("active").and_then(JsonValue::as_bool), Some(true));
        assert_eq!(arr[0].get("live").and_then(JsonValue::as_bool), Some(true));
    }
}

#[test]
fn session_list_includes_active_live_unsaved_saved_and_pending_restore_in_order() {
    let (mut wm, tmp) = make_wm();

    // Save a session to disk only (not currently live).
    wm.config_mut().history_session = "saved-only".to_string();
    wm.save_session("saved-only").unwrap();
    wm.config_mut().history_session = "default".to_string();

    // Create a pending-restore session snapshot (uses a valid saved snapshot loaded back).
    let saved_toml = std::fs::read_to_string(tmp.path().join("saved-only.toml")).unwrap();
    let mut pending_snap: bilterm::wm::SavedWorkspaceSession = toml::from_str(&saved_toml).unwrap();
    pending_snap.name = "pending-one".to_string();
    assert_eq!(wm.restore_adopt_pending(vec![pending_snap]), 1);

    // Create a live parked unsaved session ("parked-live") by disabling autosave before switching.
    wm.config_mut().layout_autosave = false;
    wm.create_new_session(Some("parked-live"), true).unwrap();
    wm.active_pane_mut().process_pty_output(b"PARKED_MARKER_123");
    // Switch back to default so parked-live stays live in background_sessions and unsaved on disk.
    wm.switch_or_create_session("default").unwrap();
    assert!(!tmp.path().join("parked-live.toml").exists());

    // Set authoritative order explicitly.
    wm.save_session_order(vec![
        "default".to_string(),
        "parked-live".to_string(),
        "pending-one".to_string(),
        "saved-only".to_string(),
    ]);

    let entries = wm.session_list_entries();
    let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, vec!["default", "parked-live", "pending-one", "saved-only"]);

    assert!(entries[0].active && entries[0].live);
    assert!(!entries[1].active && entries[1].live && !entries[1].saved);
    assert!(!entries[2].active && !entries[2].live && entries[2].pending_restore);
    assert!(!entries[3].active && !entries[3].live && entries[3].saved && !entries[3].pending_restore);
}

#[test]
fn keyboard_filter_navigation_switch_preserves_parked_panes_and_esc_closes() {
    let (mut wm, _tmp) = make_wm();
    wm.active_pane_mut().process_pty_output(b"DEFAULT_SENTINEL");
    wm.create_new_session(Some("alpha"), false).unwrap();
    wm.active_pane_mut().process_pty_output(b"ALPHA_SENTINEL");
    wm.create_new_session(Some("beta"), false).unwrap();
    wm.active_pane_mut().process_pty_output(b"BETA_SENTINEL");
    wm.save_session_order(vec!["default".into(), "alpha".into(), "beta".into()]);

    run_cmd(&mut wm, ":session list");
    assert_eq!(wm.session_list_state(), Some(("", 2)), "active session 'beta' pre-selected");

    // Esc closes without switching.
    handle_wm_key_event(&mut wm, key(KeyCode::Esc)).unwrap();
    assert!(!wm.is_session_list_visible());
    assert_eq!(wm.config().history_session, "beta");

    // Reopen, filter "alp", Enter switches to alpha and preserves beta's pane content.
    run_cmd(&mut wm, ":session list");
    for ch in ['a', 'l', 'p'] {
        handle_wm_key_event(&mut wm, key(KeyCode::Char(ch))).unwrap();
    }
    assert_eq!(wm.session_list_state(), Some(("alp", 0)));
    handle_wm_key_event(&mut wm, key(KeyCode::Enter)).unwrap();
    assert!(!wm.is_session_list_visible());
    assert_eq!(wm.config().history_session, "alpha");
    assert!(wm.active_pane().vt().contents().contains("ALPHA_SENTINEL"));

    // Navigate with Up/Down + Ctrl+N/P back to beta and verify BETA_SENTINEL survived.
    run_cmd(&mut wm, ":session list");
    assert_eq!(wm.session_list_state(), Some(("", 1)));
    handle_wm_key_event(&mut wm, ctrl('n')).unwrap();
    assert_eq!(wm.session_list_state(), Some(("", 2)));
    handle_wm_key_event(&mut wm, key(KeyCode::Enter)).unwrap();
    assert_eq!(wm.config().history_session, "beta");
    assert!(wm.active_pane().vt().contents().contains("BETA_SENTINEL"));

    // Ctrl+U clears filter; Backspace edits filter; Ctrl+C closes.
    run_cmd(&mut wm, ":session list");
    handle_wm_key_event(&mut wm, key(KeyCode::Char('x'))).unwrap();
    handle_wm_key_event(&mut wm, key(KeyCode::Char('y'))).unwrap();
    handle_wm_key_event(&mut wm, key(KeyCode::Backspace)).unwrap();
    assert_eq!(wm.session_list_state().unwrap().0, "x");
    handle_wm_key_event(&mut wm, ctrl('u')).unwrap();
    assert_eq!(wm.session_list_state().unwrap().0, "");
    handle_wm_key_event(&mut wm, ctrl('c')).unwrap();
    assert!(!wm.is_session_list_visible());
}

#[test]
fn mouse_click_row_clear_chip_close_chip_and_outside_close() {
    let (mut wm, _tmp) = make_wm();
    let screen = Rect::new(0, 0, 80, 24);
    let ws = wm.shell_layout(screen).workspace;

    wm.create_new_session(Some("alpha"), false).unwrap();
    wm.create_new_session(Some("beta"), false).unwrap();
    wm.save_session_order(vec!["default".into(), "alpha".into(), "beta".into()]);

    run_cmd(&mut wm, ":session list");
    let outer = wm.active_modal_rect(ws).unwrap();
    let layout = session_list_layout(inset_window_frame(outer), wm.config());

    // Type filter, then click [clear].
    handle_wm_key_event(&mut wm, key(KeyCode::Char('z'))).unwrap();
    assert_eq!(wm.session_list_state().unwrap().0, "z");
    handle_wm_mouse_event(&mut wm, click(layout.clear_chip.x + 1, layout.clear_chip.y), screen).unwrap();
    assert_eq!(wm.session_list_state().unwrap().0, "");

    // Click row 1 ("alpha") -> switches focus and closes modal.
    handle_wm_mouse_event(&mut wm, click(layout.list.x + 2, layout.list.y + 1), screen).unwrap();
    assert!(!wm.is_session_list_visible());
    assert_eq!(wm.config().history_session, "alpha");

    // Reopen and click [Esc close] chip.
    run_cmd(&mut wm, ":session list");
    handle_wm_mouse_event(&mut wm, click(layout.footer_chips[1].x + 1, layout.footer_chips[1].y), screen).unwrap();
    assert!(!wm.is_session_list_visible());

    // Reopen and click outside modal.
    run_cmd(&mut wm, ":session list");
    handle_wm_mouse_event(&mut wm, click(0, ws.y), screen).unwrap();
    assert!(!wm.is_session_list_visible());
}

#[test]
fn render_smoke_shows_title_names_and_badges() {
    let (mut wm, _tmp) = make_wm();
    wm.config_mut().layout_autosave = false;
    wm.create_new_session(Some("live-bg"), true).unwrap();
    wm.switch_or_create_session("default").unwrap();
    wm.save_session_order(vec!["default".into(), "live-bg".into()]);

    run_cmd(&mut wm, ":session list");
    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| f.render_widget(WorkspaceWidget::new(&wm), f.area())).unwrap();
    let snap = buffer_to_snapshot_string(terminal.backend().buffer());
    assert!(snap.contains("SESSIONS"), "missing SESSIONS title:\n{snap}");
    assert!(snap.contains("default"), "missing active session:\n{snap}");
    assert!(snap.contains("live-bg"), "missing live parked session:\n{snap}");
    assert!(snap.contains("active"), "missing active badge:\n{snap}");
    assert!(snap.contains("live"), "missing live badge:\n{snap}");
}

#[test]
fn overflow_scroll_renders_viewport_and_indicator() {
    let (mut wm, _tmp) = make_wm();
    let mut order = vec!["default".to_string()];
    for i in 1..=20 {
        let name = format!("sess-{i:02}");
        wm.config_mut().history_session = name.clone();
        wm.save_session(&name).unwrap();
        order.push(name);
    }
    wm.config_mut().history_session = "default".to_string();
    wm.save_session_order(order);

    run_cmd(&mut wm, ":session list");
    assert_eq!(wm.session_list_state(), Some(("", 0)));

    // Move to the last entry (End) so the viewport must scroll down.
    handle_wm_key_event(&mut wm, key(KeyCode::End)).unwrap();
    assert_eq!(wm.session_list_state(), Some(("", 20)));

    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| f.render_widget(WorkspaceWidget::new(&wm), f.area())).unwrap();
    let snap = buffer_to_snapshot_string(terminal.backend().buffer());
    assert!(snap.contains("sess-20"), "expected last session after scrolling:\n{snap}");
    assert!(snap.contains("21/21"), "expected footer position indicator 21/21:\n{snap}");

    // Move back up with PageUp and Home.
    handle_wm_key_event(&mut wm, key(KeyCode::PageUp)).unwrap();
    assert_eq!(wm.session_list_state(), Some(("", 15)));
    handle_wm_key_event(&mut wm, key(KeyCode::Home)).unwrap();
    assert_eq!(wm.session_list_state(), Some(("", 0)));
}

#[test]
fn paste_filters_sessions_and_empty_filter_enter_reports_status() {
    let (mut wm, _tmp) = make_wm();
    wm.create_new_session(Some("work"), false).unwrap();
    wm.switch_or_create_session("default").unwrap();

    run_cmd(&mut wm, ":session list");
    handle_wm_paste_event(&mut wm, "wo\nrk").unwrap();
    assert_eq!(wm.session_list_state(), Some(("work", 0)));

    // Append unmatched text and press Enter -> modal stays open with clear message.
    handle_wm_paste_event(&mut wm, "zzz").unwrap();
    assert_eq!(wm.session_list_state(), Some(("workzzz", 0)));
    handle_wm_key_event(&mut wm, key(KeyCode::Enter)).unwrap();
    assert!(wm.is_session_list_visible());
    assert_eq!(
        wm.active_pane().status_message(),
        Some("No matching session")
    );
}

#[test]
fn ascii_glyph_pack_uses_ascii_markers() {
    let (mut wm, _tmp) = make_wm();
    wm.config_mut().glyphs = GlyphPack::Ascii;
    wm.config_mut().layout_autosave = false;
    wm.create_new_session(Some("bg-live"), true).unwrap();
    wm.switch_or_create_session("default").unwrap();
    wm.save_session_order(vec!["default".into(), "bg-live".into()]);

    run_cmd(&mut wm, ":session list");
    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| f.render_widget(WorkspaceWidget::new(&wm), f.area())).unwrap();
    let snap = buffer_to_snapshot_string(terminal.backend().buffer());
    assert!(snap.contains("> * default"), "expected ASCII active marker:\n{snap}");
    assert!(snap.contains("+ bg-live"), "expected ASCII live marker:\n{snap}");
    assert!(!snap.contains('●') && !snap.contains('◉') && !snap.contains('▎'));
}

#[test]
fn switching_back_to_live_parked_session_syncs_history_config() {
    let (mut wm, _tmp) = make_wm();
    wm.config_mut().history_session = "default".to_string();
    wm.sync_history_config();
    wm.create_new_session(Some("parked-sync"), false).unwrap();
    assert_eq!(wm.quick_terminal().pane.history_store().session_name, "parked-sync");

    // Switch back to live parked "default" and confirm history config synced.
    wm.switch_or_create_session("default").unwrap();
    assert_eq!(wm.config().history_session, "default");
    assert_eq!(wm.active_pane().history_store().session_name, "default");
    assert_eq!(wm.quick_terminal().pane.history_store().session_name, "default");
}
