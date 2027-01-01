//! Which conversation an agent pane is in (R2): the session id, and where it came from.
//!
//! Sources, best first (a lower one never overrides a higher one, [`IdSource`] orders them):
//! 1. `Hook`: the agent reports its own id (R4, not read here);
//! 2. `Pidfile`: `~/.claude/sessions/<pid>.json` (`sessionId`) and `~/.grok/active_sessions.json`
//!    (`session_id`, `pid`), matched by the foreground pid; the directory is the one of that
//!    process's own profile (`agent_profile`);
//! 3. `Argv`: `--conversation <id>` / `-r <id>` (agy), `--resume <id>` (cursor-agent, grok, claude);
//! 4. `Scrape`: newest conversation file (R4, not here).
//!
//! Everything read is untrusted: files are size-capped, must be regular files, parsed as JSON
//! only, and an id is accepted only if [`valid_id`] (a strict charset and length). An entry whose
//! pid or process start time does not match the foreground process is ignored (pid reuse).
//! The parsers are pure; [`identify`] is the thin reader around them.

use std::io::Read;
use std::path::Path;

use crate::wm::agent_profile::{self, EnvRead};
use crate::wm::fg_probe::Foreground;
use crate::pane::SavedAgent;

/// Largest pidfile / registry read.
pub const FILE_CAP: u64 = 64 * 1024;
/// Entries examined in a registry array.
const MAX_ENTRIES: usize = 256;
/// Id length bounds (a UUID is 36).
const ID_MIN: usize = 8;
const ID_MAX: usize = 64;

pub use crate::pane::IdSource;

/// A session id and its source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ident {
    pub session_id: String,
    pub source: IdSource,
}

/// Picks the stronger of an existing and a fresh identification (`Hook` beats `Pidfile` beats
/// `Argv` beats `Scrape`); on a tie the fresh one wins, since an agent may switch conversation
/// (`/resume`) while it runs.
pub fn stronger(old: Option<Ident>, fresh: Option<Ident>) -> Option<Ident> {
    match (old, fresh) {
        (Some(o), Some(f)) => Some(if o.source < f.source { o } else { f }),
        (o, f) => o.or(f),
    }
}

/// Strict id check: 8-64 ASCII alphanumerics, `-` or `_`, starting with an alphanumeric.
pub fn valid_id(s: &str) -> bool {
    (ID_MIN..=ID_MAX).contains(&s.len())
        && s.starts_with(|c: char| c.is_ascii_alphanumeric())
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn num(v: &serde_json::Value) -> Option<u64> {
    match v {
        serde_json::Value::Number(n) => n.as_u64(),
        serde_json::Value::String(s) if s.len() <= 20 => s.parse().ok(),
        _ => None,
    }
}

/// Both starts must be known and equal. A pidfile without a start, or a foreground process
/// whose start was not observed, is not a match.
fn start_matches(file_start: Option<u64>, fg_start: Option<u64>) -> bool {
    match (file_start, fg_start) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// claude: the text of `~/.claude/sessions/<pid>.json`. `pid` is the foreground pid the file was
/// found by, `fg_start` its start time (Linux ticks; not enforced elsewhere, see [`identify`]).
pub fn parse_claude_pidfile(text: &str, pid: u32, fg_start: Option<u64>) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    if let Some(p) = v.get("pid")
        && num(p) != Some(u64::from(pid))
    {
        return None;
    }
    if !start_matches(v.get("procStart").and_then(num), fg_start) {
        return None;
    }
    let id = v.get("sessionId")?.as_str()?;
    valid_id(id).then(|| id.to_string())
}

/// grok: the text of `~/.grok/active_sessions.json` (an array of `{session_id, pid, pid_start,
/// cwd}`). The entry with the foreground pid whose `pid_start` fits; several entries for the
/// same pid are ambiguous and yield nothing.
pub fn parse_grok_active(text: &str, pid: u32, fg_start: Option<u64>) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    let mut found: Option<String> = None;
    for e in v.as_array()?.iter().take(MAX_ENTRIES) {
        if e.get("pid").and_then(num) != Some(u64::from(pid)) || !start_matches(e.get("pid_start").and_then(num), fg_start) {
            continue;
        }
        let id = e.get("session_id").and_then(|s| s.as_str()).filter(|s| valid_id(s))?;
        if found.as_deref().is_some_and(|f| f != id) {
            return None;
        }
        found = Some(id.to_string());
    }
    found
}

fn canonical_agent(agent: &str) -> &str {
    crate::wm::agent_registry::by_program(agent).map_or(agent, |s| s.id)
}

/// The id named by a resume flag in `args`. agy: `--conversation`, `--resume`, `-r`; pi / opencode: `--session`; the rest: `--resume`.
/// Both `--flag id` and `--flag=id` forms. The last valid occurrence wins.
pub fn id_from_argv(agent: &str, args: &[String]) -> Option<String> {
    let agent = canonical_agent(agent);
    if agent == "codex" {
        return codex_resume_id(args);
    }
    let flags: &[&str] = match agent {
        "agy" => &["--conversation", "--resume", "-r"],
        "cursor-agent" | "grok" | "claude" => &["--resume", "-r"],
        // pi: `--session <id>` / `--session-id <id>`; opencode: `--session <id>` / `-s <id>`.
        "pi" => &["--session", "--session-id"],
        "opencode" => &["--session", "-s"],
        _ => return None,
    };
    let mut out = None;
    for (i, a) in args.iter().enumerate() {
        let value = match a.split_once('=') {
            Some((f, v)) if flags.contains(&f) => Some(v),
            _ if flags.contains(&a.as_str()) => args.get(i + 1).map(String::as_str),
            _ => None,
        };
        if let Some(v) = value
            && valid_id(v)
        {
            out = Some(v.to_string());
        }
    }
    out
}

/// codex names its conversation as a subcommand: `codex [flags] resume <id>` (also `r`). `resume --last` and `resume --all` name no id.
fn codex_resume_id(args: &[String]) -> Option<String> {
    let at = args.iter().position(|a| matches!(a.as_str(), "resume" | "r"))?;
    args.get(at + 1).filter(|a| valid_id(a)).cloned()
}

/// Reads at most [`FILE_CAP`] bytes of a regular file as text.
fn read_capped(path: &Path) -> Option<String> {
    let f = std::fs::File::open(path).ok()?;
    if !f.metadata().ok()?.is_file() {
        return None;
    }
    let mut buf = Vec::new();
    f.take(FILE_CAP + 1).read_to_end(&mut buf).ok()?;
    (buf.len() as u64 <= FILE_CAP).then(|| String::from_utf8_lossy(&buf).into_owned())
}

/// The pidfile is looked up in the state directory of that very process, so two profiles never mix.
fn pidfile_id(agent: &str, pid: u32, start: Option<u64>, home: &Path, env: EnvRead<'_>) -> Option<String> {
    if !matches!(agent, "claude" | "grok") {
        return None;
    }
    let dir = agent_profile::state_dir(agent, pid, home, env)?;
    if agent == "claude" {
        read_capped(&dir.join("sessions").join(format!("{pid}.json"))).and_then(|t| parse_claude_pidfile(&t, pid, start))
    } else {
        read_capped(&dir.join("active_sessions.json")).and_then(|t| parse_grok_active(&t, pid, start))
    }
}

/// An id, with the start time and pid of the process it was read for.
type Found = (String, Option<u64>, u32);

/// Returns the single unambiguous match from `candidates`, or `None` when empty or when two
/// different session ids match.
fn unique_match(candidates: impl Iterator<Item = Found>) -> Option<Found> {
    let mut found: Option<Found> = None;
    for c in candidates {
        if let Some(prev) = &found
            && prev.0 != c.0
        {
            return None;
        }
        found = Some(c);
    }
    found
}

fn identify_with_start(agent: &str, fg: &Foreground, home: &Path, env: EnvRead<'_>) -> Option<(Ident, Option<u64>, u32)> {
    if fg.shell {
        return None;
    }
    let agent = canonical_agent(agent);
    let pid = fg.pid?;
    let start = fg.start;
    if let Some(session_id) = pidfile_id(agent, pid, start, home, env) {
        return Some((Ident { session_id, source: IdSource::Pidfile }, start, pid));
    }
    if let Some((session_id, m_start, m_pid)) = unique_match(fg.members.iter().filter_map(|m| pidfile_id(agent, m.pid, m.start, home, env).map(|id| (id, m.start, m.pid)))) {
        return Some((Ident { session_id, source: IdSource::Pidfile }, m_start, m_pid));
    }
    if let Some(session_id) = id_from_argv(agent, &fg.args) {
        return Some((Ident { session_id, source: IdSource::Argv }, start, pid));
    }
    let member_argv = fg.members.iter().filter(|m| m.names.iter().any(|n| canonical_agent(n) == agent)).filter_map(|m| id_from_argv(agent, &m.args).map(|id| (id, m.start, m.pid)));
    unique_match(member_argv).map(|(session_id, m_start, m_pid)| (Ident { session_id, source: IdSource::Argv }, m_start, m_pid))
}

fn unique_agent_member_start(agent: &str, fg: &Foreground) -> Option<u64> {
    if crate::wm::agent_registry::by_program(&fg.process).is_some_and(|s| s.id == canonical_agent(agent)) {
        return None;
    }
    let agent = canonical_agent(agent);
    let mut found: Option<Option<u64>> = None;
    for m in &fg.members {
        if m.names.iter().any(|n| crate::wm::agent_registry::by_program(n).is_some_and(|s| s.id == agent)) {
            if found.is_some() {
                return None;
            }
            found = Some(m.start);
        }
    }
    found.flatten()
}

/// Identifies the conversation of `agent` running as the foreground process `fg`, with agent
/// state under `home`. Pidfile first (group leader, then unambiguous process-group member), then
/// argv (leader, then matching member). `None` when nothing trustworthy is found.
///
/// The process start in the pidfile must equal the matched process's `start`. A file that records
/// no start is ignored (a reused pid would otherwise look like the same process).
pub fn identify(agent: &str, fg: &Foreground, home: &Path) -> Option<Ident> {
    identify_with_start(agent, fg, home, &agent_profile::read_config_dir).map(|(ident, _, _)| ident)
}

/// Builds the identity stored in the checkpoint for a pane running `agent`: a fresh
/// identification merged with the previous one by [`stronger`]. A previous id is dropped when
/// the foreground process changed (a restarted agent is another conversation) and nothing fresh
/// names it, or when the profile changed; while the shell is momentarily in front the previous
/// id and profile are kept.
pub fn capture(agent: &str, fg: &Foreground, typed: Option<&str>, prev: Option<&SavedAgent>, home: &Path, now_unix: u64) -> SavedAgent {
    capture_with(agent, fg, typed, prev, home, now_unix, &agent_profile::read_config_dir)
}

/// [`capture`] with the process-environment reader injected (tests).
pub fn capture_with(agent: &str, fg: &Foreground, typed: Option<&str>, prev: Option<&SavedAgent>, home: &Path, now_unix: u64, env: EnvRead<'_>) -> SavedAgent {
    let canonical = canonical_agent(agent);
    let (fresh, fresh_start, fresh_pid) = match identify_with_start(agent, fg, home, env) {
        Some((ident, start, pid)) => (Some(ident), start, Some(pid)),
        None => (None, None, None),
    };
    let proc_start = fresh_start.or_else(|| unique_agent_member_start(agent, fg)).or(fg.start);
    let same_proc = fg.shell || prev.is_none_or(|p| p.fg_pid_start.is_none() || proc_start.is_none() || p.fg_pid_start == proc_start);
    let prev_here = prev.filter(|p| p.agent == agent && same_proc);
    // `None`: not observable now (shell in front, unreadable environment).
    let seen = if fg.shell {
        None
    } else {
        fresh_pid.or_else(|| agent_profile::agent_pid(canonical, fg)).and_then(|pid| agent_profile::profile_of(canonical, pid, home, env))
    };
    let profile = seen.clone().unwrap_or_else(|| prev_here.and_then(|p| p.profile.clone()));
    let old = prev_here
        .filter(|p| p.profile == profile)
        .and_then(|p| p.session_id.clone().filter(|id| valid_id(id)).map(|session_id| Ident { session_id, source: p.id_source }));
    let best = stronger(old, fresh);
    let line = typed
        .map(|t| agent_profile::unalias(t, canonical, profile.as_ref()))
        .filter(|l| crate::wm::agent_registry::by_program(&crate::wm::restore_sched::program_of(l)).is_some_and(|s| s.id == canonical));
    SavedAgent {
        agent: agent.to_string(),
        session_id: best.as_ref().map(|i| i.session_id.clone()),
        id_source: best.map_or(IdSource::None, |i| i.source),
        resume_flags: match line {
            Some(l) => crate::wm::agent_resume::resume_flags(agent, &l),
            None => prev_here.map(|p| p.resume_flags.clone()).unwrap_or_default(),
        },
        fg_pid_start: if fg.shell { prev.and_then(|p| p.fg_pid_start) } else { proc_start },
        observed_at: now_unix,
        profile,
    }
}

/// Home directory holding the agents' state (`HOME`, else `USERPROFILE`).
pub fn home_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(Into::into).filter(|p: &std::path::PathBuf| p.is_absolute())
}

#[cfg(test)]
#[path = "agent_ident_tests.rs"]
mod tests;
