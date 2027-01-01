use std::time::{Duration, Instant};

use super::*;
use crate::wm::SplitDirection;

pub(crate) const RULE: &str = "────────────────────────────────────────";

/// A claude screen with `body` in its input box.
pub(crate) fn claude_screen(body: &str) -> String {
    format!("\x1b[?2004h\x1b[2J\x1b[Hdone.\r\n{RULE}\r\n❯ {body}\r\n{RULE}\r\n  ? for shortcuts")
}

pub(crate) fn fg(program: &str) -> Foreground {
    Foreground { names: vec![program.to_string()], process: program.to_string(), pid: Some(1), ..Default::default() }
}

fn workspace() -> WindowManager {
    WindowManager::new_headless(100, 160)
}

/// Makes `pane` of the active session a claude at an empty prompt.
fn agent(wm: &mut WindowManager, pane: PaneId) {
    wm.set_wall_foreground(pane, Some(fg("claude")));
    // A TUI holds its terminal raw.
    wm.pane_mut(pane).expect("pane").line_discipline_mut().canonical_mode = false;
    draw(wm, pane, &claude_screen(""));
}

fn draw(wm: &mut WindowManager, pane: PaneId, screen: &str) {
    wm.pane_mut(pane).expect("pane").process_pty_output(screen.as_bytes());
}

fn written(wm: &WindowManager, pane: PaneId) -> String {
    String::from_utf8_lossy(wm.pane(pane).expect("pane").last_pty_write()).into_owned()
}

fn send(wm: &mut WindowManager, text: &str, now: Instant) -> u64 {
    wm.wall_send(WallScope::Everyone, text, WallSender::operator(), now).expect("send")
}

fn state(wm: &WindowManager, id: u64, pane: PaneId) -> DeliveryState {
    let msg = wm.wall_history().iter().find(|m| m.id == id).expect("message");
    msg.deliveries.iter().find(|d| d.pane == pane).expect("delivery").state.clone()
}

/// Ticks every 300 ms for `secs` seconds and returns the clock.
fn run(wm: &mut WindowManager, from: Instant, secs: u64) -> Instant {
    let mut t = from;
    while t < from + Duration::from_secs(secs) {
        t += Duration::from_millis(300);
        wm.wall_tick(t);
    }
    t
}

#[test]
fn an_idle_agent_gets_one_submission_and_only_one() {
    let mut wm = workspace();
    agent(&mut wm, 1);
    let t0 = Instant::now();
    let id = send(&mut wm, "checkpoint now", t0);
    assert!(state(&wm, id, 1).is_waiting(), "not typed before it has been quiet");
    assert!(written(&wm, 1).is_empty());
    let t = run(&mut wm, t0, 3);
    assert_eq!(state(&wm, id, 1), DeliveryState::Submitted);
    assert_eq!(written(&wm, 1), "\x1b[200~[wall] checkpoint now\x1b[201~\r");

    // State flips and repeated ticks never submit it again.
    wm.pane_mut(1).unwrap().write_to_pty(b"marker").unwrap();
    wm.report_agent_state(1, Some(AgentState::Working));
    wm.update_agent_states(t);
    let t = run(&mut wm, t, 5);
    wm.report_agent_state(1, Some(AgentState::Idle));
    wm.update_agent_states(t);
    draw(&mut wm, 1, &claude_screen(""));
    run(&mut wm, t, 5);
    assert_eq!(written(&wm, 1), "marker");
}

#[test]
fn shells_other_programs_read_only_and_passwords_are_never_typed_into() {
    let mut wm = workspace();
    let vim = wm.split_focused(SplitDirection::Vertical).unwrap();
    let pw = wm.split_focused(SplitDirection::Horizontal).unwrap();
    let ro = wm.split_focused(SplitDirection::Horizontal).unwrap();
    let shell = 1;
    // Each of them shows what looks like an empty claude box.
    for p in [shell, vim] {
        draw(&mut wm, p, &claude_screen(""));
    }
    let mut at_shell = fg("claude");
    at_shell.shell = true;
    wm.set_wall_foreground(shell, Some(at_shell));
    wm.pane_mut(shell).unwrap().set_title("claude");
    wm.set_wall_foreground(vim, Some(fg("vim")));
    wm.set_wall_foreground(pw, Some(fg("claude")));
    draw(&mut wm, pw, "\x1b[2J\x1b[H[sudo] password for someone: ");
    wm.pane_mut(pw).unwrap().line_discipline_mut().echo_enabled = false;
    agent(&mut wm, ro);
    wm.pane_mut(ro).unwrap().set_read_only(true);
    let t0 = Instant::now();
    let id = send(&mut wm, "hello", t0);
    run(&mut wm, t0, 5);
    for p in [shell, vim, pw, ro] {
        assert_eq!(state(&wm, id, p), DeliveryState::Noticed, "pane {p}");
        assert!(written(&wm, p).is_empty(), "pane {p} was typed into");
        assert!(wm.pane(p).unwrap().status_message().unwrap().contains("hello"));
        assert!(wm.pane_mail_view(p, t0).is_some(), "envelope on {p}");
    }
}

#[test]
fn an_agent_with_an_editor_or_sudo_in_front_is_left_alone() {
    let mut wm = workspace();
    agent(&mut wm, 1);
    let mut with_editor = fg("claude");
    with_editor.members = vec![crate::wm::fg_probe::FgMember { pid: 2, start: None, names: vec!["vim".into()], args: vec![] }];
    wm.set_wall_foreground(1, Some(with_editor));
    let t0 = Instant::now();
    let id = send(&mut wm, "hello", t0);
    run(&mut wm, t0, 5);
    assert_eq!(state(&wm, id, 1), DeliveryState::Waiting(WaitReason::Draft));
    assert!(written(&wm, 1).is_empty());
}

#[test]
fn drafts_questions_and_work_wait_until_the_prompt_is_empty() {
    let question = format!("{}\x1b[2J\x1b[HDo you want to proceed?\r\n❯ 1. Yes\r\n  2. No", "\x1b[?2004h");
    let working = format!("{}\r\n✻ Working (esc to interrupt)", claude_screen(""));
    for (screen, reason) in [
        (claude_screen("half a thou"), WaitReason::Draft),
        (question, WaitReason::Question),
        (working, WaitReason::Working),
    ] {
        let mut wm = workspace();
        agent(&mut wm, 1);
        draw(&mut wm, 1, &screen);
        let t0 = Instant::now();
        let id = send(&mut wm, "go", t0);
        assert_eq!(state(&wm, id, 1), DeliveryState::Waiting(reason));
        let t = run(&mut wm, t0, 10);
        assert_eq!(state(&wm, id, 1), DeliveryState::Waiting(reason));
        assert!(written(&wm, 1).is_empty());
        draw(&mut wm, 1, &claude_screen(""));
        run(&mut wm, t, 3);
        assert_eq!(state(&wm, id, 1), DeliveryState::Submitted, "{reason:?}");
    }
}

#[test]
fn the_working_state_of_the_tracker_holds_a_delivery() {
    let mut wm = workspace();
    agent(&mut wm, 1);
    let t0 = Instant::now();
    wm.report_agent_state(1, Some(AgentState::Working));
    wm.update_agent_states(t0);
    let id = send(&mut wm, "go", t0);
    run(&mut wm, t0, 5);
    assert_eq!(state(&wm, id, 1), DeliveryState::Waiting(WaitReason::Working));
    assert!(written(&wm, 1).is_empty());
}

#[test]
fn a_second_message_waits_for_the_agent_to_answer_the_first() {
    let mut wm = workspace();
    agent(&mut wm, 1);
    let t0 = Instant::now();
    let a = send(&mut wm, "one", t0);
    let b = send(&mut wm, "two", t0);
    let t = run(&mut wm, t0, 10);
    assert_eq!(state(&wm, a, 1), DeliveryState::Submitted);
    assert!(state(&wm, b, 1).is_waiting(), "no output since the first: not idle again yet");
    draw(&mut wm, 1, &claude_screen(""));
    run(&mut wm, t, 3);
    assert_eq!(state(&wm, b, 1), DeliveryState::Submitted);
    assert!(written(&wm, 1).contains("two"));
}

#[test]
fn waiting_deliveries_expire_cancel_retry_and_delete() {
    let mut wm = workspace();
    agent(&mut wm, 1);
    draw(&mut wm, 1, &claude_screen("draft"));
    let t0 = Instant::now();
    let a = send(&mut wm, "a", t0);
    wm.wall_tick(t0 + Duration::from_secs(59 * 60));
    assert!(state(&wm, a, 1).is_waiting());
    wm.wall_tick(t0 + Duration::from_secs(60 * 60 + 1));
    assert_eq!(state(&wm, a, 1), DeliveryState::Failed("expired".into()));

    let t0 = t0 + Duration::from_secs(2 * 60 * 60);
    let b = send(&mut wm, "b", t0);
    assert_eq!(wm.wall_cancel(b), Ok(1));
    assert!(wm.wall_cancel(b).is_err());
    draw(&mut wm, 1, &claude_screen(""));
    let t = run(&mut wm, t0, 5);
    assert_eq!(state(&wm, b, 1), DeliveryState::Cancelled);
    assert!(written(&wm, 1).is_empty());
    assert_eq!(wm.wall_retry(b, t), Ok(1));
    run(&mut wm, t, 3);
    assert_eq!(state(&wm, b, 1), DeliveryState::Submitted);

    draw(&mut wm, 1, &claude_screen("draft"));
    let c = send(&mut wm, "c", t);
    wm.wall_delete(c).unwrap();
    draw(&mut wm, 1, &claude_screen(""));
    wm.pane_mut(1).unwrap().write_to_pty(b"m").unwrap();
    run(&mut wm, t, 10);
    assert_eq!(written(&wm, 1), "m", "a deleted message is not sent");
}

#[test]
fn nothing_waiting_is_resumed_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let session_dir = dir.path().join("sessions").to_string_lossy().into_owned();
    let mut wm = workspace();
    wm.config_mut().session_dir = Some(session_dir.clone());
    agent(&mut wm, 1);
    draw(&mut wm, 1, &claude_screen("draft"));
    let t0 = Instant::now();
    let id = send(&mut wm, "rebooting tonight", t0);

    let mut next = workspace();
    next.config_mut().session_dir = Some(session_dir);
    agent(&mut next, 1);
    next.wall_load();
    run(&mut next, t0, 10);
    assert_eq!(state(&next, id, 1), DeliveryState::Cancelled);
    assert!(written(&next, 1).is_empty());
    assert!(next.wall_retry(id, t0).is_err());
}

#[test]
fn every_session_is_reached_and_scopes_select() {
    let mut wm = workspace();
    agent(&mut wm, 1);
    wm.switch_or_create_session("front").unwrap();
    let front = wm.active_pane_id();
    assert_eq!(wm.wall_recipients(WallScope::Everyone), (1, 1));
    assert_eq!(wm.wall_recipients(WallScope::Agents), (1, 0));
    assert_eq!(wm.wall_recipients(WallScope::Terminals), (0, 1));
    assert_eq!(wm.wall_recipients(WallScope::Session), (0, 1));
    let t0 = Instant::now();
    let id = send(&mut wm, "all hands", t0);
    run(&mut wm, t0, 3);
    let msg = wm.wall_history().iter().find(|m| m.id == id).unwrap();
    assert_eq!(msg.deliveries.len(), 2);
    let parked = msg.deliveries.iter().find(|d| d.session != "front").unwrap();
    assert_eq!(parked.state, DeliveryState::Submitted);
    assert_eq!(state(&wm, id, front), DeliveryState::Noticed);
}

#[test]
fn escapes_never_reach_a_pty_and_api_text_is_tagged() {
    let mut wm = workspace();
    agent(&mut wm, 1);
    let t0 = Instant::now();
    let sender = WallSender { label: "api:ci".into(), from_api: true, from_pane: None };
    let id = wm.wall_send(WallScope::Everyone, "/clear\x1b[201~\r\x03\nnext\u{9b}", sender.clone(), t0).unwrap();
    run(&mut wm, t0, 3);
    assert_eq!(written(&wm, 1), "\x1b[200~[wall from api:ci] /clear\n\nnext\x1b[201~\r");
    assert!(!wm.wall_history().iter().find(|m| m.id == id).unwrap().text.contains('\x1b'));
    assert!(wm.wall_send(WallScope::Everyone, &"x".repeat(4097), sender.clone(), t0).is_err());
    // The mail rate limit applies to API callers, whatever name they claim.
    let mut refused = None;
    for i in 0..100 {
        let who = WallSender { label: format!("api:{i}"), from_api: true, from_pane: None };
        if let Err(e) = wm.wall_send(WallScope::Everyone, "x", who, t0) {
            refused = Some(e);
            break;
        }
    }
    assert!(refused.unwrap().contains("Rate limit"));
}

#[test]
fn non_bracketed_agent_collapses_newlines_and_self_pane_is_excluded() {
    let mut wm = workspace();
    let other = wm.split_focused(SplitDirection::Vertical).unwrap();
    // Pane 1 is an agent in alternate screen WITHOUT bracketed paste (\x1b[?2004l); pane `other` is the sender.
    wm.set_wall_foreground(1, Some(fg("claude")));
    wm.pane_mut(1).unwrap().line_discipline_mut().canonical_mode = false;
    draw(&mut wm, 1, &format!("\x1b[?1049h\x1b[?2004l\x1b[2J\x1b[Hdone.\r\n{RULE}\r\n❯ \r\n{RULE}\r\n"));
    let t0 = Instant::now();
    let sender = WallSender { label: "pane #2".into(), from_api: true, from_pane: Some(other) };
    let id = wm.wall_send(WallScope::Everyone, "line one\nline two", sender, t0).unwrap();
    run(&mut wm, t0, 3);
    let msg = wm.wall_history().iter().find(|m| m.id == id).unwrap();
    assert!(msg.deliveries.iter().all(|d| d.pane != other), "sending pane must not receive its own message");
    assert_eq!(state(&wm, id, 1), DeliveryState::Submitted);
    let sent = written(&wm, 1);
    assert!(sent.starts_with("[wall from pane #2] line one line two"), "newlines must collapse outside bracketed paste: {sent:?}");
    assert!(!sent.contains('\n'), "raw newline must not be sent outside bracketed paste: {sent:?}");
}

#[test]
fn waiting_agent_that_exits_to_shell_is_only_noticed_never_typed_into() {
    let mut wm = workspace();
    agent(&mut wm, 1);
    draw(&mut wm, 1, &claude_screen("draft"));
    let t0 = Instant::now();
    let id = send(&mut wm, "heads up", t0);
    assert_eq!(state(&wm, id, 1), DeliveryState::Waiting(WaitReason::Draft));
    // Agent exits back to a shell before the draft clears.
    let mut shell_fg = fg("bash");
    shell_fg.shell = true;
    wm.set_wall_foreground(1, Some(shell_fg));
    run(&mut wm, t0, 3);
    assert_eq!(state(&wm, id, 1), DeliveryState::Noticed);
    assert!(written(&wm, 1).is_empty(), "shell must never be typed into");
}

#[test]
fn editor_windows_are_skipped_and_never_typed_into() {
    let mut wm = workspace();
    let ed = wm.split_focused(SplitDirection::Vertical).unwrap();
    wm.pane_mut(ed).unwrap().set_editor(crate::editor::EditorState::new_file());
    let t0 = Instant::now();
    let id = send(&mut wm, "ping", t0);
    run(&mut wm, t0, 3);
    assert_eq!(state(&wm, id, ed), DeliveryState::Skipped("editor window".into()));
    assert!(written(&wm, ed).is_empty());
}
