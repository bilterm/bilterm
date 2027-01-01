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
    assert_eq!(menu.target, crate::links::LinkTarget::Url(URL.into()));
    assert_eq!(menu.anchor, Some(at));
    assert_eq!(wm.active_pane().prompt().text(), "", "right click on a URL does not paste");

    // Esc closes; keys after that reach the pane again.
    handle_wm_key_event(&mut wm, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)).unwrap();
    assert!(wm.link_menu().is_none());

    // Reopen, Enter on the first row opens with the default browser.
    mouse(&mut wm, MouseEventKind::Down(MouseButton::Right), at, KeyModifiers::NONE);
    handle_wm_key_event(&mut wm, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)).unwrap();
    assert_eq!(*log.lock().unwrap(), vec![UrlOpenRequest { url: URL.into(), browser: None }]);

    // Reopen, click the last row ("Copy link").
    mouse(&mut wm, MouseEventKind::Down(MouseButton::Right), at, KeyModifiers::NONE);
    let lay = crate::ui::link_menu_ui::link_menu_layout(wm.link_menu().unwrap(), Rect::new(0, 0, W, H)).unwrap();
    let last = *lay.item_rows.last().unwrap();
    mouse(&mut wm, MouseEventKind::Down(MouseButton::Left), (lay.rect.x + 1, last), KeyModifiers::NONE);
    assert!(wm.link_menu().is_none());
    assert_eq!(wm.active_pane().prompt().yank_buffer, URL);
    assert_eq!(log.lock().unwrap().len(), 1);
}

#[test]
fn right_click_highlights_the_whole_link_only_while_the_menu_is_open() {
    let long = "https://example.com/a/very/long/path/that/wraps/over/the/end/of/the/terminal/row/and/on?x=1";
    let (mut wm, log) = wm_with(&format!("go {long}"), W);
    wm.config_mut().copy_on_select = true;
    let at = find(&wm, W, "and/on?x=1");
    mouse(&mut wm, MouseEventKind::Down(MouseButton::Right), at, KeyModifiers::NONE);
    mouse(&mut wm, MouseEventKind::Up(MouseButton::Right), at, KeyModifiers::NONE);
    assert!(wm.link_menu().is_some());
    assert_eq!(selected(&wm), long, "every wrapped row is highlighted");
    assert_eq!(wm.active_pane().prompt().yank_buffer, "", "a highlight copies nothing");
    assert!(opened(&log).is_empty());
    for key in [KeyCode::Esc, KeyCode::Enter] {
        mouse(&mut wm, MouseEventKind::Down(MouseButton::Right), at, KeyModifiers::NONE);
        handle_wm_key_event(&mut wm, KeyEvent::new(key, KeyModifiers::NONE)).unwrap();
        assert!(wm.link_menu().is_none());
        let copy = wm.active_pane().copy_mode();
        assert!(!copy.active && !copy.has_selection(), "{key:?} leaves no copy mode behind");
    }
}

#[test]
fn a_right_click_on_an_inactive_pane_only_focuses_it_and_the_next_one_highlights() {
    let (mut wm, _log) = wm_with(URL, W);
    let clicked = wm.active_pane_id();
    wm.split_focused(crate::wm::split_tree::SplitDirection::Horizontal).unwrap();
    wm.resize_all(Rect::new(0, 0, W, H)).unwrap();
    assert_ne!(wm.active_pane_id(), clicked);
    right_click(&mut wm, "https://");
    assert!(wm.link_menu().is_none() && !wm.pane(clicked).unwrap().copy_mode().has_selection());
    right_click(&mut wm, "https://");
    assert_eq!(wm.link_menu().expect("menu open").pane, clicked);
    let copy = wm.pane(clicked).unwrap().copy_mode();
    assert_eq!(copy.extract_selected_text(&wm.pane(clicked).unwrap().vt().snapshot()), URL);
}

#[test]
fn a_selection_made_before_the_menu_comes_back() {
    let (mut wm, _log) = wm_with(&format!("visit {URL} now"), W);
    let at = find(&wm, W, "visit");
    mouse(&mut wm, MouseEventKind::Down(MouseButton::Left), at, KeyModifiers::NONE);
    mouse(&mut wm, MouseEventKind::Drag(MouseButton::Left), (at.0 + 4, at.1), KeyModifiers::NONE);
    mouse(&mut wm, MouseEventKind::Up(MouseButton::Left), (at.0 + 4, at.1), KeyModifiers::NONE);
    assert_eq!(selected(&wm), "visit");
    right_click(&mut wm, "example.com");
    assert_eq!(selected(&wm), URL);
    wm.apply(Action::LinkMenu(LinkMenuOp::Close)).unwrap();
    assert_eq!(selected(&wm), "visit");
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

// -- Paths (`LINK-02`) --

use crate::action::Action;
use crate::config::links::PathClick;
use crate::links::{LinkTarget, OpenHow};
use crate::wm::link_menu::{LinkMenuItem, LinkMenuOp};
use crate::wm::url_open::UrlOpenTarget;

use LinkMenuItem::{Copy, Path as Verb};

/// A directory with `a.rs`, `x.desktop`, `x.bin` and `sub/`.
fn tree() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("a.rs"), "fn main() {}\n").unwrap();
    std::fs::write(d.path().join("x.desktop"), "[Desktop Entry]\nExec=id\n").unwrap();
    std::fs::write(d.path().join("x.bin"), b"\0\x01\x02").unwrap();
    std::fs::create_dir(d.path().join("sub")).unwrap();
    d
}

/// [`wm_with`] in a fresh [`tree`], with an editor name that model-only panes never run.
fn wm_in_tree(text: &str) -> (WindowManager, tempfile::TempDir) {
    let (mut wm, _log) = wm_with(text, W);
    let d = tree();
    wm.active_pane_mut().set_tracked_cwd(Some(d.path().to_path_buf()));
    wm.config_mut().links.editor = "myedit".into();
    wm.set_path_launcher(Some(Box::new(|_, _| Ok(()))));
    (wm, d)
}

fn right_click(wm: &mut WindowManager, needle: &str) {
    let at = find(wm, W, needle);
    mouse(wm, MouseEventKind::Down(MouseButton::Right), at, KeyModifiers::NONE);
}

fn items(wm: &WindowManager) -> Vec<LinkMenuItem> {
    wm.link_menu().expect("menu open").items.clone()
}

fn labels(wm: &WindowManager) -> Vec<String> {
    let menu = wm.link_menu().unwrap();
    menu.items.iter().map(|i| menu.label(i)).collect()
}

fn full(d: &tempfile::TempDir, name: &str) -> String {
    crate::links::path::canonical(&d.path().join(name)).unwrap().to_str().unwrap().to_string()
}

fn command_data(wm: &mut WindowManager) -> String {
    wm.take_command_data().unwrap_or_default()
}

fn text_rows() -> Vec<LinkMenuItem> {
    use OpenHow::{App, Editor, Insert, Pager, Reveal, With};
    vec![Verb(Editor), Verb(Pager), Verb(App), Verb(With), Verb(Reveal), Copy, Verb(Insert)]
}

#[cfg(unix)]
#[test]
fn right_click_on_a_text_path_shows_editor_first() {
    let (mut wm, d) = wm_in_tree("see a.rs:1 here");
    right_click(&mut wm, "a.rs");
    assert_eq!(items(&wm), text_rows());
    let menu = wm.link_menu().unwrap();
    assert_eq!(menu.note, None);
    assert_eq!(menu.header, full(&d, "a.rs"));
    assert_eq!(menu.target, LinkTarget::Path { raw: full(&d, "a.rs"), line: Some(1), col: None });
    assert_eq!(labels(&wm)[0], "Open in editor pane");
    let panes = wm.pane_count();
    wm.apply(Action::LinkMenu(LinkMenuOp::Pick(None))).unwrap();
    assert_eq!(wm.pane_count(), panes + 1);
    assert!(command_data(&mut wm).contains("myedit"));
    assert!(wm.link_menu().is_none());
}

#[cfg(unix)]
#[test]
fn launchable_row_set_and_greyed_reason() {
    use OpenHow::{Editor, Insert, Pager};
    let (mut wm, _d) = wm_in_tree("./x.desktop ./x.bin");
    right_click(&mut wm, "x.desktop");
    assert_eq!(items(&wm), [Verb(Editor), Verb(Pager), Copy, Verb(Insert)]);
    let note = wm.link_menu().unwrap().note.clone().unwrap();
    assert!(note.contains(".desktop"), "{note}");

    // The note is drawn, and a press on it runs nothing.
    let lay = crate::ui::link_menu_ui::link_menu_layout(wm.link_menu().unwrap(), Rect::new(0, 0, W, H)).unwrap();
    let row = screen_rows(&wm, W)[usize::from(lay.rect.y + 1)].clone();
    assert!(row.contains(".desktop"), "{row}");
    assert!(!lay.item_rows.contains(&(lay.rect.y + 1)));
    let panes = wm.pane_count();
    mouse(&mut wm, MouseEventKind::Down(MouseButton::Left), (lay.rect.x + 1, lay.rect.y + 1), KeyModifiers::NONE);
    assert_eq!(wm.pane_count(), panes);
    assert_eq!(wm.active_pane().prompt().yank_buffer, "");

    right_click(&mut wm, "x.bin");
    assert_eq!(items(&wm), [Copy, Verb(Insert)]);
    assert!(wm.link_menu().unwrap().note.is_some());
}

#[cfg(unix)]
#[test]
fn directory_rows() {
    use OpenHow::{Insert, NewPaneHere, Reveal};
    let (mut wm, d) = wm_in_tree("ls ./sub now");
    right_click(&mut wm, "./sub");
    assert_eq!(items(&wm), [Verb(NewPaneHere), Verb(Insert), Verb(Reveal), Copy]);
    assert_eq!(labels(&wm), ["New pane here", "cd here", "Show in file manager", "Copy path"]);
    wm.apply(Action::LinkMenu(LinkMenuOp::Pick(Some(1)))).unwrap();
    let typed = wm.active_pane().prompt().text();
    assert!(typed.starts_with("cd ") && typed.contains(&full(&d, "sub")), "{typed}");
}

#[test]
fn remote_pane_path_menu_offers_remote_editor_and_pager() {
    let (mut wm, _d) = wm_in_tree("see /no/such/remote/file.rs:3 here");
    wm.active_pane_mut().set_remote_target(Some("u@box".into()));
    right_click(&mut wm, "file.rs");
    assert_eq!(items(&wm), [Verb(OpenHow::Editor), Verb(OpenHow::Pager), Copy, Verb(OpenHow::Insert)]);
    // Even once the pane is local again the menu never looks the path up here.
    wm.active_pane_mut().set_remote_target(None);
    wm.apply(Action::LinkMenu(LinkMenuOp::Pick(Some(3)))).unwrap();
    assert_eq!(wm.active_pane().prompt().text(), "/no/such/remote/file.rs");
}

#[test]
fn right_click_on_a_missing_local_path_opens_no_menu() {
    let (mut wm, _d) = wm_in_tree("see gone/file.rs here");
    right_click(&mut wm, "gone/");
    assert!(wm.link_menu().is_none());
}

#[cfg(unix)]
#[test]
fn a_click_after_a_path_is_not_on_it() {
    let (mut wm, _d) = wm_in_tree("a.rs:12:let x");
    wm.config_mut().links.path_click = PathClick::Open;
    let panes = wm.pane_count();
    let at = find(&wm, W, "let");
    click(&mut wm, at, KeyModifiers::NONE);
    assert!(!wm.active_pane().copy_mode().has_selection());
    assert_eq!(wm.pane_count(), panes);
    mouse(&mut wm, MouseEventKind::Down(MouseButton::Right), at, KeyModifiers::NONE);
    assert!(wm.link_menu().is_none());
}

#[cfg(unix)]
#[test]
fn left_click_follows_path_click() {
    // Select (default): the whole path is selected and nothing opens.
    let (mut wm, _d) = wm_in_tree("see a.rs:1 here");
    assert_eq!(wm.config().links.path_click, PathClick::Select);
    let panes = wm.pane_count();
    let at = find(&wm, W, "a.rs");
    click(&mut wm, at, KeyModifiers::NONE);
    assert_eq!(selected(&wm), "a.rs:1");
    assert_eq!(wm.pane_count(), panes);
    assert!(command_data(&mut wm).is_empty());

    // Open: the editor gets the full path.
    let (mut wm, d) = wm_in_tree("see a.rs:1 here");
    wm.config_mut().links.path_click = PathClick::Open;
    let at = find(&wm, W, "a.rs");
    click(&mut wm, at, KeyModifiers::NONE);
    assert_eq!(wm.pane_count(), panes + 1);
    let data = command_data(&mut wm);
    assert!(data.contains("\"argv\":[\"myedit\"") && data.contains(&full(&d, "a.rs")), "{data}");

    // Off: nothing selected and no menu.
    let (mut wm, _d) = wm_in_tree("see a.rs:1 here");
    wm.config_mut().links.path_click = PathClick::Off;
    let at = find(&wm, W, "a.rs");
    click(&mut wm, at, KeyModifiers::NONE);
    assert!(!wm.active_pane().copy_mode().has_selection());
    assert_eq!(wm.pane_count(), panes);
    mouse(&mut wm, MouseEventKind::Down(MouseButton::Right), at, KeyModifiers::NONE);
    assert!(wm.link_menu().is_none());
}

#[cfg(unix)]
#[test]
fn link_menu_command_takes_a_path_and_copy() {
    let (mut wm, d) = wm_in_tree("x");
    let path = full(&d, "a.rs");
    let parsed = crate::colon_command::parse_colon_command(&format!(":link-menu {path}:3"));
    let open = Action::LinkMenu(LinkMenuOp::Open { target: Some(format!("{path}:3")), at: None });
    assert_eq!(parsed, Some(Ok(open.clone())));
    wm.apply(open).unwrap();
    assert_eq!(items(&wm), text_rows());
    assert_eq!(wm.link_menu().unwrap().target, LinkTarget::Path { raw: path.clone(), line: Some(3), col: None });
    wm.apply(Action::LinkMenu(LinkMenuOp::CopyTarget)).unwrap();
    assert!(wm.link_menu().is_none());
    assert_eq!(wm.active_pane().prompt().yank_buffer, path);

    // A file named like an operation survives the round trip.
    let odd = Action::LinkMenu(LinkMenuOp::Open { target: Some("copy".into()), at: None });
    assert_eq!(crate::colon_command::parse_colon_command(&odd.colon_form_or_summary()), Some(Ok(odd)));
}

#[cfg(unix)]
#[test]
fn a_client_without_local_files_is_offered_no_app_or_reveal() {
    use OpenHow::{Editor, Insert, Pager};
    let (mut wm, d) = wm_in_tree("x");
    wm.set_url_open_target(UrlOpenTarget::Client { browsers: vec![], can_open: true, local_files: false });
    wm.apply(Action::LinkMenu(LinkMenuOp::Open { target: Some(full(&d, "a.rs")), at: None })).unwrap();
    assert_eq!(items(&wm), [Verb(Editor), Verb(Pager), Copy, Verb(Insert)]);
}

#[cfg(unix)]
#[test]
fn api_callers_cannot_open_a_path_through_the_menu() {
    let (mut wm, d) = wm_in_tree("x");
    let confine = d.path().to_path_buf();
    let open = Action::LinkMenu(LinkMenuOp::Open { target: Some(full(&d, "a.rs")), at: None });
    assert!(wm.apply_automation(open.clone(), Some(&confine)).is_err());
    assert!(wm.link_menu().is_none());
    wm.apply(open).unwrap();
    let panes = wm.pane_count();
    for row in 0..text_rows().len() {
        assert!(wm.apply_automation(Action::LinkMenu(LinkMenuOp::Pick(Some(row))), Some(&confine)).is_err(), "row {row}");
    }
    assert_eq!(wm.pane_count(), panes);
    assert!(wm.link_menu().is_some());
    assert!(wm.apply_automation(Action::LinkMenu(LinkMenuOp::CopyTarget), Some(&confine)).is_ok());
}
