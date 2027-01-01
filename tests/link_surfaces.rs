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

    // No menu may be opened without the gate, and no row of a person's menu run, not even Copy.
    colon(&mut plane.wm, &format!(":link-menu {path}")).unwrap();
    refused.push(format!(":link-menu {path}"));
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

// --- review findings: injected input, one source pane, hidden characters ---

/// `pane.send_keys` with these chords.
fn send_keys(plane: &mut AutomationControlPlane, chords: &[&str]) {
    let keys = JsonValue::Array(chords.iter().map(|c| JsonValue::String((*c).to_string())).collect());
    let reply = plane.handle_jsonrpc_line(&request("pane.send_keys", JsonValue::obj(vec![("keys", keys)])));
    assert!(JsonValue::parse(&reply).expect("json").get("error").is_none(), "{reply}");
}

/// Types `line` and Enter through `pane.send_keys`.
fn type_over_api(plane: &mut AutomationControlPlane, line: &str) {
    let chars: Vec<String> = line.chars().map(|c| if c == ' ' { "Space".to_string() } else { c.to_string() }).collect();
    let mut chords: Vec<&str> = chars.iter().map(String::as_str).collect();
    chords.push("Enter");
    send_keys(plane, &chords);
}

fn status(wm: &WindowManager) -> String {
    wm.active_pane().status_message().unwrap_or_default().to_string()
}

fn enter(wm: &mut WindowManager) {
    handle_wm_key_event(wm, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)).unwrap();
}

fn click(wm: &mut WindowManager, button: MouseButton, needle: &str) {
    let (column, row) = find(wm, needle);
    for kind in [MouseEventKind::Down(button), MouseEventKind::Up(button)] {
        let ev = MouseEvent { kind, column: column + 2, row, modifiers: KeyModifiers::NONE };
        handle_wm_mouse_event(wm, ev, Rect::new(0, 0, W, H)).unwrap();
        if button == MouseButton::Right {
            break;
        }
    }
}

fn print(wm: &mut WindowManager, text: &str) {
    wm.active_pane_mut().process_pty_output(format!("\r\n\r\n\r\n{text}\r\n").as_bytes());
}

/// Tells the focused pane its working directory (OSC 7).
fn cd(wm: &mut WindowManager, dir: &Path) {
    let dir = bilterm::links::path::canonical(dir).unwrap();
    wm.active_pane_mut().process_pty_output(format!("\x1b]7;file://localhost{}\x07", dir.display()).as_bytes());
    assert_eq!(wm.active_pane().known_cwd(), Some(dir));
}

#[test]
fn an_api_caller_without_the_write_gate_cannot_open_the_link_menu() {
    let dir = tempfile::tempdir().unwrap();
    let file = write(dir.path(), "a.txt", "x\n").display().to_string();
    for target in ["https://x.example/", file.as_str()] {
        let cmd = format!(":link-menu {target}");
        for surface in ["rpc", "mcp", "send_keys"] {
            let (mut plane, log) = plane(false);
            let before = plane.wm.pane_count();
            let refusal = match surface {
                "rpc" => rpc(&mut plane, &cmd).expect_err(&cmd),
                "mcp" => mcp(&mut plane, &cmd).expect_err(&cmd),
                _ => {
                    type_over_api(&mut plane, &cmd);
                    status(&plane.wm)
                }
            };
            assert!(refusal.contains("allow_config_write"), "{surface} {target}: {refusal}");
            assert!(plane.wm.link_menu().is_none(), "{surface} {target}");
            enter(&mut plane.wm);
            assert!(log.lock().unwrap().is_empty(), "{surface} {target}: {:?}", log.lock().unwrap());
            assert_eq!(plane.wm.pane_count(), before, "{surface} {target}");
        }
    }
    // With the gate the menu opens and the person's Enter runs its first row.
    let (mut plane, log) = plane(true);
    rpc(&mut plane, ":link-menu https://x.example/").unwrap();
    assert!(plane.wm.link_menu().is_some());
    enter(&mut plane.wm);
    assert_eq!(*log.lock().unwrap(), ["https://x.example/"]);
}

#[test]
fn an_api_caller_without_the_write_gate_cannot_steer_a_persons_menu() {
    let (mut plane, log) = plane(false);
    colon(&mut plane.wm, ":link-menu https://x.example/").unwrap();
    let opened = plane.wm.link_menu().expect("menu").clone();
    for cmd in [":link-menu next", ":link-menu prev", ":link-menu https://other.example/", ":link-menu pick"] {
        let e = rpc(&mut plane, cmd).expect_err(cmd);
        assert!(e.contains("allow_config_write"), "{cmd}: {e}");
        assert_eq!(plane.wm.link_menu(), Some(&opened), "{cmd}");
    }
    for key in ["Down", "Up", "Enter"] {
        send_keys(&mut plane, &[key]);
        assert_eq!(plane.wm.link_menu(), Some(&opened), "{key}");
        assert!(status(&plane.wm).contains("allow_config_write"), "{key}: {}", status(&plane.wm));
    }
    assert!(log.lock().unwrap().is_empty(), "{:?}", log.lock().unwrap());

    // Closing and copying stay open to the caller.
    rpc(&mut plane, ":link-menu close").unwrap();
    assert!(plane.wm.link_menu().is_none());
    colon(&mut plane.wm, ":link-menu https://x.example/").unwrap();
    rpc(&mut plane, ":link-menu copy").unwrap();
    assert_eq!(plane.wm.active_pane().prompt().yank_buffer, "https://x.example/");
    assert!(plane.wm.link_menu().is_none());
    assert!(log.lock().unwrap().is_empty());
}

#[test]
fn send_keys_cannot_type_an_open_past_the_gate_or_probe_for_files() {
    let dir = tempfile::tempdir().unwrap();
    let file = write(dir.path(), "report.pdf", "x\n");
    let mut seen = Vec::new();
    for path in [file.clone(), dir.path().join("absent.pdf")] {
        let (mut plane, log) = plane(false);
        type_over_api(&mut plane, &format!(":open-url {}", bilterm::links::fileurl::file_url_for(&path)));
        assert!(log.lock().unwrap().is_empty(), "{:?}", log.lock().unwrap());
        seen.push(status(&plane.wm));
    }
    assert!(seen[0].contains("allow_config_write"), "{seen:?}");
    assert_eq!(seen[0], seen[1], "the refusal does not say whether the file exists");

    let (mut plane, _log) = plane(false);
    type_over_api(&mut plane, ":web external https://x.example/");
    let s = status(&plane.wm);
    assert!(s.contains("allow_config_write") && !s.contains("would open"), "{s}");
}

#[test]
fn injected_mouse_input_under_api_origin_opens_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let file = write(dir.path(), "a.txt", "x\n").display().to_string();
    for target in ["https://x.example/", file.as_str()] {
        let (mut plane, log) = plane(false);
        plane.wm.config_mut().links.path_click = bilterm::config::links::PathClick::Open;
        print(&mut plane.wm, target);
        let before = plane.wm.pane_count();
        plane.wm.set_api_origin(true);
        click(&mut plane.wm, MouseButton::Left, target);
        click(&mut plane.wm, MouseButton::Right, target);
        assert!(plane.wm.link_menu().is_none(), "{target}");
        assert!(status(&plane.wm).contains("allow_config_write"), "{}", status(&plane.wm));
        enter(&mut plane.wm);
        assert!(log.lock().unwrap().is_empty(), "{:?}", log.lock().unwrap());
        assert_eq!(plane.wm.pane_count(), before, "{target}");
        // A person's menu starts a program from its first row; an injected Enter does not.
        plane.wm.set_api_origin(false);
        click(&mut plane.wm, MouseButton::Right, target);
        let first = plane.wm.link_menu().expect("menu").items[0].clone();
        let expected = if target == file { LinkMenuItem::Path(OpenHow::Editor) } else { LinkMenuItem::OpenUrl(None) };
        assert_eq!(first, expected);
        plane.wm.set_api_origin(true);
        enter(&mut plane.wm);
        assert!(status(&plane.wm).contains("allow_config_write"), "{}", status(&plane.wm));
        assert!(log.lock().unwrap().is_empty(), "{:?}", log.lock().unwrap());
        assert_eq!(plane.wm.pane_count(), before, "{target}");
    }
}

#[cfg(unix)]
#[test]
fn left_and_right_click_agree_on_a_name_ending_in_a_number() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "a", "1\n2\n3\n");
    let file = write(dir.path(), "a:12", "1\n2\n3\n").display().to_string();
    let line = r#"File "a:12", line 3"#;
    let expected = vec!["vim".to_string(), "+3".to_string(), file];
    for how in ["left", "right", "keyboard"] {
        let (mut plane, _log) = plane(true);
        plane.wm.config_mut().links.path_click = bilterm::config::links::PathClick::Open;
        cd(&mut plane.wm, dir.path());
        print(&mut plane.wm, line);
        match how {
            "left" => click(&mut plane.wm, MouseButton::Left, "a:12"),
            "right" => {
                click(&mut plane.wm, MouseButton::Right, "a:12");
                enter(&mut plane.wm);
            }
            _ => {
                let (column, row) = find(&plane.wm, "a:12");
                let (left, top) = find(&plane.wm, "File ");
                assert_eq!(row, top);
                let pane = plane.wm.active_pane_mut();
                // The printed line is the fourth row of the pane.
                pane.copy_mode_mut().cursor_row = 3;
                pane.copy_mode_mut().cursor_col = column - left + 1;
                colon(&mut plane.wm, ":link-menu").unwrap();
                colon(&mut plane.wm, ":link-menu pick 1").unwrap();
            }
        }
        assert_eq!(command_argv(&mut plane.wm), expected, "{how}");
    }
}

#[test]
fn open_path_and_link_menu_resolve_against_the_same_pane() {
    let (workspace, quick) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let in_workspace = write(workspace.path(), "f.txt", "w\n").display().to_string();
    let in_quick = write(quick.path(), "f.txt", "q\n").display().to_string();
    let both = || {
        let (mut plane, log) = plane(true);
        cd(&mut plane.wm, workspace.path());
        plane.wm.toggle_quick_terminal();
        cd(&mut plane.wm, quick.path());
        (plane, log)
    };
    let menu_path = |wm: &WindowManager| match &wm.link_menu().expect("menu").target {
        bilterm::links::LinkTarget::Path { raw, .. } => raw.clone(),
        other => panic!("{other:?}"),
    };

    // A person: the quick terminal has the keyboard.
    let (mut p, _log) = both();
    colon(&mut p.wm, ":link-menu f.txt").unwrap();
    assert_eq!(menu_path(&p.wm), in_quick);
    colon(&mut p.wm, ":link-menu close").unwrap();
    colon(&mut p.wm, ":open-path f.txt copy").unwrap();
    assert_eq!(p.wm.quick_terminal().pane.prompt().yank_buffer, in_quick);
    colon(&mut p.wm, ":open-path f.txt").unwrap();
    assert_eq!(command_argv(&mut p.wm).last(), Some(&in_quick));

    // An API caller who may not write to the quick terminal stays in the workspace.
    let (mut p, _log) = both();
    rpc(&mut p, ":link-menu f.txt").unwrap();
    assert_eq!(menu_path(&p.wm), in_workspace);
    rpc(&mut p, ":open-path f.txt insert").unwrap();
    assert!(p.wm.quick_terminal().pane.prompt().text().is_empty());
    let got = argv(&rpc(&mut p, ":open-path f.txt").unwrap()).expect("argv");
    assert_eq!(got.last(), Some(&in_workspace));
}

#[test]
fn replacing_the_session_or_removing_the_pane_closes_the_link_menu() {
    for name in [None, Some("other")] {
        let (mut plane, _log) = plane(true);
        colon(&mut plane.wm, ":link-menu https://x.example/").unwrap();
        match name {
            Some(n) => drop(plane.wm.create_new_session(Some(n), false).unwrap()),
            None => drop(plane.wm.create_new_session(Some("blank"), true).unwrap()),
        }
        assert!(plane.wm.link_menu().is_none(), "{name:?}");
    }
    let (mut plane, _log) = plane(true);
    colon(&mut plane.wm, ":split").unwrap();
    colon(&mut plane.wm, ":link-menu https://x.example/").unwrap();
    let source = plane.wm.link_menu().expect("menu").pane;
    assert!(plane.wm.remove_pane(source));
    assert!(plane.wm.link_menu().is_none());
}

#[test]
fn switching_the_session_or_moving_the_pane_closes_the_link_menu() {
    for how in ["switch", "move"] {
        let (mut plane, _log) = plane(true);
        let first = plane.wm.config().history_session.clone();
        plane.wm.create_new_session(Some("other"), false).unwrap();
        plane.wm.switch_to_session_preserving_panes(&first).unwrap();
        colon(&mut plane.wm, ":split").unwrap();
        colon(&mut plane.wm, ":link-menu https://x.example/").unwrap();
        let source = plane.wm.link_menu().expect("menu").pane;
        if how == "switch" {
            plane.wm.switch_to_session_preserving_panes("other").unwrap();
        } else {
            plane.wm.move_window_to_session(Some(source), "other", false).unwrap();
        }
        assert!(plane.wm.link_menu().is_none(), "{how}");
    }
}

#[test]
fn a_file_url_naming_a_hidden_character_is_not_opened() {
    let dir = tempfile::tempdir().unwrap();
    let plain = write(dir.path(), "plain.txt", "x\n");
    let hidden = write(dir.path(), "a\u{202e}fdp.txt", "x\n");
    for (file, opens) in [(&plain, true), (&hidden, false)] {
        let url = bilterm::links::fileurl::file_url_for(file);
        for surface in ["open-url", "left click"] {
            let (mut plane, log) = plane(true);
            if surface == "open-url" {
                colon(&mut plane.wm, &format!(":open-url {url}")).unwrap();
            } else {
                print(&mut plane.wm, &url);
                click(&mut plane.wm, MouseButton::Left, "file://");
            }
            assert_eq!(log.lock().unwrap().len(), usize::from(opens), "{surface} {url}");
            if !opens {
                assert!(status(&plane.wm).contains("invisible or direction-changing"), "{surface}: {}", status(&plane.wm));
            }
        }
    }
}

#[test]
fn a_url_with_a_raw_hidden_character_is_not_opened() {
    for c in ['\u{200b}', '\u{202e}', '\u{2028}', '\u{e0041}'] {
        let (mut plane, log) = plane(true);
        // Not a colon command: its parser splits at U+2028, which is white space.
        plane.wm.apply(Action::OpenUrl { url: Some(format!("https://x.example/a{c}b")), browser: None }).unwrap();
        assert!(log.lock().unwrap().is_empty(), "{c:?}: {:?}", log.lock().unwrap());
        assert!(status(&plane.wm).contains("invisible or direction-changing"), "{c:?}: {}", status(&plane.wm));
    }
}

#[test]
fn invisible_and_direction_changing_characters_are_refused_for_every_verb() {
    let dir = tempfile::tempdir().unwrap();
    let (mut plane, _log) = plane(true);
    for c in ['\u{061c}', '\u{200b}', '\u{200f}', '\u{2028}', '\u{2029}', '\u{202a}', '\u{202e}', '\u{2060}', '\u{2069}', '\u{feff}', '\u{e0041}'] {
        // The file exists: only the character refusal can keep it from being opened.
        let path = write(dir.path(), &format!("a{c}b"), "x\n").display().to_string();
        for verb in ["default", "editor", "pager", "app", "reveal", "here", "copy", "insert"] {
            let action = parse_colon_command(&format!(":open-path {path} {verb}")).unwrap().unwrap();
            let e = plane.wm.apply_automation(action, None).unwrap_err();
            assert!(e.contains("invisible or direction-changing"), "{c:?} {verb}: {e}");
        }
        colon(&mut plane.wm, &format!(":link-menu {path}")).unwrap();
        assert!(plane.wm.link_menu().is_none(), "{c:?}");
        assert!(status(&plane.wm).contains("invisible or direction-changing"), "{c:?}: {}", status(&plane.wm));
    }
    assert!(plane.wm.active_pane().prompt().text().is_empty());
    assert!(plane.wm.active_pane().prompt().yank_buffer.is_empty());
}

#[test]
fn a_batch_editor_is_not_given_a_name_that_cmd_would_read() {
    let dir = tempfile::tempdir().unwrap();
    for editor in ["cmd /c x.cmd", "cmd.exe /c ed", "wrap x.BAT", "ed.cmd"] {
        for name in ["a&b.txt", "a;b.txt", "a,b.txt", "a=b.txt"] {
            let file = write(dir.path(), name, "x\n");
            let (mut plane, _log) = plane(true);
            plane.wm.config_mut().links.editor = editor.into();
            let before = plane.wm.pane_count();
            let e = rpc(&mut plane, &format!(":open-path {} editor", file.display())).expect_err(editor);
            assert!(e.contains("batch"), "{editor} {name}: {e}");
            assert_eq!(plane.wm.pane_count(), before);
        }
    }
    // The file being opened does not make an ordinary editor a batch program.
    let file = write(dir.path(), "a;b.cmd", "x\n");
    let (mut plane, _log) = plane(true);
    rpc(&mut plane, &format!(":open-path {} editor", file.display())).unwrap();
}

#[test]
fn a_remote_ssh_pane_offers_remote_open_and_never_inspects_the_local_file() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "a.txt", "x\n");
    let local = bilterm::links::path::canonical(dir.path()).unwrap().display().to_string();
    for surface in ["right click", "link-menu", "open-path"] {
        let (mut plane, log) = plane(true);
        cd(&mut plane.wm, dir.path());
        plane.wm.active_pane_mut().set_remote_target(Some("u@box".into()));
        print(&mut plane.wm, "./a.txt:3");
        let before = plane.wm.pane_count();
        match surface {
            "right click" => click(&mut plane.wm, MouseButton::Right, "./a.txt:3"),
            "link-menu" => colon(&mut plane.wm, ":link-menu ./a.txt:3").unwrap(),
            _ => {
                let opened = rpc(&mut plane, ":open-path ./a.txt:3").unwrap();
                let got = argv(&opened).expect("ssh argv");
                assert_eq!(got.first().map(String::as_str), Some("ssh"), "{got:?}");
                assert_eq!(got.last().map(String::as_str), Some("'vim' '+3' './a.txt'"), "{got:?}");
                assert!(!opened.to_json_string().contains(&local), "{opened:?}");
                assert_eq!(plane.wm.pane_count(), before + 1, "{surface}");
                let e = rpc(&mut plane, ":open-path ./a.txt:3 app").expect_err("app refused");
                assert!(e.contains("remote") && !e.contains(&local), "{e}");
                let copied = rpc(&mut plane, ":open-path ./a.txt copy").unwrap().to_json_string();
                assert!(!copied.contains(&local), "{copied}");
            }
        }
        if surface != "open-path" {
            let menu = plane.wm.link_menu().expect(surface);
            assert_eq!(
                menu.items,
                [
                    LinkMenuItem::Path(OpenHow::Editor),
                    LinkMenuItem::Path(OpenHow::Pager),
                    LinkMenuItem::Copy,
                    LinkMenuItem::Path(OpenHow::Insert),
                ],
                "{surface}"
            );
            assert!(menu.note.as_deref().is_some_and(|n| n.contains("(not checked)")), "{:?}", menu.note);
            assert!(!format!("{menu:?}").contains(&local), "{menu:?}");
            assert_eq!(plane.wm.pane_count(), before, "{surface}");
        }
        assert!(!status(&plane.wm).contains(&local));
        assert!(log.lock().unwrap().is_empty());
    }
}

#[test]
fn a_relative_path_opens_the_same_editor_argv_on_every_surface() {
    let dir = tempfile::tempdir().unwrap();
    let file = write(dir.path(), "a.txt", "1\n2\n3\n").display().to_string();
    for surface in ["right click", "link-menu", "open-path", "rpc", "mcp"] {
        let (mut plane, log) = plane(true);
        cd(&mut plane.wm, dir.path());
        let got = match surface {
            "right click" => {
                print(&mut plane.wm, "./a.txt:3");
                click(&mut plane.wm, MouseButton::Right, "./a.txt:3");
                enter(&mut plane.wm);
                command_argv(&mut plane.wm)
            }
            "link-menu" => {
                colon(&mut plane.wm, ":link-menu ./a.txt:3").unwrap();
                colon(&mut plane.wm, ":link-menu pick 1").unwrap();
                command_argv(&mut plane.wm)
            }
            "open-path" => {
                colon(&mut plane.wm, ":open-path ./a.txt:3").unwrap();
                command_argv(&mut plane.wm)
            }
            "rpc" => argv(&rpc(&mut plane, ":open-path ./a.txt:3").unwrap()).expect("argv"),
            _ => argv(&JsonValue::parse(&mcp(&mut plane, ":open-path ./a.txt:3").unwrap()).expect("json")).expect("argv"),
        };
        assert_eq!(got, ["vim", "+3", file.as_str()], "{surface}");
        assert!(log.lock().unwrap().is_empty());
    }
}

#[test]
fn a_launchable_file_reaches_no_launcher_from_a_menu_row_or_a_click() {
    let dir = tempfile::tempdir().unwrap();
    let file = write(dir.path(), "x.desktop", "[Desktop Entry]\n").display().to_string();
    for row in 0..5 {
        let (mut plane, log) = plane(true);
        print(&mut plane.wm, &file);
        click(&mut plane.wm, MouseButton::Right, &file);
        assert!(plane.wm.link_menu().is_some());
        colon(&mut plane.wm, &format!(":link-menu pick {}", row + 1)).unwrap();
        assert!(log.lock().unwrap().is_empty(), "row {row}: {:?}", log.lock().unwrap());
    }
    let (mut plane, log) = plane(true);
    plane.wm.config_mut().links.path_click = bilterm::config::links::PathClick::Open;
    print(&mut plane.wm, &file);
    click(&mut plane.wm, MouseButton::Left, &file);
    assert_eq!(command_argv(&mut plane.wm), ["vim", file.as_str()]);
    assert!(log.lock().unwrap().is_empty());
}

// --- hints mode and copying a named target (`LINK-03`) ---

/// Label and link target of every hint shown, with the mode.
fn hint_state(wm: &WindowManager) -> String {
    let h = wm.active_pane().hints_mode();
    let hints: Vec<_> = h.hints.iter().map(|x| (&x.label, &x.link)).collect();
    format!("{} {:?} {hints:?}", h.active, h.mode)
}

#[test]
fn hints_commands_reach_the_same_state_from_the_key_colon_rpc_and_mcp() {
    for (cmd, keys) in [(":hints", 0), (":hints insert", 1), (":hints open", 0)] {
        let mut seen = Vec::new();
        for surface in ["key", "colon", "rpc", "mcp"] {
            let (mut plane, _log) = plane(true);
            print(&mut plane.wm, "https://x.example/ d974c7f");
            match surface {
                "key" => {
                    handle_wm_key_event(&mut plane.wm, KeyEvent::new(KeyCode::F(3), KeyModifiers::NONE)).unwrap();
                    for _ in 0..keys {
                        handle_wm_key_event(&mut plane.wm, KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)).unwrap();
                    }
                }
                "colon" => colon(&mut plane.wm, cmd).unwrap(),
                "rpc" => drop(rpc(&mut plane, cmd).unwrap()),
                _ => drop(mcp(&mut plane, cmd).unwrap()),
            }
            seen.push((surface, hint_state(&plane.wm)));
        }
        for (surface, state) in &seen {
            assert_eq!(state, &seen[0].1, "{cmd} {surface}");
        }
        assert!(seen[0].1.starts_with("true"), "{cmd}: {}", seen[0].1);
    }
}

#[test]
fn a_hint_label_and_link_menu_copy_yank_the_same_text_on_every_surface() {
    let dir = tempfile::tempdir().unwrap();
    let file = write(dir.path(), "a.txt", "x\n").display().to_string();
    for (target, want) in [(format!("{file}:1"), file.clone()), ("https://x.example/".to_string(), "https://x.example/".to_string())] {
        for surface in ["shift+label", "colon", "rpc", "mcp"] {
            let (mut plane, log) = plane(true);
            print(&mut plane.wm, &target);
            let cmd = format!(":link-menu copy {target}");
            match surface {
                "shift+label" => {
                    colon(&mut plane.wm, ":hints").unwrap();
                    handle_wm_key_event(&mut plane.wm, KeyEvent::new(KeyCode::Char('A'), KeyModifiers::SHIFT)).unwrap();
                }
                "colon" => colon(&mut plane.wm, &cmd).unwrap(),
                "rpc" => drop(rpc(&mut plane, &cmd).unwrap()),
                _ => drop(mcp(&mut plane, &cmd).unwrap()),
            }
            assert_eq!(plane.wm.active_pane().prompt().yank_buffer, want, "{surface} {target}");
            assert!(plane.wm.link_menu().is_none() && log.lock().unwrap().is_empty(), "{surface}");
        }
    }
}

#[test]
fn completion_and_the_palette_list_the_hints_and_copy_forms() {
    let hints = bilterm::command_registry::lookup(":hints").expect(":hints");
    assert_eq!(hints.subargs, ["open", "insert"]);
    for form in [":hints open", ":hints insert"] {
        assert!(hints.examples.contains(&form), "{form}: {:?}", hints.examples);
    }
    let menu = bilterm::command_registry::lookup(":link-menu").expect(":link-menu");
    assert!(menu.subargs.contains(&"copy"));
    assert!(menu.examples.contains(&":link-menu copy "), "{:?}", menu.examples);
}
