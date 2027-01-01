//! The restore types only into a waiting shell, and never over a person or an API caller.

use super::tests::open_gates;
use super::*;
use crate::wm::agent_ident::IdSource;

const ID: &str = "dc065859-42e4-47a3-836f-cf1c890a6dfb";

/// One restored `claude` pane, queued and not yet launched.
fn queued() -> (WindowManager, PaneId) {
    let mut wm = WindowManager::new_headless(24, 80);
    let id = wm.active_pane_id();
    wm.panes_mut().get_mut(&id).unwrap().prompt_mut().running_command = Some("claude".into());
    let mut snap = wm.snapshot_session("t");
    snap.panes[0].agent = Some(SavedAgent { agent: "claude".into(), session_id: Some(ID.into()), id_source: IdSource::Pidfile, ..SavedAgent::default() });
    let mut fresh = WindowManager::new_headless(24, 80);
    open_gates(&mut fresh);
    fresh.apply_saved_session_snapshot(&snap);
    (fresh, id)
}

fn line() -> Vec<u8> {
    format!("claude --resume {ID}\n").into_bytes()
}

fn pane(wm: &mut WindowManager, id: PaneId) -> &mut CompositePane {
    wm.panes_mut().get_mut(&id).unwrap()
}

fn typed(wm: &WindowManager, id: PaneId) -> bool {
    wm.panes()[&id].last_pty_write() == line().as_slice()
}

fn waits(wm: &WindowManager, id: PaneId) {
    assert!(wm.panes()[&id].last_pty_write().is_empty(), "typed: {:?}", String::from_utf8_lossy(wm.panes()[&id].last_pty_write()));
    assert_eq!(wm.restore_run.sched.state_of(id), Some(JobState::Queued));
    assert_eq!(wm.restore_run.sched.attempts_of(id), 0, "waiting uses up no attempt");
}

#[test]
fn a_person_who_typed_first_takes_the_pane_over_for_good() {
    let (mut wm, id) = queued();
    pane(&mut wm, id).write_input(b"ls\r").unwrap();
    wm.restore_tick_ms(0);
    assert!(wm.panes()[&id].status_message().unwrap_or("").contains("1 not run (pane in use)"));
    for t in (100..10_000).step_by(100) {
        wm.restore_tick_ms(t);
    }
    assert_eq!(wm.panes()[&id].last_pty_write(), b"ls\r");
    assert_eq!(wm.restore_run.sched.state_of(id), None, "never retried");
}

#[test]
fn a_program_in_front_defers_until_the_shell_is_back() {
    let (mut wm, id) = queued();
    wm.restore_run.fg_override.insert(id, false);
    wm.restore_tick_ms(0);
    wm.restore_tick_ms(5_000);
    waits(&wm, id);
    wm.restore_run.fg_override.insert(id, true);
    wm.restore_tick_ms(6_000);
    assert!(typed(&wm, id));
}

#[test]
fn a_password_prompt_defers() {
    let (mut wm, id) = queued();
    pane(&mut wm, id).process_pty_output(b"[sudo] password for someone: ");
    wm.restore_tick_ms(0);
    waits(&wm, id);
    pane(&mut wm, id).process_pty_output(b"\r\n$ ");
    wm.restore_tick_ms(1_000);
    assert!(typed(&wm, id));
}

#[test]
fn a_read_only_pane_defers() {
    let (mut wm, id) = queued();
    pane(&mut wm, id).set_read_only(true);
    wm.restore_tick_ms(0);
    waits(&wm, id);
    pane(&mut wm, id).set_read_only(false);
    wm.restore_tick_ms(1_000);
    assert!(typed(&wm, id));
}

#[test]
fn a_shell_that_marks_its_prompt_is_typed_into_only_at_the_prompt() {
    let (mut wm, id) = queued();
    pane(&mut wm, id).process_pty_output(b"\x1b]133;C\x07");
    wm.restore_tick_ms(0);
    wm.restore_tick_ms(30_000);
    waits(&wm, id);
    pane(&mut wm, id).process_pty_output(b"\x1b]133;A\x07$ ");
    wm.restore_tick_ms(31_000);
    assert!(typed(&wm, id));
}

#[test]
fn text_being_composed_in_the_prompt_defers() {
    let (mut wm, id) = queued();
    pane(&mut wm, id).prompt_mut().set_text("git sta");
    wm.restore_tick_ms(0);
    waits(&wm, id);
    pane(&mut wm, id).prompt_mut().set_text("");
    wm.restore_tick_ms(1_000);
    assert!(typed(&wm, id));
}

#[test]
fn a_pane_that_never_becomes_ready_is_parked() {
    let (mut wm, id) = queued();
    wm.restore_run.fg_override.insert(id, false);
    wm.restore_tick_ms(0);
    wm.restore_tick_ms(301_000);
    assert!(wm.panes()[&id].last_pty_write().is_empty());
    assert_eq!(wm.restore_run.sched.state_of(id), Some(JobState::Parked));
    assert_eq!(wm.panes()[&id].prompt().text(), format!("claude --resume {ID}"));
}

/// Launched, the agent seen in front, ready to exit.
fn launched() -> (WindowManager, PaneId) {
    let (mut wm, id) = queued();
    wm.restore_tick_ms(0);
    assert!(typed(&wm, id));
    wm.restore_run.fg_override.insert(id, false);
    wm.restore_tick_ms(1_000);
    (wm, id)
}

#[test]
fn an_agent_the_person_quit_is_not_started_again() {
    let (mut wm, id) = launched();
    pane(&mut wm, id).write_input(b"/exit\r").unwrap();
    wm.restore_run.fg_override.insert(id, true);
    for t in (2_000..60_000).step_by(500) {
        wm.restore_tick_ms(t);
    }
    assert_eq!(wm.panes()[&id].last_pty_write(), b"/exit\r");
    assert_eq!(wm.restore_run.sched.state_of(id), Some(JobState::Started));
}

#[test]
fn input_during_the_backoff_cancels_the_retry() {
    let (mut wm, id) = launched();
    wm.restore_run.fg_override.insert(id, true);
    wm.restore_tick_ms(2_000);
    assert!(matches!(wm.restore_run.sched.state_of(id), Some(JobState::Retrying { .. })));
    pane(&mut wm, id).write_input(b"v").unwrap();
    for t in (2_500..60_000).step_by(500) {
        wm.restore_tick_ms(t);
    }
    assert_eq!(wm.panes()[&id].last_pty_write(), b"v");
    assert_eq!(wm.restore_run.sched.state_of(id), None);
}

#[test]
fn a_retry_passes_the_same_checks() {
    let (mut wm, id) = launched();
    wm.restore_run.fg_override.insert(id, true);
    wm.restore_tick_ms(2_000);
    pane(&mut wm, id).set_read_only(true);
    wm.restore_tick_ms(30_000);
    assert_eq!(wm.restore_run.sched.attempts_of(id), 1);
    assert_eq!(wm.restore_run.sched.state_of(id), Some(JobState::Queued));
    pane(&mut wm, id).set_read_only(false);
    wm.restore_tick_ms(31_000);
    assert_eq!(wm.restore_run.sched.attempts_of(id), 2);
}

#[test]
fn restore_now_refuses_a_busy_pane_and_restore_all_asks_again() {
    let (mut wm, id) = queued();
    wm.restore_run.fg_override.insert(id, false);
    wm.apply(crate::action::Action::RestoreNow(Some(id))).unwrap();
    waits(&wm, id);
    assert!(wm.panes()[&id].status_message().unwrap_or("").contains("not launched"));
    // Input from before an explicit `:restore now` does not count against it.
    wm.restore_run.fg_override.insert(id, true);
    pane(&mut wm, id).write_input(b"cd /x\r").unwrap();
    wm.apply(crate::action::Action::RestoreNow(Some(id))).unwrap();
    assert!(typed(&wm, id));
}

#[test]
fn the_quiet_rule_without_prompt_marks() {
    use super::gate::{quiet_ready, QUIET_MS, SILENT_MS};
    assert!(!quiet_ready(0, 0, SILENT_MS - 1), "a silent shell is still starting");
    assert!(quiet_ready(0, 0, SILENT_MS), "but it does not wait forever");
    assert!(!quiet_ready(5, 1_000, 1_000 + QUIET_MS - 1));
    assert!(quiet_ready(5, 1_000, 1_000 + QUIET_MS));
}

/// The shell of `id` was opened in `/` because `/nas/project` did not answer.
fn strand(wm: &mut WindowManager, id: PaneId) {
    let p = pane(wm, id);
    p.set_tracked_cwd(Some("/".into()));
    p.held_cwd = std::sync::Mutex::new(Some(crate::pty::CwdFallback { wanted: "/nas/project".into(), used: "/".into(), is_home: false }));
}

#[test]
fn a_shell_that_is_not_in_its_directory_is_parked_and_runs_once_it_is() {
    let (mut wm, id) = queued();
    strand(&mut wm, id);
    wm.restore_tick_ms(0);
    wm.restore_tick_ms(30_000);
    assert!(wm.panes()[&id].last_pty_write().is_empty(), "nothing runs in the wrong directory");
    assert_eq!(wm.restore_run.sched.state_of(id), Some(JobState::Parked));
    let refused = wm.restore_now(Some(id), Instant::now());
    assert!(refused.contains("not launched: its directory did not respond"), "{refused}");
    assert!(wm.panes()[&id].last_pty_write().is_empty());

    pane(&mut wm, id).set_tracked_cwd(Some("/nas/project".into()));
    pane(&mut wm, id).held_cwd = Default::default();
    wm.restore_now(Some(id), Instant::now());
    assert!(typed(&wm, id));
}

#[test]
fn a_launch_does_not_type_when_the_shell_ended_up_elsewhere() {
    let (mut wm, id) = queued();
    strand(&mut wm, id);
    let command = String::from_utf8(line()).unwrap().trim_end().to_string();
    wm.restore_exec(Launch { pane: id, command, class: LaunchClass::Agent, attempt: 1 });
    assert!(wm.panes()[&id].last_pty_write().is_empty());
    assert_eq!(wm.restore_run.sched.state_of(id), Some(JobState::Parked));
}

#[test]
fn a_session_loaded_over_running_windows_keeps_their_pending_launches() {
    let (mut wm, id) = queued();
    let snap = wm.snapshot_session("loaded");
    let previous = std::mem::replace(&mut wm.config_mut().history_session, "loaded".into());
    wm.restore_follow_session(&previous);
    let mut live = std::mem::take(wm.panes_mut());
    wm.apply_saved_session_snapshot_with(&snap, &mut live);
    let key = wm.restore_here(id);
    assert_eq!(wm.restore_run.sched.state_of(key), Some(JobState::Queued));
    wm.restore_tick_ms(0);
    assert!(typed(&wm, id));
}
