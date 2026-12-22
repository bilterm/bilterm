//! UNI-R01 parity and safety guards for `ToolRegistry` and `DirectorState` across
//! keybindings, menu bar, `:colon` commands, JSON-RPC, HTTP REST, MCP, and CLI.

use bilterm::action::Action;
use bilterm::api::http::RpcRequest;
use bilterm::api::http_web::api_route;
use bilterm::api::{AutomationControlPlane, JsonValue};
use bilterm::cli::{CliEnv, parse as parse_cli};
use bilterm::colon_command::parse_colon_command;
use bilterm::input::{handle_wm_key_event, handle_wm_mouse_event};
use bilterm::ui::modals::{
    menubar_category_item_count, menubar_dropdown_rect, menubar_item_command,
};
use bilterm::ui::shell::ShellLayout;
use bilterm::wm::director::op::DirectorOp;
use bilterm::wm::tool_registry::op::ToolRegistryOp;
use bilterm::wm::{WindowManager, inset_window_frame};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use tokio::sync::mpsc;

const SCREEN: Rect = Rect {
    x: 0,
    y: 0,
    width: 100,
    height: 30,
};

fn parse_prompt_hash(val: &JsonValue) -> u64 {
    match val {
        JsonValue::Number(n) => u64::try_from(*n).expect("non-negative prompt_hash"),
        JsonValue::String(s) => s.parse::<u64>().expect("decimal u64 prompt_hash string"),
        other => panic!("unexpected prompt_hash JSON variant: {other:?}"),
    }
}

fn find_menu_slot(cmd: &str) -> (usize, usize) {
    for cat in 0..8 {
        for item in 0..menubar_category_item_count(cat) {
            if menubar_item_command(cat, item) == Some(cmd) {
                return (cat, item);
            }
        }
    }
    panic!("no menu bar item runs `{cmd}`");
}

fn setup_blocked_plane() -> (AutomationControlPlane, usize, String, u64) {
    let mut cp = AutomationControlPlane::new_headless(24, 80);
    let ok = cp
        .dispatch_method(
            "tool.register",
            &JsonValue::parse(r#"{"id":"my-agent","label":"My Agent","kind":"custom","match_argv":["my-agent"],"match_titles":[],"match_env":[],"working_patterns":[],"blocked_patterns":["approve deploy"],"error_patterns":[],"approval_rules":[{"id":"r1","blocker_kind":{"kind":"tool_approval"},"line_pattern":"contains:approve deploy","choices":[{"key":"1","label":"Allow","risk":"safe_read"}],"allow_free_text":false}],"supports_osc133":false,"supports_resume":false}"#).unwrap(),
        )
        .unwrap();
    assert_eq!(ok.get("status").and_then(JsonValue::as_str), Some("registered"));

    let id = cp.wm.active_pane_id();
    cp.wm
        .pane_mut(id)
        .unwrap()
        .process_pty_output(b"my-agent: approve deploy now?\r\n");
    cp.wm
        .tool_registry_apply(ToolRegistryOp::Bind {
            pane_id: Some(id),
            tool_id: "my-agent".into(),
            registered_by: "test".into(),
        })
        .unwrap();

    let q = cp.dispatch_method("director.queue", &JsonValue::obj([] as [(&str, JsonValue); 0])).unwrap();
    let items = q.get("items").and_then(JsonValue::as_array).unwrap();
    assert_eq!(items.len(), 1);
    let hash = parse_prompt_hash(items[0].get("prompt_hash").unwrap());
    let sess = items[0]
        .get("session")
        .and_then(JsonValue::as_str)
        .unwrap()
        .to_string();
    (cp, id, sess, hash)
}

#[test]
fn director_and_tool_registry_uni_r01_parity_and_guards() {
    // 1. Colon -> Action parity.
    let tool_action = parse_colon_command(":tool list").unwrap().unwrap();
    assert!(matches!(tool_action, Action::ToolRegistry(ToolRegistryOp::List)));
    assert!(matches!(
        parse_colon_command(":director").unwrap().unwrap(),
        Action::Director(DirectorOp::Toggle)
    ));
    assert!(matches!(
        parse_colon_command(":unblock").unwrap().unwrap(),
        Action::Director(DirectorOp::Toggle)
    ));

    // 2. Keybinding (Ctrl+X Home) and menu bar item ("Director Console") match `:director`.
    let mut wm = WindowManager::new_headless(30, 100);
    assert!(!wm.is_director_console_visible());
    handle_wm_key_event(&mut wm, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL)).unwrap();
    handle_wm_key_event(&mut wm, KeyEvent::new(KeyCode::Home, KeyModifiers::NONE)).unwrap();
    assert!(wm.is_director_console_visible(), "Ctrl+X Home must open Director Console");
    handle_wm_key_event(&mut wm, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)).unwrap();
    assert!(!wm.is_director_console_visible(), "Esc must close Director Console");

    let (cat, item) = find_menu_slot(":director");
    wm.set_menubar_open_category(Some(cat));
    let shell = ShellLayout::compute(SCREEN, wm.config(), wm.pane_count());
    let inner = inset_window_frame(menubar_dropdown_rect(cat, shell.workspace));
    handle_wm_mouse_event(
        &mut wm,
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: inner.x + 1,
            row: inner.y + item as u16,
            modifiers: KeyModifiers::NONE,
        },
        SCREEN,
    )
    .unwrap();
    assert!(wm.is_director_console_visible(), "Window -> Director Console must open modal");
    wm.apply(parse_colon_command(":director").unwrap().unwrap()).unwrap();
    assert!(!wm.is_director_console_visible(), ":director must toggle Director Console closed");

    // 3. RPC tool CRUD + validate_safe_name rejection.
    let (mut cp, id, sess, hash) = setup_blocked_plane();
    cp.wm.apply(tool_action).unwrap();
    let bad = cp.dispatch_method(
        "tool.register",
        &JsonValue::parse(r#"{"id":"../bad","label":"bad","kind":"custom","match_argv":[],"match_titles":[],"match_env":[],"working_patterns":[],"blocked_patterns":[],"error_patterns":[],"approval_rules":[],"supports_osc133":false,"supports_resume":false}"#).unwrap(),
    );
    assert!(bad.is_err(), "path traversal tool id must be rejected");

    // 4. Advice hook: invalid origin rejection, stale prompt_hash ignore, and lossless string u64 accept.
    let bad_origin = cp.dispatch_method(
        "director.advice.set",
        &JsonValue::parse(&format!(
            r#"{{"origin":"../evil","session":"{sess}","pane_id":{id},"prompt_hash":"{hash}","proposals":[]}}"#
        ))
        .unwrap(),
    );
    assert!(bad_origin.is_err(), "invalid origin must be rejected");

    let stale = cp
        .dispatch_method(
            "director.advice.set",
            &JsonValue::parse(&format!(
                r#"{{"origin":"local","session":"{sess}","pane_id":{id},"prompt_hash":"{}","proposals":[{{"id":"a1","rank":1,"action":{{"send_choice":"1"}},"payload":"1","confidence":0.9,"risk_class":"safe_read","rationale":"ok","source":"advisor","created_at_ms":10}}]}}"#,
                hash.wrapping_add(1)
            ))
            .unwrap(),
        )
        .expect("stale prompt_hash should be ignored, not error");
    assert_eq!(
        stale.get("status").and_then(JsonValue::as_str),
        Some("stale_advice_ignored")
    );
    assert_eq!(stale.get("attached").and_then(JsonValue::as_bool), Some(false));
    assert_eq!(stale.get("count").and_then(JsonValue::as_usize), Some(0));

    let attached = cp.dispatch_method(
        "director.advice.set",
        &JsonValue::parse(&format!(
            r#"{{"origin":"local","session":"{sess}","pane_id":{id},"prompt_hash":"{hash}","proposals":[{{"id":"a1","rank":1,"action":{{"send_choice":"1"}},"payload":"1","confidence":0.9,"risk_class":"safe_read","rationale":"ok","source":"advisor","created_at_ms":10}}]}}"#
        ))
        .unwrap(),
    );
    assert!(attached.is_ok(), "matching prompt_hash must succeed: {attached:?}");

    // 5. MCP parity.
    let mcp = cp
        .handle_mcp_line(r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"bilterm_tool_registry","arguments":{"action":"status"}}}"#)
        .unwrap();
    assert!(mcp.contains("\"isError\":false"), "{mcp}");

    let mcp_dir = cp
        .handle_mcp_line(r#"{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"bilterm_director","arguments":{"action":"queue"}}}"#)
        .unwrap();
    assert!(mcp_dir.contains("approve deploy"), "{mcp_dir}");

    // 6. CLI lowering parity + batch --allow-echo-lock guard.
    let env = CliEnv::default();
    assert_eq!(parse_cli(&["tool".into(), "list".into()], &env).unwrap().method, "tool.list");
    assert_eq!(
        parse_cli(&["director".into(), "queue".into()], &env).unwrap().method,
        "director.queue"
    );
    let advice_call = parse_cli(
        &[
            "director".into(),
            "advice".into(),
            format!("local:{sess}:{id}"),
            hash.to_string(),
            r#"{"id":"a1","rank":1,"action":{"send_choice":"1"},"payload":"1","confidence":0.9,"risk_class":"safe_read","rationale":"ok","source":"advisor","created_at_ms":10}"#.into(),
        ],
        &env,
    )
    .unwrap();
    assert_eq!(advice_call.method, "director.advice.set");
    let cli_batch_err = parse_cli(
        &[
            "director".into(),
            "batch-unblock".into(),
            format!("local:{sess}:{id}"),
            "--allow-echo-lock".into(),
        ],
        &env,
    )
    .unwrap_err();
    assert!(cli_batch_err.contains("allow-echo-lock"), "{cli_batch_err}");

    // 7. no_host_ptys daemon refuses director.unblock and director.batch_unblock.
    let mut no_pty = AutomationControlPlane::new_headless(24, 80).with_no_pty_daemon("lite");
    let err = no_pty
        .dispatch_method(
            "director.unblock",
            &JsonValue::parse(r#"{"key":"local:main:1","choice":"y"}"#).unwrap(),
        )
        .unwrap_err();
    assert!(err.contains("no_host_ptys"), "{err}");
    let err_batch = no_pty
        .dispatch_method(
            "director.batch_unblock",
            &JsonValue::parse(r#"{"keys":["local:main:1"],"choice":"y"}"#).unwrap(),
        )
        .unwrap_err();
    assert!(err_batch.contains("no_host_ptys"), "{err_batch}");

    // 8. batch_unblock refuses force_echo_lock flag over RPC.
    let batch_force_err = cp
        .dispatch_method(
            "director.batch_unblock",
            &JsonValue::parse(&format!(
                r#"{{"keys":["local:{sess}:{id}"],"choice":"1","force_echo_lock":true}}"#
            ))
            .unwrap(),
        )
        .unwrap_err();
    assert!(batch_force_err.contains("force_echo_lock"), "{batch_force_err}");

    // 9. !ECHO LOCK writable pane refuses batch and unforced unblock, allows forced single.
    let mut echo_cp = AutomationControlPlane::new_headless(24, 80);
    let echo_id = echo_cp.wm.active_pane_id();
    let echo_sess = echo_cp.wm.config().history_session.clone();
    let echo_key = format!("local:{echo_sess}:{echo_id}");
    {
        let p = echo_cp.wm.pane_mut(echo_id).unwrap();
        p.process_pty_output(b"[sudo] password for root: ");
        p.prompt_mut().running_command = Some("sudo ls".into());
        assert!(!p.is_read_only());
        assert!(p.is_injection_password_locked());
    }
    echo_cp.wm.refresh_director_snapshots(true);
    let echo_batch_err = echo_cp
        .dispatch_method(
            "director.batch_unblock",
            &JsonValue::parse(&format!(r#"{{"keys":["{echo_key}"],"choice":"secret"}}"#)).unwrap(),
        )
        .unwrap_err();
    assert!(echo_batch_err.contains("ECHO"), "{echo_batch_err}");
    let echo_single_err = echo_cp
        .dispatch_method(
            "director.unblock",
            &JsonValue::parse(&format!(r#"{{"key":"{echo_key}","choice":"secret"}}"#)).unwrap(),
        )
        .unwrap_err();
    assert!(echo_single_err.contains("ECHO"), "{echo_single_err}");
    let echo_forced = echo_cp
        .dispatch_method(
            "director.unblock",
            &JsonValue::parse(&format!(
                r#"{{"key":"{echo_key}","text":"hunter2","force_echo_lock":true}}"#
            ))
            .unwrap(),
        )
        .unwrap();
    assert_eq!(echo_forced.get("status").and_then(JsonValue::as_str), Some("sent"));
    assert_eq!(echo_cp.wm.pane(echo_id).unwrap().last_pty_write(), b"hunter2\r");

    // 10. Read-only (PROT) pane refuses batch, unforced, and forced unblock.
    let mut ro_cp = AutomationControlPlane::new_headless(24, 80);
    let ro_id = ro_cp.wm.active_pane_id();
    let ro_sess = ro_cp.wm.config().history_session.clone();
    let ro_key = format!("local:{ro_sess}:{ro_id}");
    ro_cp
        .wm
        .pane_mut(ro_id)
        .unwrap()
        .process_pty_output(b"Proceed? [y/N]\r\n");
    ro_cp.wm.pane_mut(ro_id).unwrap().set_read_only(true);
    ro_cp.wm.refresh_director_snapshots(true);
    for (method, body) in [
        ("director.batch_unblock", format!(r#"{{"keys":["{ro_key}"],"choice":"y"}}"#)),
        ("director.unblock", format!(r#"{{"key":"{ro_key}","choice":"y"}}"#)),
        ("director.unblock", format!(r#"{{"key":"{ro_key}","choice":"y","force_echo_lock":true}}"#)),
    ] {
        let err = ro_cp
            .dispatch_method(method, &JsonValue::parse(&body).unwrap())
            .unwrap_err();
        assert!(err.contains("PROT"), "{method} must refuse PROT: {err}");
    }
}

#[tokio::test]
async fn director_and_tool_registry_http_rest_parity() {
    let (mut plane, id, sess, hash) = setup_blocked_plane();
    let (tx, mut rx) = mpsc::channel::<RpcRequest>(8);
    let srv = tokio::spawn(async move {
        while let Some(req) = rx.recv().await {
            let res = plane.handle_jsonrpc_line(&req.line);
            let _ = req.reply.send(res);
        }
    });

    let (code, body) = api_route(&tx, "GET", "/api/tools", &[]).await;
    assert_eq!(code, 200, "{body}");
    assert!(body.contains("my-agent"), "{body}");

    let (code, body) = api_route(&tx, "GET", "/api/tools/status", &[]).await;
    assert_eq!(code, 200, "{body}");
    assert!(body.contains("\"runtime\":1"), "{body}");

    let (code, body) = api_route(&tx, "GET", "/api/director/queue", &[]).await;
    assert_eq!(code, 200, "{body}");
    assert!(body.contains("approve deploy"), "{body}");

    let advice_body = format!(
        r#"{{"origin":"local","session":"{sess}","pane_id":{id},"prompt_hash":"{hash}","proposals":[{{"id":"h1","rank":1,"action":{{"send_choice":"1"}},"payload":"1","confidence":0.8,"risk_class":"safe_read","rationale":"http","source":"advisor","created_at_ms":20}}]}}"#
    );
    let (code, body) = api_route(&tx, "POST", "/api/director/advice/set", advice_body.as_bytes()).await;
    assert_eq!(code, 200, "{body}");
    assert!(body.contains("advice_attached"), "{body}");

    drop(tx);
    srv.await.unwrap();
}
