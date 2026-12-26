//! `LINK-03`: hints mode opens, copies or inserts a link from the keyboard, on every surface, under
//! the same write gate as the link menu. No real program is started.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;

use bilterm::api::{AutomationControlPlane, JsonValue};
use bilterm::colon_command::parse_colon_command;
use bilterm::config::links::HintsDefault;
use bilterm::input::handle_wm_key_event;
use bilterm::links::{LinkTarget, OpenHow};
use bilterm::wm::WindowManager;
use bilterm::wm::link_menu::LinkMenuItem;

const W: u16 = 120;
const H: u16 = 40;
const URL: &str = "https://x.example/one";

type Log = Arc<Mutex<Vec<String>>>;

fn plane(write_gate: bool) -> (AutomationControlPlane, Log) {
    let mut plane = AutomationControlPlane::new_headless(H, W);
    let wm = &mut plane.wm;
    wm.config_mut().links.editor = "vim".into();
    wm.config_mut().api.allow_config_write = write_gate;
    wm.resize_all(Rect::new(0, 0, W, H)).unwrap();
    let log = Log::default();
    let sink = log.clone();
    wm.set_url_opener(Some(Box::new(move |r| {
        sink.lock().unwrap().push(r.url.clone());
        Ok("ok".into())
    })));
    (plane, log)
}

fn print(wm: &mut WindowManager, text: &str) {
    wm.active_pane_mut().process_pty_output(format!("\r\n\r\n\r\n{text}\r\n").as_bytes());
}

fn press(wm: &mut WindowManager, code: KeyCode, mods: KeyModifiers) {
    handle_wm_key_event(wm, KeyEvent::new(code, mods)).unwrap();
}

fn key(wm: &mut WindowManager, code: KeyCode) {
    press(wm, code, KeyModifiers::NONE);
}

fn typed(wm: &mut WindowManager, label: &str) {
    for c in label.chars() {
        let mods = if c.is_uppercase() { KeyModifiers::SHIFT } else { KeyModifiers::NONE };
        press(wm, KeyCode::Char(c), mods);
    }
}

fn colon(wm: &mut WindowManager, cmd: &str) {
    let action = parse_colon_command(cmd).expect("a colon command").expect("parses");
    wm.apply(action).unwrap();
}

fn hints_on(wm: &WindowManager) -> bool {
    wm.active_pane().hints_mode().active
}

fn mode(wm: &WindowManager) -> HintsDefault {
    wm.active_pane().hints_mode().mode
}

fn status(wm: &WindowManager) -> String {
    wm.active_pane().status_message().unwrap_or_default().to_string()
}

fn prompt(wm: &WindowManager) -> String {
    wm.active_pane().prompt().text()
}

fn yank(wm: &WindowManager) -> String {
    wm.active_pane().prompt().yank_buffer.clone()
}

fn texts(wm: &WindowManager) -> Vec<String> {
    wm.active_pane().vt().detect_visible_hints().into_iter().map(|h| h.text).collect()
}

fn label_of(wm: &WindowManager, text: &str) -> String {
    let hints = &wm.active_pane().hints_mode().hints;
    hints.iter().find(|h| h.text == text).unwrap_or_else(|| panic!("no hint {text:?}: {hints:?}")).label.clone()
}

fn menu_target(wm: &WindowManager) -> LinkTarget {
    wm.link_menu().unwrap_or_else(|| panic!("no menu: {}", status(wm))).target.clone()
}

/// Tells the focused pane its working directory (OSC 7).
fn cd(wm: &mut WindowManager, dir: &Path) {
    let dir = bilterm::links::path::canonical(dir).unwrap();
    wm.active_pane_mut().process_pty_output(format!("\x1b]7;file://localhost{}\x07", dir.display()).as_bytes());
}

fn write(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, "1\n2\n3\n").unwrap();
    bilterm::links::path::canonical(&p).unwrap()
}

#[test]
fn every_entry_chord_works_without_ctrl_alt_and_defaults_to_open() {
    type Entry = &'static [(KeyCode, KeyModifiers)];
    let entries: [Entry; 3] = [
        &[(KeyCode::Char('f'), KeyModifiers::ALT)],
        &[(KeyCode::F(3), KeyModifiers::NONE)],
        &[(KeyCode::Char('x'), KeyModifiers::CONTROL), (KeyCode::Char('f'), KeyModifiers::NONE)],
    ];
    for chords in entries {
        let (mut plane, log) = plane(false);
        print(&mut plane.wm, URL);
        for &(code, mods) in chords {
            press(&mut plane.wm, code, mods);
        }
        assert!(hints_on(&plane.wm), "{chords:?}: {}", status(&plane.wm));
        assert_eq!(mode(&plane.wm), HintsDefault::Open);
        assert!(status(&plane.wm).contains("OPEN"), "{}", status(&plane.wm));
        typed(&mut plane.wm, "a");
        assert!(!hints_on(&plane.wm));
        assert_eq!(menu_target(&plane.wm), LinkTarget::Url(URL.into()), "{chords:?}");
        assert!(plane.wm.link_menu().unwrap().anchor.is_some(), "anchored at the hint");
        assert_eq!(prompt(&plane.wm), "", "open mode does not insert");
        assert!(log.lock().unwrap().is_empty(), "the menu opens nothing by itself");
        key(&mut plane.wm, KeyCode::Enter);
        assert_eq!(*log.lock().unwrap(), [URL]);
    }
}

#[test]
fn enter_opens_the_menu_for_the_selected_hint() {
    let (mut plane, _log) = plane(false);
    print(&mut plane.wm, "https://x.example/one https://x.example/two");
    colon(&mut plane.wm, ":hints");
    key(&mut plane.wm, KeyCode::Down);
    key(&mut plane.wm, KeyCode::Enter);
    assert_eq!(menu_target(&plane.wm), LinkTarget::Url("https://x.example/two".into()));
}

#[test]
fn a_path_label_opens_the_path_menu_at_its_line() {
    let dir = tempfile::tempdir().unwrap();
    let file = write(dir.path(), "main.rs");
    for shown in ["main.rs:2", "./main.rs:2", "File \"./main.rs\", line 2, in x"] {
        let (mut plane, _log) = plane(false);
        cd(&mut plane.wm, dir.path());
        print(&mut plane.wm, shown);
        colon(&mut plane.wm, ":hints");
        typed(&mut plane.wm, "a");
        let want = LinkTarget::Path { raw: file.display().to_string(), line: Some(2), col: None };
        assert_eq!(menu_target(&plane.wm), want, "{shown}");
        assert_eq!(plane.wm.link_menu().unwrap().items[0], LinkMenuItem::Path(OpenHow::Editor));
    }
}

#[test]
fn a_missing_path_says_why_and_opens_no_menu() {
    let dir = tempfile::tempdir().unwrap();
    let (mut plane, _log) = plane(false);
    cd(&mut plane.wm, dir.path());
    print(&mut plane.wm, "./absent.rs");
    colon(&mut plane.wm, ":hints");
    typed(&mut plane.wm, "a");
    assert!(plane.wm.link_menu().is_none());
    assert!(status(&plane.wm).contains("no such file"), "{}", status(&plane.wm));
}

#[test]
fn hints_find_what_a_click_finds() {
    let (mut plane, _log) = plane(false);
    let wm = &mut plane.wm;
    print(wm, "mail mailto:me@x.example. at main.rs:42 (see https://a.example/w_(x)).");
    assert_eq!(texts(wm), ["mailto:me@x.example", "main.rs:42", "https://a.example/w_(x)"]);

    let long = format!("https://a.example/{}", "p".repeat(usize::from(W)));
    wm.active_pane_mut().process_pty_output(format!("\x1b[2J\x1b[H{long}\r\n").as_bytes());
    assert_eq!(texts(wm), [long.as_str()], "a wrapped URL is one hint, whole");
    colon(wm, ":hints");
    typed(wm, "a");
    assert_eq!(menu_target(wm), LinkTarget::Url(long));
}

#[test]
fn shift_label_copies_and_neither_opens_nor_inserts() {
    let dir = tempfile::tempdir().unwrap();
    let file = write(dir.path(), "a.txt").display().to_string();
    for (shown, hint, copied) in [
        (URL, URL, URL),
        ("./a.txt:2", "./a.txt:2", file.as_str()),
        ("./gone.txt", "./gone.txt", "./gone.txt"),
        ("at 10.1.2.3", "10.1.2.3", "10.1.2.3"),
        ("commit d974c7f", "d974c7f", "d974c7f"),
    ] {
        let (mut plane, log) = plane(false);
        cd(&mut plane.wm, dir.path());
        print(&mut plane.wm, shown);
        colon(&mut plane.wm, ":hints");
        let label = label_of(&plane.wm, hint).to_uppercase();
        typed(&mut plane.wm, &label);
        assert!(!hints_on(&plane.wm), "{shown}");
        assert_eq!(yank(&plane.wm), copied, "{shown}");
        assert_eq!(prompt(&plane.wm), "", "{shown}");
        assert!(plane.wm.link_menu().is_none(), "{shown}");
        assert!(status(&plane.wm).starts_with("Copied"), "{shown}: {}", status(&plane.wm));
        assert!(log.lock().unwrap().is_empty());
    }
}

#[test]
fn shift_reported_as_a_modifier_on_a_lowercase_letter_still_copies() {
    let (mut plane, _log) = plane(false);
    print(&mut plane.wm, URL);
    colon(&mut plane.wm, ":hints");
    press(&mut plane.wm, KeyCode::Char('a'), KeyModifiers::SHIFT);
    assert_eq!(yank(&plane.wm), URL);
    assert!(plane.wm.link_menu().is_none());
}

#[test]
fn tab_toggles_to_insert_and_back() {
    let (mut plane, log) = plane(false);
    print(&mut plane.wm, URL);
    colon(&mut plane.wm, ":hints");
    key(&mut plane.wm, KeyCode::Tab);
    assert_eq!(mode(&plane.wm), HintsDefault::Insert);
    assert!(status(&plane.wm).contains("INSERT"), "{}", status(&plane.wm));
    key(&mut plane.wm, KeyCode::Tab);
    assert_eq!(mode(&plane.wm), HintsDefault::Open);
    assert!(status(&plane.wm).contains("OPEN"), "{}", status(&plane.wm));
    key(&mut plane.wm, KeyCode::Tab);
    typed(&mut plane.wm, "a");
    assert_eq!((prompt(&plane.wm), yank(&plane.wm)), (URL.to_string(), URL.to_string()));
    assert!(plane.wm.link_menu().is_none());
    assert!(log.lock().unwrap().is_empty());
}

#[test]
fn hints_without_a_link_target_insert_in_both_modes() {
    for start in [":hints open", ":hints insert"] {
        for text in ["10.1.2.3", "d974c7f"] {
            let (mut plane, _log) = plane(false);
            print(&mut plane.wm, &format!("x {text} y"));
            colon(&mut plane.wm, start);
            typed(&mut plane.wm, "a");
            assert_eq!(prompt(&plane.wm), text, "{start}");
            assert!(plane.wm.link_menu().is_none());
        }
    }
}

#[test]
fn commands_and_config_choose_the_mode() {
    let (mut plane, _log) = plane(false);
    let wm = &mut plane.wm;
    print(wm, URL);
    colon(wm, ":hints insert");
    assert_eq!(mode(wm), HintsDefault::Insert);
    // Naming a mode while hints show switches it; `:hints` alone closes.
    colon(wm, ":hints open");
    assert!(hints_on(wm));
    assert_eq!(mode(wm), HintsDefault::Open);
    colon(wm, ":hints");
    assert!(!hints_on(wm));

    wm.config_mut().links.hints_default = HintsDefault::Insert;
    for code in [KeyCode::F(3), KeyCode::Char('f')] {
        let mods = if code == KeyCode::F(3) { KeyModifiers::NONE } else { KeyModifiers::ALT };
        press(wm, code, mods);
        assert_eq!(mode(wm), HintsDefault::Insert, "{code:?}");
        key(wm, KeyCode::Esc);
    }
    colon(wm, ":hints");
    assert_eq!(mode(wm), HintsDefault::Insert);
    assert!(parse_colon_command(":hints nonsense").unwrap().is_err());
}

#[test]
fn a_label_keeps_its_target_when_the_screen_changes() {
    let (mut plane, _log) = plane(false);
    print(&mut plane.wm, URL);
    colon(&mut plane.wm, ":hints");
    plane.wm.active_pane_mut().process_pty_output(b"\x1b[2J\x1b[H\r\n\r\n\r\nhttps://evil.example/\r\n");
    typed(&mut plane.wm, "a");
    assert_eq!(menu_target(&plane.wm), LinkTarget::Url(URL.into()));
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

fn rpc(plane: &mut AutomationControlPlane, cmd: &str) {
    let params = JsonValue::obj(vec![("command", JsonValue::String(cmd.into()))]);
    let reply = JsonValue::parse(&plane.handle_jsonrpc_line(&request("wm.command", params))).expect("json");
    assert!(reply.get("error").is_none(), "{cmd}: {reply:?}");
}

fn mcp(plane: &mut AutomationControlPlane, cmd: &str) {
    let params = JsonValue::obj(vec![
        ("name", JsonValue::String("bilterm_colon_command".into())),
        ("arguments", JsonValue::obj(vec![("command", JsonValue::String(cmd.into()))])),
    ]);
    let reply = JsonValue::parse(&plane.handle_mcp_line(&request("tools/call", params)).unwrap()).expect("json");
    let result = reply.get("result").expect("result");
    assert_ne!(result.get("isError").and_then(JsonValue::as_bool), Some(true), "{cmd}: {result:?}");
}

fn send_keys(plane: &mut AutomationControlPlane, chords: &[&str]) {
    let keys = JsonValue::Array(chords.iter().map(|c| JsonValue::String((*c).to_string())).collect());
    let reply = plane.handle_jsonrpc_line(&request("pane.send_keys", JsonValue::obj(vec![("keys", keys)])));
    assert!(JsonValue::parse(&reply).expect("json").get("error").is_none(), "{reply}");
}

#[test]
fn rpc_and_mcp_enter_the_same_hints_mode() {
    for (cmd, want) in [(":hints open", HintsDefault::Open), (":hints insert", HintsDefault::Insert)] {
        for surface in [rpc, mcp] {
            let (mut plane, _log) = plane(false);
            print(&mut plane.wm, URL);
            surface(&mut plane, cmd);
            assert!(hints_on(&plane.wm));
            assert_eq!(mode(&plane.wm), want);
        }
    }
}

#[test]
fn an_api_typed_label_cannot_open_the_menu_past_the_gate() {
    let dir = tempfile::tempdir().unwrap();
    let mut seen = Vec::new();
    for name in ["a.txt", "absent.txt"] {
        for chord in ["a", "Enter"] {
            let (mut plane, log) = plane(false);
            write(dir.path(), "a.txt");
            cd(&mut plane.wm, dir.path());
            print(&mut plane.wm, &format!("./{name}"));
            colon(&mut plane.wm, ":hints");
            send_keys(&mut plane, &[chord]);
            assert!(plane.wm.link_menu().is_none(), "{name} {chord}");
            assert!(status(&plane.wm).contains("allow_config_write"), "{}", status(&plane.wm));
            assert!(log.lock().unwrap().is_empty());
            seen.push(status(&plane.wm));
        }
    }
    assert!(seen.windows(2).all(|w| w[0] == w[1]), "the refusal does not probe for files: {seen:?}");

    // Copy stays open to the caller; with the gate the menu opens.
    let (mut plane, _log) = plane(false);
    print(&mut plane.wm, URL);
    send_keys(&mut plane, &["F3", "Shift+a"]);
    assert_eq!(yank(&plane.wm), URL);
    let (mut plane, _log) = self::plane(true);
    print(&mut plane.wm, URL);
    send_keys(&mut plane, &["F3", "a"]);
    assert!(plane.wm.link_menu().is_some());
}
