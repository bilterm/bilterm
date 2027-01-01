use super::*;
use crate::action::Action;
use crate::wm::link_menu::LinkMenuOp;
use std::sync::{Arc, Mutex};

type Launches = Arc<Mutex<Vec<(String, Vec<String>)>>>;

fn wm() -> (WindowManager, Launches) {
    let mut wm = WindowManager::new_headless(24, 80);
    let log: Launches = Arc::default();
    let sink = log.clone();
    wm.set_path_launcher(Some(Box::new(move |p, a| {
        sink.lock().unwrap().push((p.to_string(), a.to_vec()));
        Ok(())
    })));
    (wm, log)
}

fn with(path: &Path) -> Action {
    Action::OpenPath { path: path.to_str().unwrap().into(), line: None, col: None, how: OpenHow::With }
}

fn labels(wm: &WindowManager) -> Vec<String> {
    let menu = wm.link_menu().expect("menu open");
    menu.items.iter().map(|i| menu.label(i)).collect()
}

fn pick(wm: &mut WindowManager, label: &str) {
    let row = labels(wm).iter().position(|l| l == label).unwrap_or_else(|| panic!("{label}: {:?}", labels(wm)));
    wm.apply(Action::LinkMenu(LinkMenuOp::Pick(Some(row)))).unwrap();
}

/// A data directory with two editors and a browser, all of which are the program `tool` in it.
#[cfg(target_os = "linux")]
fn apps_dir() -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let dir = crate::links::path::canonical(d.path()).unwrap();
    std::fs::create_dir_all(dir.join("applications")).unwrap();
    let tool = dir.join("tool");
    std::fs::write(&tool, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    for (id, name, args, mime) in [
        ("b", "Beta", "--b %f", "text/plain"),
        ("a", "Alpha", "--a %U", "text/plain"),
        ("w", "Web", "--w %u", "x-scheme-handler/https;x-scheme-handler/mailto"),
    ] {
        let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec={} {args}\nMimeType={mime};\n", tool.display());
        std::fs::write(dir.join(format!("applications/{id}.desktop")), text).unwrap();
    }
    d
}

#[cfg(target_os = "linux")]
#[test]
fn a_file_opens_with_the_application_picked_from_the_list() {
    let (mut wm, log) = wm();
    let d = apps_dir();
    let dir = crate::links::path::canonical(d.path()).unwrap();
    wm.set_app_dirs(Some(vec![dir.clone()]));
    let file = dir.join("my notes.zz");
    std::fs::write(&file, "x\n").unwrap();
    let anchor = Some((5, 5));
    wm.apply(Action::LinkMenu(LinkMenuOp::Open { target: Some(file.to_str().unwrap().into()), at: anchor })).unwrap();
    pick(&mut wm, "Open with…");
    assert_eq!(labels(&wm), ["Alpha", "Beta"]);
    assert_eq!(wm.link_menu().unwrap().anchor, anchor, "the list hangs where the menu did");
    assert!(log.lock().unwrap().is_empty(), "nothing starts before a choice");
    pick(&mut wm, "Beta");
    assert!(wm.link_menu().is_none());
    let want = (dir.join("tool").to_str().unwrap().to_string(), vec!["--b".to_string(), file.to_str().unwrap().to_string()]);
    assert_eq!(*log.lock().unwrap(), [want]);

    // The command reaches the same list.
    wm.apply(with(&file)).unwrap();
    assert_eq!(labels(&wm), ["Alpha", "Beta"]);
}

#[cfg(target_os = "linux")]
#[test]
fn a_url_opens_with_the_application_picked_from_the_list() {
    let (mut wm, log) = wm();
    let d = apps_dir();
    wm.set_app_dirs(Some(vec![d.path().to_path_buf()]));
    for url in ["https://example.com/a?b=1&c=2", "mailto:a@example.com"] {
        wm.apply(Action::LinkMenu(LinkMenuOp::Open { target: Some(url.into()), at: None })).unwrap();
        pick(&mut wm, "Open with…");
        assert_eq!(labels(&wm), ["Web"]);
        pick(&mut wm, "Web");
        assert_eq!(log.lock().unwrap().pop().unwrap().1, ["--w", url]);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_file_that_became_launchable_is_refused_when_it_is_picked() {
    use std::os::unix::fs::PermissionsExt;
    let (mut wm, log) = wm();
    let d = apps_dir();
    wm.set_app_dirs(Some(vec![d.path().to_path_buf()]));
    let file = d.path().join("a.txt");
    std::fs::write(&file, "x\n").unwrap();
    wm.apply(with(&file)).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    pick(&mut wm, "Alpha");
    assert!(log.lock().unwrap().is_empty());
    let e = wm.apply_automation(with(&file), None).unwrap_err();
    assert!(e.to_string().contains("launchable"), "{e}");
    assert!(wm.link_menu().is_none());
}

#[cfg(target_os = "linux")]
#[test]
fn no_matching_application_is_reported() {
    let (mut wm, _log) = wm();
    let d = tempfile::tempdir().unwrap();
    wm.set_app_dirs(Some(vec![d.path().to_path_buf()]));
    let file = d.path().join("a.txt");
    std::fs::write(&file, "x\n").unwrap();
    let e = wm.apply_automation(with(&file), None).unwrap_err();
    assert!(e.to_string().contains("no installed application"), "{e}");
    assert!(wm.link_menu().is_none());
}

#[test]
fn a_local_client_is_offered_its_browsers_for_a_file() {
    let (mut wm, log) = wm();
    let d = tempfile::tempdir().unwrap();
    let file = crate::links::path::canonical(d.path()).unwrap().join("a.txt");
    std::fs::write(&file, "x\n").unwrap();
    let client = |local_files| UrlOpenTarget::Client { browsers: vec!["firefox".into()], can_open: true, local_files };
    wm.set_url_open_target(client(true));
    wm.apply(with(&file)).unwrap();
    pick(&mut wm, "Open in Firefox");
    let url = crate::links::fileurl::file_url_for(&file);
    assert_eq!(wm.take_client_url_opens(), [UrlOpenRequest { url, browser: Some("firefox".into()) }]);
    wm.set_url_open_target(client(false));
    let e = wm.apply_automation(with(&file), None).unwrap_err();
    assert!(e.to_string().contains("local client"), "{e}");
    assert!(log.lock().unwrap().is_empty() && wm.take_client_url_opens().is_empty());
}

#[test]
fn an_api_caller_without_the_write_gate_cannot_choose_an_application() {
    let (wm, _log) = wm();
    assert!(wm.config_write_denied(&with(Path::new("/w/a"))).is_some());
}

#[test]
fn system_choosers_get_the_target_as_one_argument() {
    let target = "/w/a \"b\"; $(id).txt";
    assert_eq!(chooser_command(OpenerPlatform::Linux, target, false), None);
    let (program, args) = chooser_command(OpenerPlatform::MacOs, target, false).unwrap();
    assert_eq!(program, "/usr/bin/osascript");
    assert_eq!(args.last().map(String::as_str), Some(target));
    assert!(args[..args.len() - 1].iter().all(|a| !a.contains("/w/a")), "the target is never part of the script");
    assert_eq!(chooser_command(OpenerPlatform::Windows, target, false), Some((WINDOWS_CHOOSER.into(), vec![target.into()])));
    assert_eq!(chooser_command(OpenerPlatform::Windows, "https://x", true), None);
}
