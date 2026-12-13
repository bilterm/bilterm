//! Headless WindowManager tests of the paced restore (R1): fake clock, no real shells.

use super::*;
use crate::wm::session::SavedAgent;
use crate::wm::SplitDirection;

/// A WM with `n` panes whose saved running command is `cmd_for(i)`, snapshotted and restored into
/// a fresh WM (as a restart would).
pub(super) fn restored_wm(n: usize, cmd_for: impl Fn(usize) -> String, tweak: impl Fn(&mut WindowManager)) -> WindowManager {
    let mut wm = WindowManager::new_headless(24, 80);
    let mut ids = vec![wm.active_pane_id()];
    for _ in 1..n {
        ids.push(wm.split_focused(SplitDirection::Vertical).unwrap());
    }
    for (i, id) in ids.iter().enumerate() {
        wm.panes_mut().get_mut(id).unwrap().prompt_mut().running_command = Some(cmd_for(i));
    }
    let mut saved = wm.snapshot_session("t");
    // Agent panes carry a conversation id, as a checkpoint from a probed pane would.
    for (i, sp) in saved.panes.iter_mut().enumerate() {
        let cmd = sp.running_command.clone().unwrap_or_default();
        if classify(&cmd) == LaunchClass::Agent {
            sp.agent = Some(SavedAgent {
                agent: program_of(&cmd),
                session_id: Some(format!("00000000-0000-4000-8000-{i:012}")),
                id_source: crate::wm::agent_ident::IdSource::Pidfile,
                ..SavedAgent::default()
            });
        }
    }
    let mut fresh = WindowManager::new_headless(24, 80);
    tweak(&mut fresh);
    fresh.apply_saved_session_snapshot(&saved);
    fresh
}

/// Ticks `wm` every 100 ms of fake time. A launched pane "prints a banner" `boot_ms` later.
/// Returns `(launch times by pane, peak simultaneous starting, time of the last launch)`.
pub(super) fn run(wm: &mut WindowManager, end_ms: u64, boot_ms: u64) -> (Vec<(u64, PaneId)>, usize, u64) {
    let mut launched: Vec<(u64, PaneId)> = Vec::new();
    let mut boots: Vec<(u64, PaneId)> = Vec::new();
    let mut peak = 0;
    let mut t = 0;
    while t <= end_ms {
        boots.retain(|(at, id)| {
            if *at <= t {
                wm.panes_mut().get_mut(id).unwrap().process_pty_output(b"welcome\r\n");
                false
            } else {
                true
            }
        });
        wm.restore_tick_ms(t);
        let ids: Vec<PaneId> = wm.panes().keys().copied().collect();
        for id in ids {
            let wrote = !wm.panes()[&id].last_pty_write().is_empty();
            if wrote && !launched.iter().any(|(_, p)| *p == id) {
                launched.push((t, id));
                boots.push((t + boot_ms, id));
            }
        }
        peak = peak.max(wm.restore_run.sched.summary().starting);
        t += 100;
    }
    let last = launched.last().map_or(0, |(t, _)| *t);
    (launched, peak, last)
}

pub(super) fn open_gates(wm: &mut WindowManager) {
    wm.restore_set_sample(SysSample { load_per_core: Some(0.1), mem_available_mb: Some(64_000) });
}

#[test]
fn restoring_27_agents_never_starts_more_than_two_and_drains_in_about_a_minute_or_two() {
    let mut wm = restored_wm(27, |i| format!("claude --session-{i}"), open_gates);
    assert_eq!(wm.pane_count(), 27);
    // Nothing is written at restore time any more.
    assert!(wm.panes().values().all(|p| p.last_pty_write().is_empty()), "restore must enqueue, not burst");
    assert_eq!(wm.restore_run.sched.summary().queued, 27);
    let (launched, peak, last) = run(&mut wm, 200_000, 3_000);
    assert_eq!(launched.len(), 27, "every agent is launched");
    assert!(peak <= 2, "peak simultaneous launches was {peak}");
    assert_eq!(peak, 2);
    assert!((60_000..=120_000).contains(&last), "drain took {last} ms");
    // The focused pane starts first.
    assert_eq!(launched[0].1, wm.active_pane_id());
    assert_eq!(wm.restore_run.sched.summary().started, 27);
}

#[test]
fn other_commands_are_parked_pretyped_and_launched_on_request() {
    let mut wm = restored_wm(
        3,
        |i| ["make deploy", "claude", "tail -f /var/log/x"][i].to_string(),
        open_gates,
    );
    let ids: Vec<PaneId> = wm.panes().keys().copied().collect();
    let (deploy, claude, tail) = (ids[0], ids[1], ids[2]);
    let (launched, _, _) = run(&mut wm, 30_000, 500);
    let started: Vec<PaneId> = launched.iter().map(|(_, p)| *p).collect();
    assert!(started.contains(&claude) && started.contains(&tail));
    assert!(!started.contains(&deploy), "an `other` command is parked, never run");
    let p = &wm.panes()[&deploy];
    assert!(p.last_pty_write().is_empty());
    assert_eq!(p.prompt().text(), "make deploy", "parked command is pre-typed in the prompt");
    assert!(p.status_message().unwrap_or("").contains("parked"));
    assert_eq!(wm.restore_run.sched.state_of(deploy), Some(JobState::Parked));

    // `:restore now <pane>` runs it.
    wm.apply(crate::action::Action::RestoreNow(Some(deploy))).unwrap();
    assert_eq!(wm.panes()[&deploy].last_pty_write(), b"make deploy\n");
    assert_eq!(wm.panes()[&deploy].prompt().text(), "", "pre-typed text is cleared on launch");
}

#[test]
fn enter_on_a_parked_pane_counts_as_launched_and_restore_all_queues_the_rest() {
    let mut wm = restored_wm(3, |i| format!("make t{i}"), open_gates);
    let ids: Vec<PaneId> = wm.panes().keys().copied().collect();
    assert_eq!(wm.restore_run.sched.summary().parked, 3);
    // The user presses Enter: the editor text is submitted and cleared.
    wm.panes_mut().get_mut(&ids[0]).unwrap().prompt_mut().set_text("");
    wm.restore_tick_ms(100);
    assert_eq!(wm.restore_run.sched.state_of(ids[0]), Some(JobState::Started));
    wm.apply(crate::action::Action::RestoreAll).unwrap();
    assert_eq!(wm.restore_run.sched.summary().queued, 2);
    let (launched, _, _) = run(&mut wm, 10_000, 200);
    assert_eq!(launched.len(), 2);
    // The Enter-run pane shows `resumed` for a while, like a paced launch does.
    assert_eq!(wm.restore_tile_label(ids[0]).as_deref(), Some("✔ resumed"));
}

#[test]
fn pause_resume_status_and_rpc_data() {
    let mut wm = restored_wm(2, |_| "claude".to_string(), open_gates);
    wm.apply(crate::action::Action::RestorePause).unwrap();
    let (launched, _, _) = run(&mut wm, 5_000, 200);
    assert!(launched.is_empty(), "paused");
    wm.apply(crate::action::Action::RestoreStatus).unwrap();
    let j = crate::api::json::JsonValue::parse(&wm.take_command_data().unwrap()).unwrap();
    assert_eq!(j.get("paused").and_then(crate::api::json::JsonValue::as_bool), Some(true));
    assert_eq!(j.get("queued").and_then(|v| if let crate::api::json::JsonValue::Number(n) = v { Some(*n) } else { None }), Some(2));
    wm.apply(crate::action::Action::RestoreResume).unwrap();
    let (launched, _, _) = run(&mut wm, 10_000, 200);
    assert_eq!(launched.len(), 2);
}

#[test]
fn layout_only_parks_everything_and_off_tracks_nothing() {
    let mut wm = restored_wm(2, |_| "claude".to_string(), |w| {
        open_gates(w);
        w.config_mut().restore.mode = RestoreMode::LayoutOnly;
    });
    assert_eq!(wm.restore_run.sched.summary().parked, 2);
    assert!(run(&mut wm, 5_000, 200).0.is_empty());
    let wm = restored_wm(2, |_| "claude".to_string(), |w| w.config_mut().restore.mode = RestoreMode::Off);
    assert!(wm.restore_run.sched.all_panes().is_empty());
}

#[test]
fn session_restore_processes_runs_other_commands_paced() {
    let mut wm = restored_wm(3, |i| format!("make t{i}"), |w| {
        open_gates(w);
        w.config_mut().session_restore_processes = true;
    });
    let (launched, peak, _) = run(&mut wm, 10_000, 200);
    assert_eq!(launched.len(), 3);
    assert!(peak <= 4);
}

const SID: &str = "dc065859-42e4-47a3-836f-cf1c890a6dfb";

fn agent(name: &str, sid: Option<&str>) -> SavedAgent {
    SavedAgent {
        agent: name.to_string(),
        session_id: sid.map(str::to_string),
        id_source: if sid.is_some() { crate::wm::agent_ident::IdSource::Pidfile } else { Default::default() },
        ..SavedAgent::default()
    }
}

/// Restores panes typed `cmds` with the given saved agent identities.
fn restored_with(cmds: &[(&str, Option<SavedAgent>)]) -> (WindowManager, Vec<PaneId>) {
    let mut wm = WindowManager::new_headless(24, 80);
    let mut ids = vec![wm.active_pane_id()];
    for _ in 1..cmds.len() {
        ids.push(wm.split_focused(SplitDirection::Vertical).unwrap());
    }
    for (id, (cmd, _)) in ids.iter().zip(cmds) {
        wm.panes_mut().get_mut(id).unwrap().prompt_mut().running_command = Some((*cmd).to_string());
    }
    let mut saved = wm.snapshot_session("t");
    for (sp, (_, a)) in saved.panes.iter_mut().zip(cmds) {
        sp.agent = a.clone();
    }
    let mut fresh = WindowManager::new_headless(24, 80);
    open_gates(&mut fresh);
    fresh.apply_saved_session_snapshot(&saved);
    let order: Vec<PaneId> = saved.panes.iter().map(|p| p.id).collect();
    (fresh, order)
}

#[test]
fn each_agent_is_resumed_by_its_own_exact_command() {
    let cases: [(&str, &str, String); 5] = [
        ("claude --model sonnet", "claude", format!("claude --model sonnet --resume {SID}\n")),
        ("agy --mode accept-edits", "agy", format!("agy --mode accept-edits --conversation {SID}\n")),
        ("cursor-agent", "cursor-agent", format!("cursor-agent --resume {SID}\n")),
        ("grok --model grok-4 'old prompt'", "grok", format!("grok --model grok-4 --resume {SID}\n")),
        ("codex --sandbox workspace-write", "codex", format!("codex --sandbox workspace-write resume {SID}\n")),
    ];
    let spec: Vec<(&str, Option<SavedAgent>)> = cases.iter().map(|(c, a, _)| (*c, Some(agent(a, Some(SID))))).collect();
    let (mut wm, ids) = restored_with(&spec);
    assert!(wm.panes().values().all(|p| p.last_pty_write().is_empty()));
    let (launched, peak, _) = run(&mut wm, 60_000, 500);
    assert_eq!(launched.len(), 5);
    assert!(peak <= 2);
    for (id, (_, name, want)) in ids.iter().zip(&cases) {
        assert_eq!(String::from_utf8_lossy(wm.panes()[id].last_pty_write()), *want, "{name}");
    }
}

#[test]
fn agents_without_an_id_are_parked_with_the_typed_command_pretyped() {
    let (mut wm, ids) = restored_with(&[("claude --model sonnet", Some(agent("claude", None))), ("agy", None), ("gemini", Some(agent("gemini", Some(SID))))]);
    let (launched, _, _) = run(&mut wm, 30_000, 500);
    assert!(launched.is_empty(), "no id (or no adapter) means nothing is started");
    for id in &ids {
        assert_eq!(wm.restore_run.sched.state_of(*id), Some(JobState::Parked));
        assert!(wm.panes()[id].last_pty_write().is_empty());
    }
    assert_eq!(wm.panes()[&ids[0]].prompt().text(), "claude --model sonnet");
    assert!(wm.panes()[&ids[0]].status_message().unwrap_or("").contains("no session id"));
    // `:restore now` is the user's explicit choice: the typed command runs.
    wm.apply(crate::action::Action::RestoreNow(Some(ids[1]))).unwrap();
    assert_eq!(wm.panes()[&ids[1]].last_pty_write(), b"agy\n");
}

#[test]
fn restore_status_shows_the_per_pane_note() {
    let (mut wm, ids) = restored_with(&[("claude", Some(agent("claude", Some(SID)))), ("agy", None)]);
    wm.apply(crate::action::Action::RestoreStatus).unwrap();
    let j = crate::api::json::JsonValue::parse(&wm.take_command_data().unwrap()).unwrap();
    let rows = j.get("panes").and_then(|p| if let crate::api::json::JsonValue::Array(a) = p { Some(a.clone()) } else { None }).unwrap();
    let note = |pane: PaneId| {
        rows.iter()
            .find(|r| r.get("pane").and_then(|v| if let crate::api::json::JsonValue::Number(n) = v { Some(*n) } else { None }) == Some(pane as i64))
            .and_then(|r| r.get("note").and_then(|v| v.as_str().map(str::to_string)))
    };
    assert_eq!(note(ids[0]).as_deref(), Some("resume claude dc065859… (pidfile)"));
    assert!(note(ids[1]).unwrap().contains("no session id known for agy"));
}

#[test]
fn an_agent_that_returns_to_the_shell_within_ten_seconds_is_a_failed_launch() {
    let (mut wm, ids) = restored_with(&[("claude", Some(agent("claude", Some(SID))))]);
    let id = ids[0];
    wm.restore_tick_ms(0);
    assert_eq!(wm.restore_run.sched.state_of(id), Some(JobState::Starting));
    // Shell still in front while it starts the command: not a failure.
    wm.restore_run.fg_override.insert(id, true);
    wm.restore_tick_ms(500);
    assert_eq!(wm.restore_run.sched.state_of(id), Some(JobState::Starting));
    // The program is seen, then the shell is back at 3 s: failed launch, retry scheduled.
    wm.restore_run.fg_override.insert(id, false);
    wm.restore_tick_ms(1_000);
    wm.restore_run.fg_override.insert(id, true);
    wm.restore_tick_ms(3_000);
    assert!(matches!(wm.restore_run.sched.state_of(id), Some(JobState::Retrying { .. })), "{:?}", wm.restore_run.sched.state_of(id));
    // After the backoff it is typed again; three quick failures give up.
    for round in 0..2u64 {
        let base = 10_000 + round * 20_000;
        wm.restore_run.fg_override.insert(id, true);
        wm.restore_tick_ms(base);
        wm.restore_run.fg_override.insert(id, false);
        wm.restore_tick_ms(base + 500);
        wm.restore_run.fg_override.insert(id, true);
        wm.restore_tick_ms(base + 1_500);
    }
    assert_eq!(wm.restore_run.sched.state_of(id), Some(JobState::Failed));
}

#[test]
fn a_clean_resume_that_stays_up_is_not_a_failure() {
    let (mut wm, ids) = restored_with(&[("claude", Some(agent("claude", Some(SID))))]);
    let id = ids[0];
    wm.restore_tick_ms(0);
    wm.restore_run.fg_override.insert(id, false);
    for t in (100..=20_000).step_by(100) {
        wm.restore_tick_ms(t);
    }
    assert!(!matches!(wm.restore_run.sched.state_of(id), Some(JobState::Retrying { .. } | JobState::Failed)));
}

#[test]
fn snapshot_carries_the_pane_agent_and_survives_a_round_trip() {
    let mut wm = WindowManager::new_headless(24, 80);
    let id = wm.active_pane_id();
    wm.panes_mut().get_mut(&id).unwrap().set_saved_agent(Some(agent("claude", Some(SID))), Instant::now());
    let snap = wm.snapshot_session("t");
    assert_eq!(snap.format_version, 2);
    let text = toml::to_string_pretty(&snap).unwrap();
    let back: crate::wm::SavedWorkspaceSession = toml::from_str(&text).unwrap();
    assert_eq!(back.panes[0].agent.as_ref().and_then(|a| a.session_id.as_deref()), Some(SID));
    // A plain shell writes no agent table at all.
    let plain = toml::to_string_pretty(&WindowManager::new_headless(24, 80).snapshot_session("t")).unwrap();
    assert!(!plain.contains("agent."), "{plain}");
}
/// A checkpoint exactly as a v1 build writes it (no `agent` tables, `format_version = 1`).
const V1_CKPT: &str = include_str!("testdata/session_v1.ckpt");

#[test]
fn v1_checkpoint_loads_unchanged_and_agents_without_ids_are_parked() {
    let saved: crate::wm::SavedWorkspaceSession = toml::from_str(V1_CKPT).unwrap();
    assert_eq!(saved.format_version, 1);
    assert_eq!(saved.panes.len(), 3);
    assert!(saved.panes.iter().all(|p| p.agent.is_none()));
    assert_eq!(saved.panes[0].running_command.as_deref(), Some("claude --model sonnet"));
    assert_eq!(saved.panes[2].history, vec!["cargo test", "git status"]);
    let mut wm = WindowManager::new_headless(24, 80);
    open_gates(&mut wm);
    wm.apply_saved_session_snapshot(&saved);
    assert_eq!(wm.pane_count(), 3);
    // v1 had no ids: both agents are parked with the typed command ready, the watcher runs.
    assert_eq!(wm.restore_run.sched.state_of(1), Some(JobState::Parked));
    assert_eq!(wm.restore_run.sched.state_of(2), Some(JobState::Parked));
    assert_eq!(wm.panes()[&1].prompt().text(), "claude --model sonnet");
    assert_eq!(wm.restore_run.sched.state_of(3), Some(JobState::Queued));
    // Saving again writes the current format; the layout survives.
    let again = wm.snapshot_session("work");
    assert_eq!(again.format_version, crate::wm::session::SESSION_FORMAT_VERSION);
    assert_eq!(again.split_tree, saved.split_tree);
}

#[test]
fn the_probe_tick_captures_the_agent_and_clears_it_when_the_agent_is_gone() {
    let home = tempfile::tempdir().unwrap();
    let mut wm = WindowManager::new_headless(24, 80);
    wm.restore_run.home_override = Some(home.path().to_path_buf());
    let id = wm.active_pane_id();
    wm.panes_mut().get_mut(&id).unwrap().prompt_mut().running_command = Some("claude --model sonnet -c".into());
    wm.upgrade_auto_pane_names(Instant::now());
    let a = wm.panes()[&id].saved_agent().cloned().expect("captured");
    assert_eq!((a.agent.as_str(), a.session_id.as_deref(), a.id_source), ("claude", None, crate::wm::agent_ident::IdSource::None));
    assert_eq!(a.resume_flags, vec!["--model", "sonnet"]);
    // Throttled: within 5 s the pane is not re-read.
    assert!(!wm.panes()[&id].agent_ident_due(Instant::now()));
    // The agent exits (the typed command is forgotten): the identity goes with it.
    wm.panes_mut().get_mut(&id).unwrap().prompt_mut().running_command = None;
    wm.panes_mut().get_mut(&id).unwrap().clear_agent_ident_throttle_for_test();
    wm.upgrade_auto_pane_names(Instant::now() + std::time::Duration::from_secs(2));
    assert!(wm.panes()[&id].saved_agent().is_none());
}
