//! WindowManager glue of the restore scheduler (R1): enqueue on restore, drive from the tick,
//! execute launches, show parked panes, and the `:restore` operations.
//!
//! The scheduler itself is pure (`restore_sched.rs`); everything that touches a pane lives here.
//! What may be typed, and when, is in `gate`. "Ready" (of a launched command) is PTY output quiet for 1.5 s after the first output, or a 25 s timeout. An agent
//! slot waits for a foreground program before that quiet time starts (shell echo does not count).

use std::collections::BTreeSet;
use std::time::Instant;

use super::agent_ident::valid_id;
use super::agent_profile;
use super::agent_resume::{quote, resume_command_in};
use super::restore_guard::BootGuard;
use super::restore_sched::{
    classify, fresh_text, looks_like_backpressure, program_of, Background, Inputs, JobSpec, JobState, Launch, LaunchClass,
    RestoreScheduler, SchedConfig,
};
use super::session::SavedAgent;
use super::restore_sys::SysSample;
use super::WindowManager;
use crate::api::json::JsonValue;
use crate::config::restore::{RestoreBackground, RestoreMode};
use crate::pane::{CompositePane, PaneId};

/// How long a load/memory sample is reused.
const SAMPLE_EVERY_MS: u64 = 2_000;

/// Bits of a scheduler key holding the pane id; the rest index [`RestoreRunState::sessions`].
/// Pane ids are per session, so the queue is keyed by both (the first session's keys are its ids).
const SESSION_SHIFT: u32 = 20;
const PANE_MASK: usize = (1 << SESSION_SHIFT) - 1;

/// A saved command to restore.
#[derive(Clone, Debug)]
pub(super) struct RestoreEntry {
    pub pane: PaneId,
    /// What to type: the typed line, or for an agent with a known conversation its resume line.
    pub command: String,
    /// Why the command is what it is (`resume claude dc065859... (pidfile)`), shown in `:restore status`.
    pub note: Option<String>,
    /// Track but never auto-run (an agent that cannot be resumed exactly).
    pub park: bool,
}

impl RestoreEntry {
    /// The typed `command` as is.
    pub(super) fn plain(pane: PaneId, command: String) -> Self {
        Self { pane, command, note: None, park: false }
    }

    /// Plans the restore of `typed` in `pane`. An agent with a conversation id restarts with its
    /// resume line instead of the typed one; an agent without one is parked (a fresh start, or a
    /// `--continue`, could open the wrong conversation). Both keep the agent's profile. A typed
    /// line naming a different agent than the detected one is stale and ignored. Everything else
    /// is the typed line.
    pub(super) fn plan(pane: PaneId, typed: &str, agent: Option<&SavedAgent>) -> Self {
        let mut e = Self::plain(pane, typed.to_string());
        let detected = agent.map(|a| a.agent.as_str()).filter(|a| !a.is_empty());
        let profile = agent.and_then(|a| agent_profile::usable(&a.agent, a.profile.as_ref()));
        if classify(typed) != LaunchClass::Agent && !(detected.is_some() && agent_profile::is_alias(typed, profile)) {
            return e;
        }
        let typed_agent = crate::wm::agent_registry::by_program(&program_of(typed)).map(|s| s.id);
        let id = detected.or(typed_agent).unwrap_or_default().to_string();
        let stale = typed_agent.is_some_and(|t| t != id) && super::agent_resume::supports(&id);
        let base = match agent.filter(|_| stale) {
            Some(a) => std::iter::once(id.clone()).chain(a.resume_flags.iter().map(|w| quote(w))).collect::<Vec<_>>().join(" "),
            None => agent_profile::unalias(typed, &id, profile),
        };
        let env = agent_profile::var_of(&id).zip(profile.map(|p| p.dir.as_str()));
        let shown = agent_profile::shown_name(&id, profile).unwrap_or_else(|| id.clone());
        let sid = agent.and_then(|a| a.session_id.as_deref().map(|s| (s, a.id_source))).filter(|(s, _)| valid_id(s));
        match sid.and_then(|(s, src)| resume_command_in(&id, &base, s, env).map(|c| (c, s, src))) {
            Some((cmd, sid, src)) => {
                e.note = Some(format!("resume {shown} {}… ({})", sid.chars().take(8).collect::<String>(), src.as_str()));
                e.command = cmd;
            }
            None => {
                e.park = true;
                e.command = agent_profile::with_env(&id, &base, profile);
                e.note = Some(match sid {
                    Some(_) => format!("cannot rebuild a resume line for `{shown}` from this command: parked"),
                    None => format!("no session id known for {shown}: parked (a fresh start could open the wrong conversation)"),
                });
            }
        }
        e
    }
}

/// Receiver for one conversation-directory walk. Debug so [`RestoreRunState`] can derive it.
struct ScrapeRx(std::sync::mpsc::Receiver<Vec<(PaneId, String)>>);

impl std::fmt::Debug for ScrapeRx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("scrape")
    }
}

/// Debug wrapper around a [`crate::daemon::launch_slots::LaunchPacer`] hook.
struct PacerHook(std::sync::Arc<dyn crate::daemon::launch_slots::LaunchPacer>);

impl std::fmt::Debug for PacerHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("launch_pacer")
    }
}

/// Per-workspace restore state (one private field on [`WindowManager`]).
#[derive(Debug)]
pub struct RestoreRunState {
    sched: RestoreScheduler,
    /// Optional external/supervisor launch pacer; falls back to `default_pacer` (`concurrency = 1`).
    launch_pacer: Option<PacerHook>,
    default_pacer: crate::daemon::launch_slots::LocalLaunchPacer,
    /// Sessions that have had restore jobs; a job's key holds its index here.
    sessions: Vec<String>,
    base: Instant,
    /// `output_seq` of each watched pane at its launch / last observation.
    seen_seq: std::collections::BTreeMap<PaneId, u64>,
    /// Agent screen text at launch (and after each scan), so back-pressure sees only new output.
    screen_at: std::collections::BTreeMap<PaneId, String>,
    /// One in-flight conversation-directory walk. The UI tick only receives its result.
    scrape_rx: Option<ScrapeRx>,
    /// Parked panes whose prompt holds the pre-typed command.
    pretyped: BTreeSet<PaneId>,
    sample: SysSample,
    sample_at_ms: Option<u64>,
    sample_override: Option<SysSample>,
    /// Per-pane note on how its command was derived (`resume claude ...`, `no session id ...`).
    notes: std::collections::BTreeMap<PaneId, String>,
    /// What each job's pane looked like when armed (`gate`).
    watch: std::collections::BTreeMap<PaneId, gate::Watch>,
    /// Jobs of the current wave dropped because someone used the pane.
    skipped: usize,
    /// Agent panes seen with a program (not the shell) in front since their launch.
    seen_fg: BTreeSet<PaneId>,
    /// Where agents keep their state; `None` = the user's home.
    home_override: Option<std::path::PathBuf>,
    /// Boot guard of the current wave (`restore_guard`).
    guard: BootGuard,
    /// The next restore parks everything: the previous run died during a wave.
    safe_next: bool,
    /// The current wave was enqueued in safe mode after this many unclean starts.
    safe_wave_unclean: Option<u32>,
    /// Test hook: machine uptime instead of reading it (`Some(None)` = unknown).
    uptime_override: Option<Option<u64>>,
    /// The restore wave being announced and summarised (toasts), if one is running.
    wave: Option<ui::Wave>,
    /// Scheduler clock of the last tick (labels and wave summaries read it).
    last_ms: u64,
    /// Test hook: `Some(true)` = shell in front, `Some(false)` = a program is, absent = unknown.
    #[cfg(test)]
    fg_override: std::collections::BTreeMap<PaneId, bool>,
}

impl RestoreRunState {
    /// Home directory the agents' pidfiles are read from.
    pub(super) fn agent_home(&self) -> Option<std::path::PathBuf> {
        self.home_override.clone().or_else(super::agent_ident::home_dir)
    }

    /// A conversation walk is already running.
    pub(super) fn scrape_inflight(&self) -> bool {
        self.scrape_rx.is_some()
    }

    /// The finished walk, if the worker has sent it. `None` while it is still running.
    pub(super) fn take_scrape(&mut self) -> Option<Vec<(PaneId, String)>> {
        let got = self.scrape_rx.as_mut()?.0.try_recv();
        match got {
            Ok(v) => {
                self.scrape_rx = None;
                Some(v)
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.scrape_rx = None;
                None
            }
        }
    }

    /// Starts one walk. A second call while one is running does nothing.
    pub(super) fn begin_scrape(
        &mut self,
        home: std::path::PathBuf,
        claimants: Vec<super::agent_scrape::Claimant>,
        taken: std::collections::BTreeSet<String>,
    ) {
        if self.scrape_rx.is_some() || claimants.is_empty() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        if std::thread::Builder::new().name("agent-scrape".into()).spawn(move || {
            let _ = tx.send(super::agent_scrape::scrape(&home, &claimants, &taken));
        }).is_err() {
            return;
        }
        self.scrape_rx = Some(ScrapeRx(rx));
    }
}

impl Default for RestoreRunState {
    fn default() -> Self {
        Self {
            sched: RestoreScheduler::new(SchedConfig::default()),
            launch_pacer: None,
            default_pacer: crate::daemon::launch_slots::LocalLaunchPacer::default(),
            sessions: Vec::new(),
            base: Instant::now(),
            seen_seq: Default::default(),
            screen_at: Default::default(),
            scrape_rx: None,
            pretyped: BTreeSet::new(),
            sample: SysSample::default(),
            sample_at_ms: None,
            sample_override: None,
            notes: Default::default(),
            watch: Default::default(),
            skipped: 0,
            seen_fg: BTreeSet::new(),
            home_override: None,
            guard: BootGuard::default(),
            safe_next: false,
            safe_wave_unclean: None,
            uptime_override: None,
            wave: None,
            last_ms: 0,
            #[cfg(test)]
            fg_override: Default::default(),
        }
    }
}

impl WindowManager {
    /// Scheduler key of `pane` in `session`; matches no job for a session that never had one.
    fn restore_key(&self, session: &str, pane: PaneId) -> usize {
        let s = &self.restore_run.sessions;
        let i = s.iter().position(|n| n == session).unwrap_or(s.len());
        (i << SESSION_SHIFT) | (pane & PANE_MASK)
    }

    /// [`Self::restore_key`] of a pane of the active session.
    fn restore_here(&self, pane: PaneId) -> usize {
        self.restore_key(&self.config.history_session, pane)
    }

    /// The session and pane id behind a scheduler key.
    fn restore_split(&self, key: usize) -> (&str, PaneId) {
        (self.restore_run.sessions.get(key >> SESSION_SHIFT).map_or("", String::as_str), key & PANE_MASK)
    }

    fn restore_pane(&self, key: usize) -> Option<&CompositePane> {
        let (session, pane) = self.restore_split(key);
        if session == self.config.history_session {
            self.panes.get(&pane)
        } else {
            self.window_manage.background_sessions.get(session)?.panes.get(&pane)
        }
    }

    fn restore_pane_mut(&mut self, key: usize) -> Option<&mut CompositePane> {
        let pane = key & PANE_MASK;
        let session = self.restore_run.sessions.get(key >> SESSION_SHIFT).map_or("", String::as_str);
        if session == self.config.history_session {
            self.panes.get_mut(&pane)
        } else {
            self.window_manage.background_sessions.get_mut(session)?.panes.get_mut(&pane)
        }
    }

    /// Profile name of the agent in the pane behind a scheduler key.
    fn restore_profile_name(&self, key: usize) -> Option<String> {
        let saved = self.restore_pane(key)?.saved_agent()?;
        agent_profile::shown_name(&saved.agent, saved.profile.as_ref())
    }

    /// Drops every restore job of `session` (it ended, or its windows are being replaced).
    pub(super) fn restore_drop_session(&mut self, session: &str) {
        self.restore_drop_session_except(session, &BTreeSet::new());
    }

    fn restore_drop_session_except(&mut self, session: &str, kept: &BTreeSet<PaneId>) {
        let Some(i) = self.restore_run.sessions.iter().position(|n| n == session) else { return };
        let r = &mut self.restore_run;
        for key in r.sched.all_panes().into_iter().filter(|k| k >> SESSION_SHIFT == i && !kept.contains(&(k & PANE_MASK))) {
            r.sched.remove(key);
            r.seen_seq.remove(&key);
            r.pretyped.remove(&key);
            r.notes.remove(&key);
            r.seen_fg.remove(&key);
            r.watch.remove(&key);
        }
    }

    /// Ends the job of `key` for good.
    fn restore_forget(&mut self, key: usize) {
        let r = &mut self.restore_run;
        r.sched.remove(key);
        r.seen_seq.remove(&key);
        r.screen_at.remove(&key);
        r.pretyped.remove(&key);
        r.notes.remove(&key);
        r.seen_fg.remove(&key);
        r.watch.remove(&key);
    }

    /// Re-keys the pending relaunch of a window that moved between sessions.
    pub(super) fn restore_move_pane(&mut self, from: (&str, PaneId), to: (&str, PaneId)) {
        let old = self.restore_key(from.0, from.1);
        if self.restore_run.sched.state_of(old).is_none() {
            return;
        }
        if !self.restore_run.sessions.iter().any(|n| n == to.0) {
            self.restore_run.sessions.push(to.0.to_string());
        }
        let new = self.restore_key(to.0, to.1);
        let r = &mut self.restore_run;
        r.sched.rekey(old, new, to.0);
        if let Some(v) = r.seen_seq.remove(&old) {
            r.seen_seq.insert(new, v);
        }
        if let Some(v) = r.screen_at.remove(&old) {
            r.screen_at.insert(new, v);
        }
        if let Some(v) = r.watch.remove(&old) {
            r.watch.insert(new, v);
        }
        if let Some(v) = r.notes.remove(&old) {
            r.notes.insert(new, v);
        }
        if r.pretyped.remove(&old) {
            r.pretyped.insert(new);
        }
        if r.seen_fg.remove(&old) {
            r.seen_fg.insert(new);
        }
    }

    /// The active session's windows came along from `previous`: so do their pending relaunches.
    pub(super) fn restore_follow_session(&mut self, previous: &str) {
        let active = self.config.history_session.clone();
        if previous == active {
            return;
        }
        for id in self.panes.keys().copied().collect::<Vec<_>>() {
            self.restore_move_pane((previous, id), (&active, id));
        }
    }

    pub(super) fn restore_rename_session(&mut self, old: &str, new: &str) {
        self.restore_drop_session(new);
        self.restore_run.sched.rename_session(old, new);
        self.restore_run.sessions.retain_mut(|n| {
            if n == new {
                // Keep the slot (keys hold indexes) but make it unreachable.
                n.clear();
            }
            true
        });
        if let Some(n) = self.restore_run.sessions.iter_mut().find(|n| *n == old) {
            *n = new.to_string();
        }
    }

    /// Nothing left that could launch while the active session stays in front.
    pub(super) fn restore_idle(&self) -> bool {
        self.restore_run.sched.is_drained_for(&self.config.history_session)
    }

    /// Whether a launch of `session` is in progress (a queued, idle background job is not).
    pub(super) fn restore_launching(&self, session: &str) -> bool {
        self.restore_run.sched.is_launching(session)
    }

    fn restore_sched_config(&self) -> SchedConfig {
        let c = &self.config.restore;
        SchedConfig {
            background: match c.background {
                RestoreBackground::OnFocus => Background::OnFocus,
                RestoreBackground::Trickle => Background::Trickle,
            },
            agent_concurrency: c.agent_concurrency.max(1),
            agent_spacing_ms: c.agent_spacing_ms,
            load_ceiling: if c.load_ceiling > 0.0 { c.load_ceiling } else { 0.75 },
            run_other: self.config.session_restore_processes,
            ..SchedConfig::default()
        }
    }

    /// Replaces the restore queue with `entries` (the panes a snapshot restore just rebuilt).
    /// Panes in `kept` went on running through it, and so does a relaunch still pending there.
    pub(super) fn restore_begin(&mut self, entries: Vec<RestoreEntry>, kept: &BTreeSet<PaneId>) {
        let cfg = self.restore_sched_config();
        self.restore_run.sched.set_config(cfg);
        let session = self.config.history_session.clone();
        self.restore_drop_session_except(&session, kept);
        // Jobs of other sessions stay; the queue-wide state resets only when none are left.
        if self.restore_run.sched.all_panes().is_empty() {
            self.restore_run.sched.clear();
            self.restore_run.wave = None;
            self.restore_run.guard = BootGuard::default();
            self.restore_run.skipped = 0;
            self.restore_run.safe_wave_unclean = None;
        }
        let safe = std::mem::take(&mut self.restore_run.safe_next);
        // Keep the marker across later non-safe begins while parked jobs remain (status must
        // still explain why agents stay parked). Only a full queue reset clears it above.
        if safe {
            self.restore_run.safe_wave_unclean = Some(1);
        }
        let mode = self.config.restore.mode;
        if entries.is_empty() || mode == RestoreMode::Off {
            return;
        }
        self.restore_enqueue_entries(entries, mode == RestoreMode::LayoutOnly, false, safe);
        self.restore_wave_begin(true);
    }

    /// Adds `entries` to the queue; `force` queues even classes that would be parked.
    /// `safe` (the previous run died mid-wave) queues bare shells and watchers and parks the rest.
    pub(super) fn restore_enqueue_entries(&mut self, entries: Vec<RestoreEntry>, park_all: bool, force: bool, safe: bool) {
        let session = self.config.history_session.clone();
        let order: Vec<PaneId> = self.z_stack.order().iter().rev().copied().collect();
        for e in entries {
            if !self.panes.contains_key(&e.pane) {
                continue;
            }
            let recency = order.iter().position(|p| *p == e.pane).unwrap_or(usize::MAX).min(u32::MAX as usize) as u32;
            if !self.restore_run.sessions.contains(&session) {
                self.restore_run.sessions.push(session.clone());
            }
            let key = self.restore_key(&session, e.pane);
            let spec = JobSpec {
                pane: key,
                session: session.clone(),
                command: e.command.clone(),
                visible: !self.z_stack.is_minimized(e.pane),
                recency,
            };
            let class = classify(&e.command);
            let park = if force {
                false
            } else if park_all || e.park {
                true
            } else if safe {
                !matches!(class, LaunchClass::Shell | LaunchClass::Watcher)
            } else {
                false
            };
            let state = self.restore_run.sched.enqueue(spec, park);
            match &e.note {
                Some(n) => self.restore_run.notes.insert(key, n.clone()),
                None => self.restore_run.notes.remove(&key),
            };
            if force {
                self.restore_run.sched.force_queue(key);
            }
            let msg = match self.restore_run.sched.state_of(key).unwrap_or(state) {
                JobState::Parked => {
                    let mut in_terminal_mode = false;
                    let pretype = self.panes.get_mut(&e.pane).is_some_and(|p| {
                        in_terminal_mode = p.prompt().manual_raw_override;
                        let empty = p.prompt().text().trim().is_empty();
                        if empty {
                            p.prompt_mut().set_text(&e.command);
                        }
                        // A checkpoint of a parked pane already holds the pre-typed command.
                        empty || p.prompt().text() == e.command
                    });
                    if pretype {
                        self.restore_run.pretyped.insert(key);
                    }
                    let why = e.note.as_deref().map_or(String::new(), |n| format!(" ({n})"));
                    if in_terminal_mode {
                        format!("⏸ parked (terminal mode): {}{why}  :restore now {}  :restore all", e.command, e.pane)
                    } else {
                        format!("⏸ parked: {}{why}  [Enter] run  :restore now  :restore all", e.command)
                    }
                }
                _ => format!("⏳ restore queued: {}", e.command),
            };
            if let Some(p) = self.panes.get_mut(&e.pane) {
                p.set_status_message(Some(msg));
            }
            self.restore_arm(key);
        }
    }

    fn restore_now_ms(&self, now: Instant) -> u64 {
        now.saturating_duration_since(self.restore_run.base).as_millis() as u64
    }

    fn restore_sys(&mut self, now_ms: u64) -> SysSample {
        if let Some(s) = self.restore_run.sample_override {
            return s;
        }
        if self.model_only_panes() {
            return SysSample::default();
        }
        if self.restore_run.sample_at_ms.is_none_or(|t| now_ms.saturating_sub(t) >= SAMPLE_EVERY_MS) {
            self.restore_run.sample = super::restore_sys::cached_sample();
            self.restore_run.sample_at_ms = Some(now_ms);
        }
        self.restore_run.sample
    }

    fn restore_guard_holds(&mut self, now_ms: u64, load: Option<f64>) -> bool {
        let uptime = match self.restore_run.uptime_override {
            Some(u) => u,
            None if self.model_only_panes() => None,
            None => super::restore_sys::cached_uptime(),
        };
        self.restore_run.guard.holds(now_ms, uptime, load)
    }

    /// The previous run died during a restore wave: park the whole next one (safe mode).
    pub(super) fn restore_safe_mode_next(&mut self) {
        self.restore_run.safe_next = true;
    }

    /// Whether the restore of this session is still launching (stored in checkpoints).
    pub(super) fn restore_mid_wave(&self) -> bool {
        self.restore_run.sched.wave_pending(&self.config.history_session)
    }

    /// Installs an optional cross-host [`LaunchPacer`] hook for paced restore launches.
    /// Passing `None` falls back to the built-in `LocalLaunchPacer` (`concurrency = 1`).
    pub fn set_launch_pacer(&mut self, pacer: Option<std::sync::Arc<dyn crate::daemon::launch_slots::LaunchPacer>>) {
        self.restore_run.launch_pacer = pacer.map(PacerHook);
    }

    /// Returns whether an external [`LaunchPacer`] hook is currently installed.
    pub fn has_launch_pacer(&self) -> bool {
        self.restore_run.launch_pacer.is_some()
    }

    /// Test hook: fixed load and memory instead of sampling the machine.
    #[cfg(test)]
    pub(crate) fn restore_set_sample(&mut self, s: SysSample) {
        self.restore_run.sample_override = Some(s);
    }

    /// Per-tick driver (called next to `resilience_tick`). Returns `true` when a pane changed.
    pub fn restore_tick(&mut self, now: Instant) -> bool {
        let ms = self.restore_now_ms(now);
        self.restore_tick_ms(ms)
    }

    /// [`Self::restore_tick`] with an explicit clock (milliseconds since the WM was created).
    pub fn restore_tick_ms(&mut self, now_ms: u64) -> bool {
        self.restore_run.last_ms = now_ms;
        self.restore_trickle_next();
        if self.restore_run.sched.all_panes().is_empty() {
            self.restore_run.wave = None;
            return false;
        }
        let mut changed = false;
        for p in self.restore_run.sched.all_panes() {
            if self.restore_pane(p).is_none() {
                self.restore_run.sched.remove(p);
                self.restore_run.pretyped.remove(&p);
            }
        }
        let cfg = self.restore_sched_config();
        self.restore_run.sched.set_config(cfg);
        changed |= self.restore_observe(now_ms);
        changed |= self.restore_gate(now_ms);
        let sys = self.restore_sys(now_ms);
        let focused = self.restore_here(self.active_pane_id());
        let session = self.config.history_session.clone();
        let inp = Inputs {
            now_ms,
            focused_session: &session,
            focused_pane: Some(focused),
            load_per_core: sys.load_per_core,
            mem_available_mb: sys.mem_available_mb,
        };
        let (launches, leases) = {
            let mut inp = inp;
            if self.restore_guard_holds(now_ms, sys.load_per_core) {
                // An unreachable load defers every launch, including shells, through the same gate.
                inp.load_per_core = Some(f64::INFINITY);
            }
            self.restore_note_rss();
            let pacer: &dyn crate::daemon::launch_slots::LaunchPacer = match self.restore_run.launch_pacer.as_ref() {
                Some(hook) => hook.0.as_ref(),
                None => &self.restore_run.default_pacer,
            };
            let mut leases = Vec::new();
            let launches = self.restore_run.sched.poll_paced(&inp, || match pacer.try_acquire() {
                Some(lease) => {
                    leases.push(lease);
                    true
                }
                None => false,
            });
            (launches, leases)
        };
        for (l, lease) in launches.into_iter().zip(leases) {
            changed |= self.restore_exec(l);
            drop(lease);
        }
        changed |= self.restore_wave_check();
        changed
    }

    /// Learns the resident size of agents that are starting or already up. A shell in front,
    /// or a pane with no pid, leaves the class estimate unchanged.
    fn restore_note_rss(&mut self) {
        if self.model_only_panes() {
            return;
        }
        let panes = self.restore_run.sched.panes_in(|s| matches!(s, JobState::Starting | JobState::Started));
        for key in panes {
            if self.restore_run.sched.class_of(key) != Some(LaunchClass::Agent) {
                continue;
            }
            let Some(pane) = self.restore_pane(key) else { continue };
            let fg = super::fg_probe::probe_foreground_leader(pane);
            if fg.shell {
                continue;
            }
            let Some(pid) = fg.pid else { continue };
            let Some(bytes) = crate::daemon::rss::rss_bytes_of(pid) else { continue };
            let mb = bytes / (1024 * 1024);
            if mb > 0 {
                self.restore_run.sched.observe_rss_mb(LaunchClass::Agent, mb);
            }
        }
    }

    /// Feeds output, back-pressure, exits and user-run parked commands into the scheduler.
    fn restore_observe(&mut self, now_ms: u64) -> bool {
        let mut changed = false;
        for pane in self.restore_run.sched.watch_list(now_ms) {
            let Some(p) = self.restore_pane(pane) else { continue };
            let seq = p.output_seq();
            let agent = self.restore_run.sched.class_of(pane) == Some(LaunchClass::Agent);
            let prev = self.restore_run.seen_seq.get(&pane).copied();
            let screen = (agent && prev.is_some_and(|old| old != seq)).then(|| p.screen_text());
            let moved = self.restore_run.seen_seq.insert(pane, seq).is_some_and(|old| old != seq);
            if moved {
                // A shell still in front does not arm the quiet timer. A program does. When the
                // foreground cannot be probed (headless, Windows, remote), output counts: there
                // is no shell echo to tell apart from the agent.
                if agent && self.restore_fg_state(pane) != Some(true) {
                    self.restore_run.sched.note_foreground(pane);
                }
                self.restore_run.sched.note_output(pane, now_ms);
                if let Some(after) = screen {
                    let fresh = self.restore_run.screen_at.get(&pane).map(|before| fresh_text(before, &after)).unwrap_or_default();
                    if looks_like_backpressure(&fresh)
                        && self.restore_run.sched.note_pressure(pane, now_ms)
                        && let Some(p) = self.restore_pane_mut(pane)
                    {
                        p.set_status_message(Some("⏸ provider is rate limiting: agent restores paused (back-off)".to_string()));
                        changed = true;
                    }
                    self.restore_run.screen_at.insert(pane, after);
                }
            }
            let exit = self.restore_pane(pane).and_then(|p| {
                p.held_exited_shell().map(|h| h.exit_code).or_else(|| p.has_exited().then(|| p.exit_code()))
            });
            if let Some(code) = exit {
                changed |= self.restore_report_exit(pane, code == Some(0), now_ms);
            } else if self.restore_run.sched.class_of(pane) == Some(LaunchClass::Agent) {
                // The agent quit back to the shell (the pane lives on): a failed launch when it
                // does so inside the failure window. Needs a sighting of the program first, so a
                // shell that is merely slow to start the typed command is not mistaken for it.
                match self.restore_fg_state(pane) {
                    Some(false) => {
                        self.restore_run.seen_fg.insert(pane);
                    }
                    Some(true) if self.restore_run.seen_fg.remove(&pane) => {
                        changed |= self.restore_report_exit(pane, false, now_ms);
                    }
                    _ => {}
                }
            }
        }
        // A parked pane whose pre-typed prompt was submitted or edited has been handled by the user.
        for pane in self.restore_run.sched.panes_in(|s| *s == JobState::Parked) {
            if !self.restore_run.pretyped.contains(&pane) {
                continue;
            }
            let cmd = self.restore_run.sched.command_of(pane).unwrap_or("").to_string();
            if self.restore_pane(pane).is_some_and(|p| p.prompt().text() != cmd) {
                self.restore_run.pretyped.remove(&pane);
                self.restore_run.sched.user_ran(pane, now_ms);
            }
        }
        changed
    }

    /// Feeds an end of the launched command into the scheduler and reports the outcome on the pane.
    fn restore_report_exit(&mut self, pane: PaneId, clean: bool, now_ms: u64) -> bool {
        // Someone used the pane since the launch: whatever ended, they ended it.
        let by_hand = self.restore_run.watch.get(&pane).zip(self.restore_pane(pane)).is_some_and(|(w, p)| w.input_since(p));
        let clean = clean || by_hand;
        let Some(state) = self.restore_run.sched.note_exit(pane, clean, now_ms) else { return false };
        let cmd = self.restore_run.sched.command_of(pane).unwrap_or("").to_string();
        let id = self.restore_split(pane).1;
        let msg = match state {
            JobState::Retrying { at_ms } => Some(format!("↻ restore of `{cmd}` failed; retrying in {}s", at_ms.saturating_sub(now_ms) / 1000)),
            JobState::Failed => Some(format!("✖ restore of `{cmd}` failed (3 in 5 min); not retrying. :restore now {id} to try again")),
            _ => None,
        };
        match (msg, self.restore_pane_mut(pane)) {
            (Some(m), Some(p)) => {
                p.set_status_message(Some(m));
                true
            }
            _ => false,
        }
    }

    /// Whether the pane's shell is in front (`Some(true)`) or a program is (`Some(false)`);
    /// `None` when the foreground cannot be probed (Windows, remote or model-only panes).
    fn restore_fg_state(&self, pane: PaneId) -> Option<bool> {
        #[cfg(test)]
        if let Some(v) = self.restore_run.fg_override.get(&pane) {
            return Some(*v);
        }
        let fg = super::fg_probe::probe_foreground_leader(self.restore_pane(pane)?);
        fg.pid.map(|_| fg.shell)
    }

    /// Types the command into the pane (respawning its shell first when it already exited).
    fn restore_exec(&mut self, l: Launch) -> bool {
        let id = self.restore_split(l.pane).1;
        let pretyped = self.restore_run.pretyped.remove(&l.pane);
        self.restore_run.seen_fg.remove(&l.pane);
        // Input from here on is after the launch.
        self.restore_arm(l.pane);
        let Some(p) = self.restore_pane_mut(l.pane) else { return false };
        if (p.has_exited() || p.held_exited_shell().is_some()) && p.respawn_shell_in_place().is_err() {
            p.set_status_message(Some(format!("✖ restore: shell of #{id} could not be restarted")));
            return true;
        }
        if gate::stranded(p) {
            self.restore_park_stranded(l.pane, &l.command);
            return true;
        }
        if pretyped && p.prompt().text() == l.command {
            p.prompt_mut().set_text("");
        }
        let payload = format!("{}\n", l.command);
        let agent = l.class == LaunchClass::Agent;
        match p.write_system_pty(payload.as_bytes()) {
            Ok(()) => {
                let seq = p.output_seq();
                let text = if agent { Some(p.screen_text()) } else { None };
                let tag = if l.attempt > 1 { format!(" (try {})", l.attempt) } else { String::new() };
                p.set_status_message(Some(format!("▶ restoring{tag}: {}", l.command)));
                if let Some(text) = text {
                    self.restore_run.screen_at.insert(l.pane, text);
                }
                self.restore_run.seen_seq.insert(l.pane, seq);
            }
            Err(e) => p.set_status_message(Some(format!("✖ restore of `{}` failed: {e}", l.command))),
        }
        true
    }

    /// Runs a `:restore ...` action and shows the one-line result on the active pane.
    pub fn apply_restore_op(&mut self, op: crate::action::Action) {
        use crate::action::Action;
        let now = Instant::now();
        let msg = match op {
            Action::RestoreStatus => self.restore_status(now),
            Action::RestoreNow(p) => self.restore_now(p, now),
            Action::RestoreAll => self.restore_all(),
            Action::RestorePause => self.restore_pause(),
            Action::RestoreResume => self.restore_resume(),
            _ => return,
        };
        self.active_pane_mut().set_status_message(Some(msg));
    }

    /// `:restore now [pane]`: launches the pane (default: the focused one) at once.
    pub(super) fn restore_now(&mut self, pane: Option<PaneId>, now: Instant) -> String {
        let id = pane.unwrap_or_else(|| self.active_pane_id());
        let ms = self.restore_now_ms(now);
        let key = self.restore_here(id);
        let launchable = matches!(
            self.restore_run.sched.state_of(key),
            Some(JobState::Parked | JobState::Queued | JobState::Retrying { .. } | JobState::Failed)
        );
        if launchable && let Some(why) = self.restore_refusal(key) {
            return format!("restore: #{id} not launched: {why}");
        }
        match self.restore_run.sched.launch_now(key, ms) {
            Some(l) => {
                let cmd = l.command.clone();
                self.restore_exec(l);
                format!("restore: launched #{id}: {cmd}")
            }
            None => match self.restore_run.sched.state_of(key) {
                Some(s) => format!("restore: #{id} is already {}", s.as_str()),
                None => format!("restore: #{id} has nothing to restore"),
            },
        }
    }

    /// The agent's hook said it is up (`agent.session.report` with state ready / idle).
    pub(super) fn restore_report_ready(&mut self, pane: PaneId) {
        let key = self.restore_here(pane);
        self.restore_run.sched.note_ready(key);
    }

    /// `:restore all`: every parked pane joins the paced queue.
    pub(super) fn restore_all(&mut self) -> String {
        let n = self.restore_run.sched.unpark_all(None);
        if n == 0 {
            return "restore: nothing is parked".to_string();
        }
        for p in self.restore_run.sched.panes_in(|s| *s == JobState::Queued) {
            self.restore_arm(p);
            self.restore_run.pretyped.remove(&p);
            let text = self.restore_run.sched.command_of(p).map(str::to_string).unwrap_or_default();
            if let Some(pane) = self.restore_pane_mut(p) {
                if pane.prompt().text() == text {
                    pane.prompt_mut().set_text("");
                }
                pane.set_status_message(Some(format!("⏳ restore queued: {text}")));
            }
        }
        self.restore_wave_begin(false);
        format!("restore: queued {n} parked pane(s) for a paced launch")
    }

    pub(super) fn restore_pause(&mut self) -> String {
        self.restore_run.sched.pause();
        "restore: paused (queued panes wait; :restore resume continues)".to_string()
    }

    pub(super) fn restore_resume(&mut self) -> String {
        self.restore_run.sched.resume();
        "restore: resumed".to_string()
    }

    fn restore_inputs_for_status(&self, now_ms: u64) -> Inputs<'_> {
        Inputs {
            now_ms,
            focused_session: &self.config.history_session,
            focused_pane: Some(self.restore_here(self.active_pane_id())),
            load_per_core: None,
            mem_available_mb: None,
        }
    }

    /// `:restore status`: text lines and JSON (`command_data`, for `session.restore.status`).
    pub(super) fn restore_status(&mut self, now: Instant) -> String {
        let now_ms = self.restore_now_ms(now);
        let inp = self.restore_inputs_for_status(now_ms);
        let sched = &self.restore_run.sched;
        let (sum, jobs) = (sched.summary(), sched.status(&inp));
        let rows: Vec<JsonValue> = jobs
            .iter()
            .map(|j| {
                JsonValue::obj([
                    ("pane", JsonValue::Number(self.restore_split(j.pane).1 as i64)),
                    ("session", JsonValue::String(j.session.clone())),
                    ("class", JsonValue::String(j.class.as_str().into())),
                    ("state", JsonValue::String(j.state.as_str().into())),
                    ("command", JsonValue::String(j.command.clone())),
                    ("profile", self.restore_profile_name(j.pane).map_or(JsonValue::Null, JsonValue::String)),
                    ("attempts", JsonValue::Number(i64::from(j.attempts))),
                    ("position", j.position.map_or(JsonValue::Null, |p| JsonValue::Number(p as i64))),
                    ("note", self.restore_run.notes.get(&j.pane).map_or(JsonValue::Null, |n| JsonValue::String(n.clone()))),
                ])
            })
            .collect();
        let pending: Vec<(String, usize)> =
            self.window_manage.pending_restore.iter().map(|(n, s)| (n.clone(), s.panes.len())).collect();
        let pending_json = pending
            .iter()
            .map(|(n, c)| JsonValue::obj([("session", JsonValue::String(n.clone())), ("panes", JsonValue::Number(*c as i64))]))
            .collect();
        let breaker = sum.breaker_until_ms.filter(|t| *t > now_ms).map_or(JsonValue::Null, |t| JsonValue::Number((t - now_ms) as i64));
        let json = JsonValue::obj([
            ("mode", JsonValue::String(format!("{:?}", self.config.restore.mode).to_ascii_lowercase())),
            ("paused", JsonValue::Bool(sum.paused)),
            ("queued", JsonValue::Number(sum.queued as i64)),
            ("retrying", JsonValue::Number(sum.retrying as i64)),
            ("starting", JsonValue::Number(sum.starting as i64)),
            ("started", JsonValue::Number(sum.started as i64)),
            ("parked", JsonValue::Number(sum.parked as i64)),
            ("failed", JsonValue::Number(sum.failed as i64)),
            ("agent_concurrency_halved", JsonValue::Bool(sum.agent_halved)),
            ("breaker_remaining_ms", breaker),
            ("safe_mode", JsonValue::Bool(self.restore_run.safe_wave_unclean.is_some())),
            ("unclean_starts", self.restore_run.safe_wave_unclean.map_or(JsonValue::Null, |n| JsonValue::Number(i64::from(n)))),
            ("panes", JsonValue::Array(rows)),
            ("pending_sessions", JsonValue::Array(pending_json)),
        ]);
        self.set_command_data(json.to_json_string());
        let mut line = format!(
            "restore: {} queued, {} starting, {} started, {} parked, {} failed{}",
            sum.queued + sum.retrying,
            sum.starting,
            sum.started,
            sum.parked,
            sum.failed,
            if sum.paused { " (PAUSED)" } else { "" }
        );
        if sum.agent_halved {
            line.push_str(" [provider back-off: agent concurrency halved]");
        }
        if let Some(n) = self.restore_run.safe_wave_unclean {
            line.push_str(&format!(" | safe mode: {n} unclean start{}", if n == 1 { "" } else { "s" }));
        }
        if !pending.is_empty() {
            let names: Vec<&str> = pending.iter().map(|(n, _)| n.as_str()).collect();
            line.push_str(&format!(" | {} session(s) restore on focus: {}", pending.len(), names.join(", ")));
        }
        let here = self.active_pane_id();
        let key = self.restore_here(here);
        if let Some(n) = self.restore_run.notes.get(&key) {
            line.push_str(&format!(" | #{here}: {n}"));
        }
        line
    }
}

#[path = "restore_ui.rs"]
mod ui;

#[path = "restore_gate.rs"]
mod gate;

#[cfg(test)]
#[path = "restore_run_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "restore_ui_tests.rs"]
mod ui_tests;

#[cfg(test)]
#[path = "restore_calibration_tests.rs"]
mod calibration_tests;

#[cfg(test)]
#[path = "restore_final_tests.rs"]
mod final_tests;

#[cfg(test)]
#[path = "restore_set_tests.rs"]
mod set_tests;

#[cfg(test)]
#[path = "restore_gate_tests.rs"]
mod gate_tests;
