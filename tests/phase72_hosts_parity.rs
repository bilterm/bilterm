//! Phase 72 (`UNI-R01`): cross-host control parity matrix.
//!
//! Every Phase 72 capability (one-host call, `@tag` fan-out, async ticket, host selectors, the
//! errors and the write gate) against its surfaces:
//!
//! * Command: colon `:hosts call|result`, palette, help, CLI `ctl --on` / `pane|agent --on`
//!   (`say --on` lowers to `ctl speech.say`; `tests/hosts_on_e2e.rs` runs it with the binary).
//! * API: RPC `hosts.call` / `hosts.result` / `on` / host selectors, MCP `bilterm_colon_command`
//!   and `on` on MCP tools.
//! * Mouse and Keys: the recorded exception, asserted by name below until Phase 79.
//!
//! Headless workspaces only: the link `box` (tag `gpu`) points at a program that does not exist,
//! so every call that reaches the link layer fails with the link's own error. No ssh, no PTY
//! round trips.

use std::sync::Once;
use std::time::{Duration, Instant};

use bilterm::action::Action;
use bilterm::api::{AutomationControlPlane, JsonValue};
use bilterm::cli::{CliEnv, on_flag, parse as cli_parse};
use bilterm::colon_command::parse_colon_command;
use bilterm::hosts::{HOSTS_COMMAND_ENV, HostsOp, LinkConfig};
use bilterm::input::keymap::{DEFAULT_GLOBAL_BINDINGS, DEFAULT_LEADER_BINDINGS, DEFAULT_PANE_BINDINGS};
use bilterm::input::{handle_wm_key_event, handle_wm_mouse_event};
use bilterm::remote::RemoteHostProfile;
use bilterm::thin::transport::RemoteOpts;
use bilterm::ui::drawer::navigator::{navigator_fold_marker_cells, navigator_row_at};
use bilterm::ui::modals::{HELP_LINES, PALETTE_CATALOG, menubar_category_item_count, menubar_item_command};
use bilterm::ui::shell::ShellLayout;
use bilterm::wm::keyboard_focus::KeyboardOwner;
use bilterm::wm::{DrawerRowKind, WindowManager};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

const AREA: Rect = Rect { x: 0, y: 0, width: 160, height: 44 };
/// How every surface's failure reads when it reached the down link `box`.
const LINK_ERROR: &str = "host link 'box' is";
const ONE_CALL: &str = ":hosts call box workspace.status {}";

// ---------------------------------------------------------------- fixture

/// Must run first in every test: the only environment writes of this binary, before any runtime
/// or link exists.
fn isolate() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let root = std::env::temp_dir().join(format!("bt72-parity-{}", std::process::id()));
        let _ = std::fs::create_dir_all(root.join("home"));
        // SAFETY: every test calls `isolate` before it starts a thread or reads the environment.
        unsafe {
            std::env::set_var("XDG_STATE_HOME", root.join("state"));
            std::env::set_var("XDG_CONFIG_HOME", root.join("config"));
            std::env::set_var("XDG_DATA_HOME", root.join("data"));
            std::env::set_var("HOME", root.join("home"));
            std::env::set_var(HOSTS_COMMAND_ENV, "/nonexistent/bilterm-phase72-parity {dest}");
        }
    });
}

/// The plane (dropped first) and the runtime its link runs on.
struct Linked {
    p: AutomationControlPlane,
    _rt: tokio::runtime::Runtime,
}

fn linked() -> Linked {
    isolate();
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let mut p = AutomationControlPlane::new_headless(AREA.height, AREA.width);
    p.wm.config_mut().api.allow_config_write = true;
    let mut profile = RemoteHostProfile::new("box", "box");
    profile.tags = vec!["gpu".into()];
    p.wm.config_mut().remotes.insert("box".into(), profile);
    {
        let _enter = rt.enter();
        p.wm.host_links_mut().connect("box", "box", RemoteOpts::default(), LinkConfig::default()).unwrap();
    }
    let end = Instant::now() + Duration::from_secs(20);
    while p.wm.host_links().snapshots()[0].state == "connecting" {
        assert!(Instant::now() < end, "link never left 'connecting'");
        std::thread::sleep(Duration::from_millis(10));
    }
    Linked { p, _rt: rt }
}

fn rpc(p: &mut AutomationControlPlane, method: &str, params: &str) -> JsonValue {
    let line = format!("{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"{method}\",\"params\":{params}}}");
    JsonValue::parse(&p.handle_jsonrpc_line(&line)).expect("JSON reply")
}

fn command(p: &mut AutomationControlPlane, line: &str) -> JsonValue {
    let params = JsonValue::obj([("command", JsonValue::String(line.to_string()))]).to_json_string();
    rpc(p, "wm.command", &params)
}

fn mcp(p: &mut AutomationControlPlane, tool: &str, arguments: &str) -> String {
    let line = format!("{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{{\"name\":\"{tool}\",\"arguments\":{arguments}}}}}");
    p.handle_mcp_line(&line).expect("MCP reply")
}

fn mcp_colon(p: &mut AutomationControlPlane, line: &str) -> String {
    let args = JsonValue::obj([("command", JsonValue::String(line.to_string()))]).to_json_string();
    mcp(p, "bilterm_colon_command", &args)
}

fn argv(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| (*w).to_string()).collect()
}

/// `bilterm ctl <words>`, lowered the way `main` does it.
fn ctl(p: &mut AutomationControlPlane, words: &[&str]) -> JsonValue {
    let mut rest = argv(words);
    let on = on_flag::take_on(&mut rest).unwrap().expect("--on");
    let (_, method, mut params) = bilterm::api::parse_ctl_args(&rest, "unix:/unused");
    on_flag::inject_on(&mut params, &on).unwrap();
    rpc(p, &method, &params.to_json_string())
}

/// `bilterm pane|agent ... --on X`.
fn cli(p: &mut AutomationControlPlane, words: &[&str]) -> JsonValue {
    let call = cli_parse(&argv(words), &CliEnv::default()).unwrap_or_else(|_| panic!("{words:?} parses"));
    rpc(p, &call.method, &call.params.to_json_string())
}

fn error(v: &JsonValue) -> String {
    v.get("error")
        .and_then(|e| e.get("message"))
        .and_then(JsonValue::as_str)
        .unwrap_or_else(|| panic!("expected an error: {}", v.to_json_string()))
        .to_string()
}

fn result(v: &JsonValue) -> &JsonValue {
    v.get("result").unwrap_or_else(|| panic!("expected a result: {}", v.to_json_string()))
}

// ---------------------------------------------------------------- one host

#[test]
fn one_host_call_matches_on_every_command_and_api_surface() {
    let mut l = linked();
    let p = &mut l.p;

    let canonical = error(&rpc(p, "hosts.call", r#"{"name":"box","method":"workspace.status"}"#));
    assert!(canonical.starts_with("hosts call box workspace.status: ") && canonical.contains(LINK_ERROR), "{canonical}");
    // The link's state and last error move with its backoff; the call they belong to does not.
    let oracle = &canonical[..canonical.find(LINK_ERROR).unwrap() + LINK_ERROR.len()];

    let action = parse_colon_command(ONE_CALL).expect("parses").expect("valid");
    let want = Action::Hosts(HostsOp::Call { name: "box".into(), method: "workspace.status".into(), params: "{}".into(), async_call: false });
    assert_eq!(action, want);
    let Action::Hosts(op) = &action else { unreachable!() };
    assert_eq!(parse_colon_command(&op.colon_form()).unwrap().unwrap(), want);

    let rows = [
        ("wm.command", command(p, ONE_CALL).to_json_string()),
        ("RPC on", rpc(p, "workspace.status", r#"{"on":"box"}"#).to_json_string()),
        ("MCP colon", mcp_colon(p, ONE_CALL)),
        ("MCP on", mcp(p, "bilterm_workspace_status", r#"{"on":"box"}"#)),
        ("CLI ctl --on", ctl(p, &["--on", "box", "workspace.status"]).to_json_string()),
    ];
    for (surface, out) in rows {
        assert!(out.contains(oracle), "{surface}: {out}");
    }
    let out = error(&cli(p, &["pane", "list", "--on", "box"]));
    assert!(out.starts_with("hosts call box pane.list: ") && out.contains(LINK_ERROR), "CLI pane list --on: {out}");

    for prefix in [":hosts call ", ":hosts call --async ", ":hosts result "] {
        assert!(PALETTE_CATALOG.iter().any(|row| row.0 == prefix), "palette row {prefix:?}");
    }
    assert!(HELP_LINES.iter().any(|(k, _)| k.starts_with(":hosts") && k.contains("call [--async]") && k.contains("result <ticket>")));
}

// ---------------------------------------------------------------- async, tag, selectors

/// Polls until the reply says `done`; returns the per-host `results`.
fn finished(mut poll: impl FnMut() -> JsonValue) -> String {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let v = poll();
        let r = result(&v);
        // `wm.command` wraps the op's data.
        let r = r.get("data").unwrap_or(r);
        if r.get("state").and_then(JsonValue::as_str) == Some("done") {
            return r.get("results").expect("results").to_json_string();
        }
        assert!(Instant::now() < end, "never done: {}", v.to_json_string());
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn ticket(v: &JsonValue) -> String {
    let r = result(v);
    let r = r.get("data").unwrap_or(r);
    assert_eq!(r.get("hosts").map(JsonValue::to_json_string).as_deref(), Some("[\"box\"]"), "{}", v.to_json_string());
    r.get("ticket").and_then(JsonValue::as_str).expect("ticket").to_string()
}

/// One entry, `box`, failed with the link error.
fn assert_box_failed(results: &str, surface: &str) {
    let v = JsonValue::parse(results).expect("results JSON");
    let entries = v.as_array().unwrap_or_else(|| panic!("{surface}: {results}"));
    assert_eq!(entries.len(), 1, "{surface}: {results}");
    assert_eq!(entries[0].get("host").and_then(JsonValue::as_str), Some("box"), "{surface}");
    assert_eq!(entries[0].get("ok").and_then(JsonValue::as_bool), Some(false), "{surface}");
    assert!(entries[0].get("error").and_then(JsonValue::as_str).is_some_and(|e| e.contains(LINK_ERROR)), "{surface}: {results}");
}

#[test]
fn async_ticket_matches_on_colon_and_rpc() {
    let mut l = linked();
    let p = &mut l.p;
    let colon = ticket(&command(p, ":hosts call --async box workspace.status"));
    let api = ticket(&rpc(p, "hosts.call", r#"{"name":"box","method":"workspace.status","async":true}"#));

    let by_colon = finished(|| command(p, &format!(":hosts result {colon}")));
    let by_rpc = finished(|| rpc(p, "hosts.result", &format!("{{\"ticket\":\"{api}\"}}")));
    assert_box_failed(&by_colon, ":hosts result");
    assert_box_failed(&by_rpc, "hosts.result");
}

#[test]
fn tag_fan_out_matches_on_every_surface() {
    let mut l = linked();
    let p = &mut l.p;
    let rows = [
        ("RPC on", rpc(p, "workspace.status", r#"{"on":"@gpu"}"#)),
        ("RPC hosts.call", rpc(p, "hosts.call", r#"{"name":"@gpu","method":"workspace.status"}"#)),
        ("wm.command", command(p, ":hosts call @gpu workspace.status")),
        ("CLI ctl", ctl(p, &["--on", "@gpu", "workspace.status"])),
        ("CLI pane list", cli(p, &["pane", "list", "--on", "@gpu"])),
        ("CLI agent list", cli(p, &["agent", "list", "--on", "@gpu"])),
        ("selector", rpc(p, "pane.read", r#"{"selector":"@gpu:p1"}"#)),
    ];
    for (surface, v) in rows {
        // A partial failure is a result, not an error.
        let r = result(&v);
        let r = r.get("data").unwrap_or(r);
        let results = r.get("results").unwrap_or_else(|| panic!("{surface}: {}", v.to_json_string()));
        assert_box_failed(&results.to_json_string(), surface);
    }
    // MCP wraps the same reply in a text block.
    let out = mcp(p, "bilterm_workspace_status", r#"{"on":"@gpu"}"#);
    for part in ["results", "box", LINK_ERROR] {
        assert!(out.contains(part), "MCP on: {out}");
    }
    assert!(!out.contains("\"isError\":true"), "MCP on: {out}");
    // Documented limit: `agent wait` takes one host.
    assert!(cli_parse(&argv(&["agent", "wait", "p1", "--on", "@gpu"]), &CliEnv::default()).is_err());
}

#[test]
fn host_selector_matches_on() {
    let mut l = linked();
    let p = &mut l.p;
    let selector = error(&rpc(p, "pane.read", r#"{"selector":"box:p1"}"#));
    let on = error(&rpc(p, "pane.read", r#"{"on":"box","selector":"p1"}"#));
    let call = "hosts call box pane.read: host link 'box' is";
    assert!(selector.starts_with(call), "{selector}");
    assert!(on.starts_with(call), "{on}");
}

// ---------------------------------------------------------------- errors and the gate

#[test]
fn unknown_host_and_empty_tag_errors() {
    let mut l = linked();
    let p = &mut l.p;
    assert_eq!(error(&rpc(p, "workspace.status", r#"{"on":"ghost"}"#)), "no host link named ghost (see :hosts list)");
    assert!(error(&rpc(p, "hosts.call", r#"{"name":"ghost","method":"workspace.status"}"#)).contains("ghost"));

    // Owner decision (2026-12-24): an empty match is reported as an error, never as an empty
    // `results` array, so a mistyped tag cannot look like success.
    let rows = [
        ("RPC on", rpc(p, "workspace.status", r#"{"on":"@none"}"#).to_json_string()),
        ("RPC hosts.call", rpc(p, "hosts.call", r#"{"name":"@none","method":"workspace.status"}"#).to_json_string()),
        ("wm.command", command(p, ":hosts call @none workspace.status").to_json_string()),
        ("MCP on", mcp(p, "bilterm_workspace_status", r#"{"on":"@none"}"#)),
    ];
    for (surface, out) in rows {
        assert!(out.contains("no host links tagged @none"), "{surface}: {out}");
        assert!(!out.contains("results"), "{surface}: {out}");
    }

    // A selector with a tag no link carries is a local selector by documented precedence.
    let mut bare = AutomationControlPlane::new_headless(AREA.height, AREA.width);
    let params = r#"{"selector":"@none:p1"}"#;
    assert_eq!(rpc(p, "pane.read", params).to_json_string(), rpc(&mut bare, "pane.read", params).to_json_string());
}

#[test]
fn write_gate_shuts_every_forwarding_surface() {
    let mut l = linked();
    let p = &mut l.p;
    p.wm.config_mut().api.allow_config_write = false;
    let rows = [
        ("on host", rpc(p, "workspace.status", r#"{"on":"box"}"#).to_json_string()),
        ("on tag", rpc(p, "workspace.status", r#"{"on":"@gpu"}"#).to_json_string()),
        ("hosts.call", rpc(p, "hosts.call", r#"{"name":"box","method":"workspace.status"}"#).to_json_string()),
        ("hosts.call async", rpc(p, "hosts.call", r#"{"name":"box","method":"workspace.status","async":true}"#).to_json_string()),
        ("selector", rpc(p, "pane.read", r#"{"selector":"box:p1"}"#).to_json_string()),
        ("wm.command", command(p, ONE_CALL).to_json_string()),
        ("MCP colon", mcp_colon(p, ONE_CALL)),
        ("MCP on", mcp(p, "bilterm_workspace_status", r#"{"on":"box"}"#)),
    ];
    for (surface, out) in rows {
        assert!(out.contains("allow_config_write"), "{surface}: {out}");
        assert!(!out.contains(LINK_ERROR), "{surface} reached the link: {out}");
    }
    assert!(result(&rpc(p, "hosts.list", "{}")).get("hosts").is_some());
    let out = error(&rpc(p, "hosts.result", r#"{"ticket":"00"}"#));
    assert!(out.contains("unknown or expired ticket") && !out.contains("allow_config_write"), "{out}");
}

// ---------------------------------------------------------------- the recorded exception

const RETIRE: &str = "if Phase 79 added the host-row 'Open here' action, delete the Mouse/Keys entry from 72-VERIFICATION.md \
                      `uniformity_exceptions` and replace this test with parity rows";

fn run_colon(wm: &mut WindowManager, line: &str) {
    wm.apply(parse_colon_command(line).expect("parses").expect("valid")).unwrap();
}

fn click(wm: &mut WindowManager, column: u16, row: u16) {
    let ev = MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column, row, modifiers: KeyModifiers::NONE };
    handle_wm_mouse_event(wm, ev, AREA).unwrap();
}

/// 72-VERIFICATION.md `uniformity_exceptions`, word for word:
///
/// "Mouse and Keys: cross-host calls (`hosts.call`, `--on`, `on`, host selectors) have no mouse or
/// key path. Host, remote-session and remote-pane rows in the drawer stay view-only and show a
/// status message that names the `:hosts` command. Reason: Phase 72.2 is reworking drawer row
/// clicks, and Phase 79 already requires a mouse and key action ('Open here') on the same rows; an
/// interim action would be built twice. Accepted by owner 2026-12-24. Expires with Phase 79."
#[test]
fn uniformity_exception_mouse_and_keys_until_phase_79() {
    let mut l = linked();
    let wm = &mut l.p.wm;

    let bound = DEFAULT_LEADER_BINDINGS
        .iter()
        .map(|(_, a)| a)
        .chain(DEFAULT_GLOBAL_BINDINGS.iter().map(|(_, _, a)| a))
        .chain(DEFAULT_PANE_BINDINGS.iter().map(|(_, _, a)| a))
        .any(|a| matches!(a, Action::Hosts(_)));
    assert!(!bound, "a default key binding runs a host op: {RETIRE}");
    let in_menu = (0..12)
        .flat_map(|c| (0..menubar_category_item_count(c).min(48)).map(move |i| (c, i)))
        .any(|(c, i)| menubar_item_command(c, i).is_some_and(|cmd| cmd.starts_with(":hosts call")));
    assert!(!in_menu, "a top-menu item runs a host call: {RETIRE}");

    run_colon(wm, ":set drawer.style navigator");
    run_colon(wm, ":drawer right");
    run_colon(wm, ":drawer fixed");
    wm.resize_all(AREA).unwrap();
    run_colon(wm, ":drawer focus");
    assert_eq!(wm.keyboard_owner(), KeyboardOwner::Drawer);
    let host_row = |wm: &WindowManager| {
        wm.drawer_rows()
            .iter()
            .position(|r| matches!(&r.kind, DrawerRowKind::HostLink(n) if n == "box"))
            .expect("a drawer row for host link 'box'")
    };
    let state = |wm: &WindowManager| (wm.active_pane_id(), wm.pane_count(), wm.config().history_session.clone());
    let before = state(wm);
    let view_only = |wm: &mut WindowManager, gesture: &str| {
        let msg = wm.active_pane_mut().status_message().map(str::to_string).unwrap_or_default();
        assert!(msg.contains(":hosts") && msg.contains("box"), "{gesture}: status {msg:?}; {RETIRE}");
        assert!(!msg.contains(LINK_ERROR), "{gesture} reached the link: {msg:?}; {RETIRE}");
        assert_eq!(state(wm), before, "{gesture} changed the pane or session: {RETIRE}");
        wm.active_pane_mut().set_status_message(None);
    };

    // Enter on the selected row.
    for _ in 0..wm.drawer_rows().len() {
        if wm.drawer().selected_index == host_row(wm) {
            break;
        }
        handle_wm_key_event(wm, KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)).unwrap();
    }
    assert_eq!(wm.drawer().selected_index, host_row(wm), "arrows reach the host row");
    wm.active_pane_mut().set_status_message(None);
    handle_wm_key_event(wm, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)).unwrap();
    view_only(wm, "Enter");

    // Left click on the row.
    let ws = ShellLayout::compute(AREA, wm.config(), wm.pane_count()).workspace;
    let dr = wm.drawer_rect(ws).expect("drawer on screen");
    let index = host_row(wm);
    let markers = navigator_fold_marker_cells(wm, ws);
    let cell = (dr.y..dr.bottom())
        .flat_map(|y| (dr.x + 6..dr.right().saturating_sub(8)).map(move |x| (x, y)))
        .find(|&(x, y)| navigator_row_at(wm, ws, x, y) == Some(index) && !markers.iter().any(|m| m.x == x && m.y == y))
        .expect("the host row is on screen");
    click(wm, cell.0, cell.1);
    view_only(wm, "click");

    // Remote-session and remote-pane rows share the same arm of `drawer_activate_selected`; they
    // only exist with a heartbeat from a live remote, so they are not faked here.
}
