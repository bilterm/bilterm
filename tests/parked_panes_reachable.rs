//! Issue #350: windows of a session that is not active keep running, so they must stay listed and
//! readable, their exited programs must be reaped, and nothing may silently replace them.
#![cfg(unix)]

use std::time::{Duration, Instant};

use bilterm::api::json::JsonValue;
use bilterm::api::rpc::AutomationControlPlane;
use bilterm::wm::WindowManager;
use ratatui::layout::Rect;

fn ws() -> (WindowManager, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = WindowManager::spawn_default(24, 80).expect("workspace");
    wm.config_mut().session_dir = Some(dir.path().to_string_lossy().into_owned());
    (wm, dir)
}

/// False once the process is gone; a zombie still counts as present.
fn present(pid: u32) -> bool {
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

fn kill(pid: u32) {
    unsafe { libc::kill(pid as i32, libc::SIGKILL) };
}

/// A workspace whose first session (two windows) is parked behind the active session "second".
fn parked() -> (AutomationControlPlane, String, Vec<u32>, tempfile::TempDir) {
    let (mut wm, dir) = ws();
    let first = wm.config().history_session.clone();
    wm.split_focused(bilterm::wm::SplitDirection::Vertical).unwrap();
    let pids = wm.panes().values().map(|p| p.child_pid().expect("live shell")).collect();
    wm.pane_mut(2).unwrap().vt_mut().process(b"\x1b[2J\x1b[Hparked-marker");
    wm.create_new_session(Some("second"), false).unwrap();
    (AutomationControlPlane::new(wm, Rect::new(0, 0, 80, 24)), first, pids, dir)
}

fn call(plane: &mut AutomationControlPlane, method: &str, params: &str) -> Result<JsonValue, String> {
    plane.dispatch_method(method, &JsonValue::parse(params).unwrap())
}

fn parked_ids(v: &JsonValue, session: &str) -> Vec<usize> {
    let rows = v.get("parked_panes").and_then(JsonValue::as_array).expect("parked_panes");
    rows.iter()
        .filter(|r| r.get("session").and_then(JsonValue::as_str) == Some(session))
        .filter_map(|r| r.get("id").and_then(JsonValue::as_usize))
        .collect()
}

#[test]
fn parked_windows_are_listed_with_their_session() {
    let (mut plane, first, pids, _d) = parked();
    for method in ["pane.list", "workspace.status"] {
        let v = call(&mut plane, method, "{}").unwrap();
        assert_eq!(parked_ids(&v, &first), vec![1, 2], "{method}");
        let active = v.get("panes").and_then(JsonValue::as_array).unwrap();
        assert_eq!(active.len(), 1, "{method}: ids repeat between sessions, so parked rows stay apart");
    }
    pids.into_iter().for_each(kill);
}

#[test]
fn a_parked_window_is_read_by_session() {
    let (mut plane, first, pids, _d) = parked();
    for sel in [r#""selector":"p2""#, r#""pane_id":2"#] {
        let v = call(&mut plane, "pane.read", &format!(r#"{{{sel},"session":"{first}"}}"#)).unwrap();
        assert_eq!(v.get("pane_id").and_then(JsonValue::as_usize), Some(2));
        let text = v.get("lines").unwrap().to_json_string();
        assert!(text.contains("parked-marker"), "{text}");
    }
    let err = call(&mut plane, "pane.read", &format!(r#"{{"pane_id":9,"session":"{first}"}}"#)).unwrap_err();
    assert!(err.contains(&first), "{err}");
    let err = call(&mut plane, "pane.read", &format!(r#"{{"pane_key":"a.1.1","session":"{first}"}}"#)).unwrap_err();
    assert!(err.contains("pane_key"), "{err}");
    let err = call(&mut plane, "pane.read", r#"{"pane_id":1,"session":"nope"}"#).unwrap_err();
    assert!(err.contains("nope"), "{err}");
    pids.into_iter().for_each(kill);
}

#[test]
fn a_miss_in_the_active_session_names_the_session_that_has_the_window() {
    let (mut plane, first, pids, _d) = parked();
    for params in [r#"{"selector":"p2"}"#, r#"{"pane_id":2}"#] {
        let err = call(&mut plane, "pane.read", params).unwrap_err();
        assert!(err.contains(&format!("session '{first}'")), "{params}: {err}");
    }
    pids.into_iter().for_each(kill);
}

#[test]
fn an_exited_program_in_a_parked_session_is_reaped() {
    let (mut plane, first, pids, _d) = parked();
    kill(pids[1]);
    let end = Instant::now() + Duration::from_secs(5);
    while present(pids[1]) && Instant::now() < end {
        plane.wm.poll_all_ptys();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!present(pids[1]), "the shell stays a zombie child of this process");
    assert!(present(pids[0]), "the other window is untouched");
    let v = call(&mut plane, "pane.list", "{}").unwrap();
    assert_eq!(parked_ids(&v, &first), vec![1, 2], "the exited window stays until its session is active");
    kill(pids[0]);
}

#[test]
fn renaming_onto_a_live_session_is_refused_and_ends_nothing() {
    let (mut wm, _d) = ws();
    let first = wm.config().history_session.clone();
    let mut pids = vec![wm.active_pane().child_pid().unwrap()];
    for name in ["second", "third"] {
        wm.create_new_session(Some(name), false).unwrap();
        pids.push(wm.active_pane().child_pid().unwrap());
    }
    // parked onto parked, active onto parked, parked onto active
    assert!(wm.rename_session_unified(Some(&first), "second").is_err());
    assert!(wm.rename_session_unified(None, "second").is_err());
    assert!(wm.rename_session_unified(Some(&first), "third").is_err());
    assert!(wm.rename_session(None, "second").is_err());
    std::thread::sleep(Duration::from_millis(400));
    assert!(pids.iter().all(|&p| present(p)), "no program ended");
    let mut names = wm.live_session_names();
    names.sort();
    let mut want = vec![first, "second".to_string(), "third".to_string()];
    want.sort();
    assert_eq!(names, want);
    // A free name still works for a parked session, whose programs move along.
    wm.rename_session_unified(Some("second"), "renamed").unwrap();
    assert!(present(pids[1]));
    assert_eq!(wm.session_window_dump("renamed").iter().filter_map(|w| w.1).collect::<Vec<_>>(), vec![pids[1]]);
    pids.into_iter().for_each(kill);
}
