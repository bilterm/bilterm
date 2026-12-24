//! `URL-01` mouse/key tests through the real WM mouse router (headless, no browser launched).

use std::sync::{Arc, Mutex};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use ratatui::Terminal;

use crate::config::browser::{UrlClick, UrlClickModifier};
use crate::input::{handle_wm_key_event, handle_wm_mouse_event};
use crate::wm::url_open::UrlOpenRequest;
use crate::wm::WindowManager;

const W: u16 = 80;
const H: u16 = 24;

type Log = Arc<Mutex<Vec<UrlOpenRequest>>>;

/// A headless WM showing `text` below the prompt, with a recording opener.
fn wm_with(text: &str, cols: u16) -> (WindowManager, Log) {
    let mut wm = WindowManager::new_headless(H, cols);
    wm.config_mut().copy_on_select = false;
    wm.resize_all(Rect::new(0, 0, cols, H)).unwrap();
    let mut out = b"\r\n".repeat(6);
    out.extend_from_slice(text.as_bytes());
    out.extend_from_slice(b"\r\n");
    wm.active_pane_mut().process_pty_output(&out);
    let log: Log = Arc::default();
    let sink = log.clone();
    wm.set_url_opener(Some(Box::new(move |r: &UrlOpenRequest| {
        sink.lock().unwrap().push(r.clone());
        Ok("ok".into())
    })));
    (wm, log)
}

/// Screen cells of the rendered frame, row by row.
fn screen_rows(wm: &WindowManager, cols: u16) -> Vec<String> {
    let mut term = Terminal::new(TestBackend::new(cols, H)).unwrap();
    term.draw(|f| f.render_widget(crate::ui::WorkspaceWidget::new(wm), f.area())).unwrap();
    let buf = term.backend().buffer();
    (0..H).map(|y| (0..cols).map(|x| buf[(x, y)].symbol().to_string()).collect()).collect()
}

/// Screen `(col, row)` of the first occurrence of `needle`.
fn find(wm: &WindowManager, cols: u16, needle: &str) -> (u16, u16) {
    for (y, line) in screen_rows(wm, cols).iter().enumerate() {
        if let Some(byte) = line.find(needle) {
            return (line[..byte].chars().count() as u16, y as u16);
        }
    }
    panic!("{needle:?} not on screen:\n{}", screen_rows(wm, cols).join("\n"));
}

fn mouse(wm: &mut WindowManager, kind: MouseEventKind, (column, row): (u16, u16), modifiers: KeyModifiers) {
    let ev = MouseEvent { kind, column, row, modifiers };
    handle_wm_mouse_event(wm, ev, Rect::new(0, 0, W, H)).unwrap();
}

fn click(wm: &mut WindowManager, at: (u16, u16), mods: KeyModifiers) {
    mouse(wm, MouseEventKind::Down(MouseButton::Left), at, mods);
    mouse(wm, MouseEventKind::Up(MouseButton::Left), at, mods);
}

fn selected(wm: &WindowManager) -> String {
    let p = wm.active_pane();
    p.copy_mode().extract_selected_text(&p.vt().snapshot())
}

fn opened(log: &Log) -> Vec<String> {
    log.lock().unwrap().iter().map(|r| r.url.clone()).collect()
}

const URL: &str = "https://example.com/a_(b)";

#[test]
fn click_on_url_selects_it_and_opens_it() {
    let (mut wm, log) = wm_with(&format!("visit ({URL}). now"), W);
    let at = find(&wm, W, "example.com");
    click(&mut wm, (at.0 + 3, at.1), KeyModifiers::NONE);
    assert_eq!(opened(&log), [URL]);
    assert_eq!(selected(&wm), URL, "the whole URL is the selection");
    assert!(wm.active_pane().copy_mode().has_selection());
}

#[test]
fn click_off_a_url_is_a_plain_click() {
    let (mut wm, log) = wm_with(&format!("visit {URL} now"), W);
    let at = find(&wm, W, "visit");
    click(&mut wm, at, KeyModifiers::NONE);
    assert!(opened(&log).is_empty());
    assert!(!wm.active_pane().copy_mode().has_selection());
}

#[test]
fn drag_starting_on_a_url_selects_and_never_opens() {
    let (mut wm, log) = wm_with(&format!("visit {URL} now"), W);
    let at = find(&wm, W, "example.com");
    mouse(&mut wm, MouseEventKind::Down(MouseButton::Left), at, KeyModifiers::NONE);
    mouse(&mut wm, MouseEventKind::Drag(MouseButton::Left), (at.0 + 4, at.1), KeyModifiers::NONE);
    mouse(&mut wm, MouseEventKind::Up(MouseButton::Left), (at.0 + 4, at.1), KeyModifiers::NONE);
    assert!(opened(&log).is_empty());
    assert_eq!(selected(&wm), "examp");
}

#[test]
fn wrapped_url_is_selected_whole_and_copies_as_one_line() {
    let long = "https://example.com/a/very/long/path/that/wraps/over/the/end/of/the/terminal/row/and/on?x=1";
    let (mut wm, log) = wm_with(&format!("go {long}"), W);
    // Click on the part of the URL that landed on the second row.
    let at = find(&wm, W, "and/on?x=1");
    let first = find(&wm, W, "go https://");
    assert!(at.1 > first.1, "the URL wraps onto a second row");
    click(&mut wm, at, KeyModifiers::NONE);
    assert_eq!(opened(&log), [long]);
    assert_eq!(selected(&wm), long, "no newline at the soft wrap");
}

#[test]
fn mouse_reporting_app_gets_plain_clicks_and_shift_click_opens() {
    let (mut wm, log) = wm_with(&format!("visit {URL} now"), W);
    let at = find(&wm, W, "example.com");
    wm.active_pane_mut().process_pty_output(b"\x1b[?1000h\x1b[?1006h");
    click(&mut wm, at, KeyModifiers::NONE);
    assert!(opened(&log).is_empty(), "the app owns plain clicks");
    click(&mut wm, (at.0 + 1, at.1), KeyModifiers::SHIFT);
    assert_eq!(opened(&log), [URL]);
}

#[test]
fn double_click_on_a_url_opens_only_once() {
    let (mut wm, log) = wm_with(&format!("visit {URL} now"), W);
    let at = find(&wm, W, "example.com");
    click(&mut wm, at, KeyModifiers::NONE);
    click(&mut wm, at, KeyModifiers::NONE);
    assert_eq!(opened(&log).len(), 1);
}

#[test]
fn config_select_only_off_and_shift_modifier() {
    let (mut wm, log) = wm_with(&format!("visit {URL} now"), W);
    let at = find(&wm, W, "example.com");
    wm.config_mut().browser.url_click = UrlClick::Select;
    click(&mut wm, at, KeyModifiers::NONE);
    assert!(opened(&log).is_empty());
    assert_eq!(selected(&wm), URL);

    wm.config_mut().browser.url_click = UrlClick::Off;
    click(&mut wm, (at.0 + 2, at.1), KeyModifiers::NONE);
    assert!(opened(&log).is_empty());
    assert!(!wm.active_pane().copy_mode().has_selection());

    wm.config_mut().browser.url_click = UrlClick::Open;
    wm.config_mut().browser.url_click_modifier = UrlClickModifier::Shift;
    click(&mut wm, (at.0 + 4, at.1), KeyModifiers::NONE);
    assert!(opened(&log).is_empty(), "plain click is plain when Shift is required");
    click(&mut wm, (at.0 + 6, at.1), KeyModifiers::SHIFT);
    assert_eq!(opened(&log), [URL]);
}

#[test]
fn click_uses_the_configured_browser() {
    let (mut wm, log) = wm_with(&format!("visit {URL} now"), W);
    wm.config_mut().browser.url_browser = "firefox".into();
    let at = find(&wm, W, "example.com");
    click(&mut wm, at, KeyModifiers::NONE);
    assert_eq!(log.lock().unwrap()[0].browser.as_deref(), Some("firefox"));
}

#[test]
fn right_click_menu_opens_and_is_driven_by_mouse_and_keys() {
    let (mut wm, log) = wm_with(&format!("visit {URL} now"), W);
    let at = find(&wm, W, "example.com");
    mouse(&mut wm, MouseEventKind::Down(MouseButton::Right), at, KeyModifiers::NONE);
    let menu = wm.link_menu().expect("menu open").clone();
    assert_eq!(menu.url, URL);
    assert_eq!(menu.anchor, Some(at));
    assert_eq!(wm.active_pane().prompt().text(), "", "right click on a URL does not paste");

    // Esc closes; keys after that reach the pane again.
    handle_wm_key_event(&mut wm, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)).unwrap();
    assert!(wm.link_menu().is_none());

    // Reopen, Enter on the first row opens with the default browser.
    mouse(&mut wm, MouseEventKind::Down(MouseButton::Right), at, KeyModifiers::NONE);
    handle_wm_key_event(&mut wm, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)).unwrap();
    assert_eq!(*log.lock().unwrap(), vec![UrlOpenRequest { url: URL.into(), browser: None }]);

    // Reopen, click the last row ("Copy URL").
    mouse(&mut wm, MouseEventKind::Down(MouseButton::Right), at, KeyModifiers::NONE);
    let lay = crate::ui::link_menu_ui::link_menu_layout(wm.link_menu().unwrap(), Rect::new(0, 0, W, H)).unwrap();
    let last = *lay.item_rows.last().unwrap();
    mouse(&mut wm, MouseEventKind::Down(MouseButton::Left), (lay.rect.x + 1, last), KeyModifiers::NONE);
    assert!(wm.link_menu().is_none());
    assert_eq!(wm.active_pane().prompt().yank_buffer, URL);
    assert_eq!(log.lock().unwrap().len(), 1);
}

#[test]
fn right_click_off_a_url_keeps_paste_and_click_outside_closes_menu() {
    let (mut wm, _log) = wm_with(&format!("visit {URL} now"), W);
    // URL first: the off-URL right-click pastes the shared in-process clipboard, whose contents
    // other tests running in parallel change (a multi-line paste grows the prompt over the URL row).
    let at = find(&wm, W, "example.com");
    let word = find(&wm, W, "visit");
    mouse(&mut wm, MouseEventKind::Down(MouseButton::Right), at, KeyModifiers::NONE);
    assert!(wm.link_menu().is_some());
    mouse(&mut wm, MouseEventKind::Down(MouseButton::Left), (0, H - 2), KeyModifiers::NONE);
    assert!(wm.link_menu().is_none());
    mouse(&mut wm, MouseEventKind::Down(MouseButton::Right), word, KeyModifiers::NONE);
    assert!(wm.link_menu().is_none());
}
