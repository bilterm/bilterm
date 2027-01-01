//! Surface parity, MCP/RPC/CLI gate enforcement, and visual rendering checks for Wall (`docs/plans/wall.md`).

use bilterm::action::Action;
use bilterm::api::{AutomationControlPlane, JsonValue};
use bilterm::cli::wall_cmd::with_stdin;
use bilterm::cli::{CliEnv, parse as parse_cli};
use bilterm::colon_command::parse_colon_command;
use bilterm::input::{handle_wm_key_event, handle_wm_mouse_event};
use bilterm::ui::WorkspaceWidget;
use bilterm::ui::modals::{HELP_LINES, PALETTE_CATALOG};
use bilterm::ui::menu_model::MENUBAR_CATEGORIES;
use bilterm::wm::WindowManager;
use bilterm::wm::keyboard_focus::KeyboardOwner;
use bilterm::wm::wall::{WallOp, WallScope, WallSend, WindowOp};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::widgets::Widget;

const SCREEN: Rect = Rect::new(0, 0, 120, 40);

fn drawn(wm: &WindowManager) -> String {
    let mut buf = Buffer::empty(SCREEN);
    WorkspaceWidget::new(wm).render(SCREEN, &mut buf);
    (0..SCREEN.height)
        .map(|y| (0..SCREEN.width).map(|x| buf[(x, y)].symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

fn mcp_call(plane: &mut AutomationControlPlane, tool: &str, args: &str) -> JsonValue {
    let req = format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"{tool}","arguments":{args}}}}}"#
    );
    let raw = plane.handle_mcp_line(&req).expect("response");
    JsonValue::parse(&raw).expect("valid json")
}

#[test]
fn menu_palette_help_key_and_colon_all_lower_to_wall_actions() {
    assert!(
        MENUBAR_CATEGORIES
            .iter()
            .flat_map(|c| c.items.iter())
            .any(|i| i.command == ":wall toggle"),
        "View menu must include :wall toggle"
    );
    assert!(
        PALETTE_CATALOG.iter().any(|(cmd, _, _)| *cmd == ":wall")
            && PALETTE_CATALOG.iter().any(|(cmd, _, _)| *cmd == ":wall toggle")
            && PALETTE_CATALOG.iter().any(|(cmd, _, _)| *cmd == ":wall history"),
        "palette must include :wall entries"
    );
    assert!(
        HELP_LINES.iter().any(|(k, _)| k.contains(":wall") && k.contains("Ctrl+F11")),
        "help must document Ctrl+F11 and :wall"
    );
    assert_eq!(
        parse_colon_command(":wall toggle"),
        Some(Ok(Action::Wall(WallOp::Window(WindowOp::Toggle))))
    );
    assert_eq!(
        parse_colon_command(":wall --agents stop now"),
        Some(Ok(Action::Wall(WallOp::Send(WallSend::new(WallScope::Agents, "stop now")))))
    );

    // Ctrl+F11 opens and closes Wall even when the active pane is in raw PTY passthrough.
    let mut wm = WindowManager::new_headless(40, 120);
    wm.resize_all(SCREEN).unwrap();
    wm.active_pane_mut().process_pty_output(b"\x1b[?1049h");
    assert!(wm.active_pane().vt().is_alternate_screen());
    handle_wm_key_event(&mut wm, KeyEvent::new(KeyCode::F(11), KeyModifiers::CONTROL)).unwrap();
    assert!(wm.wall_window().active);
    assert_eq!(wm.keyboard_owner(), KeyboardOwner::Wall);
    handle_wm_key_event(&mut wm, KeyEvent::new(KeyCode::F(11), KeyModifiers::CONTROL)).unwrap();
    assert!(!wm.wall_window().active);
    assert_eq!(wm.keyboard_owner(), KeyboardOwner::Pane);
}

#[test]
fn mcp_bilterm_wall_and_no_pty_enforce_gates_and_record_sender() {
    let mut plane = AutomationControlPlane::new_headless(24, 80);
    plane
        .wm
        .apply(Action::Wall(WallOp::Send(WallSend::new(WallScope::Everyone, "operator note"))))
        .unwrap();

    // Without allow_config_write: send and cancel fail; history succeeds; bad action fails.
    let denied_send = mcp_call(&mut plane, "bilterm_wall", r#"{"action":"send","text":"hi"}"#);
    assert!(denied_send.to_json_string().contains("allow_config_write"), "{}", denied_send.to_json_string());
    let denied_cancel = mcp_call(&mut plane, "bilterm_wall", r#"{"action":"cancel","id":1}"#);
    assert!(denied_cancel.to_json_string().contains("allow_config_write"), "{}", denied_cancel.to_json_string());
    let bad = mcp_call(&mut plane, "bilterm_wall", r#"{"action":"bogus"}"#);
    assert!(bad.to_json_string().contains("invalid 'action'"), "{}", bad.to_json_string());
    let hist = mcp_call(&mut plane, "bilterm_wall", r#"{"action":"history","query":"operator"}"#);
    assert!(hist.to_json_string().contains("operator note"), "{}", hist.to_json_string());

    // With allow_config_write: MCP send succeeds, records api:<from>, raises notice.
    plane.wm.config_mut().api.allow_config_write = true;
    let ok = mcp_call(
        &mut plane,
        "bilterm_wall",
        r#"{"action":"send","text":"ci green","scope":"session","from":"bot"}"#,
    );
    let ok_s = ok.to_json_string();
    assert!(ok_s.contains("api:bot") && ok_s.contains("ci green"), "{ok_s}");
    assert!(plane.wm.wall_notice().is_some());

    // A daemon without --host-ptys refuses wall.send even when allow_config_write is true.
    let mut nopty = AutomationControlPlane::new_headless(24, 80).with_no_pty_daemon("omega");
    nopty.wm.config_mut().api.allow_config_write = true;
    let err = nopty
        .dispatch_method("wall.send", &JsonValue::parse(r#"{"text":"hi"}"#).unwrap())
        .expect_err("no_host_ptys must refuse wall.send");
    assert!(err.contains("no_host_ptys"), "{err}");
}

#[test]
fn cli_wall_lowers_to_rpc_and_executes_against_control_plane() {
    let mut args: Vec<String> = vec!["wall".into(), "--session".into()];
    with_stdin(&mut args, &mut "line 1\nline 2\n".as_bytes()).unwrap();
    let env = CliEnv { pane_id: Some(7), socket: None };
    let call = parse_cli(&args, &env).unwrap();
    assert_eq!(call.method, "wall.send");
    assert_eq!(call.params.get("scope").and_then(JsonValue::as_str), Some("session"));
    assert_eq!(call.params.get("from_pane").and_then(JsonValue::as_usize), Some(7));

    let mut plane = AutomationControlPlane::new_headless(24, 80);
    plane.wm.config_mut().api.allow_config_write = true;
    let sent = plane.dispatch_method(&call.method, &call.params).unwrap();
    assert!(sent.to_json_string().contains("pane #7"), "{}", sent.to_json_string());

    let hist_call = parse_cli(&["wall".into(), "--history".into(), "line".into()], &env).unwrap();
    let hist = plane.dispatch_method(&hist_call.method, &hist_call.params).unwrap();
    assert!(hist.to_json_string().contains("line 1"), "{}", hist.to_json_string());
}

#[test]
fn wall_confirm_footer_never_overlaps_yes_no_chips_and_notice_open_works() {
    let mut wm = WindowManager::new_headless(40, 120);
    wm.resize_all(SCREEN).unwrap();
    wm.config_mut().api.allow_config_write = true;
    wm.apply_automation(
        Action::Wall(WallOp::Send(WallSend::new(WallScope::Session, "deploying soon"))),
        Some(std::path::Path::new("/nonexistent")),
    )
    .unwrap();
    // Clicking [Open wall] on the notice opens the Wall window and clears the notice.
    let ws = wm.shell_layout(SCREEN).workspace;
    let nr = wm.wall_notice_rect(ws).expect("notice visible");
    let (_, open_btn) = bilterm::wm::wall::layout::notice_buttons(nr);
    handle_wm_mouse_event(
        &mut wm,
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: open_btn.x + 1,
            row: open_btn.y,
            modifiers: KeyModifiers::NONE,
        },
        SCREEN,
    )
    .unwrap();
    assert!(wm.wall_window().active && wm.wall_notice().is_none());

    wm.apply(Action::Wall(WallOp::Window(WindowOp::AskResend))).unwrap();
    let screen = drawn(&wm);
    assert!(
        screen.contains("Send #1 again to this session?") && screen.contains("[y:Yes]") && screen.contains("[n:No]"),
        "{screen}"
    );
}
