//! Hints mode opens links (`LINK-03`): entry and keys through the `WindowManager`, under the link
//! menu's existence rule and write gate. No real program is started: the managers are headless.

use std::path::{Path, PathBuf};

use ratatui::layout::Rect;

use bilterm::action::Action;
use bilterm::api::{AutomationControlPlane, JsonValue};
use bilterm::colon_command::parse_colon_command;
use bilterm::config::links::HintsDefault;
use bilterm::pane::HintsMode;
use bilterm::wm::WindowManager;

const W: u16 = 200;
const H: u16 = 40;

fn plane(write_gate: bool) -> AutomationControlPlane {
    let mut plane = AutomationControlPlane::new_headless(H, W);
    plane.wm.config_mut().api.allow_config_write = write_gate;
    plane.wm.resize_all(Rect::new(0, 0, W, H)).unwrap();
    plane
}

fn write(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, "1\n2\n3\n").unwrap();
    bilterm::links::path::canonical(&p).unwrap()
}

fn print(wm: &mut WindowManager, text: &str) {
    wm.active_pane_mut().process_pty_output(format!("\r\n\r\n\r\n{text}\r\n").as_bytes());
}

fn colon(wm: &mut WindowManager, cmd: &str) -> Result<(), String> {
    let action = parse_colon_command(cmd).expect("a colon command")?;
    wm.apply(action).map(|_| ()).map_err(|e| e.to_string())
}

fn request(plane: &mut AutomationControlPlane, method: &str, key: &str, value: JsonValue) {
    let line = JsonValue::obj(vec![
        ("jsonrpc", JsonValue::String("2.0".into())),
        ("id", JsonValue::Number(1)),
        ("method", JsonValue::String(method.into())),
        ("params", JsonValue::obj(vec![(key, value)])),
    ])
    .to_json_string();
    let reply = plane.handle_jsonrpc_line(&line);
    assert!(JsonValue::parse(&reply).expect("json").get("error").is_none(), "{reply}");
}

fn rpc(plane: &mut AutomationControlPlane, cmd: &str) {
    request(plane, "wm.command", "command", JsonValue::String(cmd.into()));
}

/// `(text, is a link)` for every hint on the active pane.
fn links(wm: &WindowManager) -> Vec<(String, bool)> {
    wm.active_pane().hints_mode().hints.iter().map(|h| (h.text.clone(), h.link.is_some())).collect()
}

#[test]
fn an_api_caller_without_the_write_gate_cannot_tell_a_missing_path_from_an_existing_one() {
    let dir = tempfile::tempdir().unwrap();
    let file = write(dir.path(), "a.txt").display().to_string();
    let missing = format!("{}/missing.txt", bilterm::links::path::canonical(dir.path()).unwrap().display());
    let screen = format!("{file}\r\n{missing}");

    let mut blind = plane(false);
    print(&mut blind.wm, &screen);
    rpc(&mut blind, ":hints open");
    assert_eq!(links(&blind.wm), [(file.clone(), true), (missing.clone(), true)]);

    for api in [true, false] {
        let mut seeing = plane(api);
        print(&mut seeing.wm, &screen);
        match api {
            true => rpc(&mut seeing, ":hints open"),
            false => colon(&mut seeing.wm, ":hints open").unwrap(),
        }
        assert_eq!(links(&seeing.wm), [(file.clone(), true), (missing.clone(), false)], "api {api}");
    }
}

#[test]
fn entry_reads_the_config_default_and_hints_set_switches_the_mode() {
    for (default, mode) in [(HintsDefault::Open, HintsMode::Open), (HintsDefault::Insert, HintsMode::Insert)] {
        let mut p = plane(false);
        p.wm.config_mut().links.hints_default = default;
        print(&mut p.wm, "https://a.example/x");
        p.wm.apply(Action::HintsToggle).unwrap();
        assert_eq!(p.wm.active_pane().hints_mode().mode, mode);
        p.wm.apply(Action::HintsToggle).unwrap();
        assert!(!p.wm.active_pane().hints_mode().active);
    }
    let mut p = plane(false);
    print(&mut p.wm, "https://a.example/x https://b.example/y");
    colon(&mut p.wm, ":hints insert").unwrap();
    assert!(p.wm.active_pane().hints_mode().active);
    assert_eq!(p.wm.active_pane().hints_mode().mode, HintsMode::Insert);
    p.wm.active_pane_mut().hints_mode_mut().selected = 1;
    colon(&mut p.wm, ":hints open").unwrap();
    let h = p.wm.active_pane().hints_mode();
    assert_eq!((h.active, h.mode, h.selected), (true, HintsMode::Open, 1));
    assert!(colon(&mut p.wm, ":hints sideways").unwrap_err().contains("Usage: :hints"));
    colon(&mut p.wm, ":hints").unwrap();
    assert!(!p.wm.active_pane().hints_mode().active);
}
