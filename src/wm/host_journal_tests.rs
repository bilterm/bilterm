#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::*;
use crate::wm::SplitDirection;

fn store(tag: &str) -> (HostJournalStore, PathBuf) {
    let root = secure_fs::short_test_root().join(format!("bt-hj-{tag}-{}", secure_fs::unique_suffix()));
    secure_fs::create_private_dir_all(&root).unwrap();
    (HostJournalStore::open(&root, "main").unwrap(), root)
}

fn workspace() -> WindowManager {
    let mut wm = WindowManager::new_headless(24, 80);
    let second = wm.split_focused(SplitDirection::Vertical).unwrap();
    let p = wm.panes_mut().get_mut(&second).unwrap();
    p.set_title("build box");
    p.set_tracked_cwd(Some(PathBuf::from("/usr/share")));
    p.process_pty_output(b"compiled 42 crates\r\nall green\r\n");
    wm
}

#[test]
fn flush_then_recover_restores_layout_cwd_title_and_scrollback() {
    let (mut s, root) = store("rt");
    let wm = workspace();
    assert!(s.flush_now(&wm));
    #[cfg(unix)] // POSIX modes; secure_fs's Windows ACL path has its own tests
    {
        let md = std::fs::metadata(s.path()).unwrap();
        assert_eq!(md.permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(s.path().parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
    }

    // A new host process: same journal file, fresh workspace.
    let mut s2 = HostJournalStore::open(&root, "main").unwrap();
    let mut fresh = WindowManager::new_headless(24, 80);
    let rec = s2.recover(&mut fresh);
    assert!(matches!(rec, Recovery::Restored { panes: 2, from_backup: false, .. }), "{rec:?}");
    assert!(rec.notice().unwrap().contains("shells are fresh"));
    assert_eq!(fresh.panes().len(), 2);
    let restored = fresh.panes().values().find(|p| p.title() == "build box").expect("title restored");
    assert_eq!(restored.resolve_cwd(), PathBuf::from("/usr/share"));
    let text: String = (0..24).map(|r| restored.vt().row_text(r)).collect::<Vec<_>>().join("\n");
    assert!(text.contains("compiled 42 crates"), "{text}");
    assert!(s2.path().exists(), "the restored host journals itself again at once");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn clean_end_discards_the_journal_so_nothing_is_restored() {
    let (mut s, root) = store("clean");
    let wm = workspace();
    s.flush_now(&wm);
    s.discard();
    assert!(!s.path().exists() && !secure_fs::backup_path(s.path()).exists());
    let mut fresh = WindowManager::new_headless(24, 80);
    assert_eq!(s.recover(&mut fresh), Recovery::Fresh);
    assert_eq!(fresh.panes().len(), 1);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn flush_respects_interval_and_skips_unchanged_state() {
    let (s, root) = store("iv");
    let mut s = s.with_interval(Duration::from_secs(10));
    let mut wm = workspace();
    let t0 = Instant::now();
    assert!(s.flush_if_due(&wm, t0), "first flush is due immediately");
    wm.active_pane_mut().set_title("changed");
    assert!(!s.flush_if_due(&wm, t0 + Duration::from_secs(5)), "inside the interval nothing is written");
    assert!(s.flush_if_due(&wm, t0 + Duration::from_secs(11)), "changed state flushes once the interval passed");
    assert!(!s.flush_if_due(&wm, t0 + Duration::from_secs(30)), "unchanged state is not rewritten");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn journal_is_size_bounded_on_write() {
    let (mut s, root) = store("big");
    let mut wm = workspace();
    for i in 0..3000 {
        wm.active_pane_mut().prompt_mut().history.push(format!("{i} {}", "x".repeat(5000)));
    }
    let long = format!("{}\r\n", "y".repeat(70_000));
    wm.active_pane_mut().process_pty_output(long.as_bytes());
    assert!(s.flush_now(&wm));
    let len = std::fs::metadata(s.path()).unwrap().len() as usize;
    assert!(len < MAX_JOURNAL_BYTES, "{len}");
    let (j, _) = s.load().unwrap();
    for p in &j.session.panes {
        assert!(p.history.len() <= MAX_HISTORY_ENTRIES && p.scrollback_lines.len() <= MAX_TAIL_LINES);
        assert!(p.history.iter().chain(&p.scrollback_lines).all(|l| l.len() <= MAX_LINE_BYTES));
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn bound_clips_on_char_boundaries() {
    let mut s = "é".repeat(2000);
    clip(&mut s, 1023);
    assert!(s.len() <= 1023 && s.chars().all(|c| c == 'é'));
}

fn corrupt(path: &std::path::Path, bytes: &[u8]) {
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn truncated_primary_falls_back_to_the_backup() {
    let (mut s, root) = store("trunc");
    let mut wm = workspace();
    s.flush_now(&wm);
    wm.active_pane_mut().set_title("second");
    s.flush_now(&wm); // the first journal is now the .bak
    let full = std::fs::read(s.path()).unwrap();
    corrupt(s.path(), &full[..full.len() / 2]);
    let mut fresh = WindowManager::new_headless(24, 80);
    let rec = s.recover(&mut fresh);
    assert!(matches!(rec, Recovery::Restored { from_backup: true, .. }), "{rec:?}");
    assert_eq!(fresh.panes().len(), 2);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn unusable_journals_start_fresh_without_panicking() {
    for (tag, bytes) in [
        ("garbage", b"\x00\xffnot toml at all".to_vec()),
        ("empty", Vec::new()),
        ("missing_fields", b"version=1\nsaved_at_epoch_secs=0\nhost_name='main'\n[session]\nname='main'\nlayout_mode='tiled'\nz_order=[]\n[session.split_tree]\n".to_vec()),
    ] {
        let (mut s, root) = store(tag);
        corrupt(s.path(), &bytes);
        let mut fresh = WindowManager::new_headless(24, 80);
        let rec = s.recover(&mut fresh);
        assert!(matches!(rec, Recovery::Unusable(_)), "{tag}: {rec:?}");
        assert!(rec.notice().unwrap().contains("shells are fresh"));
        assert_eq!(fresh.panes().len(), 1, "{tag}");
        assert!(!s.path().exists(), "{tag}: an unusable journal is not retried");
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[test]
fn oversize_journal_file_is_refused_unread() {
    let (mut s, root) = store("huge");
    let f = std::fs::File::create(s.path()).unwrap();
    f.set_len(MAX_JOURNAL_READ_BYTES + 1).unwrap();
    let mut fresh = WindowManager::new_headless(24, 80);
    assert!(matches!(s.recover(&mut fresh), Recovery::Unusable(_)));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn validate_rejects_hostile_ids_names_and_counts() {
    let (s, root) = store("val");
    let wm = workspace();
    let mut j = wm.host_journal_snapshot("main");
    assert!(j.validate().is_ok());
    let mut bad = j.clone();
    bad.session.panes[0].id = usize::MAX;
    assert!(bad.validate().is_err());
    let mut dup = j.clone();
    dup.session.panes[1].id = dup.session.panes[0].id;
    assert!(dup.validate().is_err());
    j.session.name = "../x".into();
    assert!(j.validate().is_err());
    let mut many = wm.host_journal_snapshot("main");
    let p = many.session.panes[0].clone();
    many.session.panes = (1..=MAX_JOURNAL_PANES + 1).map(|i| { let mut q = p.clone(); q.id = i; q }).collect();
    assert!(many.validate().is_err());
    let _ = (s, std::fs::remove_dir_all(&root));
}

#[test]
fn a_journal_that_crashed_the_restore_is_never_retried() {
    let (mut s, root) = store("poison");
    let wm = workspace();
    s.flush_now(&wm);
    // Simulate: restore began (primary moved aside) and the host died.
    std::fs::rename(s.path(), &s.restoring).unwrap();
    let mut fresh = WindowManager::new_headless(24, 80);
    let rec = s.recover(&mut fresh);
    assert!(matches!(&rec, Recovery::Unusable(w) if w.contains("crashed the host")), "{rec:?}");
    assert_eq!(fresh.panes().len(), 1);
    assert_eq!(s.recover(&mut WindowManager::new_headless(24, 80)), Recovery::Fresh, "marker cleared: next start is a plain fresh start");
    let _ = std::fs::remove_dir_all(&root);
}

/// ccecho: `cc` + Enter followed by a host kill -9 inside the flush interval used to leave the
/// draft "cc" in the journal; recovery restored it and the next typing ran "ccecho ...". A
/// submit must reach the journal on the next tick, not after the interval.
#[test]
fn submit_flushes_the_journal_at_once_so_no_stale_draft_survives() {
    let (s, root) = store("submit");
    let mut s = s.with_interval(Duration::from_secs(3600));
    let mut wm = workspace();
    let id = wm.active_pane_id();
    wm.active_pane_mut().prompt_mut().set_text("cc");
    let t0 = Instant::now();
    assert!(s.tick(&wm, t0), "first tick writes");
    let draft = |s: &HostJournalStore| {
        let (j, _) = s.load().unwrap();
        j.session.panes.iter().find(|p| p.id == id).unwrap().prompt_input.clone()
    };
    assert_eq!(draft(&s), "cc");

    assert_eq!(wm.active_pane_mut().submit_prompt().unwrap(), "cc");
    assert!(!s.flush_if_due(&wm, t0), "the interval alone would keep the stale draft");
    assert!(s.tick(&wm, t0), "a submit flushes without waiting for the interval");
    assert_eq!(draft(&s), "", "the journal no longer holds the submitted draft");
    let _ = std::fs::remove_dir_all(&root);
}

/// Logout deletes the runtime directory. The journal has to live under the state dir, and a
/// copy still in the runtime dir is read once and then removed.
#[test]
fn the_journal_is_durable_under_the_state_dir_and_adopts_a_runtime_copy() {
    let root = secure_fs::short_test_root().join(format!("bt-hj-dur-{}", secure_fs::unique_suffix()));
    let state = root.join("state");
    let runtime = root.join("run");
    secure_fs::create_private_dir_all(&state).unwrap();
    secure_fs::create_private_dir_all(&runtime).unwrap();
    let mut old = HostJournalStore::open(&runtime, "main").unwrap();
    let wm = workspace();
    assert!(old.flush_now(&wm));
    assert!(old.path().starts_with(&runtime));
    let mut dur = HostJournalStore::open_durable(&state, &runtime, "main").unwrap();
    assert!(dur.path().starts_with(&state) && !dur.path().starts_with(&runtime));
    let mut fresh = WindowManager::new_headless(24, 80);
    let rec = dur.recover(&mut fresh);
    assert!(matches!(rec, Recovery::Restored { panes: 2, .. }), "{rec:?}");
    assert!(dur.path().exists(), "adopted journal is rewritten under the state dir");
    assert!(!old.path().exists(), "runtime copy is discarded after adopt");
    let _ = std::fs::remove_dir_all(&runtime);
    let mut again = HostJournalStore::open_durable(&state, &runtime, "main").unwrap();
    let mut fresh2 = WindowManager::new_headless(24, 80);
    let rec2 = again.recover(&mut fresh2);
    assert!(matches!(rec2, Recovery::Restored { .. }), "{rec2:?}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn multi_screen_scrollback_is_preserved_across_flush_and_recover() {
    let (mut s, root) = store("sb");
    let mut wm = WindowManager::new_headless(24, 80);
    let id = wm.active_pane_id();
    let p = wm.panes_mut().get_mut(&id).unwrap();
    for i in 0..80 {
        p.process_pty_output(format!("history-line-{i:03}\r\n").as_bytes());
    }
    assert!(p.vt_mut().scrollback_used_rows() > 0);
    assert!(s.flush_now(&wm));
    let (j, _) = s.load().unwrap();
    let saved_lines = &j.session.panes.iter().find(|p| p.id == id).unwrap().scrollback_lines;
    assert!(saved_lines.iter().any(|l| l == "history-line-000"), "oldest line lost: {:?}", &saved_lines[..saved_lines.len().min(5)]);
    assert!(saved_lines.iter().any(|l| l == "history-line-079"));

    let mut fresh = WindowManager::new_headless(24, 80);
    let rec = s.recover(&mut fresh);
    assert!(matches!(rec, Recovery::Restored { panes: 1, .. }), "{rec:?}");
    let rp = fresh.active_pane_mut();
    assert!(rp.vt_mut().scrollback_used_rows() > 0, "restored pane must retain scrollable history above viewport");
    let full = (0..rp.vt_mut().total_available_rows())
        .filter_map(|r| rp.vt_mut().abs_row_text(r))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(full.contains("history-line-000") && full.contains("history-line-079"), "{full}");
    assert!(full.contains("bilterm restored"), "restore context banner missing: {full}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn alt_screen_captures_last_visible_screen_and_redacts_secrets() {
    let (mut s, root) = store("alt-redact");
    let mut wm = WindowManager::new_headless(24, 80);
    let id = wm.active_pane_id();
    let p = wm.panes_mut().get_mut(&id).unwrap();
    p.process_pty_output(b"normal-output-before\r\n");
    p.process_pty_output(b"export API_TOKEN=hunter2-super-secret\r\n");
    for i in 0..30 {
        p.process_pty_output(format!("pad-{i:02}\r\n").as_bytes());
    }
    p.process_pty_output(b"\x1b[?1049h\x1b[2J\x1b[1;1Halt-agent-visible-line\r\nexport SECRET_KEY=alt-hidden-value\r\n");
    assert!(p.vt().is_alternate_screen());
    assert!(s.flush_now(&wm));
    let (j, _) = s.load().unwrap();
    let lines = &j.session.panes.iter().find(|p| p.id == id).unwrap().scrollback_lines;
    assert!(lines.iter().any(|l| l == "normal-output-before"), "{lines:?}");
    assert!(lines.iter().any(|l| l == "alt-agent-visible-line"), "{lines:?}");
    assert!(lines.iter().filter(|l| l.as_str() == "[redacted]").count() == 2, "{lines:?}");
    assert!(!lines.iter().any(|l| l.contains("hunter2") || l.contains("alt-hidden-value")), "secret leaked: {lines:?}");
    let _ = std::fs::remove_dir_all(&root);
}
