//! Journal-backed crash recovery for the session host (thin-client plan PR 8).
//!
//! While the host runs it flushes a bounded snapshot of its workspace (layout, panes, cwd,
//! titles, a screen tail per pane) to `<state>/journals/host-<name>.journal.toml`
//! (`$XDG_STATE_HOME/bilterm` or `~/.local/state/bilterm`). The runtime directory is deleted on
//! logout, so a journal left there is adopted once into the state directory. A clean end
//! (`:quit --end`, SIGTERM, live hand-off) discards it, so a journal that is still there when a
//! host starts means the previous host died. The supervisor restarts the host and
//! [`HostJournalStore::recover`] rebuilds the workspace with FRESH shells; the old processes are gone.
//!
//! Everything is bounded (the file is untrusted input on read) and written with
//! `secure_fs` (`0700` dir, `0600` atomic durable files with a `.bak`).

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::session::SavedWorkspaceSession;
use super::WindowManager;
use crate::secure_fs;

/// Journal file schema version.
pub const HOST_JOURNAL_VERSION: u32 = 1;
/// How often a changed workspace is flushed.
pub const HOST_JOURNAL_INTERVAL: Duration = Duration::from_secs(3);
/// A journal bigger than this is never written (scrollback is dropped first).
pub const MAX_JOURNAL_BYTES: usize = 4 << 20;
/// A journal file bigger than this is refused on read.
pub const MAX_JOURNAL_READ_BYTES: u64 = 8 << 20;
/// Most windows a journal may describe.
pub const MAX_JOURNAL_PANES: usize = 256;
/// Screen-tail lines kept per pane.
pub const MAX_TAIL_LINES: usize = 400;
/// Longest kept line / history entry / prompt text, in bytes.
pub const MAX_LINE_BYTES: usize = 1024;
/// Command-history entries kept per pane.
pub const MAX_HISTORY_ENTRIES: usize = 100;
/// Highest pane id accepted from a journal (ids come from untrusted input).
const MAX_PANE_ID: usize = 1 << 20;

/// On-disk journal: the active session as the project's session snapshot format.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostJournal {
    pub version: u32,
    pub saved_at_epoch_secs: u64,
    pub host_name: String,
    pub session: SavedWorkspaceSession,
    /// The other sessions the host holds (live or still waiting), restored when focused.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub others: Vec<SavedWorkspaceSession>,
}

fn clip(s: &mut String, max: usize) {
    if s.len() > max {
        let mut n = max;
        while !s.is_char_boundary(n) {
            n -= 1;
        }
        s.truncate(n);
    }
}

impl HostJournal {
    /// What decides whether the file needs rewriting (everything but the timestamp).
    fn body(&self) -> Result<String, toml::ser::Error> {
        let mut body = toml::to_string(&self.session)?;
        for s in &self.others {
            body.push_str(&toml::to_string(s)?);
        }
        Ok(body)
    }

    /// Applies every size bound in place (used on write and again on untrusted read).
    pub fn bound(&mut self, keep_tails: bool) {
        for p in std::iter::once(&mut self.session).chain(&mut self.others).flat_map(|s| &mut s.panes) {
            let skip = p.scrollback_lines.len().saturating_sub(if keep_tails { MAX_TAIL_LINES } else { 0 });
            p.scrollback_lines.drain(..skip);
            p.scrollback_lines.iter_mut().for_each(|l| clip(l, MAX_LINE_BYTES));
            let skip = p.history.len().saturating_sub(if keep_tails { MAX_HISTORY_ENTRIES } else { 0 });
            p.history.drain(..skip);
            p.history.iter_mut().for_each(|l| clip(l, MAX_LINE_BYTES));
            let skip = p.api_history.len().saturating_sub(if keep_tails { MAX_HISTORY_ENTRIES } else { 0 });
            p.api_history.drain(..skip);
            p.api_history.iter_mut().for_each(|l| clip(l, MAX_LINE_BYTES));
            p.yank_history.clear();
            p.api_yank_history.clear();
            clip(&mut p.prompt_input, MAX_LINE_BYTES * 4);
            clip(&mut p.title, MAX_LINE_BYTES);
            clip(&mut p.cwd, 4096);
        }
    }

    /// Rejects journals that cannot be restored safely (count, ids, schema).
    pub fn validate(&self) -> Result<(), String> {
        if self.version > HOST_JOURNAL_VERSION {
            return Err(format!("journal schema v{} is newer than v{HOST_JOURNAL_VERSION}", self.version));
        }
        let n = &self.session.name;
        if n.is_empty() || n.len() > 64 || !n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')) {
            return Err("journal session name is not a plain name".into());
        }
        let panes = &self.session.panes;
        if panes.len() > MAX_JOURNAL_PANES {
            return Err(format!("journal lists {} windows (max {MAX_JOURNAL_PANES})", panes.len()));
        }
        let mut seen = std::collections::BTreeSet::new();
        for p in panes {
            if p.id == 0 || p.id > MAX_PANE_ID || !seen.insert(p.id) {
                return Err(format!("journal has an invalid or duplicate window id {}", p.id));
            }
        }
        Ok(())
    }
}

/// What [`HostJournalStore::recover`] found.
#[derive(Debug, PartialEq, Eq)]
pub enum Recovery {
    /// No journal: a normal fresh start.
    Fresh,
    /// The workspace was rebuilt from the journal (fresh shells; `agents` panes had a known agent
    /// that the restore wave relaunches).
    Restored { panes: usize, saved_at_epoch_secs: u64, from_backup: bool, stopped: bool, agents: usize },
    /// A journal existed but could not (or must not) be used; the host starts fresh.
    Unusable(String),
}

impl Recovery {
    /// Loud one-line notice for the status line, when there is something to say.
    pub fn notice(&self) -> Option<String> {
        match self {
            Self::Fresh => None,
            Self::Restored { panes, from_backup, stopped, agents, .. } => Some(format!(
                "{} - shells are fresh{}, layout and scrollback restored ({panes} window(s){})",
                if *stopped { "host started again after a stop" } else { "host restarted after a crash" },
                if *agents > 0 { format!("; {agents} agent(s) will be resumed") } else { String::new() },
                if *from_backup { ", from the backup journal" } else { "" }
            )),
            Self::Unusable(why) => Some(format!("host restarted after a crash - shells are fresh, journal not restored ({why})")),
        }
    }
}

/// The host's journal file and flush bookkeeping.
pub struct HostJournalStore {
    path: PathBuf,
    restoring: PathBuf,
    host_name: String,
    interval: Duration,
    last_flush: Option<Instant>,
    last_hash: Option<u64>,
    /// `crate::pane::submit_sequence()` as of the last [`Self::tick`].
    last_submit_seq: Option<u64>,
    /// While finalizing: the journal being replaced.
    final_of: Option<Option<SavedWorkspaceSession>>,
    /// A journal still in the runtime directory, read once and then removed.
    legacy: Option<PathBuf>,
}

impl HostJournalStore {
    /// Journal for host `name` under `dir/journals` (created `0700`).
    pub fn open(dir: &Path, name: &str) -> io::Result<Self> {
        secure_fs::validate_plain_file_name(name).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        let journals = secure_fs::private_dir_in(dir, "journals")?;
        Ok(Self::at(journals.join(format!("host-{name}.journal.toml")), name))
    }

    /// State directory that survives logout: `$XDG_STATE_HOME/bilterm`, else
    /// `~/.local/state/bilterm`.
    pub fn durable_state_root() -> io::Result<PathBuf> {
        if let Some(state) = std::env::var_os("XDG_STATE_HOME") {
            let p = PathBuf::from(&state);
            if p.is_absolute() {
                return secure_fs::private_dir_in(&p, "bilterm");
            }
        }
        if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            let home = PathBuf::from(home);
            if home.is_absolute() {
                return secure_fs::private_dir_in(&home.join(".local").join("state"), "bilterm");
            }
        }
        Err(io::Error::new(io::ErrorKind::NotFound, "no durable state directory"))
    }

    /// Journal under `state_dir`. A copy still in `runtime_dir` (deleted on logout) is read once.
    pub fn open_durable(state_dir: &Path, runtime_dir: &Path, name: &str) -> io::Result<Self> {
        let mut store = Self::open(state_dir, name)?;
        let old = runtime_dir.join("journals").join(format!("host-{name}.journal.toml"));
        if old != store.path {
            let have_new = store.path.exists() || secure_fs::backup_path(&store.path).exists();
            let have_old = old.exists() || secure_fs::backup_path(&old).exists();
            if !have_new && have_old {
                store.legacy = Some(old);
            }
        }
        Ok(store)
    }

    fn at(path: PathBuf, name: &str) -> Self {
        let mut r = path.clone().into_os_string();
        r.push(".restoring");
        Self {
            path,
            restoring: PathBuf::from(r),
            host_name: name.to_string(),
            interval: HOST_JOURNAL_INTERVAL,
            last_flush: None,
            last_hash: None,
            last_submit_seq: None,
            final_of: None,
            legacy: None,
        }
    }

    /// Overrides the flush spacing (tests).
    pub fn with_interval(mut self, interval: Duration) -> Self {
        self.interval = interval;
        self
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The final journal of a host stopped by a signal (R5): written before its children are
    /// signalled and kept, so the next start of this host restores it. `false` = nothing to keep
    /// (a transient `kept-*` holder, or every terminal already ended).
    pub fn finalize(&mut self, wm: &WindowManager) -> bool {
        if self.host_name.starts_with(crate::daemon::auto_reattach::KEPT_PREFIX) || (wm.all_panes_exited() && !wm.is_session_empty()) {
            return false;
        }
        let previous = self.load().ok().map(|(j, _)| j.session);
        self.final_of = Some(previous);
        self.last_hash = None;
        let written = self.flush_now(wm);
        self.final_of = None;
        written
    }

    /// Removes every journal file: the host ended on purpose, nothing is to be recovered.
    pub fn discard(&self) {
        let mut paths = vec![self.path.clone(), secure_fs::backup_path(&self.path), self.restoring.clone()];
        if let Some(old) = &self.legacy {
            paths.push(old.clone());
            paths.push(secure_fs::backup_path(old));
        }
        for p in paths {
            let _ = std::fs::remove_file(p);
        }
    }

    fn read_bounded(path: &Path) -> io::Result<String> {
        let f = std::fs::File::open(path)?;
        if f.metadata()?.len() > MAX_JOURNAL_READ_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "journal file too large"));
        }
        let mut s = String::new();
        f.take(MAX_JOURNAL_READ_BYTES + 1).read_to_string(&mut s)?;
        Ok(s)
    }

    /// Loads the newest usable journal (primary, else `.bak`), without touching the files.
    pub fn load(&self) -> Result<(HostJournal, bool), String> {
        let parse = |t: &str| toml::from_str::<HostJournal>(t).map_err(|e| e.to_string()).and_then(|j| j.validate().map(|()| j));
        let mut candidates = vec![self.path.clone(), secure_fs::backup_path(&self.path)];
        if let Some(old) = &self.legacy {
            candidates.push(old.clone());
            candidates.push(secure_fs::backup_path(old));
        }
        let mut first_err = None;
        for (i, path) in candidates.iter().enumerate() {
            match Self::read_bounded(path).map_err(|e| e.to_string()).and_then(|t| parse(&t)) {
                Ok(j) => return Ok((j, i != 0)),
                Err(e) if first_err.is_none() => first_err = Some(e),
                Err(_) => {}
            }
        }
        Err(first_err.unwrap_or_else(|| "no journal".into()))
    }

    /// Start-up recovery. A leftover journal means the previous host died. The primary file is
    /// moved aside to `.restoring` before it is applied, so a journal that itself crashes the
    /// host is never retried (the next start finds only the marker and starts fresh).
    pub fn recover(&mut self, wm: &mut WindowManager) -> Recovery {
        let legacy_files = self.legacy.as_ref().is_some_and(|p| p.exists() || secure_fs::backup_path(p).exists());
        let has_files = self.path.exists() || secure_fs::backup_path(&self.path).exists() || legacy_files;
        if self.restoring.exists() {
            self.discard();
            tracing::warn!("host journal crashed the host during restore; discarded");
            return Recovery::Unusable("it crashed the host while restoring".into());
        }
        if !has_files {
            return Recovery::Fresh;
        }
        let loaded = self.load();
        // Mark the attempt before applying anything.
        if self.path.exists() {
            let _ = std::fs::rename(&self.path, &self.restoring);
        } else {
            let _ = std::fs::write(&self.restoring, b"");
        }
        let rec = match loaded {
            Err(e) => {
                tracing::warn!(error = %e, "host journal unusable");
                Recovery::Unusable(e)
            }
            Ok((mut j, from_backup)) => {
                j.bound(true);
                let stopped = j.session.quit_reason.is_some();
                let agents = j.session.panes.iter().filter(|p| p.agent.as_ref().is_some_and(|a| !a.agent.is_empty())).count();
                let panes = wm.restore_host_journal(&j.session);
                wm.restore_adopt_pending(std::mem::take(&mut j.others));
                tracing::info!(panes, from_backup, "restored workspace from host journal");
                Recovery::Restored { panes, saved_at_epoch_secs: j.saved_at_epoch_secs, from_backup, stopped, agents }
            }
        };
        self.discard();
        if matches!(rec, Recovery::Restored { .. }) {
            self.flush_now(wm);
        }
        rec
    }

    /// Host-tick entry: flushes at once when a command was submitted since the last tick (so the
    /// submitted prompt draft never outlives the submit in the journal; a crash right after
    /// `cc` + Enter must not restore "cc"), otherwise on the interval. True when a write happened.
    pub fn tick(&mut self, wm: &WindowManager, now: Instant) -> bool {
        let seq = crate::pane::submit_sequence();
        let submitted = self.last_submit_seq.is_some_and(|s| s != seq);
        self.last_submit_seq = Some(seq);
        if submitted {
            self.last_flush = Some(now);
            return self.flush_inner(wm);
        }
        self.flush_if_due(wm, now)
    }

    /// Flushes when the interval elapsed and the workspace changed. True when a write happened.
    pub fn flush_if_due(&mut self, wm: &WindowManager, now: Instant) -> bool {
        if self.last_flush.is_some_and(|t| now.saturating_duration_since(t) < self.interval) {
            return false;
        }
        self.last_flush = Some(now);
        self.flush_inner(wm)
    }

    /// Flushes now if the workspace changed since the last write.
    pub fn flush_now(&mut self, wm: &WindowManager) -> bool {
        self.last_flush = Some(Instant::now());
        self.flush_inner(wm)
    }

    fn flush_inner(&mut self, wm: &WindowManager) -> bool {
        let mut journal = wm.host_journal_snapshot(&self.host_name);
        if let Some(previous) = &self.final_of {
            wm.mark_clean_quit(&mut journal.session, previous.as_ref());
            journal.others.iter_mut().for_each(|s| {
                s.mid_wave = false;
                s.quit_reason = journal.session.quit_reason.clone();
            });
        }
        journal.bound(true);
        let mut body = match journal.body() {
            Ok(b) => b,
            Err(e) => {
                tracing::warn!(error = %e, "host journal serialize failed");
                return false;
            }
        };
        if body.len() > MAX_JOURNAL_BYTES {
            journal.bound(false);
            body = journal.body().unwrap_or_default();
            if body.len() > MAX_JOURNAL_BYTES {
                tracing::warn!(bytes = body.len(), "host journal over the size cap even without tails; not written");
                return false;
            }
        }
        let mut h = DefaultHasher::new();
        body.hash(&mut h);
        let hash = h.finish();
        if self.last_hash == Some(hash) {
            return false;
        }
        journal.saved_at_epoch_secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let text = match toml::to_string(&journal) {
            Ok(t) => t,
            Err(_) => return false,
        };
        match secure_fs::write_private_file_durable(&self.path, text.as_bytes()) {
            Ok(()) => {
                self.last_hash = Some(hash);
                true
            }
            Err(e) => {
                tracing::warn!(error = %e, "host journal write failed");
                false
            }
        }
    }
}

impl WindowManager {
    /// Bounded snapshot of the active session for the host journal.
    pub fn host_journal_snapshot(&self, host_name: &str) -> HostJournal {
        let name = if self.config.history_session.trim().is_empty() { "default" } else { self.config.history_session.trim() };
        HostJournal {
            version: HOST_JOURNAL_VERSION,
            saved_at_epoch_secs: 0,
            host_name: host_name.to_string(),
            session: self.snapshot_session(name),
            others: self.other_live_sessions(),
        }
    }

    /// Rebuilds the workspace from a journal session: layout, cwd, titles and screen tails come
    /// back, every shell is a fresh process. Returns the window count.
    pub fn restore_host_journal(&mut self, saved: &SavedWorkspaceSession) -> usize {
        self.config.history_session = saved.name.clone();
        self.config.active_layout_profile = saved.name.clone();
        if saved.mid_wave {
            self.restore_safe_mode_next();
        }
        let n = self.apply_saved_session_snapshot(saved);
        self.client_detached = false;
        self.daemon_state.session_panes.insert(saved.name.clone(), n);
        n
    }

    /// Shows `note` on the active window's status line (host crash-recovery notice).
    pub fn set_host_notice(&mut self, note: String) {
        self.active_pane_mut().set_status_message(Some(note));
    }
}

#[cfg(test)]
#[path = "host_journal_tests.rs"]
mod tests;
