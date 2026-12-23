//! No window operation may end a running program by accident: undoing a move brings the same
//! process back, a session name in use is not taken over, and closing a window leaves the layout
//! sound. Real PTY shells.
#![cfg(unix)]

use bilterm::wm::split_tree::SplitDirection;
use bilterm::wm::window_manage::WindowBulkOp;
use bilterm::wm::WindowManager;

/// Kills the shells a test started, however it ends.
struct Reap(Vec<u32>);

impl Drop for Reap {
    fn drop(&mut self) {
        for &pid in &self.0 {
            unsafe { libc::kill(pid as i32, libc::SIGKILL) };
        }
    }
}

/// Waits out the asynchronous PTY reaper, which is what would kill a dropped window's child.
fn all_alive(pids: &[u32]) -> bool {
    std::thread::sleep(std::time::Duration::from_millis(200));
    pids.iter().all(|&pid| unsafe { libc::kill(pid as i32, 0) == 0 })
}

fn ws() -> (WindowManager, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = WindowManager::spawn_default(24, 80).expect("workspace");
    wm.config_mut().session_dir = Some(dir.path().to_string_lossy().into_owned());
    (wm, dir)
}

fn pid(wm: &WindowManager, id: usize) -> u32 {
    wm.pane(id).and_then(|p| p.child_pid()).unwrap_or_else(|| panic!("window {id} has no program"))
}

fn parked_pid(wm: &WindowManager, session: &str, id: usize) -> Option<u32> {
    wm.window_manage().background_sessions.get(session)?.panes.get(&id)?.child_pid()
}

/// Every running program reachable in any session.
fn reachable(wm: &WindowManager) -> Vec<u32> {
    let parked = wm.window_manage().background_sessions.values().flat_map(|s| s.panes.values());
    let mut out: Vec<u32> = parked.chain(wm.panes().values()).filter_map(|p| p.child_pid()).collect();
    out.sort_unstable();
    out
}

/// "default" (active, windows 1 and 2) and "b" (window 1); returns their pids.
fn two_sessions() -> (WindowManager, tempfile::TempDir, [u32; 3], Reap) {
    let (mut wm, dir) = ws();
    let home = wm.config().history_session.clone();
    assert_eq!(home, "default");
    wm.split_focused(SplitDirection::Vertical).unwrap();
    wm.create_new_session(Some("b"), false).unwrap();
    let b1 = pid(&wm, 1);
    wm.switch_to_session_preserving_panes("default").unwrap();
    let pids = [pid(&wm, 1), pid(&wm, 2), b1];
    (wm, dir, pids, Reap(pids.to_vec()))
}

#[test]
fn undo_of_a_move_brings_the_same_program_back() {
    let (mut wm, _d, pids, _r) = two_sessions();
    let tree = wm.split_tree().clone();
    wm.move_window_to_session(Some(2), "b", false).unwrap();

    wm.undo_topology().unwrap();

    assert!(all_alive(&pids), "undo ended a program");
    assert_eq!((pid(&wm, 1), pid(&wm, 2)), (pids[0], pids[1]), "not the same processes");
    assert_eq!(wm.split_tree(), &tree);
    assert_eq!(parked_pid(&wm, "b", 1), Some(pids[2]));
    assert_eq!(reachable(&wm).len(), 3, "a replacement shell was started");
}

#[test]
fn undo_of_a_switching_move_returns_to_the_source() {
    let (mut wm, _d, pids, _r) = two_sessions();
    wm.move_window_to_session(Some(2), "b", true).unwrap();

    wm.undo_topology().unwrap();

    assert!(all_alive(&pids));
    assert_eq!(wm.config().history_session, "default");
    assert_eq!(pid(&wm, 2), pids[1]);
    assert_eq!(parked_pid(&wm, "b", 1), Some(pids[2]));
    assert_eq!(reachable(&wm).len(), 3);
}

#[test]
fn undo_of_a_move_between_parked_and_active() {
    let (mut wm, _d, pids, _r) = two_sessions();
    wm.move_window_from_session(Some(1), Some("b"), "default", false).unwrap();
    let mut live = reachable(&wm);
    let _fresh = Reap(live.clone());

    wm.undo_topology().unwrap();

    assert!(all_alive(&pids));
    live = reachable(&wm);
    assert!(all_alive(&live));
    assert_eq!(wm.config().history_session, "default");
    assert_eq!((pid(&wm, 1), pid(&wm, 2)), (pids[0], pids[1]));
    assert_eq!(wm.pane_count(), 2);
    assert_eq!(parked_pid(&wm, "b", 1), Some(pids[2]), "b's window did not come back");
}

/// The number the window had was taken again after the move.
#[test]
fn undo_of_a_move_when_the_number_was_reused() {
    let (mut wm, _d, pids, mut r) = two_sessions();
    wm.move_window_to_session(Some(2), "b", false).unwrap();
    wm.switch_to_session_preserving_panes("b").unwrap();
    wm.switch_to_session_preserving_panes("default").unwrap();
    assert_eq!(wm.split_focused(SplitDirection::Vertical).unwrap(), 2);
    let newer = pid(&wm, 2);
    r.0.push(newer);

    wm.undo_topology().unwrap();

    assert!(all_alive(&[pids[0], pids[1], pids[2], newer]));
    assert_eq!(pid(&wm, 2), pids[1]);
    assert!(reachable(&wm).contains(&newer), "the newer window is kept and reachable");
}

#[test]
fn one_undo_reverts_a_whole_bulk_move() {
    let (mut wm, _d, pids, mut r) = two_sessions();
    wm.window_manage_mut().selected_windows.extend([1, 2]);
    wm.apply_bulk_op(&WindowBulkOp::Move { target_session: "b".to_string() }).unwrap();
    let fresh = pid(&wm, wm.active_pane_id());
    r.0.push(fresh);

    wm.undo_topology().unwrap();

    assert!(all_alive(&[pids[0], pids[1], pids[2], fresh]), "undo ended a program");
    assert_eq!((pid(&wm, 1), pid(&wm, 2)), (pids[0], pids[1]));
    assert_eq!(wm.pane_count(), 2);
    assert_eq!(parked_pid(&wm, "b", 1), Some(pids[2]));
    assert_eq!(wm.window_manage().background_sessions["b"].panes.len(), 1);
}

#[test]
fn saving_under_a_running_session_name_is_refused() {
    let (mut wm, _d, pids, _r) = two_sessions();

    let err = wm.save_and_activate_session(Some("b")).unwrap_err().to_string();

    assert!(err.contains("already running in the background"), "{err}");
    assert_eq!(wm.config().history_session, "default");
    wm.switch_to_session_preserving_panes("b").unwrap();
    assert!(all_alive(&pids));
    assert_eq!(pid(&wm, 1), pids[2]);
}

/// Last line of defence: whatever leaves two sessions under one name, parking keeps both.
#[test]
fn parking_never_overwrites_a_running_session() {
    let (mut wm, _d, pids, _r) = two_sessions();
    wm.config_mut().history_session = "b".to_string();

    wm.switch_to_session_preserving_panes("elsewhere").unwrap();
    let _fresh = Reap(vec![pid(&wm, 1)]);

    assert!(all_alive(&pids), "a parked session was overwritten");
    assert_eq!(parked_pid(&wm, "b", 1), Some(pids[0]));
    assert_eq!(parked_pid(&wm, "b-kept", 1), Some(pids[2]));
}

#[test]
fn closing_the_only_tiled_window_leaves_no_ghost_leaf() {
    let (mut wm, _d, pids, _r) = two_sessions();
    wm.float_window(2).unwrap();

    assert!(wm.remove_pane(1));

    assert_eq!(wm.split_tree().leaves(), vec![2], "the layout still names a closed window");
    assert!(all_alive(&pids[1..]));
}
