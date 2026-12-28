//! Hints mode opens links (`LINK-03`): entry and keys through the `WindowManager`, under the link
//! menu's existence rule and write gate. No real program is started: the managers are headless.

use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use ratatui::style::Modifier;

use bilterm::action::Action;
use bilterm::api::{AutomationControlPlane, JsonValue};
use bilterm::colon_command::parse_colon_command;
use bilterm::config::links::HintsDefault;
use bilterm::input::handle_wm_key_event;
use bilterm::links::LinkTarget;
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

fn reply(plane: &mut AutomationControlPlane, method: &str, key: &str, value: JsonValue) -> JsonValue {
    let line = JsonValue::obj(vec![
        ("jsonrpc", JsonValue::String("2.0".into())),
        ("id", JsonValue::Number(1)),
        ("method", JsonValue::String(method.into())),
        ("params", JsonValue::obj(vec![(key, value)])),
    ])
    .to_json_string();
    JsonValue::parse(&plane.handle_jsonrpc_line(&line)).expect("json")
}

fn request(plane: &mut AutomationControlPlane, method: &str, key: &str, value: JsonValue) {
    let reply = reply(plane, method, key, value);
    assert!(reply.get("error").is_none(), "{}", reply.to_json_string());
}

fn rpc(plane: &mut AutomationControlPlane, cmd: &str) {
    request(plane, "wm.command", "command", JsonValue::String(cmd.into()));
}

fn send_keys(plane: &mut AutomationControlPlane, keys: &[&str]) {
    let keys = keys.iter().map(|k| JsonValue::String((*k).into())).collect();
    request(plane, "pane.send_keys", "keys", JsonValue::Array(keys));
}

fn mode(wm: &WindowManager) -> Option<HintsMode> {
    let hints = wm.active_pane().hints_mode();
    hints.active.then_some(hints.mode)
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
    rpc(&mut blind, ":hints");
    assert_eq!(mode(&blind.wm), Some(HintsMode::Insert));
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

fn key(wm: &mut WindowManager, code: KeyCode, mods: KeyModifiers) {
    handle_wm_key_event(wm, KeyEvent::new(code, mods)).unwrap();
}

fn press(wm: &mut WindowManager, code: KeyCode) {
    key(wm, code, KeyModifiers::NONE);
}

fn draw(wm: &WindowManager) -> ratatui::buffer::Buffer {
    let mut term = Terminal::new(TestBackend::new(W, H)).unwrap();
    term.draw(|f| f.render_widget(bilterm::ui::WorkspaceWidget::new(wm), f.area())).unwrap();
    term.backend().buffer().clone()
}

/// Screen `(column, row)` of the first occurrence of `needle` in the rendered workspace.
fn find(wm: &WindowManager, needle: &str) -> (u16, u16) {
    let buf = draw(wm);
    for y in 0..H {
        let line: String = (0..W).map(|x| buf[(x, y)].symbol().to_string()).collect();
        if let Some(byte) = line.find(needle) {
            return (line[..byte].chars().count() as u16, y);
        }
    }
    panic!("{needle:?} is not on screen");
}

const URL: &str = "https://a.example/x";

/// A person's workspace showing `path:3`, a URL and a git SHA (labels `a`, `b`, `c`).
fn screen() -> (AutomationControlPlane, String, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let file = write(dir.path(), "a.txt").display().to_string();
    let mut p = plane(false);
    print(&mut p.wm, &format!("{file}:3\r\n{URL}\r\nd974c7f"));
    (p, file, dir)
}

fn prompt(wm: &WindowManager) -> String {
    wm.active_pane().prompt().text()
}

#[test]
fn a_label_in_open_mode_opens_the_link_menu_at_the_hint() {
    for (label, needle) in [('a', None), ('b', Some(URL))] {
        let (mut p, file, _dir) = screen();
        let at = find(&p.wm, needle.unwrap_or(&file));
        colon(&mut p.wm, ":hints").unwrap();
        press(&mut p.wm, KeyCode::Char(label));
        assert!(!p.wm.active_pane().hints_mode().active);
        let menu = p.wm.link_menu().expect("menu");
        let want = match needle {
            None => LinkTarget::Path { raw: file.clone(), line: Some(3), col: None },
            Some(u) => LinkTarget::Url(u.to_string()),
        };
        assert_eq!(menu.target, want);
        assert_eq!(menu.anchor, Some(at));
        assert!(prompt(&p.wm).is_empty());
    }
}

#[test]
fn enter_opens_the_selected_hint_and_up_down_move() {
    let (mut p, _file, _dir) = screen();
    colon(&mut p.wm, ":hints").unwrap();
    press(&mut p.wm, KeyCode::Down);
    press(&mut p.wm, KeyCode::Down);
    press(&mut p.wm, KeyCode::Up);
    assert_eq!(p.wm.active_pane().hints_mode().selected, 1);
    press(&mut p.wm, KeyCode::Enter);
    assert_eq!(p.wm.link_menu().expect("menu").target, LinkTarget::Url(URL.into()));
}

#[test]
fn shift_however_the_terminal_reports_it_copies_and_opens_nothing() {
    for (ch, mods) in [('A', KeyModifiers::NONE), ('A', KeyModifiers::SHIFT), ('a', KeyModifiers::SHIFT)] {
        let (mut p, file, _dir) = screen();
        colon(&mut p.wm, ":hints").unwrap();
        key(&mut p.wm, KeyCode::Char(ch), mods);
        assert!(!p.wm.active_pane().hints_mode().active, "{ch} {mods:?}");
        assert!(p.wm.link_menu().is_none(), "{ch} {mods:?}");
        assert_eq!(p.wm.active_pane().prompt().yank_buffer, file, "{ch} {mods:?}");
        assert!(prompt(&p.wm).is_empty());
    }
}

#[test]
fn insert_mode_inserts_and_yanks_the_shown_text() {
    let (mut p, file, _dir) = screen();
    colon(&mut p.wm, ":hints insert").unwrap();
    press(&mut p.wm, KeyCode::Char('a'));
    assert!(p.wm.link_menu().is_none());
    assert_eq!(prompt(&p.wm), format!("{file}:3"));
    assert_eq!(p.wm.active_pane().prompt().yank_buffer, format!("{file}:3"));
}

#[test]
fn tab_and_backtab_flip_the_mode() {
    let (mut p, _file, _dir) = screen();
    colon(&mut p.wm, ":hints").unwrap();
    for (code, want) in [(KeyCode::Tab, HintsMode::Insert), (KeyCode::BackTab, HintsMode::Open), (KeyCode::Tab, HintsMode::Insert)] {
        press(&mut p.wm, code);
        let h = p.wm.active_pane().hints_mode();
        assert_eq!((h.active, h.mode, h.selected), (true, want, 0));
    }
    press(&mut p.wm, KeyCode::Char('b'));
    assert_eq!(prompt(&p.wm), URL);
    assert!(p.wm.link_menu().is_none());
}

#[test]
fn a_hint_without_a_link_inserts_in_open_mode_and_is_only_yanked_with_shift() {
    for (ch, inserted) in [('c', "d974c7f"), ('C', "")] {
        let (mut p, _file, _dir) = screen();
        colon(&mut p.wm, ":hints").unwrap();
        press(&mut p.wm, KeyCode::Char(ch));
        assert!(!p.wm.active_pane().hints_mode().active);
        assert!(p.wm.link_menu().is_none());
        assert_eq!(prompt(&p.wm), inserted);
        assert_eq!(p.wm.active_pane().prompt().yank_buffer, "d974c7f");
    }
}

#[test]
fn an_api_caller_without_the_write_gate_cannot_open_the_menu_with_a_label() {
    let (mut p, _file, _dir) = screen();
    colon(&mut p.wm, ":hints open").unwrap();
    send_keys(&mut p, &["a"]);
    assert!(p.wm.link_menu().is_none());
    let status = p.wm.active_pane().status_message().unwrap_or_default();
    assert!(status.contains("allow_config_write"), "{status}");
}

#[test]
fn an_api_caller_without_the_write_gate_cannot_enter_or_switch_to_open_mode() {
    let refused = |p: &mut AutomationControlPlane| {
        let answer = reply(p, "wm.command", "command", JsonValue::String(":hints open".into())).to_json_string();
        assert!(answer.contains("error") && answer.contains("allow_config_write"), "{answer}");
    };
    let (mut p, _file, _dir) = screen();
    refused(&mut p);
    assert_eq!(mode(&p.wm), None);
    colon(&mut p.wm, ":hints insert").unwrap();
    refused(&mut p);
    assert_eq!(mode(&p.wm), Some(HintsMode::Insert));
    // The `Tab` key over the API is the same switch.
    send_keys(&mut p, &["tab"]);
    assert_eq!(mode(&p.wm), Some(HintsMode::Insert));
    let status = p.wm.active_pane().status_message().unwrap_or_default();
    assert!(status.contains("allow_config_write"), "{status}");
}

#[test]
fn an_api_toggle_without_the_write_gate_enters_insert_mode_even_when_the_default_is_open() {
    for by_key in [false, true] {
        let (mut p, file, _dir) = screen();
        p.wm.config_mut().links.hints_default = HintsDefault::Open;
        match by_key {
            true => send_keys(&mut p, &["alt+f"]),
            false => rpc(&mut p, ":hints"),
        }
        assert_eq!(mode(&p.wm), Some(HintsMode::Insert), "by key {by_key}");
        press(&mut p.wm, KeyCode::Char('a'));
        assert!(p.wm.link_menu().is_none());
        assert_eq!(prompt(&p.wm), format!("{file}:3"));
    }
}

#[test]
fn with_the_write_gate_an_api_caller_enters_open_mode() {
    let open = Action::HintsSet(HintsMode::Open);
    assert!(plane(false).wm.config_write_denied(&open).is_some());
    assert!(plane(true).wm.config_write_denied(&open).is_none());
    let mut p = plane(true);
    print(&mut p.wm, URL);
    rpc(&mut p, ":hints open");
    assert_eq!(mode(&p.wm), Some(HintsMode::Open));
}

fn status(wm: &WindowManager) -> String {
    wm.active_pane().status_message().unwrap_or_default().to_string()
}

#[test]
fn a_link_badge_and_a_text_badge_differ_in_colour_and_underline() {
    let (mut p, _file, _dir) = screen();
    colon(&mut p.wm, ":hints").unwrap();
    // Labels `b` (URL) and `c` (git SHA); `a` is selected, so neither is highlighted.
    let buf = draw(&p.wm);
    let cell = |needle: &str, dx: u16| {
        let (x, y) = find(&p.wm, needle);
        buf[(x + dx, y)].clone()
    };
    let (link, text) = (cell("[b]", 0), cell("[c]", 0));
    assert_ne!(link.bg, text.bg);
    // Past the badge: the underline is the difference that is not a colour.
    assert!(cell("[b]", 4).modifier.contains(Modifier::UNDERLINED));
    assert!(!cell("[c]", 4).modifier.contains(Modifier::UNDERLINED));
}

#[test]
fn the_status_line_names_the_mode_the_keys_and_what_is_selected() {
    let (mut p, _file, _dir) = screen();
    colon(&mut p.wm, ":hints").unwrap();
    for word in ["HINTS OPEN", "[a: link]", "Tab", "Shift+label", "Enter", "Esc"] {
        assert!(status(&p.wm).contains(word), "{word}: {}", status(&p.wm));
    }
    find(&p.wm, "HINTS OPEN");
    press(&mut p.wm, KeyCode::Up);
    assert!(status(&p.wm).contains("[c: text]"), "{}", status(&p.wm));
    press(&mut p.wm, KeyCode::Tab);
    assert!(status(&p.wm).contains("HINTS INSERT [c: text]"), "{}", status(&p.wm));
    assert!(!status(&p.wm).contains("COPY"));
}

/// Only a two-letter label has a prefix to show: a one-letter uppercase label acts at once.
#[test]
fn copy_shows_while_an_uppercase_prefix_is_typed_and_backspace_forgets_it() {
    let mut p = plane(false);
    let urls: Vec<String> = (0..30).map(|i| format!("https://a.example/{i}")).collect();
    print(&mut p.wm, &urls.join("\r\n"));
    colon(&mut p.wm, ":hints").unwrap();
    let label = p.wm.active_pane().hints_mode().hints[29].label.clone();
    let first = label.chars().next().unwrap().to_ascii_uppercase();
    assert_eq!(label.len(), 2);
    press(&mut p.wm, KeyCode::Char(first));
    assert!(status(&p.wm).contains("HINTS OPEN COPY"), "{}", status(&p.wm));
    press(&mut p.wm, KeyCode::Backspace);
    assert!(!status(&p.wm).contains("COPY"), "{}", status(&p.wm));
    assert!(!p.wm.active_pane().hints_mode().copy);
    // A letter that also begins two-letter labels only selects; `Enter` acts on it.
    press(&mut p.wm, KeyCode::Char('a'));
    assert!(p.wm.link_menu().is_none() && p.wm.active_pane().hints_mode().active);
    press(&mut p.wm, KeyCode::Enter);
    assert_eq!(p.wm.link_menu().expect("menu").target, LinkTarget::Url("https://a.example/0".into()));
}

#[test]
fn a_label_typed_under_a_menu_the_copy_cursor_or_a_paste_prompt_goes_where_it_went_before() {
    for up in ["menu", "copy cursor", "paste prompt"] {
        let (mut p, _file, _dir) = screen();
        colon(&mut p.wm, ":hints").unwrap();
        match up {
            "menu" => colon(&mut p.wm, ":link-menu https://b.example/").unwrap(),
            "copy cursor" => drop(p.wm.apply(Action::CopyModeToggle).unwrap()),
            _ => p.wm.active_pane_mut().set_pending_unsafe_paste(Some("x\ny".into())),
        }
        // The menu keeps its own keys; any other key closes it and goes on to the hints.
        if up == "menu" {
            press(&mut p.wm, KeyCode::Down);
            assert_eq!(p.wm.link_menu().expect("menu").selected, 1);
            assert_eq!(p.wm.active_pane().hints_mode().selected, 0);
            press(&mut p.wm, KeyCode::Char('b'));
            assert_eq!(p.wm.link_menu().expect("menu").target, LinkTarget::Url(URL.into()));
            continue;
        }
        press(&mut p.wm, KeyCode::Char('b'));
        let pane = p.wm.active_pane();
        assert!(pane.hints_mode().active && pane.hints_mode().typed_prefix.is_empty(), "{up}");
        assert!(prompt(&p.wm).is_empty() && pane.prompt().yank_buffer.is_empty(), "{up}");
        assert!(p.wm.link_menu().is_none(), "{up}");
    }
}

/// A full screen of links and one very long word: the scan ends, and no label is handed out twice.
#[test]
fn a_full_screen_of_links_gets_only_as_many_hints_as_there_are_labels() {
    let mut p = plane(false);
    p.wm.resize_all(Rect::new(0, 0, 200, 80)).unwrap();
    let urls = "http://a/b ".repeat(1200);
    let long = "x/".repeat(3000);
    p.wm.active_pane_mut().process_pty_output(format!("{long}\r\n{urls}").as_bytes());
    colon(&mut p.wm, ":hints").unwrap();
    let hints = &p.wm.active_pane().hints_mode().hints;
    assert_eq!(hints.len(), 702);
    let labels: std::collections::BTreeSet<_> = hints.iter().map(|h| &h.label).collect();
    assert_eq!(labels.len(), hints.len());
}

/// `:link-menu copy <target>` gives a blind API caller nothing `:open-path <target> copy` did not.
#[test]
fn a_blind_link_menu_copy_gives_the_same_text_as_open_path_copy() {
    let dir = tempfile::tempdir().unwrap();
    let file = write(dir.path(), "a.txt").display().to_string();
    let missing = format!("{file}.gone");
    for target in [file.as_str(), missing.as_str(), "~/a.txt:3:4", "rel/a.txt:7"] {
        let mut got = Vec::new();
        for cmd in [format!(":link-menu copy {target}"), format!(":open-path {target} copy")] {
            let mut p = plane(false);
            rpc(&mut p, &cmd);
            got.push(p.wm.active_pane().prompt().yank_buffer.clone());
        }
        assert!(!got[0].is_empty(), "{target}");
        assert_eq!(got[0], got[1], "{target}");
    }
    for cmd in [":link-menu copy /tmp/a\u{1b}]52;x", ":link-menu copy https://a.example/\u{202e}x"] {
        let mut p = plane(false);
        reply(&mut p, "wm.command", "command", JsonValue::String(cmd.into()));
        assert!(p.wm.active_pane().prompt().yank_buffer.is_empty(), "{cmd:?}");
    }
}

/// Types `line` as `pane.send_keys` chords, ending with `last`.
fn type_over_api(p: &mut AutomationControlPlane, line: &str, last: &str) {
    let chars: Vec<String> = line.chars().map(|c| if c == ' ' { "Space".to_string() } else { c.to_string() }).collect();
    let mut keys: Vec<&str> = chars.iter().map(String::as_str).collect();
    keys.push(last);
    send_keys(p, &keys);
}

fn show_quick(p: &mut AutomationControlPlane, visible: bool) {
    p.wm.quick_terminal_mut().visible = visible;
    p.wm.resize_all(Rect::new(0, 0, W, H)).unwrap();
}

/// `Shift+Enter` and `Alt+Enter` add a line to the prompt and run nothing; `Ctrl+Enter` submits
/// through the workspace, under its gate.
#[test]
fn no_enter_chord_gives_a_blind_caller_open_hints() {
    for enter in ["shift+enter", "alt+enter", "ctrl+enter"] {
        let mut p = plane(false);
        print(&mut p.wm, URL);
        type_over_api(&mut p, ":hints open", enter);
        assert_eq!(mode(&p.wm), None, "{enter}");
        assert!(p.wm.link_menu().is_none(), "{enter}");
    }
}

/// A bare `name:line` is a link only to the workspace, which knows the pane's directory.
#[test]
fn the_shortcut_finds_links_only_the_workspace_can_see() {
    for code in [KeyCode::F(3), KeyCode::Char('f')] {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "a.txt");
        let mut p = plane(false);
        p.wm.active_pane_mut().set_tracked_cwd(Some(dir.path().to_path_buf()));
        print(&mut p.wm, "a.txt:2");
        let mods = if code == KeyCode::F(3) { KeyModifiers::NONE } else { KeyModifiers::ALT };
        key(&mut p.wm, code, mods);
        assert_eq!(links(&p.wm), [("a.txt:2".to_string(), true)], "{code:?}");
        assert_eq!(mode(&p.wm), Some(HintsMode::Open));
    }
}

/// Hints asked for by a key are built on the pane that has the keyboard, and on no other.
#[test]
fn hints_asked_for_by_key_are_built_on_the_pane_that_got_the_key() {
    for (code, mods) in [(KeyCode::Char('f'), KeyModifiers::ALT), (KeyCode::F(3), KeyModifiers::NONE)] {
        let mut p = plane(true);
        print(&mut p.wm, URL);
        show_quick(&mut p, true);
        print(&mut p.wm, URL);
        key(&mut p.wm, code, mods);
        let hints = p.wm.quick_terminal().pane.hints_mode();
        assert_eq!((hints.active, hints.blind()), (true, false), "{code:?}");
        show_quick(&mut p, false);
        assert_eq!(mode(&p.wm), None, "{code:?}");
    }
}

/// Everything a key could change on a list.
fn untouched(wm: &WindowManager) -> (bool, HintsMode, usize, String, String, String) {
    let pane = wm.active_pane();
    let h = pane.hints_mode();
    (h.active, h.mode, h.selected, h.typed_prefix.clone(), pane.prompt().yank_buffer.clone(), pane.prompt().text())
}

#[test]
fn a_blind_caller_cannot_drive_a_persons_list() {
    let dir = tempfile::tempdir().unwrap();
    let file = write(dir.path(), "a.txt").display().to_string();
    let mut screen = format!("{file}\r\n{file}.gone");
    for i in 0..30 {
        screen.push_str(&format!("\r\nhttps://a.example/{i}"));
    }
    let mut p = plane(false);
    print(&mut p.wm, &screen);
    colon(&mut p.wm, ":hints").unwrap();
    assert_eq!(links(&p.wm)[..2], [(file.clone(), true), (format!("{file}.gone"), false)]);
    let before = untouched(&p.wm);
    let mut answers = Vec::new();
    // `a` starts two-letter labels; `c` exists as a link, `b` names a missing path.
    for keys in ["down", "up", "a", "b", "c", "shift+b", "shift+c", "tab", "enter", "backspace"] {
        p.wm.active_pane_mut().set_status_message(None);
        send_keys(&mut p, &[keys]);
        assert_eq!(untouched(&p.wm), before, "{keys}");
        assert!(p.wm.link_menu().is_none(), "{keys}");
        answers.push(status(&p.wm));
    }
    assert!(answers.iter().all(|a| *a == answers[0] && a.contains("allow_config_write")), "{answers:?}");
    send_keys(&mut p, &["esc"]);
    assert_eq!(mode(&p.wm), None, "leaving stays allowed");
    colon(&mut p.wm, ":hints").unwrap();
    send_keys(&mut p, &["f3"]);
    assert_eq!(mode(&p.wm), None, "so does the toggle");
}

#[test]
fn a_blind_list_stays_insert_only_for_the_person_too() {
    let (mut p, _file, _dir) = screen();
    rpc(&mut p, ":hints");
    press(&mut p.wm, KeyCode::Tab);
    assert_eq!(mode(&p.wm), Some(HintsMode::Insert));
    assert!(status(&p.wm).contains("enter hints again"), "{}", status(&p.wm));
    colon(&mut p.wm, ":hints open").unwrap();
    assert_eq!(mode(&p.wm), Some(HintsMode::Insert));
    press(&mut p.wm, KeyCode::Char('b'));
    assert_eq!(prompt(&p.wm), URL);
    press(&mut p.wm, KeyCode::Enter);
    assert!(p.wm.link_menu().is_none());
    // Their own list opens again, and a path that is not there is no link on it.
    print(&mut p.wm, "/no/such/file.txt");
    colon(&mut p.wm, ":hints open").unwrap();
    assert_eq!(mode(&p.wm), Some(HintsMode::Open));
    assert!(links(&p.wm).contains(&("/no/such/file.txt".to_string(), false)));
}

#[test]
fn a_persons_hints_line_keeps_the_mode_asked_for_and_shift_enter_only_adds_a_line() {
    for (default, line, want) in [
        (HintsDefault::Open, ":hints insert", HintsMode::Insert),
        (HintsDefault::Insert, ":hints open", HintsMode::Open),
    ] {
        let mut p = plane(false);
        p.wm.config_mut().links.hints_default = default;
        print(&mut p.wm, URL);
        for ch in line.chars() {
            press(&mut p.wm, KeyCode::Char(ch));
        }
        key(&mut p.wm, KeyCode::Enter, KeyModifiers::SHIFT);
        assert_eq!((mode(&p.wm), prompt(&p.wm)), (None, format!("{line}\n")));
        press(&mut p.wm, KeyCode::Backspace);
        key(&mut p.wm, KeyCode::Enter, KeyModifiers::CONTROL);
        assert_eq!(mode(&p.wm), Some(want), "{line}");
    }
}

/// `Tab` switches the mode of the hints on the pane that has the keyboard.
#[test]
fn tab_on_the_quick_terminals_hints_switches_its_mode_and_not_the_workspace_panes() {
    let mut p = plane(true);
    print(&mut p.wm, URL);
    colon(&mut p.wm, ":hints").unwrap();
    show_quick(&mut p, true);
    print(&mut p.wm, URL);
    colon(&mut p.wm, ":hints").unwrap();
    press(&mut p.wm, KeyCode::Tab);
    assert_eq!(p.wm.quick_terminal().pane.hints_mode().mode, HintsMode::Insert);
    show_quick(&mut p, false);
    assert_eq!(mode(&p.wm), Some(HintsMode::Open));
}

#[test]
fn chords_are_not_labels() {
    let ctrl = KeyModifiers::CONTROL;
    let alt = KeyModifiers::ALT;
    for (code, mods, leaves) in [
        (KeyCode::Char('c'), ctrl, true),
        (KeyCode::Char('g'), ctrl, true),
        (KeyCode::F(3), KeyModifiers::NONE, true),
        (KeyCode::Char('f'), alt, true),
        (KeyCode::Char('F'), alt | KeyModifiers::SHIFT, true),
        (KeyCode::Char('a'), ctrl, false),
        (KeyCode::Char('a'), alt, false),
    ] {
        let (mut p, _file, _dir) = screen();
        colon(&mut p.wm, ":hints").unwrap();
        key(&mut p.wm, code, mods);
        assert_eq!(mode(&p.wm).is_none(), leaves, "{code:?} {mods:?}");
        assert!(p.wm.link_menu().is_none() && prompt(&p.wm).is_empty(), "{code:?} {mods:?}");
        assert!(p.wm.active_pane().prompt().yank_buffer.is_empty(), "{code:?} {mods:?}");
    }
}
