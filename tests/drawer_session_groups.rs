//! Navigator drawer: the session order is fixed (persisted, user-arranged) whatever is active or
//! saved; `:drawer delete` and the context menu delete a session after a confirming repeat.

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

/// Session rows in drawer order.
fn layout(wm: &WindowManager) -> Vec<String> {
    wm.drawer_rows()
        .into_iter()
        .filter_map(|r| match r.kind {
            DrawerRowKind::SessionHeader(n) => Some(n),
            _ => None,
        })
        .collect()
}

#[test]
fn the_order_never_depends_on_which_session_is_active() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = setup(dir.path(), &["alpha", "beta", "gamma"], "beta");
    let before = layout(&wm);
    assert_eq!(before.len(), 3, "{before:?}");
    for active in ["alpha", "gamma", "beta", "gamma", "alpha"] {
        wm.config_mut().history_session = active.to_string();
        run(&mut wm, ":drawer");
        assert_eq!(layout(&wm), before, "activating {active} moved a row");
    }
}

#[test]
fn a_dragged_order_is_kept_across_activation() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = setup(dir.path(), &["alpha", "beta", "gamma"], "beta");
    run(&mut wm, ":session move gamma top");
    let moved = layout(&wm);
    assert_eq!(moved.first().map(String::as_str), Some("gamma"), "{moved:?}");
    for active in ["alpha", "beta", "gamma"] {
        wm.config_mut().history_session = active.to_string();
        run(&mut wm, ":drawer");
        assert_eq!(layout(&wm), moved, "activating {active} undid the arrangement");
    }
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

/// Titles of the saved-window rows in drawer order.
fn saved_windows(wm: &WindowManager) -> Vec<(String, String)> {
    wm.drawer_rows()
        .into_iter()
        .filter_map(|r| match r.kind {
            DrawerRowKind::SavedWindow { session, .. } => Some((session, r.title)),
            _ => None,
        })
        .collect()
}

/// A saved session `name` with `titles` as windows, made by saving a headless workspace.
fn save_session_with_windows(dir: &std::path::Path, name: &str, titles: &[&str]) {
    let mut other = WindowManager::new_headless(30, 100);
    other.config_mut().session_dir = Some(dir.to_str().unwrap().to_string());
    for i in 1..titles.len() {
        let _ = i;
        run(&mut other, ":drawer new-pane");
    }
    other.save_session(name).unwrap();
}

#[test]
fn expand_all_lists_the_windows_of_saved_sessions_and_collapse_all_hides_them() {
    let dir = tempfile::tempdir().unwrap();
    save_session_with_windows(dir.path(), "alpha", &["build", "logs"]);
    let mut wm = setup(dir.path(), &["beta"], "beta");
    assert!(saved_windows(&wm).is_empty(), "saved sessions start folded");
    run(&mut wm, ":drawer expand all");
    let w: Vec<_> = saved_windows(&wm).into_iter().filter(|(s, _)| s == "alpha").collect();
    assert_eq!(w.len(), 2, "expand all must list both saved windows of alpha: {:?}", layout(&wm));
    run(&mut wm, ":drawer collapse all");
    assert!(saved_windows(&wm).is_empty());
}

#[test]
fn folding_a_saved_session_row_toggles_only_that_session() {
    let dir = tempfile::tempdir().unwrap();
    save_session_with_windows(dir.path(), "alpha", &["one"]);
    save_session_with_windows(dir.path(), "gamma", &["two"]);
    let mut wm = setup(dir.path(), &["beta"], "beta");
    let idx = wm
        .drawer_rows()
        .iter()
        .position(|r| matches!(&r.kind, DrawerRowKind::SessionHeader(n) if n == "alpha"))
        .unwrap();
    let _ = wm.apply_drawer_nav(DrawerNavOp::Row(idx));
    let _ = wm.apply_drawer_nav(DrawerNavOp::Unfold);
    let w = saved_windows(&wm);
    assert!(!w.is_empty() && w.iter().all(|(s, _)| s == "alpha"), "only alpha unfolds: {w:?}");
}

#[test]
fn activating_a_saved_window_row_restores_its_session_without_moving_rows() {
    let dir = tempfile::tempdir().unwrap();
    save_session_with_windows(dir.path(), "alpha", &["one"]);
    let mut wm = setup(dir.path(), &["beta"], "beta");
    run(&mut wm, ":drawer expand all");
    let before = layout(&wm);
    let idx = wm.drawer_rows().iter().position(|r| matches!(r.kind, DrawerRowKind::SavedWindow { .. })).unwrap();
    let _ = wm.apply_drawer_nav(DrawerNavOp::Row(idx));
    let _ = wm.apply_drawer_nav(DrawerNavOp::Activate);
    assert_eq!(wm.config().history_session, "alpha");
    assert_eq!(layout(&wm), before, "restoring a saved session must not reorder the list");
}
