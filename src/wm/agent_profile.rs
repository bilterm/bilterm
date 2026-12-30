//! Agent profiles: which configuration directory (that is, which account) an agent runs with.
//!
//! Aliases such as `claude-ultra` set `CLAUDE_CONFIG_DIR` and run `claude`, so the directory is
//! only visible in the agent process's own environment. That environment holds secrets: the only
//! thing ever read out of it is the one directory variable listed in [`var_of`], chosen by agent
//! id (a caller cannot ask for another name), and nothing else is stored, logged or shown.
//!
//! Sources: `/proc/<pid>/environ` (Linux), `KERN_PROCARGS2` (macOS). Elsewhere (Windows, remote
//! panes) the profile is unknown and an agent is treated as using its default directory.

use std::path::{Path, PathBuf};

use crate::pane::SavedProfile;
use crate::wm::fg_probe::Foreground;

/// Longest configuration directory accepted.
const DIR_CAP: usize = 512;
/// Longest profile display name.
const NAME_CAP: usize = 32;
/// Largest process environment read.
#[cfg(target_os = "linux")]
const ENVIRON_CAP: u64 = 256 * 1024;

/// Reads the configuration directory of `agent` from process `pid`: `None` = the environment
/// could not be read, `Some(None)` = read, and the variable is not set.
pub type EnvRead<'a> = &'a dyn Fn(u32, &str) -> Option<Option<String>>;

/// The one directory variable of each agent that may be read. `agy` has none.
pub fn var_of(agent: &str) -> Option<&'static str> {
    match agent {
        "claude" => Some("CLAUDE_CONFIG_DIR"),
        "codex" => Some("CODEX_HOME"),
        "grok" => Some("GROK_HOME"),
        "opencode" => Some("OPENCODE_CONFIG_DIR"),
        "pi" => Some("PI_CODING_AGENT_DIR"),
        _ => None,
    }
}

/// Where the agent keeps its state when the variable is unset.
pub fn default_dir(agent: &str, home: &Path) -> Option<PathBuf> {
    match agent {
        "claude" => Some(home.join(".claude")),
        "codex" => Some(home.join(".codex")),
        "grok" => Some(home.join(".grok")),
        "opencode" => Some(home.join(".config").join("opencode")),
        "pi" => Some(home.join(".pi").join("agent")),
        _ => None,
    }
}

/// Absolute, bounded, and free of control characters.
pub fn valid_dir(dir: &str) -> bool {
    dir.len() <= DIR_CAP && Path::new(dir).is_absolute() && !dir.chars().any(char::is_control)
}

/// `.claude-ultra` -> `claude-ultra`; `None` for the default directory.
pub fn profile_name(agent: &str, dir: &str, home: &Path) -> Option<String> {
    let path = Path::new(dir);
    if default_dir(agent, home).is_some_and(|d| d == path) {
        return None;
    }
    let mut base = path.file_name()?.to_str()?;
    // pi's directory is `<profile>/agent`.
    if base == "agent" {
        base = path.parent()?.file_name()?.to_str()?;
    }
    let name: String = base
        .trim_start_matches('.')
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .take(NAME_CAP)
        .collect();
    (!name.is_empty()).then_some(name)
}

/// A saved profile that can be used: the agent has a variable and the directory is valid (a
/// checkpoint is a file, so it is checked again).
pub fn usable<'a>(agent: &str, profile: Option<&'a SavedProfile>) -> Option<&'a SavedProfile> {
    profile.filter(|p| var_of(agent).is_some() && valid_dir(&p.dir))
}

/// The name shown for a saved profile.
pub fn shown_name(agent: &str, profile: Option<&SavedProfile>) -> Option<String> {
    usable(agent, profile)?.name.as_deref().map(|n| crate::vt::sanitize_display(n, NAME_CAP)).filter(|n| !n.is_empty())
}

/// The profile of process `pid`. `None` = unknown, `Some(None)` = the agent's default.
pub fn profile_of(agent: &str, pid: u32, home: &Path, env: EnvRead<'_>) -> Option<Option<SavedProfile>> {
    var_of(agent)?;
    let Some(dir) = env(pid, agent)? else { return Some(None) };
    if !valid_dir(&dir) {
        return None;
    }
    Some(Some(SavedProfile { name: profile_name(agent, &dir, home), dir }))
}

/// The state directory of process `pid`. A set but unusable variable yields `None` rather than
/// the default directory: two profiles must never mix.
pub fn state_dir(agent: &str, pid: u32, home: &Path, env: EnvRead<'_>) -> Option<PathBuf> {
    match var_of(agent).and_then(|_| env(pid, agent)) {
        Some(Some(dir)) => valid_dir(&dir).then(|| PathBuf::from(dir)),
        _ => default_dir(agent, home),
    }
}

/// The process of the foreground group that is the agent: the leader when it is, else the first
/// member named after it, else the leader.
pub fn agent_pid(agent: &str, fg: &Foreground) -> Option<u32> {
    let is_agent = |word: &str| crate::wm::agent_registry::by_program(crate::wm::pane_names::head_word(word)).is_some_and(|s| s.id == agent);
    if is_agent(&fg.process) || fg.args.first().is_some_and(|a| is_agent(a)) {
        return fg.pid;
    }
    fg.members.iter().find(|m| m.names.iter().take(2).any(|n| is_agent(n))).map(|m| m.pid).or(fg.pid)
}

/// Whether the program typed in `typed` is the alias that selected `profile` (`claude-ultra`).
pub fn is_alias(typed: &str, profile: Option<&SavedProfile>) -> bool {
    let program = crate::wm::restore_sched::program_of(typed);
    crate::wm::agent_registry::by_program(&program).is_none()
        && profile.and_then(|p| p.name.as_deref()).is_some_and(|n| n.eq_ignore_ascii_case(&program))
}

/// `typed` with the alias word replaced by the agent's program name; otherwise unchanged.
pub fn unalias(typed: &str, agent: &str, profile: Option<&SavedProfile>) -> String {
    let name = profile.and_then(|p| p.name.as_deref()).filter(|_| is_alias(typed, profile));
    if let Some(name) = name
        && let Some(word) = typed.split_whitespace().find(|w| w.eq_ignore_ascii_case(name))
    {
        let at = word.as_ptr() as usize - typed.as_ptr() as usize;
        return format!("{}{agent}{}", &typed[..at], &typed[at + word.len()..]);
    }
    typed.to_string()
}

/// `line` run in `profile`: unchanged without one. A line that already sets the variable is
/// rebuilt, since its own assignment would win over one put in front.
pub fn with_env(agent: &str, line: &str, profile: Option<&SavedProfile>) -> String {
    let Some((var, p)) = var_of(agent).zip(usable(agent, profile)) else { return line.to_string() };
    let assigns = line.split_whitespace().any(|w| w.split_once('=').is_some_and(|(k, _)| k == var));
    if assigns {
        return crate::wm::agent_resume::launch_command_in(agent, line, (var, &p.dir)).unwrap_or_else(|| line.to_string());
    }
    format!("{var}={} {line}", crate::wm::agent_resume::quote(&p.dir))
}

/// The value of `var` in NUL-separated `NAME=value` entries. An entry without its terminator
/// (cut at the read cap) is ignored.
fn env_value(environ: &[u8], var: &str) -> Option<String> {
    environ.split_inclusive(|b| *b == 0).find_map(|e| {
        let value = e.strip_suffix(&[0])?.strip_prefix(var.as_bytes())?.strip_prefix(b"=")?;
        std::str::from_utf8(value).ok().map(str::to_string)
    })
}

/// The environment part of a `KERN_PROCARGS2` buffer: after `argc`, the exec path, its padding
/// and `argc` arguments.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn procargs2_environ(buf: &[u8]) -> Option<&[u8]> {
    let argc = usize::try_from(i32::from_ne_bytes(buf.get(..4)?.try_into().ok()?)).ok()?;
    let rest = &buf[4..];
    let mut cur = rest.iter().position(|b| *b == 0)?;
    while rest.get(cur) == Some(&0) {
        cur += 1;
    }
    for _ in 0..argc {
        cur += rest.get(cur..)?.iter().position(|b| *b == 0)? + 1;
    }
    rest.get(cur..)
}

/// [`EnvRead`] of a live process.
#[cfg(target_os = "linux")]
pub fn read_config_dir(pid: u32, agent: &str) -> Option<Option<String>> {
    use std::io::Read;
    let var = var_of(agent)?;
    let mut buf = Vec::new();
    std::fs::File::open(format!("/proc/{pid}/environ")).ok()?.take(ENVIRON_CAP + 1).read_to_end(&mut buf).ok()?;
    match env_value(&buf, var) {
        // Not found in a cut environment: unknown, not unset.
        None if buf.len() as u64 > ENVIRON_CAP => None,
        found => Some(found),
    }
}

/// [`EnvRead`] of a live process.
#[cfg(target_os = "macos")]
pub fn read_config_dir(pid: u32, agent: &str) -> Option<Option<String>> {
    let var = var_of(agent)?;
    let buf = crate::wm::fg_probe::procargs_raw(libc::c_int::try_from(pid).ok()?)?;
    Some(env_value(procargs2_environ(&buf)?, var))
}

/// No process environment on this platform.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn read_config_dir(_pid: u32, _agent: &str) -> Option<Option<String>> {
    None
}

#[cfg(test)]
#[path = "agent_profile_tests.rs"]
mod tests;
