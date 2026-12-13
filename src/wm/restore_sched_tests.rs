//! Table tests of the restore scheduler under a fake clock (no process, thread or sleep).

use super::*;

fn spec(pane: PaneId, session: &str, cmd: &str) -> JobSpec {
    JobSpec { pane, session: session.to_string(), command: cmd.to_string(), visible: true, recency: pane as u32 }
}

fn inp(now_ms: u64) -> Inputs<'static> {
    Inputs { now_ms, focused_session: "main", focused_pane: None, load_per_core: None, mem_available_mb: None }
}

/// Runs the scheduler until `end_ms` in 100 ms steps. Every launched command prints once
/// `boot_ms` later (so it is ready 1.5 s after that). Returns `(launch time, launch)` and the
/// highest number of simultaneously starting commands per class.
fn drive(
    s: &mut RestoreScheduler,
    end_ms: u64,
    boot_ms: Option<u64>,
    mk: impl Fn(u64) -> Inputs<'static>,
) -> (Vec<(u64, Launch)>, BTreeMap<LaunchClass, usize>) {
    let mut launches = Vec::new();
    let mut peak: BTreeMap<LaunchClass, usize> = BTreeMap::new();
    let mut pending: Vec<(u64, PaneId)> = Vec::new();
    let mut t = 0;
    while t <= end_ms {
        pending.retain(|(at, pane)| {
            if *at <= t {
                s.note_foreground(*pane);
                s.note_output(*pane, t);
                false
            } else {
                true
            }
        });
        for l in s.poll(&mk(t)) {
            if let Some(b) = boot_ms {
                pending.push((t + b, l.pane));
            }
            launches.push((t, l));
        }
        for c in LaunchClass::ALL {
            let n = s.panes_in(|st| *st == JobState::Starting).into_iter().filter(|p| s.class_of(*p) == Some(c)).count();
            let e = peak.entry(c).or_default();
            *e = (*e).max(n);
        }
        t += 100;
    }
    (launches, peak)
}

#[test]
fn classification_table() {
    use LaunchClass::*;
    let rows = [
        ("", Shell),
        ("bash", Shell),
        ("/bin/zsh -l", Shell),
        ("zsh -l", Shell),
        ("bash -c 'make deploy'", Other),
        ("zsh -lic 'claude'", Other),
        ("sh -c make", Other),
        ("bash script.sh", Other),
        ("bash | tee", Other),
        ("env bash -c foo", Other),
        ("claude", Agent),
        ("claude --dangerously-skip-permissions", Agent),
        ("FOO=1 codex resume", Agent),
        ("/usr/local/bin/gemini", Agent),
        ("env grok", Agent),
        ("aider --model x", Agent),
        ("ssh bigmac.local", Ssh),
        ("ssh -p 2222 me@host", Ssh),
        ("mosh host", Ssh),
        ("tmux attach -t main", Ssh),
        ("tmux new -s x", Other),
        ("htop", Watcher),
        ("top", Watcher),
        ("less log.txt", Watcher),
        ("vim a.rs", Watcher),
        ("nvim", Watcher),
        ("tail -f /var/log/syslog", Watcher),
        ("tail -n 5 x", Other),
        ("watch make deploy", Other),
        ("watch -n 1 htop", Other),
        ("make deploy", Other),
        ("rm -rf x && make", Other),
        ("claude; rm -rf /", Other),
        ("cargo watch -x test", Other),
        ("code .", Gui),
    ];
    for (cmd, want) in rows {
        assert_eq!(classify(cmd), want, "{cmd:?}");
    }
    assert!(LaunchClass::Agent.auto_runs(false) && LaunchClass::Ssh.auto_runs(false) && LaunchClass::Watcher.auto_runs(false));
    assert!(!LaunchClass::Other.auto_runs(false) && LaunchClass::Other.auto_runs(true));
    assert!(!LaunchClass::Gui.auto_runs(false));
}

#[test]
fn ssh_host_table() {
    let rows = [
        ("ssh bigmac.local", Some("bigmac.local")),
        ("ssh me@Host.Example", Some("host.example")),
        ("ssh -p 2222 -i ~/.ssh/k me@h1 uptime", Some("h1")),
        ("ssh -A h2", Some("h2")),
        ("ssh -J jump me@h3", Some("h3")),
        ("ssh", None),
    ];
    for (cmd, want) in rows {
        assert_eq!(ssh_host(cmd).as_deref(), want, "{cmd:?}");
    }
}

#[test]
fn backpressure_patterns() {
    for yes in ["HTTP 429", "Rate limit reached", "API is Overloaded", "Too Many Requests", "rate_limit_error"] {
        assert!(looks_like_backpressure(yes), "{yes}");
    }
    for no in ["welcome", "ready", "all good", "14290", "4290", "1429"] {
        assert!(!looks_like_backpressure(no), "{no}");
    }
    let before = "welcome 14290\n";
    let after = "welcome 14290\nHTTP 429\n";
    assert!(!looks_like_backpressure(&fresh_text(before, before)));
    assert!(looks_like_backpressure(&fresh_text(before, after)));
    assert!(looks_like_backpressure(&fresh_text("old line", "redraw\nerror 429")));
}

#[test]
fn agent_concurrency_and_spacing_hold() {
    let mut s = RestoreScheduler::new(SchedConfig::default());
    for p in 1..=12 {
        s.enqueue(spec(p, "main", "claude"), false);
    }
    // Agents print 3 s after launch, so each occupies a slot for about 4.5 s.
    let (launches, peak) = drive(&mut s, 120_000, Some(3_000), inp);
    assert_eq!(launches.len(), 12, "every agent is eventually launched");
    assert!(peak[&LaunchClass::Agent] <= 2, "agent cap exceeded: {peak:?}");
    assert_eq!(peak[&LaunchClass::Agent], 2, "the cap is actually used");
    for w in launches.windows(2) {
        let gap = w[1].0 - w[0].0;
        assert!((2_000..=3_100).contains(&gap), "spacing {gap} ms outside 2 s + 0..1 s jitter");
    }
}

#[test]
fn spacing_is_deterministic_for_a_seed() {
    let run = |seed: u64| {
        let mut s = RestoreScheduler::new(SchedConfig { seed, ..SchedConfig::default() });
        for p in 1..=6 {
            s.enqueue(spec(p, "main", "codex"), false);
        }
        drive(&mut s, 60_000, Some(500), inp).0.into_iter().map(|(t, _)| t).collect::<Vec<_>>()
    };
    assert_eq!(run(7), run(7));
    assert_ne!(run(7), run(8), "a different seed jitters differently");
}

#[test]
fn focused_pane_first_then_visible_then_recency() {
    let mut s = RestoreScheduler::new(SchedConfig::default());
    let mut hidden = spec(1, "main", "claude");
    hidden.visible = false;
    hidden.recency = 0;
    s.enqueue(hidden, false);
    let mut old = spec(2, "main", "claude");
    old.recency = 9;
    s.enqueue(old, false);
    let mut recent = spec(3, "main", "claude");
    recent.recency = 1;
    s.enqueue(recent, false);
    s.enqueue(spec(4, "main", "claude"), false); // recency 4
    let focus = Inputs { focused_pane: Some(4), ..inp(0) };
    let order: Vec<PaneId> = s.status(&focus).into_iter().filter_map(|j| j.position.map(|p| (p, j.pane))).collect::<BTreeMap<_, _>>().into_values().collect();
    assert_eq!(order, vec![4, 3, 2, 1]);
    let mut got = Vec::new();
    let mut t = 0;
    while got.len() < 4 && t < 60_000 {
        for l in s.poll(&Inputs { focused_pane: Some(4), ..inp(t) }) {
            s.note_output(l.pane, t);
            got.push(l.pane);
        }
        t += 100;
    }
    assert_eq!(got, vec![4, 3, 2, 1]);
}

#[test]
fn focused_session_first_and_unfocused_sessions_are_lazy() {
    let mut s = RestoreScheduler::new(SchedConfig::default());
    s.enqueue(spec(1, "other", "claude"), false);
    s.enqueue(spec(2, "main", "claude"), false);
    s.enqueue(spec(3, "other", "ssh h"), false);
    let (launches, _) = drive(&mut s, 60_000, Some(500), inp);
    let panes: Vec<PaneId> = launches.iter().map(|(_, l)| l.pane).collect();
    assert_eq!(panes, vec![2], "on-focus: only the focused session starts");
    assert_eq!(s.state_of(1), Some(JobState::Queued));
    // Focusing the other session releases its panes.
    let mut t = 60_000;
    let mut more = Vec::new();
    while t < 120_000 {
        for l in s.poll(&Inputs { focused_session: "other", ..inp(t) }) {
            s.note_output(l.pane, t);
            more.push(l.pane);
        }
        t += 100;
    }
    more.sort_unstable();
    assert_eq!(more, vec![1, 3]);
}

#[test]
fn trickle_starts_background_sessions_after_the_focused_one_drains() {
    let mut s = RestoreScheduler::new(SchedConfig { background: Background::Trickle, ..SchedConfig::default() });
    s.enqueue(spec(1, "other", "claude"), false);
    s.enqueue(spec(2, "main", "claude"), false);
    s.enqueue(spec(3, "main", "claude"), false);
    let (launches, _) = drive(&mut s, 60_000, Some(500), inp);
    let panes: Vec<PaneId> = launches.iter().map(|(_, l)| l.pane).collect();
    assert_eq!(panes, vec![2, 3, 1], "focused session first, background only afterwards");
    let t1 = launches[2].0;
    assert!(t1 >= launches[1].0 + 2_000, "trickle also obeys the spacing");
}

#[test]
fn ssh_per_host_and_class_caps() {
    let mut s = RestoreScheduler::new(SchedConfig::default());
    for p in 1..=5 {
        s.enqueue(spec(p, "main", "ssh me@alpha"), false);
    }
    for p in 6..=9 {
        s.enqueue(spec(p, "main", "ssh beta"), false);
    }
    // No output: every start stays "starting" until the 25 s timeout.
    let mut max_host = 0;
    let mut max_all = 0;
    let mut t = 0;
    while t < 30_000 {
        s.poll(&inp(t));
        let starting = s.panes_in(|st| *st == JobState::Starting);
        let on = |host: &str| starting.iter().filter(|p| s.command_of(**p).is_some_and(|c| ssh_host(c).as_deref() == Some(host))).count();
        max_host = max_host.max(on("alpha")).max(on("beta"));
        max_all = max_all.max(starting.len());
        t += 100;
    }
    assert_eq!(max_host, 2, "per-host cap");
    assert_eq!(max_all, 4, "ssh class cap");
}

#[test]
fn breaker_pauses_agents_doubles_and_halves_concurrency() {
    let mut s = RestoreScheduler::new(SchedConfig::default());
    for p in 1..=6 {
        s.enqueue(spec(p, "main", "claude"), false);
    }
    let first = s.poll(&inp(0));
    assert_eq!(first.len(), 1);
    assert!(s.poll(&inp(1_000)).is_empty(), "spacing");
    let second = s.poll(&inp(3_100));
    assert_eq!(second.len(), 1);
    // Pressure on the first pane inside the 10 s window trips the breaker.
    assert!(s.note_pressure(1, 4_000));
    assert!(!s.note_pressure(2, 4_500), "already paused: no double trip");
    assert!(s.summary().agent_halved);
    assert_eq!(s.summary().breaker_until_ms, Some(34_000));
    assert!(s.poll(&inp(33_900)).is_empty(), "agent class paused 30 s");
    // Both earlier agents are in front and quiet, so only the halved cap (1) limits now.
    s.note_foreground(1);
    s.note_output(1, 20_000);
    s.note_foreground(2);
    s.note_output(2, 20_000);
    let after = s.poll(&inp(34_000));
    assert_eq!(after.len(), 1);
    assert!(s.poll(&inp(40_000)).is_empty(), "halved concurrency: the second agent waits for the first");
    // Pressure again: pause doubles to 60 s.
    assert!(s.note_pressure(after[0].pane, 41_000));
    assert_eq!(s.summary().breaker_until_ms, Some(101_000));
    // A clean agent start after the pause clears the halving.
    let mut t = 101_000;
    let mut next = Vec::new();
    while next.is_empty() {
        next = s.poll(&inp(t));
        t += 100;
    }
    s.note_foreground(next[0].pane);
    s.note_output(next[0].pane, t);
    s.poll(&inp(t + 2_000));
    assert!(!s.summary().agent_halved);
    // Pressure on a pane launched long ago does not trip.
    assert!(!s.note_pressure(1, t + 60_000));
}

#[test]
fn breaker_ignores_non_agents() {
    let mut s = RestoreScheduler::new(SchedConfig::default());
    s.enqueue(spec(1, "main", "htop"), false);
    s.poll(&inp(0));
    assert!(!s.note_pressure(1, 100));
    assert!(!s.summary().agent_halved);
}

#[test]
fn failed_starts_retry_with_backoff_then_give_up() {
    let mut s = RestoreScheduler::new(SchedConfig::default());
    s.enqueue(spec(1, "main", "ssh flaky"), false);
    let l = s.poll(&inp(0));
    assert_eq!(l.len(), 1);
    // 1st failure at 3 s: retry after 2 s.
    assert_eq!(s.note_exit(1, false, 3_000), Some(JobState::Retrying { at_ms: 5_000 }));
    assert!(s.poll(&inp(4_900)).is_empty());
    let again = s.poll(&inp(5_000));
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].attempt, 2);
    // 2nd failure: backoff doubles to 4 s.
    assert_eq!(s.note_exit(1, false, 6_000), Some(JobState::Retrying { at_ms: 10_000 }));
    assert_eq!(s.poll(&inp(10_000)).len(), 1);
    // 3rd failure inside five minutes: give up.
    assert_eq!(s.note_exit(1, false, 11_000), Some(JobState::Failed));
    assert!(s.poll(&inp(60_000)).is_empty());
    assert_eq!(s.summary().failed, 1);
    // The user can still force it.
    assert_eq!(s.launch_now(1, 61_000).map(|l| l.attempt), Some(4));
}

#[test]
fn late_or_clean_exit_is_not_a_failed_start() {
    let mut s = RestoreScheduler::new(SchedConfig::default());
    s.enqueue(spec(1, "main", "claude"), false);
    s.enqueue(spec(2, "main", "claude"), false);
    s.poll(&inp(0));
    assert_eq!(s.note_exit(1, true, 2_000), Some(JobState::Started));
    s.poll(&inp(3_000));
    assert_eq!(s.note_exit(2, false, 60_000), Some(JobState::Started), "exit after the 10 s window is an ordinary exit");
}

#[test]
fn other_is_parked_unless_opted_in() {
    let mut s = RestoreScheduler::new(SchedConfig::default());
    assert_eq!(s.enqueue(spec(1, "main", "make deploy"), false), JobState::Parked);
    assert_eq!(s.enqueue(spec(2, "main", "claude"), false), JobState::Queued);
    assert_eq!(s.enqueue(spec(3, "main", "claude"), true), JobState::Parked, "layout-only parks everything");
    let (launches, _) = drive(&mut s, 30_000, Some(500), inp);
    assert_eq!(launches.iter().map(|(_, l)| l.pane).collect::<Vec<_>>(), vec![2], "parked panes never start by themselves");
    assert_eq!(s.summary().parked, 2);

    let mut opted = RestoreScheduler::new(SchedConfig { run_other: true, ..SchedConfig::default() });
    assert_eq!(opted.enqueue(spec(1, "main", "make deploy"), false), JobState::Queued);
}

#[test]
fn parked_panes_launch_on_request() {
    let mut s = RestoreScheduler::new(SchedConfig::default());
    s.enqueue(spec(1, "main", "make deploy"), false);
    s.enqueue(spec(2, "main", "make test"), false);
    s.enqueue(spec(3, "main", "make lint"), false);
    let l = s.launch_now(1, 100).expect("parked pane launches now");
    assert_eq!((l.pane, l.command.as_str(), l.attempt), (1, "make deploy", 1));
    assert_eq!(s.state_of(1), Some(JobState::Starting));
    assert!(s.launch_now(1, 200).is_none(), "already starting");
    s.user_ran(3, 300);
    assert_eq!(s.state_of(3), Some(JobState::Started));
    assert_eq!(s.unpark_all(None), 1);
    assert_eq!(s.state_of(2), Some(JobState::Queued));
    let (launches, _) = drive(&mut s, 5_000, Some(200), inp);
    assert_eq!(launches.len(), 1);
}

#[test]
fn shells_wait_on_the_load_and_memory_gates() {
    let mut s = RestoreScheduler::new(SchedConfig::default());
    s.enqueue(spec(1, "main", "bash"), false);
    let blocked = Inputs { load_per_core: Some(f64::INFINITY), ..inp(0) };
    assert!(s.poll(&blocked).is_empty(), "an unreachable load defers shells too");
    let tight = Inputs { mem_available_mb: Some(10), ..inp(50) };
    assert!(s.poll(&tight).is_empty(), "a shell wants twice its 16 MiB estimate free");
    assert_eq!(s.state_of(1), Some(JobState::Queued));
    let ok = Inputs { load_per_core: Some(0.1), mem_available_mb: Some(64), ..inp(100) };
    assert_eq!(s.poll(&ok).len(), 1);
}

#[test]
fn agent_shell_echo_does_not_open_a_slot() {
    let mut s = RestoreScheduler::new(SchedConfig::default());
    for p in 1..=3 {
        s.enqueue(spec(p, "main", "claude"), false);
    }
    let (early, _) = drive(&mut s, 4_000, None, inp);
    assert_eq!(early.len(), 2, "the agent cap fills");
    for (t, l) in &early {
        s.note_output(l.pane, t + 100);
    }
    assert!(s.poll(&inp(10_000)).is_empty(), "shell echo is not the agent becoming ready");
    s.note_foreground(early[0].1.pane);
    s.note_output(early[0].1.pane, 10_000);
    assert_eq!(s.poll(&inp(11_500)).len(), 1, "foreground output, then quiet, frees one slot");
}

#[test]
fn pause_resume_and_gates_defer_without_dropping() {
    let mut s = RestoreScheduler::new(SchedConfig::default());
    s.enqueue(spec(1, "main", "claude"), false);
    s.pause();
    assert!(s.poll(&inp(0)).is_empty());
    s.resume();
    let busy = Inputs { load_per_core: Some(0.9), ..inp(0) };
    assert!(s.poll(&busy).is_empty(), "load gate defers");
    let low_mem = Inputs { mem_available_mb: Some(1_500), ..inp(100) };
    assert!(s.poll(&low_mem).is_empty(), "memory gate wants 2x the 1 GiB agent estimate");
    assert_eq!(s.state_of(1), Some(JobState::Queued));
    let ok = Inputs { load_per_core: Some(0.2), mem_available_mb: Some(4_096), ..inp(200) };
    assert_eq!(s.poll(&ok).len(), 1);
    // Learned estimate raises the bar for the next agent.
    s.observe_rss_mb(LaunchClass::Agent, 3_000);
    s.enqueue(spec(2, "main", "claude"), false);
    let still = Inputs { mem_available_mb: Some(5_000), ..inp(10_000) };
    assert!(s.poll(&still).is_empty());
}

#[test]
fn unstarted_commands_never_wedge_the_queue() {
    // No output at all: each agent holds a slot for the 25 s timeout, then the next goes.
    let mut s = RestoreScheduler::new(SchedConfig::default());
    for p in 1..=4 {
        s.enqueue(spec(p, "main", "claude"), false);
    }
    let (launches, peak) = drive(&mut s, 120_000, None, inp);
    assert_eq!(launches.len(), 4);
    assert!(peak[&LaunchClass::Agent] <= 2);
    assert!(launches[2].0 >= 25_000, "third agent waits for a slot to time out");
}
