//! Every live session across a restart (R6): headless, fake clock.

use super::final_tests::{empty_wm, Dir};
use super::tests::run;
use super::*;
use crate::config::restore::RestoreBackground;
use crate::wm::host_journal::HostJournalStore;
use crate::wm::SplitDirection;

/// Types `cmd` as the running command of the focused pane.
fn running(wm: &mut WindowManager, cmd: &str) {
    wm.active_pane_mut().prompt_mut().running_command = Some(cmd.to_string());
}

fn wrote(wm: &WindowManager, pane: PaneId) -> String {
    String::from_utf8_lossy(wm.panes()[&pane].last_pty_write()).into_owned()
}

/// Sessions `t` (htop), `work` (two panes, tail + make) and `logs` (less); `work` is in front.
fn three_sessions(dir: &Dir) -> WindowManager {
    let mut wm = empty_wm(dir);
    wm.begin_run(false);
    running(&mut wm, "htop");
    wm.create_new_session(Some("logs"), false).unwrap();
    running(&mut wm, "less /var/log/x");
    wm.create_new_session(Some("work"), false).unwrap();
    running(&mut wm, "tail -f a.log");
    wm.split_focused(SplitDirection::Vertical).unwrap();
    running(&mut wm, "make deploy");
    wm
}

fn restart(dir: &Dir) -> (WindowManager, Option<String>) {
    let mut wm = empty_wm(dir);
    wm.resume_last_active_session();
    let note = wm.begin_run_resuming(true, true);
    (wm, note)
}

fn waiting(wm: &WindowManager) -> Vec<String> {
    wm.window_manage.pending_restore.keys().cloned().collect()
}

#[test]
fn every_session_returns_and_starts_only_when_focused() {
    let dir = Dir::new();
    let mut wm = three_sessions(&dir);
    wm.end_run();
    drop(wm);

    let (mut next, note) = restart(&dir);
    assert_eq!(next.config().history_session, "work", "the session in front at quit");
    assert!(note.unwrap().contains("2 other session(s)"));
    assert_eq!(waiting(&next), ["logs", "t"]);
    assert!(next.list_sessions().contains(&"logs".to_string()));
    next.restore_status(Instant::now());
    assert!(next.take_command_data().unwrap().contains("pending_sessions"));
    run(&mut next, 20_000, 500);
    assert_eq!(wrote(&next, 1), "tail -f a.log\n");
    assert_eq!(wrote(&next, 2), "", "parked stays parked");

    next.switch_or_create_session("t").unwrap();
    assert_eq!(waiting(&next), ["logs"]);
    assert_eq!(wrote(&next, 1), "", "queued, not burst");
    run(&mut next, 20_000, 500);
    assert_eq!(wrote(&next, 1), "htop\n");

    // `logs` was never focused: it survives another quit, as do the parked command and layout.
    next.end_run();
    drop(next);
    let (mut third, _) = restart(&dir);
    assert_eq!(third.config().history_session, "t");
    assert_eq!(waiting(&third), ["logs", "work"]);
    third.switch_or_create_session("work").unwrap();
    assert_eq!(third.pane_count(), 2);
    assert_eq!(third.panes()[&2].resolve_running_command().as_deref(), Some("make deploy"));
    third.switch_or_create_session("logs").unwrap();
    assert_eq!(third.panes()[&1].resolve_running_command().as_deref(), Some("less /var/log/x"));
}

#[test]
fn switching_during_a_wave_never_types_into_another_session() {
    let dir = Dir::new();
    let mut wm = three_sessions(&dir);
    wm.end_run();
    drop(wm);
    let (mut next, _) = restart(&dir);
    // Nothing of `work` has launched yet; `t` also has a pane 1.
    next.switch_or_create_session("t").unwrap();
    run(&mut next, 20_000, 500);
    assert_eq!(wrote(&next, 1), "htop\n");
    next.switch_or_create_session("work").unwrap();
    assert_eq!(wrote(&next, 1), "", "waited while unfocused");
    run(&mut next, 20_000, 500);
    assert_eq!(wrote(&next, 1), "tail -f a.log\n");
}

#[test]
fn ended_sessions_stay_ended() {
    let dir = Dir::new();
    let mut wm = three_sessions(&dir);
    wm.end_session(Some("logs"), false).unwrap(); // running in the background
    wm.end_run();
    drop(wm);
    let (mut next, _) = restart(&dir);
    assert_eq!(waiting(&next), ["t"]);
    next.end_session(Some("t"), false).unwrap(); // still waiting
    next.end_run();
    drop(next);
    let (third, _) = restart(&dir);
    assert!(waiting(&third).is_empty());

        // The only session: ending it leaves the quit nothing to resume.
    let dir = Dir::new();
    let mut only = empty_wm(&dir);
    only.begin_run(false);
    running(&mut only, "htop");
    only.checkpoint_now();
    only.end_session(None, false).unwrap();
    only.end_run();
    drop(only);
    let (mut fresh, note) = restart(&dir);
    assert!(note.is_none() && waiting(&fresh).is_empty(), "{note:?}");
    run(&mut fresh, 5_000, 500);
    assert_eq!(wrote(&fresh, 1), "");
}

#[test]
fn a_crash_brings_every_session_back_even_when_started_elsewhere() {
    let dir = Dir::new();
    let mut wm = three_sessions(&dir);
    wm.checkpoint_now();
    // The session list is written before the checkpoint.
    let ckpt = dir.0.join("work.ckpt");
    for _ in 0..500 {
        if ckpt.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    std::mem::forget(wm); // a kill: no final snapshot, the marker stays
    std::fs::write(dir.0.join("t.running"), "999999999\n").unwrap();

    let mut next = empty_wm(&dir);
    next.config_mut().history_session = "logs".to_string(); // `-s logs`
    let note = next.begin_run_resuming(true, true).unwrap();
    assert!(note.contains("after an unclean shutdown"), "{note}");
    assert_eq!(waiting(&next), ["t", "work"]);
    run(&mut next, 20_000, 500);
    assert_eq!(wrote(&next, 1), "less /var/log/x\n");
    assert!(!dir.0.join("t.running").exists());
}

#[test]
fn off_resumes_nothing_and_trickle_brings_the_rest_up_in_the_background() {
    let dir = Dir::new();
    let mut wm = three_sessions(&dir);
    wm.end_run();
    drop(wm);
    let mut off = empty_wm(&dir);
    off.config_mut().restore.mode = RestoreMode::Off;
    off.resume_last_active_session();
    assert_eq!(off.config().history_session, "t");
    assert!(off.begin_run_resuming(true, true).is_none());
    assert!(waiting(&off).is_empty());
    off.keep_sessions_on_exit(false);
    std::mem::forget(off);
    let _ = std::fs::remove_file(dir.0.join("t.running"));

    let (mut next, _) = restart(&dir);
    next.config_mut().restore.background = RestoreBackground::Trickle;
    run(&mut next, 60_000, 500);
    assert!(waiting(&next).is_empty());
    assert_eq!(next.config().history_session, "work", "focus does not move");
    let t = &next.window_manage.background_sessions["t"].panes[&1];
    assert_eq!(t.last_pty_write(), b"htop\n");
}

#[test]
fn the_host_journal_carries_every_session() {
    let dir = Dir::new();
    let wm = three_sessions(&dir);
    let mut store = HostJournalStore::open(&dir.0, "main").unwrap();
    assert!(store.flush_now(&wm));
    let mut fresh = WindowManager::new_headless(24, 80);
    super::tests::open_gates(&mut fresh);
    HostJournalStore::open(&dir.0, "main").unwrap().recover(&mut fresh);
    assert_eq!(fresh.config().history_session, "work");
    assert_eq!(waiting(&fresh), ["logs", "t"]);
    fresh.switch_or_create_session("t").unwrap();
    run(&mut fresh, 20_000, 500);
    assert_eq!(wrote(&fresh, 1), "htop\n");
}

#[cfg(unix)]
#[test]
fn startup_shells_are_replaced_so_their_commands_are_resumed() {
    let dir = Dir::new();
    let mut wm = three_sessions(&dir);
    wm.end_run();
    drop(wm);
    // A real start already runs a shell in pane 1.
    let mut next = WindowManager::new_host(24, 80).unwrap();
    next.config_mut().session_dir = Some(dir.0.to_string_lossy().into_owned());
    next.config_mut().history_session = "work".to_string();
    super::tests::open_gates(&mut next);
    next.begin_run_resuming(true, true);
    assert_eq!(next.restore_run.sched.all_panes().len(), 2);
}
