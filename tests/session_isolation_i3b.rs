//! Integration tests for Session Isolation I3b:
//! - Per-session host spawning (`ensure_session_host_exe`) with `session_name` / `generation`
//!   recorded in both `DaemonRegistry` and `SessionRegistry`
//! - Idempotent `ensure_session_host_exe` when the current host is healthy
//! - Immediate replacement (`gen + 1`) when the prior host is `abandoned` while still holding
//!   its kernel `flock`, keeping abandoned evidence intact and leaving sibling hosts unaffected
//! - CLI validation for `--session-owner` / `--generation`
//! - `LaunchPacer` hook & default `LocalLaunchPacer` (`concurrency = 1`) gating in restore

#![cfg(unix)]

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use bilterm::action::Action;
use bilterm::api::json::JsonValue;
use bilterm::daemon::launch_slots::{LaunchPacer, LocalLaunchPacer};
use bilterm::daemon::list_view::row_for;
use bilterm::daemon::process::session_daemon_socket_path_in;
use bilterm::daemon::registry::DaemonRegistry;
use bilterm::daemon::session_registry::{
    parse_session_owner_cli, session_host_name, SessionHostRecord, SessionRegistry, MAX_GENERATION,
};
use bilterm::daemon::supervisor::{
    acquire_lock, kill_or_abandon_daemon, DaemonLockResult, FORCE_STOP_WAIT,
};
use bilterm::thin::ensure::ensure_session_host_exe;
use bilterm::wm::{SplitDirection, WindowManager};

fn bin() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_bilterm"))
}

struct HostCleanup {
    runtime_dir: PathBuf,
    hosts: Vec<String>,
}

impl HostCleanup {
    fn new(runtime_dir: &Path) -> Self {
        Self {
            runtime_dir: runtime_dir.to_path_buf(),
            hosts: Vec::new(),
        }
    }

    fn track(&mut self, host: String) {
        if !self.hosts.contains(&host) {
            self.hosts.push(host);
        }
    }
}

impl Drop for HostCleanup {
    fn drop(&mut self) {
        for host in self.hosts.drain(..).rev() {
            let _ = kill_or_abandon_daemon(&self.runtime_dir, &host, true, FORCE_STOP_WAIT);
        }
    }
}

fn wait_host_ready(rt: &Path, host: &str) -> u32 {
    let mut pid = None;
    let ok = common::wait_until(Duration::from_secs(20), || {
        let row = row_for(rt, host);
        if row.status == "running" && row.pid.is_some() && row.last_heartbeat_ms.is_some() {
            pid = row.pid;
            true
        } else {
            false
        }
    });
    assert!(ok, "host '{host}' did not become running in time: {:?}", row_for(rt, host));
    pid.expect("pid")
}

#[test]
fn per_session_hosts_are_isolated_idempotent_and_replace_abandoned_without_blocking() {
    let tmp = common::short_tempdir();
    let rt = tmp.path();
    std::fs::set_permissions(rt, std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut cleanup = HostCleanup::new(rt);

    // 1. Spawn two isolated per-session hosts: alpha and bravo.
    let alpha1 = ensure_session_host_exe(bin(), rt, "alpha").expect("spawn alpha gen 1");
    cleanup.track(alpha1.host.clone());
    assert!(alpha1.started);
    assert_eq!(alpha1.generation, 1);
    assert_eq!(alpha1.host, session_host_name("alpha", 1).unwrap());
    assert!(alpha1.socket_path.exists());

    let bravo1 = ensure_session_host_exe(bin(), rt, "bravo").expect("spawn bravo gen 1");
    cleanup.track(bravo1.host.clone());
    assert!(bravo1.started);
    assert_eq!(bravo1.generation, 1);
    assert_eq!(bravo1.host, session_host_name("bravo", 1).unwrap());
    assert_ne!(alpha1.host, bravo1.host);

    let alpha1_pid = wait_host_ready(rt, &alpha1.host);
    let bravo1_pid = wait_host_ready(rt, &bravo1.host);
    assert_ne!(alpha1_pid, bravo1_pid);

    // Verify DaemonRegistry records session_name and generation on both hosts.
    let active = DaemonRegistry::list_active(rt);
    let a_entry = active.iter().find(|e| e.name == alpha1.host).expect("alpha daemon entry");
    assert_eq!(a_entry.session_name.as_deref(), Some("alpha"));
    assert_eq!(a_entry.generation, Some(1));
    assert_eq!(a_entry.host_ptys, Some(true));
    let b_entry = active.iter().find(|e| e.name == bravo1.host).expect("bravo daemon entry");
    assert_eq!(b_entry.session_name.as_deref(), Some("bravo"));
    assert_eq!(b_entry.generation, Some(1));

    // Verify SessionRegistry records both hosts.
    let a_rec = SessionRegistry::get(rt, "alpha").unwrap().expect("alpha session rec");
    assert_eq!((a_rec.host.as_str(), a_rec.generation, a_rec.abandoned), (alpha1.host.as_str(), 1, false));
    let b_rec = SessionRegistry::get(rt, "bravo").unwrap().expect("bravo session rec");
    assert_eq!((b_rec.host.as_str(), b_rec.generation, b_rec.abandoned), (bravo1.host.as_str(), 1, false));

    // 2. Idempotent call while current host is already running returns the same host without spawning.
    let alpha1_again = ensure_session_host_exe(bin(), rt, "alpha").expect("idempotent alpha");
    assert!(!alpha1_again.started);
    assert_eq!(alpha1_again.host, alpha1.host);
    assert_eq!(alpha1_again.generation, 1);
    assert_eq!(alpha1_again.socket_path, alpha1.socket_path);
    assert_eq!(row_for(rt, &alpha1.host).pid, Some(alpha1_pid));

    // 3. Stop real alpha1, then hold its kernel flock in-process and mark it abandoned in both
    // DaemonRegistry and SessionRegistry (exact state left by AbandonResult::Abandoned on D-state).
    kill_or_abandon_daemon(rt, &alpha1.host, true, FORCE_STOP_WAIT).expect("stop real alpha1");
    let sock_a1 = session_daemon_socket_path_in(rt, &alpha1.host).unwrap();
    let DaemonLockResult::Acquired(stuck_lock) = acquire_lock(rt, &alpha1.host, sock_a1).unwrap() else {
        panic!("expected to hold old flock simulating D-state");
    };
    DaemonRegistry::mark_abandoned_entry(rt, stuck_lock.record()).unwrap();
    assert!(SessionRegistry::mark_host_abandoned(rt, &alpha1.host).unwrap());
    assert!(SessionRegistry::get(rt, "alpha").unwrap().unwrap().abandoned);
    let views = SessionRegistry::list_views(rt).unwrap();
    assert_eq!(views.iter().find(|v| v.session == "alpha").unwrap().state, "abandoned");

    // Calling ensure_session_host("alpha") must immediately spawn s-alpha-2 without WouldBlock.
    let alpha2 = ensure_session_host_exe(bin(), rt, "alpha").expect("spawn replacement alpha gen 2");
    cleanup.track(alpha2.host.clone());
    assert!(alpha2.started);
    assert_eq!(alpha2.generation, 2);
    assert_eq!(alpha2.host, session_host_name("alpha", 2).unwrap());
    let alpha2_pid = wait_host_ready(rt, &alpha2.host);
    assert_ne!(alpha2_pid, bravo1_pid);

    // Old abandoned host evidence remains on disk marked abandoned.
    let active_after = DaemonRegistry::list_active(rt);
    let old_entry = active_after.iter().find(|e| e.name == alpha1.host).expect("old abandoned entry kept");
    assert!(old_entry.abandoned);
    let new_entry = active_after.iter().find(|e| e.name == alpha2.host).expect("new alpha2 entry");
    assert_eq!(new_entry.session_name.as_deref(), Some("alpha"));
    assert_eq!(new_entry.generation, Some(2));
    assert!(!new_entry.abandoned);

    // SessionRegistry now points to s-alpha-2 (gen 2, not abandoned).
    let a_rec2 = SessionRegistry::get(rt, "alpha").unwrap().expect("alpha gen 2 rec");
    assert_eq!((a_rec2.host.as_str(), a_rec2.generation, a_rec2.abandoned), (alpha2.host.as_str(), 2, false));

    // Sibling host bravo is completely unaffected (tolerate transient heartbeat lag under load).
    let bravo_ok = common::wait_until(Duration::from_secs(5), || {
        let r = row_for(rt, &bravo1.host);
        r.pid == Some(bravo1_pid) && r.status != "abandoned"
    });
    assert!(bravo_ok, "bravo host affected: {:?}", row_for(rt, &bravo1.host));

    // Release simulated D-state flock and let Drop clean up real hosts.
    drop(stuck_lock);
}

#[test]
fn cli_rejects_invalid_session_owner_and_generation_flags() {
    let env = common::IsolatedEnv::new();
    let over_max = (MAX_GENERATION + 1).to_string();
    let cases: &[&[&str]] = &[
        &["--headless", "--generation", "1"],
        &["--headless", "--session-owner", "alpha", "--generation", "0"],
        &["--headless", "--session-owner", "alpha", "--generation", &over_max],
        &["--headless", "--session-owner", "", "--generation", "1"],
        &["--headless", "--session-owner", "alpha", "--generation", "not-a-num"],
        &["--headless", "--session-owner", "alpha", "--generation"],
        &["--headless", "--session-owner"],
        &["--headless", "--session-owner", "--generation", "1"],
        &["--headless", "--session-owner", "--takeover", "--generation", "1"],
        &["--headless", "--session-owner=a", "--session-owner=b"],
        &["--headless", "--session-owner=a", "--generation=1", "--generation=2"],
        &["--session-owner", "alpha", "--generation", "1"],
    ];
    for args in cases {
        let out = env.run(args);
        assert!(
            !out.status.success(),
            "expected failure for args {args:?}, got success"
        );
    }
}

#[test]
fn leading_dash_session_names_do_not_inject_flags() {
    let s = |a: &[&str]| a.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    assert_eq!(
        parse_session_owner_cli(&s(&["--headless", "--session-owner=--takeover", "--generation=3"]), true),
        Ok(Some(("--takeover".to_string(), Some(3))))
    );
    assert_eq!(
        parse_session_owner_cli(&s(&["--headless", "--session-owner=--help"]), true),
        Ok(Some(("--help".to_string(), None)))
    );
    // Space-separated leading-dash values and duplicates are rejected.
    assert!(parse_session_owner_cli(&s(&["--headless", "--session-owner", "--generation", "1"]), true).is_err());
    assert!(parse_session_owner_cli(&s(&["--headless", "--session-owner", "--takeover"]), true).is_err());
    assert!(parse_session_owner_cli(&s(&["--headless", "--session-owner=a", "--session-owner=b"]), true).is_err());
    assert!(parse_session_owner_cli(&s(&["--headless", "--session-owner=a", "--generation=1", "--generation=2"]), true).is_err());
    // Parsing stops at `--`, and skips values of known flags.
    assert_eq!(
        parse_session_owner_cli(&s(&["--headless", "--name", "--session-owner", "--", "--generation", "1"]), true),
        Ok(None)
    );

    // End-to-end spawn: session named "--takeover" must NOT activate takeover mode.
    let tmp = common::short_tempdir();
    let rt = tmp.path();
    std::fs::set_permissions(rt, std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut cleanup = HostCleanup::new(rt);
    let handle = ensure_session_host_exe(bin(), rt, "--takeover").expect("spawn leading-dash session host");
    cleanup.track(handle.host.clone());
    assert_eq!(handle.generation, 1);
    let _pid = wait_host_ready(rt, &handle.host);
    let entry = DaemonRegistry::list_active(rt)
        .into_iter()
        .find(|e| e.name == handle.host)
        .expect("daemon entry for --takeover session");
    assert_eq!(entry.session_name.as_deref(), Some("--takeover"));
    assert_eq!(entry.generation, Some(1));
}

#[test]
fn mark_host_abandoned_preserves_record_and_never_clobbers_newer_generation() {
    let tmp = common::short_tempdir();
    let rt = tmp.path();
    let host1 = session_host_name("ghost", 1).unwrap();
    let host2 = session_host_name("ghost", 2).unwrap();
    SessionRegistry::upsert(
        rt,
        &SessionHostRecord {
            session: "ghost".into(),
            host: host1.clone(),
            generation: 1,
            updated_at_ms: 100,
            abandoned: false,
        },
    )
    .unwrap();
    assert!(SessionRegistry::mark_host_abandoned(rt, &host1).unwrap());
    assert!(!SessionRegistry::mark_host_abandoned(rt, &host1).unwrap());
    let views = SessionRegistry::list_views(rt).unwrap();
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].state, "abandoned");
    assert_eq!(views[0].generation, 1);
    assert_eq!(SessionRegistry::next_generation(rt, "ghost").unwrap(), 2);

    // Once session advances to host2, abandoning stale host1 must not clobber host2.
    SessionRegistry::upsert(
        rt,
        &SessionHostRecord {
            session: "ghost".into(),
            host: host2.clone(),
            generation: 2,
            updated_at_ms: 200,
            abandoned: false,
        },
    )
    .unwrap();
    assert!(!SessionRegistry::mark_host_abandoned(rt, &host1).unwrap());
    let rec = SessionRegistry::get(rt, "ghost").unwrap().expect("ghost rec");
    assert_eq!((rec.host.as_str(), rec.generation, rec.abandoned), (host2.as_str(), 2, false));
}

#[test]
fn restore_scheduler_respects_launch_pacer_hook_and_default_single_slot_fallback() {
    // Prepare a snapshot with 2 shell panes (spacing 100ms, max_starting 8).
    let mut seed = WindowManager::new_headless(24, 80);
    let p1 = seed.active_pane_id();
    let p2 = seed.split_focused(SplitDirection::Vertical).unwrap();
    seed.panes_mut().get_mut(&p1).unwrap().prompt_mut().running_command = Some("bash".into());
    seed.panes_mut().get_mut(&p2).unwrap().prompt_mut().running_command = Some("zsh".into());
    let saved = seed.snapshot_session("paced");

    // 1. Custom shared LaunchPacer blocks launches while slot is held, consuming zero attempts.
    let pacer = Arc::new(LocalLaunchPacer::new(Duration::ZERO));
    let mut wm = WindowManager::new_headless(24, 80);
    assert!(!wm.has_launch_pacer());
    wm.set_launch_pacer(Some(Arc::clone(&pacer) as Arc<dyn LaunchPacer>));
    assert!(wm.has_launch_pacer());
    wm.apply_saved_session_snapshot(&saved);

    let held = pacer.try_acquire().expect("hold external slot");
    wm.restore_tick_ms(0);
    wm.restore_tick_ms(500);
    assert!(wm.panes().values().all(|p| p.last_pty_write().is_empty()));
    wm.apply(Action::RestoreStatus).unwrap();
    let status = JsonValue::parse(&wm.take_command_data().unwrap()).unwrap();
    assert_eq!(status.get("queued").and_then(JsonValue::as_i64), Some(2));
    assert_eq!(status.get("starting").and_then(JsonValue::as_i64), Some(0));

    // Releasing the slot lets the next tick launch exactly 1 pane (concurrency = 1).
    drop(held);
    wm.restore_tick_ms(600);
    let launched_after_release = wm.panes().values().filter(|p| !p.last_pty_write().is_empty()).count();
    assert_eq!(launched_after_release, 1);

    // 2. Clearing the hook falls back cleanly to built-in LocalLaunchPacer (concurrency = 1).
    wm.set_launch_pacer(None);
    assert!(!wm.has_launch_pacer());
    wm.restore_tick_ms(800);
    let launched_total = wm.panes().values().filter(|p| !p.last_pty_write().is_empty()).count();
    assert_eq!(launched_total, 2);
}
