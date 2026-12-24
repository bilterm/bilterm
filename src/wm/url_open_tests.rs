//! `URL-01` WM-side tests: parsing, the open decision per target, the menu, the API gate.

use std::sync::{Arc, Mutex};

use super::*;
use crate::wm::link_menu::{LinkMenuItem, LinkMenuOp};
use crate::colon_command::parse_colon_command;

type Log = Arc<Mutex<Vec<UrlOpenRequest>>>;

fn recording_wm() -> (WindowManager, Log) {
    let mut wm = WindowManager::new_headless(24, 80);
    let log: Log = Arc::default();
    let sink = log.clone();
    wm.set_url_opener(Some(Box::new(move |r: &UrlOpenRequest| {
        sink.lock().unwrap().push(r.clone());
        Ok(format!("test-opened {}", r.url))
    })));
    (wm, log)
}

fn status(wm: &WindowManager) -> String {
    wm.active_pane().status_message().unwrap_or("").to_string()
}

fn req(url: &str, browser: Option<&str>) -> UrlOpenRequest {
    UrlOpenRequest { url: url.into(), browser: browser.map(str::to_string) }
}

#[test]
fn parses_open_url_and_link_menu() {
    let p = |s: &str| parse_colon_command(s);
    assert_eq!(p(":open-url"), Some(Ok(Action::OpenUrl { url: None, browser: None })));
    assert_eq!(p(":open-url https://a.b/c"), Some(Ok(Action::OpenUrl { url: Some("https://a.b/c".into()), browser: None })));
    assert_eq!(
        p(":open-url firefox https://a.b/c"),
        Some(Ok(Action::OpenUrl { url: Some("https://a.b/c".into()), browser: Some("firefox".into()) }))
    );
    assert_eq!(p(":open-url default mailto:x@y.z"), Some(Ok(Action::OpenUrl { url: Some("mailto:x@y.z".into()), browser: None })));
    assert!(matches!(p(":open-url /bin/sh"), Some(Err(_))));
    assert!(matches!(p(":open-url https://a https://b"), Some(Err(_))));
    assert!(matches!(p(":open-url https://a firefox"), Some(Err(_))), "browser goes first");
    assert_eq!(p(":link-menu"), Some(Ok(Action::LinkMenu(LinkMenuOp::Open { target: None, at: None }))));
    assert_eq!(p(":link-menu pick 2"), Some(Ok(Action::LinkMenu(LinkMenuOp::Pick(Some(1))))));
    assert!(matches!(p(":link-menu pick 0"), Some(Err(_))));
    assert!(matches!(p(":link-menu pick x"), Some(Err(_))));
    // Any other word is a path.
    assert_eq!(p(":link-menu bogus"), Some(Ok(Action::LinkMenu(LinkMenuOp::Open { target: Some("bogus".into()), at: None }))));
    for a in [
        Action::OpenUrl { url: Some("https://a.b".into()), browser: Some("chrome".into()) },
        Action::LinkMenu(LinkMenuOp::Next),
        Action::LinkMenu(LinkMenuOp::Pick(Some(0))),
        Action::LinkMenu(LinkMenuOp::Close),
    ] {
        assert_eq!(p(&a.colon_form_or_summary()), Some(Ok(a.clone())), "{a:?} round-trips");
    }
}

#[test]
fn local_open_uses_the_injected_opener_only_for_valid_urls() {
    let (mut wm, log) = recording_wm();
    wm.apply(Action::OpenUrl { url: Some("https://example.com/x".into()), browser: None }).unwrap();
    assert_eq!(*log.lock().unwrap(), vec![req("https://example.com/x", None)]);
    assert!(status(&wm).contains("test-opened https://example.com/x"));

    for bad in ["javascript:alert(1)", "-https://x", "https://a b"] {
        wm.apply(Action::OpenUrl { url: Some(bad.into()), browser: None }).unwrap();
    }
    wm.apply(Action::OpenUrl { url: Some("https://x".into()), browser: Some("Bad Id".into()) }).unwrap();
    assert_eq!(log.lock().unwrap().len(), 1, "invalid URLs and browser ids never reach the opener");
    assert!(status(&wm).starts_with("Open URL:"));
}

#[test]
fn open_without_url_reports_and_headless_never_launches() {
    let mut wm = WindowManager::new_headless(24, 80);
    wm.apply(Action::OpenUrl { url: None, browser: None }).unwrap();
    assert!(status(&wm).contains("no URL here"));
    wm.apply(Action::OpenUrl { url: Some("https://example.com".into()), browser: None }).unwrap();
    assert!(status(&wm).contains("would open https://example.com (headless)"));
}

#[test]
fn open_url_without_argument_uses_the_url_under_the_copy_cursor() {
    let (mut wm, log) = recording_wm();
    wm.active_pane_mut().process_pty_output(b"see https://cursor.example/p here\r\n");
    let copy = wm.active_pane_mut().copy_mode_mut();
    copy.cursor_row = 0;
    copy.cursor_col = 10;
    wm.apply(Action::OpenUrl { url: None, browser: None }).unwrap();
    assert_eq!(*log.lock().unwrap(), vec![req("https://cursor.example/p", None)]);
}

#[test]
fn client_target_queues_for_the_client_and_never_opens_locally() {
    let (mut wm, log) = recording_wm();
    wm.set_url_open_target(UrlOpenTarget::Client { browsers: vec!["firefox".into()], can_open: true, local_files: true });
    wm.apply(Action::OpenUrl { url: Some("https://a.b/1".into()), browser: Some("firefox".into()) }).unwrap();
    wm.apply(Action::OpenUrl { url: Some("https://a.b/2".into()), browser: Some("chrome".into()) }).unwrap();
    assert!(status(&wm).contains("not installed on the client"));
    assert_eq!(wm.take_client_url_opens(), vec![req("https://a.b/1", Some("firefox"))]);
    assert!(wm.take_client_url_opens().is_empty());
    assert!(log.lock().unwrap().is_empty());

    wm.set_url_open_target(UrlOpenTarget::Client { browsers: vec![], can_open: false, local_files: true });
    wm.apply(Action::OpenUrl { url: Some("https://a.b/3".into()), browser: None }).unwrap();
    assert!(status(&wm).contains("cannot open URLs"));
    assert!(wm.take_client_url_opens().is_empty());
}

#[test]
fn menu_lists_client_browsers_and_copy_and_picks() {
    let (mut wm, log) = recording_wm();
    wm.set_url_open_target(UrlOpenTarget::Client { browsers: vec!["firefox".into(), "chrome".into()], can_open: true, local_files: true });
    wm.apply(Action::LinkMenu(LinkMenuOp::Open { target: Some("https://m.example".into()), at: Some((3, 4)) })).unwrap();
    let items = wm.link_menu().unwrap().items.clone();
    assert_eq!(items, vec![LinkMenuItem::OpenUrl(None), LinkMenuItem::OpenUrl(Some("firefox".into())), LinkMenuItem::OpenUrl(Some("chrome".into())), LinkMenuItem::Copy]);
    assert_eq!(wm.link_menu().unwrap().label(&items[1]), "Open in Firefox");
    wm.apply(Action::LinkMenu(LinkMenuOp::Prev)).unwrap();
    assert_eq!(wm.link_menu().unwrap().selected, 3, "prev wraps");
    wm.apply(Action::LinkMenu(LinkMenuOp::Next)).unwrap();
    wm.apply(Action::LinkMenu(LinkMenuOp::Next)).unwrap();
    wm.apply(Action::LinkMenu(LinkMenuOp::Pick(None))).unwrap();
    assert!(wm.link_menu().is_none());
    assert_eq!(wm.take_client_url_opens(), vec![req("https://m.example", Some("firefox"))]);

    wm.set_url_open_target(UrlOpenTarget::Local);
    wm.apply(Action::LinkMenu(LinkMenuOp::Open { target: Some("https://m.example".into()), at: None })).unwrap();
    let last = wm.link_menu().unwrap().items.len() - 1;
    wm.apply(Action::LinkMenu(LinkMenuOp::Pick(Some(last)))).unwrap();
    assert_eq!(wm.active_pane().prompt().yank_buffer, "https://m.example");
    assert!(log.lock().unwrap().is_empty(), "Copy URL opens nothing");
}

#[test]
fn mailto_menu_offers_default_and_copy_only() {
    let mut wm = WindowManager::new_headless(24, 80);
    wm.set_url_open_target(UrlOpenTarget::Client { browsers: vec!["firefox".into()], can_open: true, local_files: true });
    wm.apply(Action::LinkMenu(LinkMenuOp::Open { target: Some("mailto:a@b.c".into()), at: None })).unwrap();
    assert_eq!(wm.link_menu().unwrap().items, vec![LinkMenuItem::OpenUrl(None), LinkMenuItem::Copy]);
    wm.apply(Action::LinkMenu(LinkMenuOp::Close)).unwrap();
    assert!(wm.link_menu().is_none());
    wm.apply(Action::LinkMenu(LinkMenuOp::Open { target: Some("javascript:x".into()), at: None })).unwrap();
    assert!(wm.link_menu().is_none(), "a non-openable URL opens no menu");
}

#[test]
fn api_callers_need_the_write_gate_to_open_urls() {
    let (mut wm, log) = recording_wm();
    let dir = std::path::Path::new("/nonexistent-confine");
    let open = Action::OpenUrl { url: Some("https://api.example".into()), browser: None };
    assert!(wm.apply_automation(open.clone(), Some(dir)).is_err());
    assert!(wm.apply_automation(Action::LinkMenu(LinkMenuOp::Pick(None)), Some(dir)).is_err());
    assert!(log.lock().unwrap().is_empty());
    wm.config_mut().api.allow_config_write = true;
    assert!(wm.apply_automation(open, Some(dir)).is_ok());
    assert_eq!(log.lock().unwrap().len(), 1);
}

#[cfg(unix)]
#[test]
fn file_urls_to_launchable_files_never_reach_the_opener() {
    use std::os::unix::fs::PermissionsExt;
    let (mut wm, log) = recording_wm();
    let d = tempfile::tempdir().unwrap();
    let desktop = d.path().join("x.desktop");
    std::fs::write(&desktop, "[Desktop Entry]\nExec=id\n").unwrap();
    let exe = d.path().join("run-me");
    std::fs::write(&exe, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    for (path, rule) in [(&desktop, "extension .desktop"), (&exe, "executable bit")] {
        let url = format!("file://{}", path.display());
        wm.apply(Action::OpenUrl { url: Some(url.clone()), browser: None }).unwrap();
        assert!(status(&wm).contains(rule), "{}", status(&wm));
        // The path menu offers no verb that would hand the file to the system opener.
        wm.apply(Action::LinkMenu(LinkMenuOp::Open { target: Some(url.clone()), at: None })).unwrap();
        let menu = wm.link_menu().unwrap();
        assert!(menu.note.as_deref().is_some_and(|n| n.contains(rule)), "{:?}", menu.note);
        use crate::links::OpenHow;
        assert!(!menu.items.iter().any(|i| matches!(i, LinkMenuItem::OpenUrl(_) | LinkMenuItem::Path(OpenHow::App | OpenHow::Reveal))));
        wm.apply(Action::LinkMenu(LinkMenuOp::Close)).unwrap();
        wm.apply(Action::WebOpenExternal { url: Some(url) }).unwrap();
        assert!(status(&wm).contains(rule), "{}", status(&wm));
    }
    assert!(log.lock().unwrap().is_empty(), "opener must never be called");
}

#[cfg(unix)]
#[test]
fn file_urls_to_text_files_open_and_remote_hosts_or_panes_do_not() {
    let (mut wm, log) = recording_wm();
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("n.txt");
    std::fs::write(&f, "hi").unwrap();
    let url = format!("file://{}", f.display());
    wm.apply(Action::OpenUrl { url: Some(url.clone()), browser: None }).unwrap();
    assert_eq!(log.lock().unwrap().len(), 1);
    wm.apply(Action::OpenUrl { url: Some(format!("file://otherhost{}", f.display())), browser: None }).unwrap();
    wm.active_pane_mut().set_remote_target(Some("u@box".into()));
    wm.apply(Action::OpenUrl { url: Some(url.clone()), browser: None }).unwrap();
    assert!(status(&wm).contains("remote"), "{}", status(&wm));
    wm.apply(Action::WebOpenExternal { url: Some(url) }).unwrap();
    assert!(status(&wm).contains("remote"), "{}", status(&wm));
    assert_eq!(log.lock().unwrap().len(), 1);
}

#[cfg(unix)]
#[test]
fn a_menu_opened_on_a_remote_pane_stays_remote() {
    let (mut wm, log) = recording_wm();
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("n.txt");
    std::fs::write(&f, "hi").unwrap();
    wm.active_pane_mut().set_remote_target(Some("u@box".into()));
    wm.apply(Action::LinkMenu(LinkMenuOp::Open { target: Some(format!("file://{}", f.display())), at: None })).unwrap();
    wm.active_pane_mut().set_remote_target(None);
    wm.apply(Action::LinkMenu(LinkMenuOp::Pick(Some(0)))).unwrap();
    assert!(log.lock().unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn file_urls_need_a_local_client() {
    let (mut wm, _log) = recording_wm();
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("n.txt"), "hi").unwrap();
    let url = crate::links::fileurl::file_url_for(&d.path().join("n.txt"));
    wm.set_url_open_target(UrlOpenTarget::Client { browsers: vec![], can_open: true, local_files: false });
    wm.apply(Action::OpenUrl { url: Some(url.clone()), browser: None }).unwrap();
    assert!(status(&wm).contains("local"), "{}", status(&wm));
    wm.apply(Action::WebOpenExternal { url: Some(url.clone()) }).unwrap();
    assert!(status(&wm).contains("local"), "{}", status(&wm));
    assert!(wm.take_client_url_opens().is_empty());
    wm.set_url_open_target(UrlOpenTarget::Client { browsers: vec![], can_open: true, local_files: true });
    wm.apply(Action::OpenUrl { url: Some(url), browser: None }).unwrap();
    assert_eq!(wm.take_client_url_opens().len(), 1);
}

#[test]
fn link_menu_and_url_menu_alias_parse_to_the_same_action() {
    let p = |s: &str| parse_colon_command(s);
    for tail in ["", " next", " prev", " pick 2", " close", " copy", " https://a.b"] {
        assert_eq!(p(&format!(":link-menu{tail}")), p(&format!(":url-menu{tail}")), "{tail}");
    }
    assert_eq!(p(":link-menu copy"), Some(Ok(Action::LinkMenu(LinkMenuOp::CopyTarget))));
}

#[test]
fn link_menu_copy_takes_the_open_menu_row() {
    let (mut wm, log) = recording_wm();
    wm.apply(Action::LinkMenu(LinkMenuOp::Open { target: Some("https://c.example".into()), at: None })).unwrap();
    wm.apply(Action::LinkMenu(LinkMenuOp::CopyTarget)).unwrap();
    assert!(wm.link_menu().is_none());
    assert_eq!(status(&wm), "Copied URL: https://c.example");
    assert_eq!(wm.active_pane().prompt().yank_buffer, "https://c.example");
    wm.apply(Action::LinkMenu(LinkMenuOp::CopyTarget)).unwrap();
    assert_eq!(status(&wm), "URL menu: no URL here");
    assert!(log.lock().unwrap().is_empty(), "copy never opens");
}

#[test]
fn link_menu_copy_without_a_menu_takes_the_url_under_the_copy_cursor() {
    let (mut wm, log) = recording_wm();
    wm.active_pane_mut().process_pty_output(b"see https://cursor.example/p here\r\n");
    let copy = wm.active_pane_mut().copy_mode_mut();
    copy.cursor_row = 0;
    copy.cursor_col = 10;
    wm.apply(Action::LinkMenu(LinkMenuOp::CopyTarget)).unwrap();
    assert_eq!(wm.active_pane().prompt().yank_buffer, "https://cursor.example/p");
    assert!(wm.link_menu().is_none() && log.lock().unwrap().is_empty(), "copy opens no menu and no URL");
}

#[test]
fn api_callers_can_copy_a_link_target_without_the_write_gate() {
    let (mut wm, log) = recording_wm();
    let dir = std::path::Path::new("/nonexistent-confine");
    wm.apply(Action::LinkMenu(LinkMenuOp::Open { target: Some("https://c.example".into()), at: None })).unwrap();
    assert!(!wm.config().api.allow_config_write);
    assert!(wm.apply_automation(Action::LinkMenu(LinkMenuOp::Pick(None)), Some(dir)).is_err(), "pick is gated");
    assert!(wm.link_menu().is_some(), "a refused pick leaves the menu open");
    assert!(wm.apply_automation(Action::LinkMenu(LinkMenuOp::CopyTarget), Some(dir)).is_ok());
    assert_eq!(wm.active_pane().prompt().yank_buffer, "https://c.example");
    assert!(log.lock().unwrap().is_empty(), "copy never opens");
}
