//! Quitting the UI must not signal or end any terminal program (unix).
//! Models the quit path: the UI workspace hands its PTYs to a background host, then is dropped.
#![cfg(unix)]

mod common;

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use bilterm::daemon::transfer::{serve_connection, transfer_sessions_with, SocketKind, TransferListener, TransferOpts};
use bilterm::wm::WindowManager;

const T: Duration = Duration::from_secs(20);

fn tmp_dir(tag: &str) -> PathBuf {
    let d = common::short_root().join(format!("bt-quit-{tag}-{}", bilterm::secure_fs::unique_suffix()));
    bilterm::secure_fs::create_private_dir_all(&d).unwrap();
    d
}

fn alive(pid: u32) -> bool {
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

/// Runs a program in the active pane that records any HUP/TERM/INT it receives in `marker`,
/// then exits (so it never outlives the test as an orphaned loop).
fn run_signal_recorder(wm: &mut WindowManager, marker: &std::path::Path) {
    let cmd = format!(
        "sh -c 'trap \"touch {m}; exit 0\" HUP TERM INT; while :; do sleep 0.05; done'",
        m = marker.display()
    );
    wm.active_pane_mut().submit_command(&cmd).expect("submit");
}

fn pump(wm: &mut WindowManager, ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        wm.poll_all_ptys();
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A stand-in for the background keeper host: accepts one takeover offer, then holds the PTYs.
fn spawn_keeper(dir: &std::path::Path) -> (PathBuf, mpsc::Sender<()>, std::thread::JoinHandle<()>) {
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let (ready_tx, ready_rx) = mpsc::channel();
    let d = dir.to_path_buf();
    let join = std::thread::spawn(move || {
        let mut wm = WindowManager::new_host(24, 80).expect("keeper");
        let l = TransferListener::bind(&d, "keep", SocketKind::Takeover).expect("bind");
        ready_tx.send(l.path().to_path_buf()).unwrap();
        loop {
            if let Some(s) = l.poll_accept() {
                let _ = serve_connection(&mut wm, s, SocketKind::Takeover);
            }
            wm.poll_all_ptys();
            if stop_rx.try_recv().is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    (ready_rx.recv().unwrap(), stop_tx, join)
}

#[test]
fn quit_hands_terminals_to_the_keeper_and_signals_nothing() {
    let dir = tmp_dir("ok");
    let marker = dir.join("signaled");
    let (sock, stop, join) = spawn_keeper(&dir);
    let mut wm = WindowManager::new_host(24, 80).expect("ui workspace");
    run_signal_recorder(&mut wm, &marker);
    pump(&mut wm, 800);
    let names = wm.transferable_session_names();
    assert_eq!(names.len(), 1);
    let pid = wm.active_pane().child_pid().expect("shell pid");

    let rep = transfer_sessions_with(&mut wm, &names, &sock, true, TransferOpts::default(), WindowManager::commit_transfer_on_exit).expect("handoff");
    assert_eq!(rep.pids, vec![pid]);
    drop(wm); // the UI quits
    std::thread::sleep(Duration::from_millis(1500)); // longer than the reaper's flush patience
    assert!(alive(pid), "shell must survive the UI quitting");
    assert!(!marker.exists(), "no HUP/TERM/INT may reach the terminal's programs");
    let _ = stop.send(());
    join.join().unwrap();
    unsafe { libc::kill(pid as i32, libc::SIGKILL) };
}

/// Control: without the handoff the same drop does hang up the program (the bug being fixed).
#[test]
fn control_plain_drop_still_hangs_up_children() {
    let dir = tmp_dir("ctl");
    let marker = dir.join("signaled");
    let mut wm = WindowManager::new_host(24, 80).expect("ui workspace");
    run_signal_recorder(&mut wm, &marker);
    pump(&mut wm, 800);
    let pid = wm.active_pane().child_pid().expect("shell pid");
    drop(wm);
    let end = Instant::now() + T;
    while alive(pid) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!alive(pid), "plain close of a pane still ends its shell");
}

#[test]
fn model_only_sessions_have_nothing_to_hand_off() {
    let wm = WindowManager::new_headless(24, 80);
    assert!(wm.transferable_session_names().is_empty(), "model-only panes have no PTY to keep");
}

/// A program the user did not type (here started through a raw PTY write) must never be
/// recorded from its `/proc` argv for later replay.
#[test]
fn foreground_process_argv_is_never_captured_for_restore() {
    let mut wm = WindowManager::new_host(24, 80).expect("host");
    pump(&mut wm, 500);
    wm.active_pane_mut().write_to_pty(b"sleep 31\n").unwrap();
    let end = Instant::now() + T;
    loop {
        wm.poll_all_ptys();
        wm.active_pane_mut().refresh_line_discipline();
        if wm.active_pane().line_discipline().has_foreground_subcommand() {
            break;
        }
        assert!(Instant::now() < end, "foreground sleep never observed");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(wm.active_pane().resolve_running_command(), None, "no argv replay material");
    let pid = wm.active_pane().child_pid().unwrap();
    drop(wm);
    let _ = pid;
}

/// #350: a session that cannot be moved whole (here: one window has exited) is closed on quit;
/// the programs that go with it must be reported, not dropped silently.
#[test]
fn a_session_the_quit_cannot_keep_is_reported() {
    let mut wm = WindowManager::new_host(24, 80).expect("ui workspace");
    let first = wm.active_pane().id();
    wm.split_focused(bilterm::wm::split_tree::SplitDirection::Vertical).expect("split");
    pump(&mut wm, 500);
    assert!(wm.sessions_closed_by_quit().is_empty(), "a whole session is kept");
    // As a dropped `:ssh` connection held on screen: an exited window that stays.
    wm.active_pane_mut().hold_exited_shell(Some(255));
    assert!(wm.transferable_session_names().is_empty());
    assert_ne!(wm.active_pane().id(), first);
    let lost = wm.sessions_closed_by_quit();
    assert_eq!(lost.len(), 1, "{lost:?}");
    assert_eq!(lost[0].1, 1, "one running program goes with it: {lost:?}");
}
