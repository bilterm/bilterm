//! Unit/integration tests for Session Isolation PR I3a:
//! - Generation-suffixed session host naming & socket path budget
//! - `SessionRegistry` CRUD, private permissions, reconciliation with `DaemonRegistry`,
//!   and monotonic `next_generation` past `abandoned` hosts
//! - `DaemonRegistryEntry` backward-compatible `session_name` / `generation` fields
//! - `LocalLaunchPacer` single-slot (`concurrency = 1`) pacing

mod common;

use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bilterm::daemon::launch_slots::{LaunchPacer, LocalLaunchPacer};
use bilterm::daemon::registry::{DaemonRegistry, DaemonRegistryEntry};
use bilterm::daemon::session_registry::{
    parse_session_host_name, session_host_name, validate_host_socket_paths, SessionHostRecord,
    SessionRegistry, MAX_GENERATION, MAX_HOST_NAME_LEN, MAX_SESSION_NAME_BYTES,
};
use bilterm::daemon::supervisor::{now_ms, DaemonLockRecord};
use bilterm::secure_fs::validate_safe_name;

const MAX_SOCKET_PATH_BYTES: usize = 103;

#[test]
fn session_host_name_round_trips_simple_names_and_respects_budget() {
    for (session, generation) in [("main", 1), ("work-1", 2), ("alpha_2", 42), ("a-b-c", 999)] {
        let host = session_host_name(session, generation).expect("valid host name");
        assert_eq!(host, format!("s-{session}-{generation}"));
        assert!(host.len() <= MAX_HOST_NAME_LEN);
        assert!(host.len() <= 64);
        assert!(validate_safe_name(&host).is_ok());
        assert_eq!(parse_session_host_name(&host), Some((session.to_string(), generation)));
    }

    // Realistic runtime dir budget: <runtime>/host-<host>.takeover.sock < 103 bytes.
    let realistic_rt = "/run/user/1000/bilterm";
    let long_a = format!("{}_alpha", "x".repeat(80));
    let long_b = format!("{}_bravo", "x".repeat(80));
    let host_a = session_host_name(&long_a, MAX_GENERATION).expect("long host A");
    let host_b = session_host_name(&long_b, MAX_GENERATION).expect("long host B");
    assert_ne!(host_a, host_b, "distinct long names must not collide");
    for h in [&host_a, &host_b] {
        assert!(h.len() <= MAX_HOST_NAME_LEN, "{h} len={}", h.len());
        assert!(validate_safe_name(h).is_ok(), "{h}");
        let takeover_sock = format!("{realistic_rt}/host-{h}.takeover.sock");
        assert!(
            takeover_sock.len() < MAX_SOCKET_PATH_BYTES,
            "{takeover_sock} len={}",
            takeover_sock.len()
        );
        assert!(validate_host_socket_paths(Path::new(realistic_rt), h).is_ok());
        // Hashed forms are intentionally non-invertible.
        assert_eq!(parse_session_host_name(h), None);
    }

    // Overly long runtime dir is rejected by validate_host_socket_paths.
    let huge_rt = PathBuf::from(format!("/{}", "d".repeat(80)));
    assert!(validate_host_socket_paths(&huge_rt, &host_a).is_err());

    // Special-character names stay collision-free against clean names and each other.
    let names = ["a/b", "a_b", "a:b", "a b", "proj/api:1", "proj/api:2", "日本語"];
    let mut seen = HashSet::new();
    for name in names {
        let host = session_host_name(name, 1).expect("special host name");
        assert!(host.len() <= MAX_HOST_NAME_LEN, "{host}");
        assert!(validate_safe_name(&host).is_ok(), "{host}");
        assert!(seen.insert(host), "collision for {name}");
    }

    // Reject invalid inputs including >256-byte session names and generation > i64::MAX.
    assert!(session_host_name("", 1).is_err());
    assert!(session_host_name("main", 0).is_err());
    assert!(session_host_name("main", MAX_GENERATION + 1).is_err());
    assert!(session_host_name(&"a".repeat(MAX_SESSION_NAME_BYTES + 1), 1).is_err());
    assert!(session_host_name("bad\0name", 1).is_err());
    assert!(session_host_name("bad\nname", 1).is_err());
    assert!(session_host_name("bad\tname", 1).is_err());

    // parse_session_host_name rejects malformed strings and leading zeros.
    for bad in ["main-1", "s-main-0", "s-main-01", "s--1", "s-main-abc", "s-main"] {
        assert_eq!(parse_session_host_name(bad), None, "{bad}");
    }
    // Literal hash-like session name gets hashed so it stays unambiguous.
    let spoof = "foo-h0123456789abcdef";
    let spoof_host = session_host_name(spoof, 1).expect("spoof host");
    assert_eq!(parse_session_host_name(&spoof_host), None);
}

#[test]
fn registry_entry_session_fields_are_backward_compatible() {
    let legacy = r#"{"id":"d1","name":"old","pid":42,"version":"1.0","started_at_ms":0,"socket_path":"/tmp/x.sock","sessions_count":1,"panes_count":2,"agents_count":0,"last_heartbeat_ms":10}"#;
    let parsed = DaemonRegistryEntry::from_json(legacy).unwrap();
    assert_eq!(parsed.session_name, None);
    assert_eq!(parsed.generation, None);
    let parsed_serde: DaemonRegistryEntry = serde_json::from_str(legacy).unwrap();
    assert_eq!(parsed_serde.session_name, None);
    assert_eq!(parsed_serde.generation, None);

    // None fields are omitted on serialization.
    let emitted = parsed.to_json();
    assert!(!emitted.contains("session_name"), "{emitted}");
    assert!(!emitted.contains("generation"), "{emitted}");
    let emitted_serde = serde_json::to_string(&parsed).unwrap();
    assert!(!emitted_serde.contains("session_name"), "{emitted_serde}");
    assert!(!emitted_serde.contains("generation"), "{emitted_serde}");

    // Some fields round-trip identically via both custom JSON and serde.
    let tagged = DaemonRegistryEntry {
        id: "d2".into(),
        name: "s-dev-3".into(),
        pid: 99,
        version: "1.0".into(),
        socket_path: PathBuf::from("/tmp/s-dev-3.sock"),
        session_name: Some("dev".into()),
        generation: Some(3),
        ..Default::default()
    };
    let rt = DaemonRegistryEntry::from_json(&tagged.to_json()).unwrap();
    assert_eq!(rt.session_name.as_deref(), Some("dev"));
    assert_eq!(rt.generation, Some(3));
    let rt_serde: DaemonRegistryEntry =
        serde_json::from_str(&serde_json::to_string(&tagged).unwrap()).unwrap();
    assert_eq!(rt_serde.session_name.as_deref(), Some("dev"));
    assert_eq!(rt_serde.generation, Some(3));

    // Verify registry rejects out-of-range generation (> i64::MAX or 0).
    let tmp = common::short_tempdir();
    let bad_entry = DaemonRegistryEntry {
        id: "d-bad".into(),
        name: "s-dev-1".into(),
        pid: 100,
        version: "1.0".into(),
        socket_path: PathBuf::from("/tmp/bad.sock"),
        generation: Some(MAX_GENERATION + 1),
        ..Default::default()
    };
    assert_eq!(
        DaemonRegistry::register(tmp.path(), &bad_entry).unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
    let zero_entry = DaemonRegistryEntry { generation: Some(0), ..bad_entry };
    assert_eq!(
        DaemonRegistry::register(tmp.path(), &zero_entry).unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
}

#[test]
fn session_registry_get_rejects_session_mismatch_and_oversized_name() {
    let tmp = common::short_tempdir();
    let rt = tmp.path();
    let too_long = "z".repeat(MAX_SESSION_NAME_BYTES + 1);
    assert_eq!(
        SessionRegistry::get(rt, &too_long).unwrap_err().kind(),
        ErrorKind::InvalidInput
    );

    // Plant a record whose internal `session` does not match the filename key.
    let path = SessionRegistry::record_path_in(rt, "expected").unwrap();
    let forged = SessionHostRecord {
        session: "other".into(),
        host: session_host_name("other", 1).unwrap(),
        generation: 1,
        updated_at_ms: now_ms(),
        abandoned: false,
    };
    bilterm::secure_fs::write_private_file(&path, &serde_json::to_vec(&forged).unwrap()).unwrap();
    assert_eq!(
        SessionRegistry::get(rt, "expected").unwrap_err().kind(),
        ErrorKind::InvalidData
    );
}

#[test]
fn next_generation_scans_lock_only_entries_and_errors_on_overflow() {
    let tmp = common::short_tempdir();
    let rt = tmp.path();
    let daemons = rt.join("daemons");
    bilterm::secure_fs::ensure_private_dir(&daemons).unwrap();

    // Lock-only record (no .json file at all) for generation 5.
    let lock_host = session_host_name("lockonly", 5).unwrap();
    let lock_rec = DaemonLockRecord {
        pid: 999_994,
        name: lock_host.clone(),
        version: env!("CARGO_PKG_VERSION").into(),
        started_at_ms: 400,
        socket_path: rt.join("lockonly5.sock"),
    };
    bilterm::secure_fs::write_private_file(
        &daemons.join(format!("daemon-{lock_host}.lock")),
        lock_rec.to_json().as_bytes(),
    )
    .unwrap();
    assert_eq!(SessionRegistry::next_generation(rt, "lockonly").unwrap(), 6);

    // Tagged entry with generation: None falls back to host name parsing.
    let tagged_no_gen_host = session_host_name("lockonly", 8).unwrap();
    DaemonRegistry::register(
        rt,
        &DaemonRegistryEntry {
            id: "d-ng-8".into(),
            name: tagged_no_gen_host,
            pid: 999_995,
            version: env!("CARGO_PKG_VERSION").into(),
            started_at_ms: 500,
            socket_path: rt.join("lockonly8.sock"),
            session_name: Some("lockonly".into()),
            generation: None,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(SessionRegistry::next_generation(rt, "lockonly").unwrap(), 9);

    // Generation at MAX_GENERATION overflows cleanly with InvalidData.
    SessionRegistry::upsert(
        rt,
        &SessionHostRecord {
            session: "maxed".into(),
            host: session_host_name("maxed", MAX_GENERATION).unwrap(),
            generation: MAX_GENERATION,
            updated_at_ms: now_ms(),
            abandoned: false,
        },
    )
    .unwrap();
    assert_eq!(
        SessionRegistry::next_generation(rt, "maxed").unwrap_err().kind(),
        ErrorKind::InvalidData
    );
}

#[test]
fn session_registry_crud_permissions_and_reconciliation() {
    let tmp = common::short_tempdir();
    let rt = tmp.path();

    assert_eq!(SessionRegistry::get(rt, "live").unwrap(), None);
    assert!(SessionRegistry::list_views(rt).unwrap().is_empty());

    let now = now_ms();
    let live_host = session_host_name("live", 1).unwrap();
    let ab_host = session_host_name("stuck", 2).unwrap();
    let missing_host = session_host_name("gone", 1).unwrap();

    for (session, host, generation) in [
        ("live", &live_host, 1),
        ("stuck", &ab_host, 2),
        ("gone", &missing_host, 1),
    ] {
        SessionRegistry::upsert(
            rt,
            &SessionHostRecord {
                session: session.to_string(),
                host: host.clone(),
                generation,
                updated_at_ms: now,
                abandoned: false,
            },
        )
        .unwrap();
    }

    #[cfg(unix)]
    {
        use std::fs;
        use std::os::unix::fs::PermissionsExt;
        let dir_mode = fs::symlink_metadata(rt.join("sessions"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700);
        let file_path = SessionRegistry::record_path_in(rt, "live").unwrap();
        let file_mode = fs::symlink_metadata(&file_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(file_mode, 0o600);
    }

    let got = SessionRegistry::get(rt, "live").unwrap().expect("live record");
    assert_eq!(got.host, live_host);
    assert_eq!(got.generation, 1);

    // Register a live daemon entry (current process PID) and an abandoned entry.
    DaemonRegistry::register(
        rt,
        &DaemonRegistryEntry {
            id: "d-live".into(),
            name: live_host.clone(),
            pid: std::process::id(),
            version: env!("CARGO_PKG_VERSION").into(),
            started_at_ms: now,
            socket_path: rt.join("live.sock"),
            last_heartbeat_ms: now,
            session_name: Some("live".into()),
            generation: Some(1),
            ..Default::default()
        },
    )
    .unwrap();
    DaemonRegistry::register(
        rt,
        &DaemonRegistryEntry {
            id: "d-stuck".into(),
            name: ab_host.clone(),
            pid: std::process::id(),
            version: env!("CARGO_PKG_VERSION").into(),
            started_at_ms: now,
            socket_path: rt.join("stuck.sock"),
            last_heartbeat_ms: now,
            abandoned: true,
            session_name: Some("stuck".into()),
            generation: Some(2),
            ..Default::default()
        },
    )
    .unwrap();

    let views = SessionRegistry::list_views(rt).unwrap();
    assert_eq!(views.len(), 3);

    let gone_v = views.iter().find(|v| v.session == "gone").unwrap();
    assert_eq!(gone_v.pid, None);
    assert_eq!(gone_v.state, "stopped");
    assert_eq!(gone_v.last_heartbeat_ms, None);

    let live_v = views.iter().find(|v| v.session == "live").unwrap();
    assert_eq!(live_v.pid, Some(std::process::id()));
    assert_eq!(live_v.state, "running");
    assert_eq!(live_v.last_heartbeat_ms, Some(now));

    let ab_v = views.iter().find(|v| v.session == "stuck").unwrap();
    assert_eq!(ab_v.pid, Some(std::process::id()));
    assert_eq!(ab_v.state, "abandoned");

    assert!(SessionRegistry::remove(rt, "gone").unwrap());
    assert!(!SessionRegistry::remove(rt, "gone").unwrap());
    assert_eq!(SessionRegistry::get(rt, "gone").unwrap(), None);
}

#[test]
fn next_generation_increments_past_abandoned_daemon_entries() {
    let tmp = common::short_tempdir();
    let rt = tmp.path();

    assert_eq!(SessionRegistry::next_generation(rt, "work").unwrap(), 1);

    // Record generation 1 in SessionRegistry.
    SessionRegistry::upsert(
        rt,
        &SessionHostRecord {
            session: "work".into(),
            host: session_host_name("work", 1).unwrap(),
            generation: 1,
            updated_at_ms: now_ms(),
            abandoned: false,
        },
    )
    .unwrap();
    assert_eq!(SessionRegistry::next_generation(rt, "work").unwrap(), 2);

    // Simulate an abandoned generation-4 host whose daemons/*.json entry remains (tagged).
    let ab_host_4 = session_host_name("work", 4).unwrap();
    DaemonRegistry::register(
        rt,
        &DaemonRegistryEntry {
            id: "d-ab-4".into(),
            name: ab_host_4,
            pid: 999_991,
            version: env!("CARGO_PKG_VERSION").into(),
            started_at_ms: 100,
            socket_path: rt.join("ab4.sock"),
            abandoned: true,
            session_name: Some("work".into()),
            generation: Some(4),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(SessionRegistry::next_generation(rt, "work").unwrap(), 5);

    // Also increment past an untagged abandoned lock-synthesized entry parsed from host name.
    let ab_host_7 = session_host_name("work", 7).unwrap();
    DaemonRegistry::register(
        rt,
        &DaemonRegistryEntry {
            id: "d-ab-7".into(),
            name: ab_host_7,
            pid: 999_992,
            version: env!("CARGO_PKG_VERSION").into(),
            started_at_ms: 200,
            socket_path: rt.join("ab7.sock"),
            abandoned: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(SessionRegistry::next_generation(rt, "work").unwrap(), 8);

    // And for special-char session names matched via deterministic hashed host name.
    let special = "team/build:1";
    let special_host_3 = session_host_name(special, 3).unwrap();
    DaemonRegistry::register(
        rt,
        &DaemonRegistryEntry {
            id: "d-sp-3".into(),
            name: special_host_3,
            pid: 999_993,
            version: env!("CARGO_PKG_VERSION").into(),
            started_at_ms: 300,
            socket_path: rt.join("sp3.sock"),
            abandoned: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(SessionRegistry::next_generation(rt, special).unwrap(), 4);
}

#[cfg(unix)]
#[test]
fn next_generation_handles_abandoned_host_holding_kernel_flock() {
    use bilterm::daemon::supervisor::{acquire_lock, DaemonLockResult};

    let tmp = common::short_tempdir();
    let rt = tmp.path();
    let host = session_host_name("dstate", 3).unwrap();
    let sock = rt.join("dstate3.sock");
    let DaemonLockResult::Acquired(lock) = acquire_lock(rt, &host, sock).unwrap() else {
        panic!("expected lock");
    };
    DaemonRegistry::mark_abandoned_entry(rt, lock.record()).unwrap();
    assert_eq!(SessionRegistry::next_generation(rt, "dstate").unwrap(), 4);
    drop(lock);
}

#[test]
fn local_launch_pacer_enforces_single_slot_and_spacing() {
    let pacer = LocalLaunchPacer::new(Duration::from_millis(40));
    let lease1 = pacer.try_acquire().expect("first lease");
    assert!(pacer.is_busy());
    assert!(pacer.try_acquire().is_none(), "concurrency must be 1");
    assert!(
        pacer.acquire_timeout(Duration::from_millis(15)).is_none(),
        "timeout must fire while held"
    );

    let released_at = Instant::now();
    drop(lease1);
    assert!(!pacer.is_busy());
    assert!(
        pacer.try_acquire().is_none(),
        "spacing window must reject immediate re-acquire"
    );

    let lease2 = pacer
        .acquire_timeout(Duration::from_millis(200))
        .expect("second lease after spacing");
    assert!(released_at.elapsed() >= Duration::from_millis(35));
    assert!(lease2.slot_id() > 1);
    drop(lease2);

    // Concurrent threads must never observe >1 active lease simultaneously.
    let shared = LocalLaunchPacer::new(Duration::ZERO);
    let in_flight = Arc::new(AtomicUsize::new(0));
    let max_seen = Arc::new(AtomicUsize::new(0));
    let mut handles = Vec::new();
    for _ in 0..4 {
        let p = shared.clone();
        let inf = Arc::clone(&in_flight);
        let mx = Arc::clone(&max_seen);
        handles.push(std::thread::spawn(move || {
            for _ in 0..5 {
                let _lease = p
                    .acquire_timeout(Duration::from_secs(2))
                    .expect("acquire slot");
                let cur = inf.fetch_add(1, Ordering::SeqCst) + 1;
                mx.fetch_max(cur, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(2));
                inf.fetch_sub(1, Ordering::SeqCst);
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }
    assert_eq!(max_seen.load(Ordering::SeqCst), 1);

    // Duration::MAX must not panic in Instant::now().checked_add(timeout).
    let max_pacer = LocalLaunchPacer::new(Duration::ZERO);
    let held = max_pacer.try_acquire().expect("hold slot");
    let releaser = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(15));
        drop(held);
    });
    let acquired = max_pacer.acquire_timeout(Duration::MAX).expect("acquire after release");
    drop(acquired);
    releaser.join().unwrap();
}
