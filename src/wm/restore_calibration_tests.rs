//! Calibration replay (R5): an invented inventory shaped like a busy workstation (46 panes, 27
//! agents, several sessions and windows) driven through the real plan and scheduler under a fake
//! clock. No processes, hosts or ids of any real machine.

use super::*;

const INVENTORY: &str = include_str!("testdata/restore_inventory.txt");
/// A launched command prints this long after launch (ready 1.5 s later).
const BOOT_MS: u64 = 3_000;

struct Pane {
    id: PaneId,
    session: &'static str,
    command: &'static str,
}

fn inventory() -> Vec<Pane> {
    INVENTORY
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .enumerate()
        .map(|(i, l)| {
            let mut f = l.splitn(3, ' ');
            let (session, _window, command) = (f.next().unwrap(), f.next().unwrap(), f.next().unwrap());
            Pane { id: i + 1, session, command }
        })
        .collect()
}

fn scheduler(panes: &[Pane], background: Background) -> RestoreScheduler {
    let mut s = RestoreScheduler::new(SchedConfig { background, ..SchedConfig::default() });
    for p in panes.iter().filter(|p| p.command != "-") {
        let agent = (classify(p.command) == LaunchClass::Agent).then(|| SavedAgent {
            agent: program_of(p.command),
            session_id: Some(format!("00000000-0000-4000-8000-{:012}", p.id)),
            id_source: crate::wm::agent_ident::IdSource::Hook,
            ..SavedAgent::default()
        });
        let e = RestoreEntry::plan(p.id, p.command, agent.as_ref());
        let spec = JobSpec { pane: p.id, session: p.session.to_string(), command: e.command, visible: true, recency: p.id as u32 };
        s.enqueue(spec, e.park);
    }
    s
}

#[derive(Default)]
struct Seen {
    launches: Vec<(u64, Launch)>,
    peak_agents: usize,
    peak_per_host: usize,
}

/// Drives from `from_ms` until nothing of `focus` (or, with trickle, of anything) is left.
fn drive(s: &mut RestoreScheduler, panes: &[Pane], focus: &str, focused: PaneId, from_ms: u64, seen: &mut Seen) -> u64 {
    let mut pending: Vec<(u64, PaneId)> = Vec::new();
    let mut t = from_ms;
    loop {
        pending.retain(|(at, pane)| {
            if *at <= t {
                // The banner is the program's own output, so the agent is in front.
                s.note_foreground(*pane);
                s.note_output(*pane, t);
                false
            } else {
                true
            }
        });
        let inp = Inputs { now_ms: t, focused_session: focus, focused_pane: Some(focused), load_per_core: Some(0.1), mem_available_mb: Some(64_000) };
        for l in s.poll(&inp) {
            pending.push((t + BOOT_MS, l.pane));
            seen.launches.push((t, l));
        }
        let starting = s.panes_in(|st| *st == JobState::Starting);
        seen.peak_agents = seen.peak_agents.max(starting.iter().filter(|p| s.class_of(**p) == Some(LaunchClass::Agent)).count());
        let per_host = starting.iter().filter(|p| panes[**p - 1].command.ends_with("build.example.test")).count();
        seen.peak_per_host = seen.peak_per_host.max(per_host);
        let all = s.config().background == Background::Trickle;
        let left = s.panes_in(|st| matches!(st, JobState::Queued | JobState::Starting));
        if left.iter().all(|p| !all && panes[*p - 1].session != focus) {
            return t;
        }
        t += 100;
        assert!(t < from_ms + 600_000, "restore wedged");
    }
}

fn assert_pacing(seen: &Seen) {
    assert_eq!(seen.peak_agents, 2, "at most (and normally) two agents starting");
    assert!(seen.peak_per_host <= 2, "ssh per-host cap");
    for (class, spacing) in [(LaunchClass::Agent, 2_000), (LaunchClass::Ssh, 500), (LaunchClass::Watcher, 250)] {
        let at: Vec<u64> = seen.launches.iter().filter(|(_, l)| l.class == class).map(|(t, _)| *t).collect();
        assert!(at.windows(2).all(|w| w[1] - w[0] >= spacing), "{class:?} spacing: {at:?}");
    }
}

#[test]
fn the_inventory_has_the_calibration_shape() {
    let p = inventory();
    assert_eq!(p.len(), 46);
    assert_eq!(p.iter().filter(|p| classify(p.command) == LaunchClass::Agent && p.command != "-").count(), 27);
    for a in ["claude", "codex", "agy", "cursor-agent", "grok"] {
        assert!(p.iter().any(|p| program_of(p.command) == a), "{a}");
    }
    assert!(!INVENTORY.contains('@') || INVENTORY.lines().filter(|l| l.contains('@')).all(|l| l.contains(".example.test")));
}

#[test]
fn on_focus_restores_the_focused_session_first_and_the_others_when_focused() {
    let panes = inventory();
    let mut s = scheduler(&panes, Background::OnFocus);
    assert_eq!(s.summary().parked, 5, "other typed commands are never run");
    let mut seen = Seen::default();
    let focused = panes.iter().find(|p| p.session == "alpha" && p.command == "codex").unwrap().id;
    let end = drive(&mut s, &panes, "alpha", focused, 0, &mut seen);
    assert_eq!(seen.launches[0].1.pane, focused, "focus first");
    assert_eq!(seen.launches[0].0, 0);
    assert!(seen.launches.iter().all(|(_, l)| panes[l.pane - 1].session == "alpha"), "background stays lazy");
    assert!(end <= 30_000, "focused session drained at {end} ms");
    // Visiting the other sessions one after another drains the fleet.
    let mut now = end;
    for session in ["beta", "gamma", "delta"] {
        let first = panes.iter().find(|p| p.session == session && p.command != "-").unwrap().id;
        let before = seen.launches.len();
        now = drive(&mut s, &panes, session, first, now + 100, &mut seen);
        assert!(seen.launches[before..].iter().all(|(_, l)| panes[l.pane - 1].session == session));
    }
    assert!(now <= 120_000, "fleet drained at {now} ms");
    assert_pacing(&seen);
    assert_eq!(seen.launches.iter().filter(|(_, l)| l.class == LaunchClass::Agent).count(), 27);
    assert_eq!(s.summary().parked, 5);
    assert!(seen.launches.iter().all(|(_, l)| l.class != LaunchClass::Agent || l.command.contains("00000000-")), "exact resume");
}

#[test]
fn trickle_drains_everything_within_the_bound() {
    let panes = inventory();
    let mut s = scheduler(&panes, Background::Trickle);
    let mut seen = Seen::default();
    let end = drive(&mut s, &panes, "alpha", 1, 0, &mut seen);
    assert!((60_000..=120_000).contains(&end), "27 agents drained in {end} ms");
    assert_pacing(&seen);
    // Nothing of another session starts while the focused one still has queued work.
    let last_focused = seen.launches.iter().rposition(|(_, l)| panes[l.pane - 1].session == "alpha").unwrap();
    assert!(seen.launches[..last_focused].iter().all(|(_, l)| panes[l.pane - 1].session == "alpha"));
}
