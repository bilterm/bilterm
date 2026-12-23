//! Window moves between sessions must not lose windows, programs or per-window state: saved
//! targets, bulk moves, the `window.move` reply, floated windows and the source's cleanup.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use bilterm::api::json::JsonValue;
use bilterm::api::rpc::AutomationControlPlane;
use bilterm::wm::split_tree::SplitDirection;
use bilterm::wm::{FloatingWindowGeometry, WindowManager};

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn isolated<T>(f: impl FnOnce(&Path) -> T) -> T {
    let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    unsafe {
        std::env::set_var("XDG_CONFIG_HOME", dir.path());
        std::env::set_var("XDG_STATE_HOME", dir.path());
    }
    f(dir.path())
}

fn sessions_dir(dir: &Path) -> PathBuf {
    dir.join("sessions")
}

fn headless(dir: &Path) -> WindowManager {
    let mut wm = WindowManager::new_headless(24, 80);
    wm.config_mut().session_dir = Some(sessions_dir(dir).to_string_lossy().into_owned());
    wm
}

/// Sessions "default" (active) and "b", each with windows 1 and 2.
fn two_sessions(dir: &Path) -> WindowManager {
    let mut wm = headless(dir);
    wm.split_focused(SplitDirection::Vertical).unwrap();
    wm.create_new_session(Some("b"), false).unwrap();
    wm.split_focused(SplitDirection::Vertical).unwrap();
    wm.switch_to_session_preserving_panes("default").unwrap();
    wm
}

fn mark(wm: &mut WindowManager, id: usize, text: &str) {
    wm.pane_mut(id).unwrap().process_pty_output(format!("{text}\r\n").as_bytes());
}

fn shows(wm: &WindowManager, id: usize, text: &str) -> bool {
    wm.pane(id).is_some_and(|p| p.vt().snapshot().contents().contains(text))
}

/// Writes a session file `name` this build refuses to read (newer format).
fn save_unreadable_session(dir: &Path, name: &str) {
    headless(dir).save_session(name).unwrap();
    let path = sessions_dir(dir).join(format!("{name}.toml"));
    let text = std::fs::read_to_string(&path).unwrap();
    let version = text.lines().find(|l| l.starts_with("format_version")).unwrap();
    std::fs::write(&path, text.replace(version, "format_version = 9999")).unwrap();
}

#[test]
fn failed_restore_of_a_saved_target_keeps_every_live_window() {
    isolated(|dir| {
        save_unreadable_session(dir, "newer");
        let mut wm = two_sessions(dir);
        mark(&mut wm, 1, "LIVE_ONE");

        assert!(wm.move_window_to_session(Some(1), "newer", true).is_err());
        assert!(wm.move_window_from_session(Some(1), Some("b"), "newer", false).is_err());
        assert_eq!(wm.config().history_session, "default");
        assert_eq!(wm.pane_count(), 2);
        assert!(shows(&wm, 1, "LIVE_ONE"));
        assert_eq!(wm.window_manage().background_sessions["b"].panes.len(), 2);
    });
}

/// A session saved under the name of one still waiting to be restored: the background restore
/// must not rebuild over the running windows.
#[test]
fn background_restore_never_replaces_the_live_session() {
    isolated(|dir| {
        let mut wm = headless(dir);
        let mut waiting = headless(dir).snapshot_session("work");
        waiting.name = "work".to_string();
        assert_eq!(wm.restore_adopt_pending(vec![waiting]), 1);
        wm.save_and_activate_session(Some("work")).unwrap();
        wm.split_focused(SplitDirection::Vertical).unwrap();
        mark(&mut wm, 1, "LIVE_ONE");
        wm.config_mut().restore.background = bilterm::config::restore::RestoreBackground::Trickle;

        wm.restore_tick_ms(10);

        assert_eq!(wm.config().history_session, "work");
        assert_eq!(wm.pane_count(), 2, "running window was dropped");
        assert!(shows(&wm, 1, "LIVE_ONE"), "running window was replaced");
    });
}

#[test]
fn failed_bulk_move_leaves_no_trace() {
    isolated(|dir| {
        save_unreadable_session(dir, "newer");
        let mut wm = two_sessions(dir);
        wm.window_manage_mut().selected_windows.extend([1, 2]);
        let undo = wm.window_manage().undo_stack.len();

        let op = bilterm::wm::window_manage::WindowBulkOp::Move { target_session: "newer".to_string() };
        assert!(wm.apply_bulk_op(&op).is_err());

        assert_eq!(wm.pane_count(), 2);
        assert_eq!(wm.window_manage().selected_windows.len(), 2);
        assert_eq!(wm.window_manage().undo_stack.len(), undo, "a move that did nothing is undoable");
    });
}

#[test]
fn rpc_window_move_returns_the_number_the_window_landed_under() {
    isolated(|dir| {
        let wm = two_sessions(dir);
        let mut cp = AutomationControlPlane::new(wm, ratatui::layout::Rect::new(0, 0, 80, 24));
        let params = JsonValue::obj([
            ("window_id", JsonValue::Number(2)),
            ("target_session", JsonValue::String("b".to_string())),
        ]);

        let res = cp.dispatch_method("window.move", &params).unwrap();

        assert_eq!(res.get("window_id").and_then(JsonValue::as_usize), Some(3));
        assert_eq!(res.get("previous_window_id").and_then(JsonValue::as_usize), Some(2));
    });
}

#[test]
fn floated_window_stays_floated_after_a_move() {
    isolated(|dir| {
        let mut wm = two_sessions(dir);
        wm.float_window(2).unwrap();

        wm.move_window_to_session(Some(2), "b", false).unwrap();

        let bg = &wm.window_manage().background_sessions["b"];
        assert!(bg.float_layer.contains(3), "moved window lost its float");
        assert!(!bg.split_tree.contains(3), "floated window also tiled: {:?}", bg.split_tree);
        assert!(!wm.is_floated(2));
    });
}

#[test]
fn custom_position_follows_the_moved_window() {
    isolated(|dir| {
        let mut wm = two_sessions(dir);
        let place = FloatingWindowGeometry {
            x_offset: Some(7),
            y_offset: Some(3),
            width: Some(33),
            height: Some(9),
            minimized: false,
        };
        let mut snap = wm.snapshot_session("default");
        snap.z_geometries.insert("2".to_string(), place);
        wm.apply_saved_session_snapshot(&snap);

        wm.move_window_to_session(Some(2), "b", false).unwrap();

        let bg = &wm.window_manage().background_sessions["b"];
        assert_eq!(bg.z_stack.geometries().get(&3), Some(&place));
    });
}

#[test]
fn moving_the_only_tiled_window_leaves_no_ghost_leaf() {
    isolated(|dir| {
        let mut wm = two_sessions(dir);
        wm.float_window(2).unwrap();

        wm.move_window_to_session(Some(1), "b", false).unwrap();

        assert_eq!(wm.split_tree().leaves(), vec![2], "the layout still names a window that left");
        wm.unfloat_window(2).unwrap();
        assert_eq!(wm.split_tree().leaves(), vec![2]);
    });
}
