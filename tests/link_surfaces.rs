//! `UNI-R01` for opening paths (`LINK-02`): the mouse menu, the colon commands, JSON-RPC and MCP
//! run the same executor, under the same write gate and file classification. No real program is
//! started: the managers are headless and both launchers are recorders.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;

use bilterm::action::Action;
use bilterm::api::{AutomationControlPlane, JsonValue};
use bilterm::colon_command::parse_colon_command;
use bilterm::input::{handle_wm_key_event, handle_wm_mouse_event};
use bilterm::links::OpenHow;
use bilterm::wm::WindowManager;
use bilterm::wm::link_menu::LinkMenuItem;

const W: u16 = 200;
const H: u16 = 40;

/// Everything either launcher seam was asked to start (URL openers and path launcher).
type Log = Arc<Mutex<Vec<String>>>;

/// A headless control plane with fixed editor and pager and both launcher seams recording.
fn plane(write_gate: bool) -> (AutomationControlPlane, Log) {
    let mut plane = AutomationControlPlane::new_headless(H, W);
    let wm = &mut plane.wm;
    wm.config_mut().links.editor = "vim".into();
    wm.config_mut().links.pager = "less".into();
    wm.config_mut().api.allow_config_write = write_gate;
    wm.resize_all(Rect::new(0, 0, W, H)).unwrap();
    let log = Log::default();
    let sink = log.clone();
    wm.set_url_opener(Some(Box::new(move |r| {
        sink.lock().unwrap().push(r.url.clone());
        Ok("ok".into())
    })));
    let sink = log.clone();
    wm.set_path_launcher(Some(Box::new(move |program, args| {
        sink.lock().unwrap().push(format!("{program} {args:?}"));
        Ok(())
    })));
    (plane, log)
}

fn write(dir: &Path, name: &str, body: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, body).unwrap();
    bilterm::links::path::canonical(&p).unwrap()
}

fn colon(wm: &mut WindowManager, cmd: &str) -> Result<(), String> {
    let action = parse_colon_command(cmd).expect("a colon command").expect("parses");
    wm.apply(action).map(|_| ()).map_err(|e| e.to_string())
}

fn request(method: &str, params: JsonValue) -> String {
    JsonValue::obj(vec![
        ("jsonrpc", JsonValue::String("2.0".into())),
        ("id", JsonValue::Number(1)),
        ("method", JsonValue::String(method.into())),
        ("params", params),
    ])
    .to_json_string()
}

/// `wm.command` over JSON-RPC: the result, or the error message.
fn rpc(plane: &mut AutomationControlPlane, cmd: &str) -> Result<JsonValue, String> {
    let params = JsonValue::obj(vec![("command", JsonValue::String(cmd.into()))]);
    let reply = JsonValue::parse(&plane.handle_jsonrpc_line(&request("wm.command", params))).expect("json");
    match reply.get("error") {
        Some(e) => Err(e.get("message").and_then(JsonValue::as_str).unwrap_or_default().to_string()),
        None => Ok(reply.get("result").expect("result").clone()),
    }
}

/// MCP `bilterm_colon_command`: the result text, or the error text.
fn mcp(plane: &mut AutomationControlPlane, cmd: &str) -> Result<String, String> {
    let params = JsonValue::obj(vec![
        ("name", JsonValue::String("bilterm_colon_command".into())),
        ("arguments", JsonValue::obj(vec![("command", JsonValue::String(cmd.into()))])),
    ]);
    let reply = JsonValue::parse(&plane.handle_mcp_line(&request("tools/call", params)).unwrap()).expect("json");
    let result = reply.get("result").expect("result");
    let text = match result.get("content") {
        Some(JsonValue::Array(a)) => a[0].get("text").and_then(JsonValue::as_str).unwrap_or_default().to_string(),
        _ => String::new(),
    };
    match result.get("isError").and_then(JsonValue::as_bool) {
        Some(true) => Err(text),
        _ => Ok(text),
    }
}

/// The first `argv` array anywhere in `v`.
fn argv(v: &JsonValue) -> Option<Vec<String>> {
    match v {
        JsonValue::Object(map) => match map.get("argv") {
            Some(JsonValue::Array(a)) => Some(a.iter().filter_map(|s| s.as_str().map(str::to_string)).collect()),
            _ => map.values().find_map(argv),
        },
        JsonValue::Array(a) => a.iter().find_map(argv),
        _ => None,
    }
}

fn command_argv(wm: &mut WindowManager) -> Vec<String> {
    let data = wm.take_command_data().expect("command data");
    argv(&JsonValue::parse(&data).expect("json")).unwrap_or_else(|| panic!("no argv: {data}"))
}

/// Screen `(column, row)` of the first occurrence of `needle` in the rendered workspace.
fn find(wm: &WindowManager, needle: &str) -> (u16, u16) {
    let mut term = Terminal::new(TestBackend::new(W, H)).unwrap();
    term.draw(|f| f.render_widget(bilterm::ui::WorkspaceWidget::new(wm), f.area())).unwrap();
    let buf = term.backend().buffer();
    for y in 0..H {
        let line: String = (0..W).map(|x| buf[(x, y)].symbol().to_string()).collect();
        if let Some(byte) = line.find(needle) {
            return (line[..byte].chars().count() as u16, y);
        }
    }
    panic!("{needle:?} is not on screen");
}

#[test]
fn right_click_menu_command_rpc_and_mcp_open_the_same_editor_argv() {
    let dir = tempfile::tempdir().unwrap();
    let file = write(dir.path(), "a.txt", "1\n2\n3\n");
    let target = format!("{}:3", file.display());
    let expected = ["vim".to_string(), "+3".to_string(), file.display().to_string()];
    let mut seen = Vec::new();
    for surface in ["right click", "link-menu", "open-path", "rpc", "mcp"] {
        let (mut plane, log) = plane(true);
        let before = plane.wm.pane_count();
        let got = match surface {
            "right click" => {
                plane.wm.active_pane_mut().process_pty_output(format!("\r\n\r\n\r\n{target}\r\n").as_bytes());
                let (column, row) = find(&plane.wm, &target);
                let press = MouseEvent { kind: MouseEventKind::Down(MouseButton::Right), column: column + 2, row, modifiers: KeyModifiers::NONE };
                handle_wm_mouse_event(&mut plane.wm, press, Rect::new(0, 0, W, H)).unwrap();
                assert!(plane.wm.link_menu().is_some(), "right click opens the menu");
                handle_wm_key_event(&mut plane.wm, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)).unwrap();
                command_argv(&mut plane.wm)
            }
            "link-menu" => {
                colon(&mut plane.wm, &format!(":link-menu {target}")).unwrap();
                colon(&mut plane.wm, ":link-menu pick 1").unwrap();
                command_argv(&mut plane.wm)
            }
            "open-path" => {
                colon(&mut plane.wm, &format!(":open-path {target}")).unwrap();
                command_argv(&mut plane.wm)
            }
            "rpc" => argv(&rpc(&mut plane, &format!(":open-path {target}")).unwrap()).expect("argv in the result"),
            _ => {
                let text = mcp(&mut plane, &format!(":open-path {target}")).unwrap();
                argv(&JsonValue::parse(&text).expect("json")).expect("argv in the result")
            }
        };
        assert_eq!(plane.wm.pane_count(), before + 1, "{surface}");
        assert!(log.lock().unwrap().is_empty(), "{surface}: an editor is a pane, not a launch");
        seen.push((surface, got));
    }
    for (surface, got) in seen {
        assert_eq!(got, expected, "{surface}");
    }
}

#[test]
fn write_gate_refuses_open_verbs_over_rpc_and_mcp() {
    let dir = tempfile::tempdir().unwrap();
    let file = write(dir.path(), "a.txt", "x\n");
    let path = file.display().to_string();
    let (mut plane, log) = plane(false);
    let before = plane.wm.pane_count();
    let mut refused: Vec<String> = ["editor", "pager", "app", "reveal", "here"].iter().map(|v| format!(":open-path {path} {v}")).collect();
    refused.push(format!(":open-path {path}"));

    // A menu may be opened without the gate, but no row of it may be run, not even Copy.
    rpc(&mut plane, &format!(":link-menu {path}")).unwrap();
    assert_eq!(plane.wm.link_menu().expect("menu").items, [LinkMenuItem::Copy, LinkMenuItem::Path(OpenHow::Insert)]);
    refused.extend([":link-menu pick".to_string(), ":link-menu pick 1".to_string(), ":link-menu pick 2".to_string()]);

    for cmd in &refused {
        let e = rpc(&mut plane, cmd).expect_err(cmd);
        assert!(e.contains("allow_config_write"), "rpc {cmd}: {e}");
        let e = mcp(&mut plane, cmd).expect_err(cmd);
        assert!(e.contains("allow_config_write"), "mcp {cmd}: {e}");
    }
    assert_eq!(plane.wm.pane_count(), before);
    assert!(log.lock().unwrap().is_empty());
    assert!(plane.wm.active_pane().prompt().text().is_empty());

    rpc(&mut plane, ":link-menu copy").unwrap();
    assert_eq!(plane.wm.active_pane().prompt().yank_buffer, path);
    // Without the gate the path is raw text: a file that does not exist is copied as written.
    for (i, cmd) in ["/no/such/one copy", "/no/such/two copy"].iter().enumerate() {
        let cmd = format!(":open-path {cmd}");
        match i {
            0 => drop(rpc(&mut plane, &cmd).unwrap()),
            _ => drop(mcp(&mut plane, &cmd).unwrap()),
        }
    }
    assert_eq!(plane.wm.active_pane().prompt().yank_buffer, "/no/such/two");
    rpc(&mut plane, ":open-path /no/such/one insert").unwrap();
    mcp(&mut plane, ":open-path /no/such/two insert").unwrap();
    assert_eq!(plane.wm.active_pane().prompt().text(), "/no/such/one/no/such/two");

    // The section that names the programs stays closed, with or without the gate.
    for gate in [false, true] {
        plane.wm.config_mut().api.allow_config_write = gate;
        for cmd in [":set links.editor /tmp/x", ":set links.pager /tmp/x"] {
            let e = rpc(&mut plane, cmd).expect_err(cmd);
            assert!(e.contains("[links]"), "{e}");
            let e = mcp(&mut plane, cmd).expect_err(cmd);
            assert!(e.contains("[links]"), "{e}");
        }
    }
    assert_eq!(plane.wm.config().links.editor, "vim");
    assert_eq!(plane.wm.pane_count(), before);
    assert!(log.lock().unwrap().is_empty());
}

#[test]
fn launchable_file_is_refused_on_every_surface() {
    let dir = tempfile::tempdir().unwrap();
    let mut files = vec![(write(dir.path(), "x.desktop", "[Desktop Entry]\n"), "extension .desktop")];
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let tool = write(dir.path(), "tool", "data\n");
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        files.push((tool, "executable bit"));
    }
    for (file, rule) in &files {
        let path = file.display().to_string();
        let url = bilterm::links::fileurl::file_url_for(file);
        let (mut plane, log) = plane(true);
        let before = plane.wm.pane_count();
        let refused = |surface: &str, e: String| assert!(e.contains(rule), "{surface} {path}: {e}");

        for verb in ["app", "reveal"] {
            let cmd = format!(":open-path {path} {verb}");
            let action = parse_colon_command(&cmd).unwrap().unwrap();
            refused("colon", plane.wm.apply_automation(action, None).unwrap_err());
            refused("rpc", rpc(&mut plane, &cmd).expect_err(&cmd));
            refused("mcp", mcp(&mut plane, &cmd).expect_err(&cmd));
        }
        for cmd in [format!(":open-url {url}"), format!(":web external {url}")] {
            let action = parse_colon_command(&cmd).unwrap().unwrap();
            refused("colon", plane.wm.apply_automation(action, None).unwrap_err());
            refused("rpc", rpc(&mut plane, &cmd).expect_err(&cmd));
            refused("mcp", mcp(&mut plane, &cmd).expect_err(&cmd));
        }
        // The menu, for the path and for its file URL, has no app or reveal row to pick.
        for target in [&path, &url] {
            plane.wm.apply(Action::LinkMenu(bilterm::wm::link_menu::LinkMenuOp::Open { target: Some(target.clone()), at: None })).unwrap();
            let menu = plane.wm.link_menu().expect("menu");
            for how in [OpenHow::App, OpenHow::Reveal] {
                assert!(!menu.items.contains(&LinkMenuItem::Path(how)), "{target}: {:?}", menu.items);
            }
            assert!(!menu.items.iter().any(|i| matches!(i, LinkMenuItem::OpenUrl(_))), "{target}");
            colon(&mut plane.wm, ":link-menu close").unwrap();
        }
        assert_eq!(plane.wm.pane_count(), before);
        assert!(log.lock().unwrap().is_empty(), "{:?}", log.lock().unwrap());
    }
}
