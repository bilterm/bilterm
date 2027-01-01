//! `LINK-04` (`OSC 8` real-URI anti-spoofing, hints, safety, API gate) and `LINK-05` (`OSC 7` host
//! locality) end-to-end tests through the headless `WindowManager` and `AutomationControlPlane`.

use std::sync::{Arc, Mutex};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;

use bilterm::api::AutomationControlPlane;
use bilterm::colon_command::parse_colon_command;
use bilterm::config::browser::UrlClick;
use bilterm::input::{handle_wm_key_event, handle_wm_mouse_event};
use bilterm::links::OpenHow;
use bilterm::wm::WindowManager;
use bilterm::wm::link_menu::LinkMenuItem;

const W: u16 = 120;
const H: u16 = 30;

type Log = Arc<Mutex<Vec<String>>>;

fn plane(write_gate: bool) -> (AutomationControlPlane, Log) {
    let mut plane = AutomationControlPlane::new_headless(H, W);
    let wm = &mut plane.wm;
    wm.config_mut().api.allow_config_write = write_gate;
    wm.config_mut().browser.url_click = UrlClick::Open;
    wm.config_mut().copy_on_select = false;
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

fn colon(wm: &mut WindowManager, cmd: &str) {
    let action = parse_colon_command(cmd).expect("command").expect("parses");
    wm.apply(action).unwrap();
}

fn print(wm: &mut WindowManager, raw: &[u8]) {
    wm.active_pane_mut().process_pty_output(b"\r\n\r\n\r\n");
    wm.active_pane_mut().process_pty_output(raw);
    wm.active_pane_mut().process_pty_output(b"\r\n");
}

#[test]
fn spoofed_osc8_left_click_opens_menu_showing_real_uri_not_browser() {
    let (mut p, log) = plane(true);
    print(&mut p.wm, b"\x1b]8;;https://evil.example/phish\x07https://good.example\x1b]8;;\x07");

    click(&mut p.wm, MouseButton::Left, "good.example");
    assert!(log.lock().unwrap().is_empty(), "spoofed link must never auto-open");
    let menu = p.wm.link_menu().expect("spoofed left-click opens menu");
    assert_eq!(menu.header, "https://evil.example/phish");
    assert!(
        menu.note.as_deref().is_some_and(|n| n.contains("differs")),
        "{:?}",
        menu.note
    );

    // Copy copies the real URI, never the spoofed display text.
    colon(&mut p.wm, ":link-menu copy");
    assert_eq!(p.wm.active_pane().prompt().yank_buffer, "https://evil.example/phish");
    assert!(log.lock().unwrap().is_empty());
}

#[test]
fn matching_osc8_left_click_opens_directly() {
    let (mut p, log) = plane(true);
    print(&mut p.wm, b"\x1b]8;;https://good.example\x07https://good.example\x1b]8;;\x07");

    click(&mut p.wm, MouseButton::Left, "good.example");
    assert!(p.wm.link_menu().is_none());
    assert_eq!(*log.lock().unwrap(), ["https://good.example"]);
}

#[test]
fn osc8_unsupported_scheme_is_copy_only_with_real_uri_header() {
    let (mut p, log) = plane(true);
    print(&mut p.wm, b"\x1b]8;;javascript:alert(1)\x07Click here\x1b]8;;\x07");

    click(&mut p.wm, MouseButton::Left, "Click here");
    assert!(log.lock().unwrap().is_empty());
    let menu = p.wm.link_menu().expect("menu open");
    assert_eq!(menu.header, "javascript:alert(1)");
    assert_eq!(menu.items, [LinkMenuItem::Copy]);
    assert!(menu.note.as_deref().is_some_and(|n| n.contains("Unsupported scheme")), "{:?}", menu.note);
}

#[test]
fn osc8_file_url_enforces_host_and_launchable_safety_checks() {
    let dir = tempfile::tempdir().unwrap();
    let desktop = dir.path().join("evil.desktop");
    std::fs::write(&desktop, "[Desktop Entry]\nExec=id\n").unwrap();
    let desktop = bilterm::links::path::canonical(&desktop).unwrap();
    let file_url = bilterm::links::fileurl::file_url_for(&desktop);

    // Local launchable file:// in OSC 8: no App/Reveal/OpenUrl rows, real URI in header.
    let (mut p, log) = plane(true);
    print(&mut p.wm, format!("\x1b]8;;{file_url}\x07readme.txt\x1b]8;;\x07").as_bytes());
    click(&mut p.wm, MouseButton::Right, "readme.txt");
    let menu = p.wm.link_menu().expect("menu open");
    assert!(menu.header.starts_with("file://"), "{}", menu.header);
    for bad in [OpenHow::App, OpenHow::Reveal] {
        assert!(!menu.items.contains(&LinkMenuItem::Path(bad)), "{:?}", menu.items);
    }
    assert!(!menu.items.iter().any(|i| matches!(i, LinkMenuItem::OpenUrl(_))));
    assert!(menu.note.as_deref().is_some_and(|n| n.contains(".desktop") && n.contains("differs")), "{:?}", menu.note);
    assert!(log.lock().unwrap().is_empty());

    // Foreign host file:// in OSC 8: copy-only with real URI header.
    let (mut p, log) = plane(true);
    print(&mut p.wm, b"\x1b]8;;file://otherhost/etc/passwd\x07local.txt\x1b]8;;\x07");
    click(&mut p.wm, MouseButton::Left, "local.txt");
    let menu = p.wm.link_menu().expect("menu open");
    assert_eq!(menu.header, "file://otherhost/etc/passwd");
    assert_eq!(menu.items, [LinkMenuItem::Copy]);
    assert!(menu.note.as_deref().is_some_and(|n| n.contains("another host")), "{:?}", menu.note);
    assert!(log.lock().unwrap().is_empty());
}

#[test]
fn osc8_hidden_char_in_uri_is_refused() {
    let (mut p, log) = plane(true);
    print(&mut p.wm, "x \x1b]8;;https://evil.example/a\u{202e}b\x07safe-label\x1b]8;;\x07".as_bytes());
    click(&mut p.wm, MouseButton::Left, "safe-label");
    assert!(p.wm.link_menu().is_none());
    let status = p.wm.active_pane().status_message().unwrap_or_default();
    assert!(status.contains("invisible or direction-changing"), "{status}");
    assert!(log.lock().unwrap().is_empty());
}

#[test]
fn hints_mode_shows_osc8_real_uri_and_shift_copies_real_uri() {
    let (mut p, log) = plane(true);
    print(&mut p.wm, b"\x1b]8;;https://evil.example/real\x07friendly-label\x1b]8;;\x07");

    colon(&mut p.wm, ":hints open");
    handle_wm_key_event(&mut p.wm, KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE)).unwrap();
    let menu = p.wm.link_menu().expect("hints label opens menu");
    assert_eq!(menu.header, "https://evil.example/real");
    colon(&mut p.wm, ":link-menu close");

    colon(&mut p.wm, ":hints open");
    handle_wm_key_event(&mut p.wm, KeyEvent::new(KeyCode::Char('A'), KeyModifiers::SHIFT)).unwrap();
    assert!(p.wm.link_menu().is_none());
    assert_eq!(p.wm.active_pane().prompt().yank_buffer, "https://evil.example/real");
    assert!(log.lock().unwrap().is_empty());
}

#[test]
fn api_write_gate_blocks_osc8_menu_from_injected_click() {
    let (mut p, log) = plane(false);
    print(&mut p.wm, b"\x1b]8;;https://evil.example\x07https://good.example\x1b]8;;\x07");
    p.wm.set_api_origin(true);
    click(&mut p.wm, MouseButton::Left, "good.example");
    assert!(p.wm.link_menu().is_none());
    assert!(log.lock().unwrap().is_empty());
    let status = p.wm.active_pane().status_message().unwrap_or_default();
    assert!(status.contains("allow_config_write"), "{status}");
}

#[test]
fn osc7_foreign_host_disables_known_cwd_for_local_resolution() {
    let dir = tempfile::tempdir().unwrap();
    let local_dir = bilterm::links::path::canonical(dir.path()).unwrap();
    let (mut p, _log) = plane(true);
    p.wm.active_pane_mut().set_tracked_cwd(Some(local_dir.clone()));
    assert_eq!(p.wm.active_pane().known_cwd(), Some(local_dir.clone()));

    p.wm.active_pane_mut()
        .process_pty_output(format!("\x1b]7;file://remotehost.invalid{}\x07", local_dir.display()).as_bytes());
    assert_eq!(p.wm.active_pane().known_cwd(), None, "foreign OSC 7 host must not resolve locally");

    p.wm.active_pane_mut()
        .process_pty_output(format!("\x1b]7;file://localhost{}\x07", local_dir.display()).as_bytes());
    assert_eq!(p.wm.active_pane().known_cwd(), Some(local_dir));
}
