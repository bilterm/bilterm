//! Clean-quit snapshot, its resume, safe mode and the boot guard (R5): headless, fake clock.

use super::tests::{open_gates, run};
use super::*;
use crate::wm::host_journal::{HostJournalStore, Recovery};
use crate::wm::session::SavedWorkspaceSession;
use crate::wm::SplitDirection;

const SID: &str = "00000000-0000-4000-8000-00000000abcd";

pub(super) struct Dir(pub(super) std::path::PathBuf);

impl Dir {
    pub(super) fn new() -> Self {
        let d = crate::secure_fs::short_test_root().join(format!("bt-r5-{}", crate::secure_fs::unique_suffix()));
        crate::secure_fs::create_private_dir_all(&d).unwrap();
        Self(d)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(super) fn empty_wm(dir: &Dir) -> WindowManager {
    let mut wm = WindowManager::new_headless(24, 80);
    wm.config_mut().session_dir = Some(dir.0.to_string_lossy().into_owned());
    wm.config_mut().history_session = "t".to_string();
    open_gates(&mut wm);
    wm
}

/// A running workspace: an agent pane with a known conversation and a parked `make` pane.
fn working_wm(dir: &Dir) -> (WindowManager, PaneId, PaneId) {
    let mut wm = empty_wm(dir);
    wm.begin_run(false);
    let a = wm.active_pane_id();
    let b = wm.split_focused(SplitDirection::Vertical).unwrap();
    let agent = SavedAgent {
        agent: "claude".to_string(),
        session_id: Some(SID.to_string()),
        id_source: crate::wm::agent_ident::IdSource::Pidfile,
        ..SavedAgent::default()
    };
    for (id, cmd) in [(a, "claude"), (b, "make deploy")] {
        wm.panes_mut().get_mut(&id).unwrap().prompt_mut().running_command = Some(cmd.to_string());
    }
    wm.panes_mut().get_mut(&a).unwrap().set_saved_agent(Some(agent), Instant::now());
    (wm, a, b)
}

fn ckpt(wm: &WindowManager) -> SavedWorkspaceSession {
    toml::from_str(&std::fs::read_to_string(wm.checkpoint_path().unwrap()).unwrap()).unwrap()
}

fn resumed(dir: &Dir) -> (WindowManager, Option<String>) {
    let mut wm = empty_wm(dir);
    let note = wm.begin_run_resuming(true, true);
    (wm, note)
}

#[test]
fn a_clean_quit_is_snapshotted_and_resumed_with_the_same_conversation() {
    let dir = Dir::new();
    let (mut wm, a, b) = working_wm(&dir);
    wm.checkpoint_now(); // queued on the writer: must not land after the final one
    wm.end_run();
    let snap = ckpt(&wm);
    assert_eq!((snap.quit_reason.as_deref(), snap.mid_wave, snap.panes.len()), (Some("clean-quit"), false, 2));
    drop(wm);

    let (mut next, note) = resumed(&dir);
    assert!(note.unwrap().contains("from the last quit"));
    run(&mut next, 20_000, 500);
    assert_eq!(next.panes()[&a].last_pty_write(), format!("claude --resume {SID}\n").as_bytes());
    assert!(next.panes()[&b].last_pty_write().is_empty(), "typed commands stay parked");

    // A second quit while that pane is still parked loses nothing, and it is parked again.
    next.end_run();
    drop(next);
    let (mut third, _) = resumed(&dir);
    assert_eq!(third.panes()[&b].resolve_running_command().as_deref(), Some("make deploy"));
    third.apply(crate::action::Action::RestoreNow(Some(b))).unwrap();
    assert_eq!(third.panes()[&b].last_pty_write(), b"make deploy\n");
    assert_eq!(third.panes()[&b].prompt().text(), "");
    assert_eq!(third.panes()[&a].saved_agent().and_then(|s| s.session_id.as_deref()), Some(SID));
}

#[test]
fn dropping_the_workspace_writes_the_final_snapshot_too() {
    let dir = Dir::new();
    let (wm, _, _) = working_wm(&dir);
    let path = wm.checkpoint_path().unwrap();
    drop(wm);
    assert!(std::fs::read_to_string(path).unwrap().contains("clean-quit"));
    assert!(!dir.0.join("t.running").exists(), "a clean exit clears the marker");
}

#[test]
fn a_quit_before_the_wave_ran_keeps_every_command_and_id() {
    let dir = Dir::new();
    let (mut wm, _, _) = working_wm(&dir);
    wm.end_run();
    drop(wm);
    let (mut next, _) = resumed(&dir);
    next.end_run(); // quit again before any tick
    let snap = ckpt(&next);
    assert!(!snap.mid_wave);
    let cmds: Vec<_> = snap.panes.iter().filter_map(|p| p.running_command.as_deref()).collect();
    assert_eq!(cmds, ["claude", "make deploy"]);
    assert_eq!(snap.panes[0].agent.as_ref().and_then(|a| a.session_id.as_deref()), Some(SID));
}

#[test]
fn nothing_is_resumed_without_a_clean_quit_tag_with_live_holders_or_when_off() {
    let dir = Dir::new();
    let (mut wm, _, _) = working_wm(&dir);
    wm.checkpoint_now();
    wm.write_final_snapshot();
    // The terminals were handed to a host that is still alive (this very process stands in).
    wm.final_snapshot_held(&[std::process::id()]);
    drop(wm);
    let (next, note) = resumed(&dir);
    assert!(note.is_none() && next.pane_count() == 1);
    drop(next); // overwrites the snapshot with its own one-pane layout

    let (mut wm, _, _) = working_wm(&dir);
    wm.end_run();
    drop(wm);
    let mut off = empty_wm(&dir);
    off.config_mut().restore.mode = RestoreMode::Off;
    assert!(off.begin_run_resuming(true, true).is_none());
    assert_eq!(off.pane_count(), 1);
    drop(off);
    // A caller that restored something else does not ask for it.
    let mut other = empty_wm(&dir);
    assert!(other.begin_run(true).is_none());
}

#[test]
fn panes_that_all_ended_are_not_snapshotted_and_an_ended_pane_keeps_its_identity() {
    let dir = Dir::new();
    let (mut wm, a, b) = working_wm(&dir);
    wm.checkpoint_now();
    // The agent's pane lost its program (and what was known about it) before the quit.
    let p = wm.panes_mut().get_mut(&a).unwrap();
    p.hold_exited_shell(None);
    p.prompt_mut().running_command = None;
    p.set_saved_agent(None, Instant::now());
    // Wait for the queued checkpoint, then restore it to its pre-exit content.
    let (mut other, _, _) = working_wm(&Dir::new());
    other.checkpoint_now();
    let before = other.snapshot_session("t");
    std::thread::sleep(std::time::Duration::from_millis(200));
    std::fs::write(wm.checkpoint_path().unwrap(), toml::to_string(&before).unwrap()).unwrap();
    wm.write_final_snapshot();
    let snap = ckpt(&wm);
    let sp = snap.panes.iter().find(|p| p.id == a).unwrap();
    assert_eq!(sp.running_command.as_deref(), Some("claude"));
    assert_eq!(sp.agent.as_ref().and_then(|s| s.session_id.as_deref()), Some(SID));
    assert!(snap.panes.iter().any(|p| p.id == b));
}

#[test]
fn dying_during_a_wave_starts_the_next_run_in_safe_mode() {
    let dir = Dir::new();
    let (mut wm, a, _) = working_wm(&dir);
    wm.end_run();
    drop(wm);
    // The resumed run dies while the agent is still starting.
    let (mut dying, _) = resumed(&dir);
    dying.restore_tick_ms(0);
    dying.checkpoint_now();
    for _ in 0..200 {
        if ckpt(&dying).mid_wave {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let saved = ckpt(&dying);
    assert!(saved.mid_wave && saved.quit_reason.is_none());
    let path = dying.checkpoint_path().unwrap();
    std::mem::forget(dying); // a kill: no final snapshot, the marker stays
    std::fs::write(&path, toml::to_string(&saved).unwrap()).unwrap();

    let (mut safe, note) = resumed(&dir);
    let note = note.unwrap();
    assert!(note.contains("safe mode"), "{note}");
    assert!(!note.contains(":restore all"), "{note}");
    assert!(run(&mut safe, 30_000, 500).0.is_empty(), "layout and shells only");
    assert_eq!(safe.restore_run.sched.state_of(a), Some(JobState::Parked));
    assert!(!safe.restore_mid_wave(), "the next start after this one is normal");
    let status = safe.restore_status(std::time::Instant::now());
    assert!(status.contains("safe mode: 1 unclean start"), "{status}");
    assert!(!status.contains("starts"), "{status}");
    let data = safe.take_command_data().unwrap();
    assert!(data.contains("\"safe_mode\":true") && data.contains("\"unclean_starts\":1"), "{data}");
}

#[test]
fn safe_mode_queues_a_bare_shell_and_parks_other_commands() {
    let dir = Dir::new();
    let mut wm = empty_wm(&dir);
    wm.begin_run(false);
    let shell = wm.active_pane_id();
    let other = wm.split_focused(SplitDirection::Vertical).unwrap();
    wm.restore_safe_mode_next();
    wm.restore_begin(vec![
        crate::wm::restore_run::RestoreEntry::plain(shell, "bash".into()),
        crate::wm::restore_run::RestoreEntry::plain(other, "make deploy".into()),
    ], &Default::default());
    assert_eq!(wm.restore_run.sched.state_of(shell), Some(JobState::Queued));
    assert_eq!(wm.restore_run.sched.state_of(other), Some(JobState::Parked));
}

#[test]
fn a_failed_final_snapshot_leaves_the_running_marker() {
    let dir = Dir::new();
    let (mut wm, _, _) = working_wm(&dir);
    let path = wm.checkpoint_path().unwrap();
    std::fs::create_dir(&path).unwrap();
    std::fs::write(path.join("keep"), b"x").unwrap();
    assert!(!wm.write_final_snapshot());
    assert!(dir.0.join("t.running").exists());
    drop(wm);
    assert!(dir.0.join("t.running").exists(), "drop does not clear a marker the snapshot missed");
    let (_next, note) = resumed(&dir);
    assert!(note.unwrap().contains("unclean"));
}

#[test]
fn an_empty_held_list_with_a_live_host_does_not_relaunch() {
    let dir = Dir::new();
    let (mut wm, _, _) = working_wm(&dir);
    wm.end_run();
    assert!(wm.final_snapshot_held(&[]));
    drop(wm);
    struct Off;
    impl Drop for Off {
        fn drop(&mut self) {
            crate::wm::resilience::set_host_alive_for_test(false);
        }
    }
    let _off = Off;
    crate::wm::resilience::set_host_alive_for_test(true);
    let (next, note) = resumed(&dir);
    assert!(note.is_none() && next.pane_count() == 1, "{note:?}");
}

#[test]
fn a_just_booted_machine_holds_the_first_launch_until_it_settles() {
    let dir = Dir::new();
    let (mut wm, _, _) = working_wm(&dir);
    wm.end_run();
    drop(wm);
    let (mut next, _) = resumed(&dir);
    next.restore_run.uptime_override = Some(Some(20));
    let (launched, _, _) = run(&mut next, 30_000, 500);
    assert_eq!(launched.len(), 1);
    assert!((10_000..11_000).contains(&launched[0].0), "{launched:?}");
}

#[test]
fn a_stopped_host_keeps_a_final_journal_and_the_next_start_restores_it() {
    let dir = Dir::new();
    let (wm, _, _) = working_wm(&dir);
    let mut store = HostJournalStore::open(&dir.0, "main").unwrap();
    assert!(store.flush_now(&wm));
    assert!(store.finalize(&wm), "rewritten even when nothing changed");
    assert!(store.load().unwrap().0.session.quit_reason.is_some());
    let mut fresh = empty_wm(&dir);
    let rec = HostJournalStore::open(&dir.0, "main").unwrap().recover(&mut fresh);
    assert!(matches!(rec, Recovery::Restored { panes: 2, stopped: true, .. }), "{rec:?}");
    assert!(rec.notice().unwrap().contains("after a stop"));
    assert!(!HostJournalStore::open(&dir.0, "kept-1").unwrap().finalize(&wm), "keepers are transient");
}

/// Startup restores the autosaved layout before the clean-quit snapshot. The layout must not
/// keep the fresh shell or clear the queue the snapshot just built.
#[test]
fn an_autosaved_layout_does_not_swallow_the_clean_quit_resume() {
    let dir = Dir::new();
    let (mut wm, a, _) = working_wm(&dir);
    wm.end_run();
    wm.config_mut().default_layout_profile = "t".into();
    wm.save_layout_profile(Some("t")).unwrap();
    drop(wm);
    let mut next = empty_wm(&dir);
    assert!(next.restore_default_layout_profile_on_startup().is_some());
    let note = next.begin_run_resuming(true, true);
    assert!(note.unwrap().contains("from the last quit"));
    next.refresh_pane_activity(&[]);
    assert_eq!(next.panes()[&a].saved_agent().and_then(|s| s.session_id.as_deref()), Some(SID));
    run(&mut next, 20_000, 500);
    assert_eq!(next.panes()[&a].last_pty_write(), format!("claude --resume {SID}\n").as_bytes());
}

/// A kill -9 leaves a checkpoint and a marker. The next start (with the autosaved layout loaded
/// first, or with `layout_autosave = false` so the startup shell is the only window) must replace
/// the fresh shells with the checkpoint and relaunch the command, not keep them "live".
fn crashed_then_started(autosave: bool) -> (WindowManager, PaneId) {
    let dir = Dir::new();
    let (mut wm, a, _) = working_wm(&dir);
    assert!(wm.checkpoint_now());
    let end = Instant::now() + std::time::Duration::from_secs(5);
    while wm.resilience().checkpoints_written() == 0 && Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    if autosave {
        wm.config_mut().default_layout_profile = "t".into();
        wm.save_layout_profile(Some("t")).unwrap();
    }
    std::mem::forget(wm); // kill -9: no final snapshot, the marker stays
    let mut next = empty_wm(&dir);
    std::mem::forget(dir);
    if autosave {
        assert!(next.restore_default_layout_profile_on_startup().is_some());
    }
    let note = next.begin_run_resuming(true, true);
    assert!(note.unwrap().contains("Recovered"), "marker of a dead process must trigger recovery");
    (next, a)
}

#[test]
fn a_crash_relaunches_the_agent_after_the_autosaved_layout() {
    let (mut next, a) = crashed_then_started(true);
    run(&mut next, 20_000, 500);
    assert_eq!(next.panes()[&a].last_pty_write(), format!("claude --resume {SID}\n").as_bytes());
}

#[test]
fn a_crash_relaunches_pane_one_without_layout_autosave() {
    let (mut next, a) = crashed_then_started(false);
    run(&mut next, 20_000, 500);
    assert_eq!(next.panes()[&a].last_pty_write(), format!("claude --resume {SID}\n").as_bytes());
    assert_eq!(next.snapshot_session("t").panes.iter().filter(|p| p.running_command.is_some()).count(), 2);
}

/// Trial3: an agent started through attach / a raw PTY has hook identity but no typed line.
/// The host journal must still relaunch it after the host restarts.
#[test]
fn host_journal_relaunches_an_agent_that_has_no_typed_command() {
    let dir = Dir::new();
    let mut wm = empty_wm(&dir);
    wm.begin_run(false);
    let a = wm.active_pane_id();
    let agent = SavedAgent {
        agent: "claude".to_string(),
        session_id: Some(SID.to_string()),
        id_source: crate::wm::agent_ident::IdSource::Hook,
        ..SavedAgent::default()
    };
    let p = wm.panes_mut().get_mut(&a).unwrap();
    assert!(p.prompt().running_command.is_none());
    p.set_saved_agent(Some(agent), Instant::now());

    let mut store = HostJournalStore::open(&dir.0, "main").unwrap();
    assert!(store.flush_now(&wm));
    let (j, _) = store.load().unwrap();
    let sp = j.session.panes.iter().find(|p| p.id == a).unwrap();
    assert_eq!(sp.running_command.as_deref(), Some("claude"));
    assert_eq!(sp.agent.as_ref().and_then(|s| s.session_id.as_deref()), Some(SID));
    drop(wm);

    let mut fresh = empty_wm(&dir);
    let rec = HostJournalStore::open(&dir.0, "main").unwrap().recover(&mut fresh);
    assert!(matches!(rec, Recovery::Restored { agents: 1, .. }), "{rec:?}");
    let notice = rec.notice().unwrap();
    assert!(notice.contains("shells are fresh") && notice.contains("1 agent(s) will be resumed"), "{notice}");
    run(&mut fresh, 20_000, 500);
    assert_eq!(fresh.panes()[&a].last_pty_write(), format!("claude --resume {SID}\n").as_bytes());
}

#[test]
fn a_normal_wave_reports_no_safe_mode() {
    let dir = Dir::new();
    let mut wm = empty_wm(&dir);
    wm.begin_run(false);
    let shell = wm.active_pane_id();
    wm.restore_begin(vec![crate::wm::restore_run::RestoreEntry::plain(shell, "bash".into())], &Default::default());
    let status = wm.restore_status(std::time::Instant::now());
    assert!(!status.contains("safe mode"), "{status}");
    let data = wm.take_command_data().unwrap();
    assert!(data.contains("\"safe_mode\":false") && data.contains("\"unclean_starts\":null"), "{data}");
}

#[test]
fn restore_emits_context_banner_and_terminal_mode_parked_status() {
    let dir = Dir::new();
    let mut wm = empty_wm(&dir);
    let a = wm.active_pane_id();
    let p = wm.panes_mut().get_mut(&a).unwrap();
    p.prompt_mut().manual_raw_override = true;
    p.prompt_mut().running_command = Some("claude --model sonnet".into());
    p.set_saved_agent(
        Some(SavedAgent {
            agent: "claude".into(),
            session_id: None,
            ..SavedAgent::default()
        }),
        Instant::now(),
    );
    p.process_pty_output(b"saved-line-one\r\n");
    let snap = wm.snapshot_session("work-sess");
    assert_eq!(snap.panes[0].raw_passthrough, Some(true));

    let mut fresh = empty_wm(&dir);
    fresh.apply_saved_session_snapshot(&snap);
    let rp = fresh.panes().get(&a).unwrap();
    let screen = rp.vt().contents();
    assert!(screen.contains("─── [bilterm restored · session: work-sess · agent: claude (parked) · cmd: claude --model sonnet] ───"), "{screen}");
    let status = rp.status_message().unwrap_or("");
    assert!(status.contains("parked (terminal mode)") && status.contains(":restore now"), "{status}");

    // ASCII glyph pack emits ASCII banner fallback and shows sid8 when known.
    let mut ascii_wm = empty_wm(&dir);
    ascii_wm.config_mut().glyphs = crate::ui::glyphs::GlyphPack::Ascii;
    let mut snap2 = snap;
    snap2.panes[0].agent.as_mut().unwrap().session_id = Some(SID.into());
    ascii_wm.apply_saved_session_snapshot(&snap2);
    let screen2 = ascii_wm.panes().get(&a).unwrap().vt().contents();
    assert!(screen2.contains("--- [bilterm restored | session: work-sess | agent: claude (00000000) | cmd: claude --model sonnet] ---"), "{screen2}");
}
