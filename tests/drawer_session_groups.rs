//! Navigator drawer: running sessions above a divider, saved-only below; `:drawer delete` and the
//! context menu delete a session after a confirming repeat; the selection follows a session that
//! changes group.

use bilterm::colon_command::parse_colon_command;
use bilterm::wm::drawer::{DrawerNavOp, NavigatorMenuEntry};
use bilterm::wm::{DrawerRowKind, WindowManager};

fn isolate_xdg() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let dir = std::env::temp_dir().join(format!("bilterm-drawer-groups-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        unsafe {
            std::env::set_var("XDG_CONFIG_HOME", dir.join("config"));
            std::env::set_var("XDG_STATE_HOME", dir.join("state"));
            std::env::set_var("XDG_DATA_HOME", dir.join("data"));
        }
    });
}

fn run(wm: &mut WindowManager, cmd: &str) {
    let _ = wm.apply(parse_colon_command(cmd).unwrap().unwrap());
}

fn setup(dir: &std::path::Path, names: &[&str], active: &str) -> WindowManager {
    isolate_xdg();
    let mut wm = WindowManager::new_headless(30, 100);
    run(&mut wm, ":set drawer.style navigator");
    wm.config_mut().session_dir = Some(dir.to_str().unwrap().to_string());
    for n in names {
        std::fs::write(dir.join(format!("{n}.toml")), "").unwrap();
    }
    wm.config_mut().history_session = active.to_string();
    run(&mut wm, ":drawer");
    wm
}

/// Session and divider rows in drawer order, as text (`~` marks the divider).
fn layout(wm: &WindowManager) -> Vec<String> {
    wm.drawer_rows()
        .into_iter()
        .filter_map(|r| match r.kind {
            DrawerRowKind::SessionHeader(n) => Some(n),
            DrawerRowKind::Divider(_) => Some("~".to_string()),
            _ => None,
        })
        .collect()
}

#[test]
fn saved_sessions_sit_below_a_divider() {
    let dir = tempfile::tempdir().unwrap();
    let wm = setup(dir.path(), &["alpha", "beta", "gamma"], "beta");
    let l = layout(&wm);
    let div = l.iter().position(|n| n == "~").expect("a divider between running and saved");
    assert_eq!(l[..div], ["beta"], "{l:?}");
    assert_eq!(l[div + 1..], ["alpha", "gamma"], "{l:?}");
    assert_eq!(l.iter().filter(|n| *n == "~").count(), 1);
}

#[test]
fn no_divider_when_every_session_is_running_or_none_is() {
    let dir = tempfile::tempdir().unwrap();
    let wm = setup(dir.path(), &[], "solo");
    assert!(!layout(&wm).contains(&"~".to_string()), "{:?}", layout(&wm));
}

#[test]
fn activating_a_saved_session_keeps_each_group_stable() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = setup(dir.path(), &["alpha", "beta", "gamma"], "beta");
    let saved = |wm: &WindowManager| {
        let l = layout(wm);
        let div = l.iter().position(|n| n == "~").unwrap_or(l.len());
        l[div.min(l.len())..].iter().filter(|n| *n != "~").cloned().collect::<Vec<_>>()
    };
    assert_eq!(saved(&wm), ["alpha", "gamma"]);
    // The newly active session crosses the divider; the sessions left below keep their order.
    // (The headless switch here does not park `beta`, so it counts as saved.)
    wm.config_mut().history_session = "alpha".to_string();
    run(&mut wm, ":drawer");
    assert_eq!(saved(&wm), ["beta", "gamma"]);
    let l = layout(&wm);
    assert!(l.iter().position(|n| n == "alpha") < l.iter().position(|n| n == "~"), "{l:?}");
}

#[test]
fn delete_session_needs_a_repeat_and_removes_the_saved_layout() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = setup(dir.path(), &["alpha", "beta", "gamma"], "beta");
    let file = dir.path().join("gamma.toml");
    assert!(file.exists());
    run(&mut wm, ":drawer delete gamma");
    assert!(file.exists(), "the first delete only arms it");
    assert!(layout(&wm).contains(&"gamma".to_string()));
    run(&mut wm, ":drawer delete gamma");
    assert!(!file.exists(), "the repeat deletes the saved layout");
    assert!(!layout(&wm).contains(&"gamma".to_string()), "{:?}", layout(&wm));
}

#[test]
fn another_command_disarms_a_pending_delete() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = setup(dir.path(), &["alpha", "beta"], "beta");
    run(&mut wm, ":drawer delete alpha");
    let _ = wm.apply_drawer_nav(DrawerNavOp::Next);
    run(&mut wm, ":drawer delete alpha");
    assert!(dir.path().join("alpha.toml").exists(), "a key in between cancels the pending delete");
}

#[test]
fn the_only_session_is_never_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = setup(dir.path(), &[], "solo");
    run(&mut wm, ":drawer delete solo");
    run(&mut wm, ":drawer delete solo");
    assert!(layout(&wm).contains(&"solo".to_string()));
}

#[test]
fn context_menu_offers_delete_session() {
    assert!(NavigatorMenuEntry::ALL.contains(&NavigatorMenuEntry::DeleteSession));
    assert_eq!(NavigatorMenuEntry::DeleteSession.label(), "Delete session");
    let dir = tempfile::tempdir().unwrap();
    let mut wm = setup(dir.path(), &["alpha", "beta"], "beta");
    let idx = wm
        .drawer_rows()
        .iter()
        .position(|r| matches!(&r.kind, DrawerRowKind::SessionHeader(n) if n == "alpha"))
        .unwrap();
    let _ = wm.apply_drawer_nav(DrawerNavOp::Row(idx));
    NavigatorMenuEntry::DeleteSession.apply(&mut wm);
    assert!(dir.path().join("alpha.toml").exists());
    NavigatorMenuEntry::DeleteSession.apply(&mut wm);
    assert!(!dir.path().join("alpha.toml").exists());
}

#[test]
fn divider_row_does_nothing_when_activated() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = setup(dir.path(), &["alpha", "beta"], "beta");
    let idx = wm.drawer_rows().iter().position(|r| matches!(r.kind, DrawerRowKind::Divider(_))).unwrap();
    let _ = wm.apply_drawer_nav(DrawerNavOp::Row(idx));
    let before = layout(&wm);
    let _ = wm.apply_drawer_nav(DrawerNavOp::Activate);
    assert_eq!(layout(&wm), before);
}
