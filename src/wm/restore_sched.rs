//! `RestoreScheduler`: paced relaunch of the commands a restored session had running (R1).
//!
//! Pure and clock-injected like `daemon::restart_policy`: the caller passes `now_ms` (and the
//! load and memory numbers) into every call and executes the [`Launch`]es that [`poll`] returns.
//! There is no thread, sleep, process or file here, so every rule is table-testable under a fake
//! clock (`restore_sched_tests.rs`).
//!
//! Rules (docs/plans/session-restore-resume.md sections 3 and 4):
//! * a typed command is classified ([`classify`]); `agent`, `ssh`, `watcher` and `shell` start on
//!   their own, `other` (and `gui`) are *parked* (tracked, never run) unless the user opts in;
//! * each class has a cap on commands that are *starting* at once and a minimum spacing (plus
//!   deterministic jitter from an injected seed); ssh also has a per-host cap;
//! * order: focused session, then the focused pane, visible panes, most recent first;
//!   panes of unfocused sessions stay queued until their session is focused (`on-focus`) or the
//!   focused session has drained (`trickle`);
//! * load and memory gates defer (never drop) a launch;
//! * provider back-pressure ([`looks_like_backpressure`] output) pauses the agent class for 30 s,
//!   doubling to 5 min, and halves agent concurrency until a later agent starts cleanly;
//! * a command that dies within 10 s is retried with `restart_policy` backoff; three failures in
//!   five minutes mark it `failed`.
//!
//! [`poll`]: RestoreScheduler::poll

use std::collections::BTreeMap;

use crate::daemon::restart_policy::{decide, Decision, LastExit, RestartConfig, RestartMode, RestartState};
use crate::pane::PaneId;

/// What kind of program a restored command starts; picks the pacing budget and the auto-run rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LaunchClass {
    Shell,
    Agent,
    Ssh,
    Watcher,
    Other,
    Gui,
}

impl LaunchClass {
    pub const ALL: [LaunchClass; 6] = [Self::Shell, Self::Agent, Self::Ssh, Self::Watcher, Self::Other, Self::Gui];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Shell => "shell",
            Self::Agent => "agent",
            Self::Ssh => "ssh",
            Self::Watcher => "watcher",
            Self::Other => "other",
            Self::Gui => "gui",
        }
    }

    /// Whether commands of this class start without being asked. `run_other` is the user's
    /// opt-in (`session_restore_processes = true`).
    pub const fn auto_runs(self, run_other: bool) -> bool {
        match self {
            Self::Shell | Self::Agent | Self::Ssh | Self::Watcher => true,
            Self::Other | Self::Gui => run_other,
        }
    }

    /// Rough resident memory of one start, in MiB (the memory gate wants twice this free).
    pub const fn default_mem_mb(self) -> u64 {
        match self {
            Self::Agent => 1024,
            Self::Gui => 512,
            Self::Shell => 16,
            Self::Ssh | Self::Watcher | Self::Other => 128,
        }
    }
}

const SHELLS: &[&str] = &["sh", "bash", "zsh", "fish", "dash", "ksh", "nu", "pwsh", "powershell", "cmd"];
const WATCHERS: &[&str] = &["htop", "top", "btop", "less", "more", "vim", "nvim", "vi", "nano", "glances"];
const GUI_APPS: &[&str] = &["code", "firefox", "chromium", "google-chrome", "gimp", "xdg-open", "open", "evince"];
const WRAPPERS: &[&str] = &["env", "command", "exec", "nohup", "time", "sudo", "doas", "nice"];

/// The program word of a typed command: skips `VAR=value` words and thin wrappers, strips the
/// directory and a `.exe` suffix. Empty when nothing is left.
pub fn program_of(cmd: &str) -> String {
    // Quote-aware where the line is a plain command (`VAR='a b' claude`).
    let words = crate::wm::agent_resume::split_words(cmd).unwrap_or_else(|| cmd.split_whitespace().map(str::to_string).collect());
    for word in words.iter().map(String::as_str) {
        if word.contains('=') && !word.starts_with('-') && !word.starts_with('/') {
            continue;
        }
        let base = word.rsplit(['/', '\\']).next().unwrap_or(word);
        let base = base.strip_suffix(".exe").unwrap_or(base).to_ascii_lowercase();
        if WRAPPERS.contains(&base.as_str()) || base.starts_with('-') {
            continue;
        }
        return base;
    }
    String::new()
}

fn word_base(word: &str) -> String {
    let base = word.rsplit(['/', '\\']).next().unwrap_or(word);
    base.strip_suffix(".exe").unwrap_or(base).to_ascii_lowercase()
}

fn is_assign_word(word: &str) -> bool {
    word.contains('=') && !word.starts_with('-') && !word.starts_with('/')
}

/// A shell argument that runs something (`-c`, a script, `--command`), rather than a login flag.
fn shell_arg_is_payload(word: &str) -> bool {
    if let Some(rest) = word.strip_prefix("--") {
        if rest.is_empty() {
            return false;
        }
        let name = rest.split('=').next().unwrap_or(rest);
        return !matches!(name, "login" | "interactive" | "noprofile" | "norc" | "no-rcs" | "no-globalrcs");
    }
    if let Some(cluster) = word.strip_prefix('-') {
        return cluster.is_empty() || cluster.chars().any(|c| !matches!(c, 'i' | 'l' | 's' | 'f'));
    }
    true
}

/// `bash -c …`, `zsh -lic …`, and `bash script.sh` run a payload. Bare shells and login shells do not.
fn shell_carries_payload(cmd: &str) -> bool {
    let mut at_shell = false;
    for word in cmd.split_whitespace() {
        if !at_shell {
            if is_assign_word(word) {
                continue;
            }
            let base = word_base(word);
            if WRAPPERS.contains(&base.as_str()) || base.starts_with('-') {
                continue;
            }
            if !SHELLS.contains(&base.as_str()) {
                return false;
            }
            at_shell = true;
            continue;
        }
        if shell_arg_is_payload(word) {
            return true;
        }
    }
    false
}

/// Classifies a typed command line.
pub fn classify(cmd: &str) -> LaunchClass {
    let cmd = cmd.trim();
    if cmd.is_empty() {
        return LaunchClass::Shell;
    }
    // Compound lines can run anything: never a known-safe class.
    if cmd.contains(['|', ';', '&', '>', '<', '`', '$', '\n']) {
        return LaunchClass::Other;
    }
    let prog = program_of(cmd);
    if prog.is_empty() || (SHELLS.contains(&prog.as_str()) && !shell_carries_payload(cmd)) {
        return LaunchClass::Shell;
    }
    if SHELLS.contains(&prog.as_str()) {
        return LaunchClass::Other;
    }
    if crate::wm::agent_registry::by_program(&prog).is_some() {
        return LaunchClass::Agent;
    }
    let words: Vec<&str> = cmd.split_whitespace().collect();
    match prog.as_str() {
        "ssh" | "mosh" => LaunchClass::Ssh,
        "tmux" | "screen" if words.iter().any(|w| matches!(*w, "attach" | "attach-session" | "a" | "-r" | "-x")) => LaunchClass::Ssh,
        "tail" if words.iter().any(|w| matches!(*w, "-f" | "-F" | "--follow")) => LaunchClass::Watcher,
        p if WATCHERS.contains(&p) => LaunchClass::Watcher,
        p if GUI_APPS.contains(&p) => LaunchClass::Gui,
        _ => LaunchClass::Other,
    }
}

/// The ssh destination host of a typed `ssh ...` line (user and port stripped), for the per-host cap.
pub fn ssh_host(cmd: &str) -> Option<String> {
    const WITH_ARG: &str = "bcDEeFIiJLlmOopQRSWw";
    let mut words = cmd.split_whitespace().skip_while(|w| program_of(w) != "ssh").skip(1);
    while let Some(w) = words.next() {
        if let Some(opt) = w.strip_prefix('-') {
            let last = opt.chars().last();
            if opt.len() == 1 && last.is_some_and(|c| WITH_ARG.contains(c)) {
                words.next();
            }
            continue;
        }
        let host = w.rsplit('@').next().unwrap_or(w);
        let host = host.trim_start_matches('[').split([']', ':']).next().unwrap_or(host);
        return (!host.is_empty()).then(|| host.to_ascii_lowercase());
    }
    None
}

/// `429` as its own number (`HTTP 429`), not a digit inside a larger one (`14290`).
fn has_status_429(text: &str) -> bool {
    let b = text.as_bytes();
    let mut i = 0;
    while i + 3 <= b.len() {
        if &b[i..i + 3] == b"429" {
            let before = i > 0 && b[i - 1].is_ascii_digit();
            let after = i + 3 < b.len() && b[i + 3].is_ascii_digit();
            if !before && !after {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// Output that means the provider is throttling (HTTP 429, rate limit, overloaded).
pub fn looks_like_backpressure(text: &str) -> bool {
    let t = text.to_ascii_lowercase();
    has_status_429(&t)
        || t.contains("overloaded")
        || t.contains("too many requests")
        || t.contains("rate limit")
        || t.contains("rate-limit")
        || t.contains("ratelimit")
        || t.contains("rate_limit")
}

/// Text that appeared after `before`. A suffix when the screen only grew; otherwise the lines a
/// redraw replaced. Empty when `after` is unchanged.
pub fn fresh_text(before: &str, after: &str) -> String {
    if let Some(rest) = after.strip_prefix(before) {
        return rest.to_string();
    }
    let old: std::collections::BTreeSet<&str> = before.lines().collect();
    after.lines().filter(|l| !old.contains(l)).collect::<Vec<_>>().join("\n")
}

/// Pacing budget of one class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClassBudget {
    /// Commands of the class that may be `starting` at once.
    pub max_starting: usize,
    /// Minimum time between two launches of the class.
    pub spacing_ms: u64,
    /// Upper bound of the deterministic jitter added to the spacing.
    pub jitter_ms: u64,
}

/// Whether unfocused sessions restore lazily or trickle in once the focused one drained.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Background {
    #[default]
    OnFocus,
    Trickle,
}

/// Tunables of the scheduler.
#[derive(Clone, Debug, PartialEq)]
pub struct SchedConfig {
    pub background: Background,
    pub agent_concurrency: usize,
    pub agent_spacing_ms: u64,
    /// Defer launches while `loadavg1 / cores` is at or above this.
    pub load_ceiling: f64,
    /// Auto-run `other` and `gui` commands too (`session_restore_processes`).
    pub run_other: bool,
    /// Seed of the deterministic jitter.
    pub seed: u64,
    /// Output quiet this long after the first output means the command is ready.
    pub ready_quiet_ms: u64,
    /// A command never ready after this long counts as started (never wedge the queue).
    pub ready_timeout_ms: u64,
    /// An exit within this long of the launch is a failed start.
    pub fail_window_ms: u64,
    /// Back-pressure output within this long of an agent launch trips the breaker.
    pub pressure_window_ms: u64,
}

impl Default for SchedConfig {
    fn default() -> Self {
        Self {
            background: Background::OnFocus,
            agent_concurrency: 2,
            agent_spacing_ms: 2_000,
            load_ceiling: 0.75,
            run_other: false,
            seed: 0x5eed_b11e,
            ready_quiet_ms: 1_500,
            ready_timeout_ms: 25_000,
            fail_window_ms: 10_000,
            pressure_window_ms: 10_000,
        }
    }
}

/// First and longest pause of the provider breaker.
const BREAKER_BASE_MS: u64 = 30_000;
const BREAKER_MAX_MS: u64 = 300_000;

impl SchedConfig {
    /// Budget of `class` (agent values come from the config).
    pub fn budget(&self, class: LaunchClass) -> ClassBudget {
        match class {
            LaunchClass::Shell => ClassBudget { max_starting: 8, spacing_ms: 100, jitter_ms: 0 },
            LaunchClass::Agent => ClassBudget {
                max_starting: self.agent_concurrency.max(1),
                spacing_ms: self.agent_spacing_ms,
                jitter_ms: (self.agent_spacing_ms / 2).min(1_000),
            },
            LaunchClass::Ssh => ClassBudget { max_starting: 4, spacing_ms: 500, jitter_ms: 0 },
            LaunchClass::Watcher | LaunchClass::Other => ClassBudget { max_starting: 4, spacing_ms: 250, jitter_ms: 0 },
            LaunchClass::Gui => ClassBudget { max_starting: 1, spacing_ms: 3_000, jitter_ms: 0 },
        }
    }

    fn retry_policy() -> RestartConfig {
        RestartConfig { mode: RestartMode::OnCrash, base_backoff_ms: 2_000, max_backoff_ms: 60_000, max_burst: 3, window_ms: 300_000 }
    }
}

/// Max starting commands per ssh host.
const SSH_PER_HOST: usize = 2;

/// A command to restore.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobSpec {
    pub pane: PaneId,
    pub session: String,
    pub command: String,
    /// On screen (not minimized or hidden).
    pub visible: bool,
    /// Lower = more recently used.
    pub recency: u32,
}

/// Where a job is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobState {
    Queued,
    /// Waiting out a retry backoff.
    Retrying { at_ms: u64 },
    /// Tracked but not run: the user launches it.
    Parked,
    Starting,
    Started,
    Failed,
}

impl JobState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Retrying { .. } => "retrying",
            Self::Parked => "parked",
            Self::Starting => "starting",
            Self::Started => "started",
            Self::Failed => "failed",
        }
    }
}

/// What the caller must do now: type `command` into `pane`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub pane: PaneId,
    pub class: LaunchClass,
    pub command: String,
    /// 1 for the first start.
    pub attempt: u32,
}

/// Plain numbers the caller samples for one [`RestoreScheduler::poll`].
#[derive(Clone, Copy, Debug)]
pub struct Inputs<'a> {
    pub now_ms: u64,
    pub focused_session: &'a str,
    pub focused_pane: Option<PaneId>,
    /// `loadavg1 / cores`; `None` = unknown (gate open).
    pub load_per_core: Option<f64>,
    /// `MemAvailable` in MiB; `None` = unknown (gate open).
    pub mem_available_mb: Option<u64>,
}

#[derive(Clone, Debug)]
struct Job {
    spec: JobSpec,
    class: LaunchClass,
    host: Option<String>,
    state: JobState,
    attempts: u32,
    launched_ms: u64,
    first_output_ms: Option<u64>,
    last_output_ms: u64,
    /// An agent slot stays quiet until a real foreground program is seen (shell echo does not count).
    fg_seen: bool,
    pressure_seen: bool,
    retry: RestartState,
}

/// One row of [`RestoreScheduler::status`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobStatus {
    pub pane: PaneId,
    pub session: String,
    pub class: LaunchClass,
    pub state: JobState,
    pub command: String,
    pub attempts: u32,
    /// 1-based place in the launch order while queued.
    pub position: Option<usize>,
}

/// Counters and flags of the whole scheduler.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub paused: bool,
    pub queued: usize,
    pub retrying: usize,
    pub starting: usize,
    pub started: usize,
    pub parked: usize,
    pub failed: usize,
    /// Provider breaker: the agent class is paused until this time.
    pub breaker_until_ms: Option<u64>,
    /// Agent concurrency is halved after a breaker trip.
    pub agent_halved: bool,
}

/// The paced restore queue.
#[derive(Debug)]
pub struct RestoreScheduler {
    cfg: SchedConfig,
    jobs: BTreeMap<PaneId, Job>,
    paused: bool,
    next_ok_ms: BTreeMap<LaunchClass, u64>,
    /// Jobs the caller found unsafe to type into right now; they keep their place and attempts.
    held: std::collections::BTreeSet<PaneId>,
    launch_count: u64,
    breaker_until_ms: u64,
    breaker_level: u32,
    halved: bool,
    mem_mb: BTreeMap<LaunchClass, u64>,
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

impl RestoreScheduler {
    pub fn new(cfg: SchedConfig) -> Self {
        Self {
            cfg,
            jobs: BTreeMap::new(),
            paused: false,
            next_ok_ms: BTreeMap::new(),
            held: Default::default(),
            launch_count: 0,
            breaker_until_ms: 0,
            breaker_level: 0,
            halved: false,
            mem_mb: BTreeMap::new(),
        }
    }

    pub fn config(&self) -> &SchedConfig {
        &self.cfg
    }

    /// Replaces the tunables (a config reload); queued jobs keep their place.
    pub fn set_config(&mut self, cfg: SchedConfig) {
        self.cfg = cfg;
    }

    /// Adds a command. With `park_all` (mode `layout-only`) everything is parked; otherwise only
    /// classes that do not auto-run are. Replaces any earlier job of the same pane.
    pub fn enqueue(&mut self, spec: JobSpec, park_all: bool) -> JobState {
        let class = classify(&spec.command);
        let host = (class == LaunchClass::Ssh).then(|| ssh_host(&spec.command)).flatten();
        let state = if park_all || !class.auto_runs(self.cfg.run_other) { JobState::Parked } else { JobState::Queued };
        self.jobs.insert(
            spec.pane,
            Job {
                spec,
                class,
                host,
                state,
                attempts: 0,
                launched_ms: 0,
                first_output_ms: None,
                last_output_ms: 0,
                fg_seen: false,
                pressure_seen: false,
                retry: RestartState::default(),
            },
        );
        state
    }

    /// Forgets a pane (closed or replaced).
    pub fn remove(&mut self, pane: PaneId) {
        self.jobs.remove(&pane);
    }

    /// Forgets every job and resets the breaker (a new restore replaces the old one).
    pub fn clear(&mut self) {
        self.jobs.clear();
        self.next_ok_ms.clear();
        self.breaker_until_ms = 0;
        self.breaker_level = 0;
        self.halved = false;
    }

    /// Replaces the set of jobs [`Self::poll`] must not launch.
    pub fn set_held(&mut self, held: std::collections::BTreeSet<PaneId>) {
        self.held = held;
    }

    /// Stops trying: the job waits for the user.
    pub fn park(&mut self, pane: PaneId) {
        if let Some(j) = self.jobs.get_mut(&pane) {
            j.state = JobState::Parked;
        }
    }

    pub fn pause(&mut self) {
        self.paused = true;
    }

    pub fn resume(&mut self) {
        self.paused = false;
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn state_of(&self, pane: PaneId) -> Option<JobState> {
        self.jobs.get(&pane).map(|j| j.state)
    }

    pub fn class_of(&self, pane: PaneId) -> Option<LaunchClass> {
        self.jobs.get(&pane).map(|j| j.class)
    }

    pub fn command_of(&self, pane: PaneId) -> Option<&str> {
        self.jobs.get(&pane).map(|j| j.spec.command.as_str())
    }

    /// Launch attempts so far (0 while parked or never started).
    pub fn attempts_of(&self, pane: PaneId) -> u32 {
        self.jobs.get(&pane).map_or(0, |j| j.attempts)
    }

    /// Scheduler time of the pane's last launch, or `None` when it never launched.
    pub fn launched_ms_of(&self, pane: PaneId) -> Option<u64> {
        self.jobs.get(&pane).filter(|j| j.attempts > 0 || j.state == JobState::Started).map(|j| j.launched_ms)
    }

    /// Panes in `state`, in pane order.
    pub fn panes_in(&self, state: fn(&JobState) -> bool) -> Vec<PaneId> {
        self.jobs.iter().filter(|(_, j)| state(&j.state)).map(|(p, _)| *p).collect()
    }

    /// Every pane the scheduler tracks.
    pub fn all_panes(&self) -> Vec<PaneId> {
        self.jobs.keys().copied().collect()
    }

    /// Panes whose output or exit the caller should watch: starting ones, plus started ones
    /// still inside the failure / back-pressure windows.
    pub fn watch_list(&self, now_ms: u64) -> Vec<PaneId> {
        let keep = self.cfg.fail_window_ms.max(self.cfg.pressure_window_ms);
        self.jobs
            .values()
            .filter(|j| match j.state {
                JobState::Starting => true,
                JobState::Started => j.attempts > 0 && now_ms.saturating_sub(j.launched_ms) <= keep,
                _ => false,
            })
            .map(|j| j.spec.pane)
            .collect()
    }

    /// Queues a parked job for the paced launch even though its class does not auto-run
    /// (`:session relaunch`: the user asked for it).
    pub fn force_queue(&mut self, pane: PaneId) {
        if let Some(j) = self.jobs.get_mut(&pane)
            && j.state == JobState::Parked
        {
            j.state = JobState::Queued;
        }
    }

    /// [`Self::is_drained`], ignoring jobs of unfocused sessions that wait for focus.
    pub fn is_drained_for(&self, focused: &str) -> bool {
        !self.jobs.values().any(|j| {
            (j.spec.session == focused || self.cfg.background == Background::Trickle || j.state == JobState::Starting)
                && matches!(j.state, JobState::Queued | JobState::Retrying { .. } | JobState::Starting)
        })
    }

    /// Whether a job of `session` is being launched right now.
    pub fn is_launching(&self, session: &str) -> bool {
        self.jobs.values().any(|j| j.spec.session == session && matches!(j.state, JobState::Retrying { .. } | JobState::Starting))
    }

    /// Re-keys the job of a window that moved to `session`.
    pub fn rekey(&mut self, old: PaneId, new: PaneId, session: &str) {
        if let Some(mut j) = self.jobs.remove(&old) {
            j.spec.pane = new;
            j.spec.session = session.to_string();
            self.jobs.insert(new, j);
        }
    }

    pub fn rename_session(&mut self, old: &str, new: &str) {
        for j in self.jobs.values_mut().filter(|j| j.spec.session == old) {
            j.spec.session = new.to_string();
        }
    }

    /// Nothing left to launch or wait for (parked and failed panes do not count).
    pub fn is_drained(&self) -> bool {
        !self.jobs.values().any(|j| matches!(j.state, JobState::Queued | JobState::Retrying { .. } | JobState::Starting))
    }

    /// Whether a restore of `session` is still launching (queued, retrying or starting).
    pub fn wave_pending(&self, session: &str) -> bool {
        self.jobs.values().any(|j| {
            j.spec.session == session && matches!(j.state, JobState::Queued | JobState::Retrying { .. } | JobState::Starting)
        })
    }

    /// The user ran a parked pane's command (Enter in its prompt): it is no longer parked.
    pub fn user_ran(&mut self, pane: PaneId, now_ms: u64) {
        if let Some(j) = self.jobs.get_mut(&pane)
            && j.state == JobState::Parked
        {
            j.state = JobState::Started;
            j.launched_ms = now_ms;
        }
    }

    /// Moves every parked job (of `session` when given) into the paced queue (`:restore all`).
    pub fn unpark_all(&mut self, session: Option<&str>) -> usize {
        let mut n = 0;
        for j in self.jobs.values_mut() {
            if j.state == JobState::Parked && session.is_none_or(|s| s == j.spec.session) {
                j.state = JobState::Queued;
                n += 1;
            }
        }
        n
    }

    /// Launches `pane` at once, past the gates, spacing and caps (`:restore now`): parked, queued,
    /// retrying and failed jobs qualify. The slot still counts as starting.
    pub fn launch_now(&mut self, pane: PaneId, now_ms: u64) -> Option<Launch> {
        let ok = matches!(
            self.jobs.get(&pane)?.state,
            JobState::Parked | JobState::Queued | JobState::Retrying { .. } | JobState::Failed
        );
        ok.then(|| self.start(pane, now_ms, false))
    }

    /// A program other than the shell is in front on `pane`. Agent quiet-time starts only after this.
    pub fn note_foreground(&mut self, pane: PaneId) {
        if let Some(j) = self.jobs.get_mut(&pane)
            && j.state == JobState::Starting
        {
            j.fg_seen = true;
        }
    }

    /// Output arrived on `pane`. Agent echo while the shell is still in front does not arm the timer.
    pub fn note_output(&mut self, pane: PaneId, now_ms: u64) {
        if let Some(j) = self.jobs.get_mut(&pane)
            && j.state == JobState::Starting
        {
            if j.class == LaunchClass::Agent && !j.fg_seen {
                return;
            }
            j.first_output_ms.get_or_insert(now_ms);
            j.last_output_ms = now_ms;
        }
    }

    /// The launched program reported itself ready: no need to wait for quiet output.
    pub fn note_ready(&mut self, pane: PaneId) {
        if let Some(j) = self.jobs.get_mut(&pane)
            && j.state == JobState::Starting
        {
            j.first_output_ms = Some(0);
            j.last_output_ms = 0;
        }
    }

    /// Back-pressure text was seen on `pane`. Trips the breaker when it is an agent that was
    /// launched within `pressure_window_ms`. Returns whether it tripped.
    pub fn note_pressure(&mut self, pane: PaneId, now_ms: u64) -> bool {
        let window = self.cfg.pressure_window_ms;
        let Some(j) = self.jobs.get_mut(&pane) else { return false };
        let recent = matches!(j.state, JobState::Starting | JobState::Started) && now_ms.saturating_sub(j.launched_ms) <= window;
        if j.class != LaunchClass::Agent || !recent || j.attempts == 0 {
            return false;
        }
        j.pressure_seen = true;
        if now_ms < self.breaker_until_ms {
            return false; // already paused for this wave of 429s
        }
        let pause = BREAKER_BASE_MS.saturating_mul(1u64 << self.breaker_level.min(10)).min(BREAKER_MAX_MS);
        self.breaker_level = self.breaker_level.saturating_add(1);
        self.breaker_until_ms = now_ms + pause;
        self.halved = true;
        true
    }

    /// The command of `pane` ended (`code`, or killed by a signal when `None`). An unclean end
    /// within `fail_window_ms` of the launch schedules a retry or, after three in five minutes,
    /// gives up. Returns the resulting state.
    pub fn note_exit(&mut self, pane: PaneId, clean: bool, now_ms: u64) -> Option<JobState> {
        let window = self.cfg.fail_window_ms;
        let j = self.jobs.get_mut(&pane)?;
        if !matches!(j.state, JobState::Starting | JobState::Started) {
            return Some(j.state);
        }
        if clean || now_ms.saturating_sub(j.launched_ms) > window {
            j.state = JobState::Started;
            return Some(j.state);
        }
        let exit = LastExit { code: if clean { Some(0) } else { Some(1) }, signal: None, at_ms: now_ms };
        j.state = match decide(&SchedConfig::retry_policy(), &mut j.retry, &exit, false) {
            Decision::Restart { delay_ms } => JobState::Retrying { at_ms: now_ms + delay_ms },
            _ => JobState::Failed,
        };
        Some(j.state)
    }

    /// Records the observed resident size of a started command (the memory gate learns from it).
    pub fn observe_rss_mb(&mut self, class: LaunchClass, mb: u64) {
        let e = self.mem_mb.entry(class).or_insert(mb);
        *e = (*e).max(mb);
    }

    fn mem_estimate(&self, class: LaunchClass) -> u64 {
        self.mem_mb.get(&class).copied().unwrap_or_else(|| class.default_mem_mb())
    }

    fn agent_cap(&self) -> usize {
        let cap = self.cfg.agent_concurrency.max(1);
        if self.halved { (cap / 2).max(1) } else { cap }
    }

    fn cap_of(&self, class: LaunchClass) -> usize {
        if class == LaunchClass::Agent { self.agent_cap() } else { self.cfg.budget(class).max_starting }
    }

    fn starting(&self, class: LaunchClass) -> usize {
        self.jobs.values().filter(|j| j.class == class && j.state == JobState::Starting).count()
    }

    fn starting_on(&self, host: &str) -> usize {
        self.jobs.values().filter(|j| j.state == JobState::Starting && j.host.as_deref() == Some(host)).count()
    }

    /// Marks `pane` starting and books the class spacing.
    fn start(&mut self, pane: PaneId, now_ms: u64, honor_spacing: bool) -> Launch {
        self.launch_count += 1;
        let (class, command, attempt) = {
            let j = self.jobs.get_mut(&pane).expect("start of a known job");
            j.state = JobState::Starting;
            j.attempts += 1;
            j.launched_ms = now_ms;
            j.first_output_ms = None;
            j.last_output_ms = now_ms;
            j.fg_seen = false;
            j.pressure_seen = false;
            (j.class, j.spec.command.clone(), j.attempts)
        };
        let b = self.cfg.budget(class);
        let jitter = if b.jitter_ms == 0 {
            0
        } else {
            splitmix64(self.cfg.seed ^ (pane as u64).wrapping_mul(0x1_0000_0001) ^ self.launch_count) % (b.jitter_ms + 1)
        };
        let next = now_ms + b.spacing_ms + jitter;
        let slot = self.next_ok_ms.entry(class).or_insert(0);
        if honor_spacing || next > *slot {
            *slot = next;
        }
        Launch { pane, class, command, attempt }
    }

    /// Moves starting jobs that became ready (or timed out) to `started`; clears the breaker's
    /// halving once an agent launched after the pause came up without back-pressure.
    fn advance(&mut self, now_ms: u64) {
        let (quiet, timeout) = (self.cfg.ready_quiet_ms, self.cfg.ready_timeout_ms);
        let mut clean_agent = false;
        for j in self.jobs.values_mut().filter(|j| j.state == JobState::Starting) {
            let ready = j.first_output_ms.is_some() && now_ms.saturating_sub(j.last_output_ms) >= quiet;
            let timed_out = now_ms.saturating_sub(j.launched_ms) >= timeout;
            if ready || timed_out {
                j.state = JobState::Started;
                clean_agent |= j.class == LaunchClass::Agent && !j.pressure_seen && j.launched_ms >= self.breaker_until_ms;
            }
        }
        if clean_agent && self.halved && now_ms >= self.breaker_until_ms {
            self.halved = false;
            self.breaker_level = 0;
        }
        for j in self.jobs.values_mut() {
            if let JobState::Retrying { at_ms } = j.state
                && now_ms >= at_ms
            {
                j.state = JobState::Queued;
            }
        }
    }

    /// Launch order of the queued jobs: focused session, focused pane, visible, recency, pane id.
    fn order(&self, inp: &Inputs) -> Vec<PaneId> {
        let mut q: Vec<&Job> = self.jobs.values().filter(|j| j.state == JobState::Queued).collect();
        q.sort_by_key(|j| {
            (
                j.spec.session != inp.focused_session,
                inp.focused_pane != Some(j.spec.pane),
                !j.spec.visible,
                j.spec.recency,
                j.spec.pane,
            )
        });
        q.iter().map(|j| j.spec.pane).collect()
    }

    /// The jobs that may be launched now, already marked `starting`. Call on every tick.
    pub fn poll(&mut self, inp: &Inputs) -> Vec<Launch> {
        self.poll_paced(inp, || true)
    }

    /// Like [`Self::poll`], but asks `try_slot` before starting each job. Stops early when no
    /// slot is available so remaining jobs stay queued with zero attempts consumed.
    pub fn poll_paced(&mut self, inp: &Inputs, mut try_slot: impl FnMut() -> bool) -> Vec<Launch> {
        self.advance(inp.now_ms);
        if self.paused {
            return Vec::new();
        }
        let focused_busy = self.jobs.values().any(|j| {
            j.spec.session == inp.focused_session
                && matches!(j.state, JobState::Queued | JobState::Retrying { .. } | JobState::Starting)
        });
        let mut out = Vec::new();
        for pane in self.order(inp) {
            let (class, host, session_ok) = {
                let j = &self.jobs[&pane];
                let other = j.spec.session != inp.focused_session;
                let ok = !other
                    || match self.cfg.background {
                        Background::OnFocus => false,
                        Background::Trickle => !focused_busy,
                    };
                (j.class, j.host.clone(), ok)
            };
            if !session_ok || self.held.contains(&pane) {
                continue;
            }
            if self.starting(class) >= self.cap_of(class) || inp.now_ms < self.next_ok_ms.get(&class).copied().unwrap_or(0) {
                continue;
            }
            if class == LaunchClass::Agent && inp.now_ms < self.breaker_until_ms {
                continue;
            }
            if class == LaunchClass::Ssh && host.as_deref().is_some_and(|h| self.starting_on(h) >= SSH_PER_HOST) {
                continue;
            }
            if inp.load_per_core.is_some_and(|l| l >= self.cfg.load_ceiling) {
                continue;
            }
            if inp.mem_available_mb.is_some_and(|m| m < 2 * self.mem_estimate(class)) {
                continue;
            }
            if !try_slot() {
                break;
            }
            out.push(self.start(pane, inp.now_ms, true));
        }
        out
    }

    /// Counters for `:restore status` and the pane tiles.
    pub fn summary(&self) -> Summary {
        let mut s = Summary { paused: self.paused, agent_halved: self.halved, ..Summary::default() };
        for j in self.jobs.values() {
            match j.state {
                JobState::Queued => s.queued += 1,
                JobState::Retrying { .. } => s.retrying += 1,
                JobState::Starting => s.starting += 1,
                JobState::Started => s.started += 1,
                JobState::Parked => s.parked += 1,
                JobState::Failed => s.failed += 1,
            }
        }
        s.breaker_until_ms = (self.breaker_until_ms > 0).then_some(self.breaker_until_ms);
        s
    }

    /// Every job, with its queue position, for `:restore status`.
    pub fn status(&self, inp: &Inputs) -> Vec<JobStatus> {
        let order = self.order(inp);
        self.jobs
            .values()
            .map(|j| JobStatus {
                pane: j.spec.pane,
                session: j.spec.session.clone(),
                class: j.class,
                state: j.state,
                command: j.spec.command.clone(),
                attempts: j.attempts,
                position: order.iter().position(|p| *p == j.spec.pane).map(|i| i + 1),
            })
            .collect()
    }
}

#[cfg(test)]
#[path = "restore_sched_tests.rs"]
mod tests;
