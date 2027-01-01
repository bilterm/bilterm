//! `bilterm integration install|uninstall|status [agent]` (R4): adds a session-start hook to an
//! agent CLI's own configuration, so it can tell bilterm which conversation a pane is in.
//!
//! Only ever run on request. Install is idempotent and merges into what is there; uninstall
//! removes only entries naming [`SCRIPT`]. Other tools' hooks are never touched.

mod files;
pub mod hook;
mod json;

use std::path::{Path, PathBuf};

use json::Node;

/// File name of the hook script; a config entry is ours when its command names it.
pub const SCRIPT: &str = "bilterm-agent-state.sh";
/// Line identifying a script bilterm wrote.
const MARKER: &str = "# installed by `bilterm integration install`";

/// Agents with a hook integration (`agy` is also accepted as `antigravity-cli`).
pub const AGENTS: &[&str] = &["claude", "codex", "grok", "agy"];

/// Where the agents keep their configuration.
#[derive(Clone, Debug)]
pub struct Dirs {
    pub claude: PathBuf,
    pub codex: PathBuf,
    pub grok: PathBuf,
    /// `~/.gemini/config` (Antigravity CLI hooks).
    pub gemini: PathBuf,
    /// The bilterm binary the hook script runs.
    pub bin: PathBuf,
}

impl Dirs {
    pub fn under(home: &Path, bin: PathBuf) -> Self {
        Self {
            claude: home.join(".claude"),
            codex: home.join(".codex"),
            grok: home.join(".grok"),
            gemini: home.join(".gemini").join("config"),
            bin,
        }
    }

    /// From the environment (`HOME`, `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `GROK_HOME`): set one to
    /// install into that profile.
    pub fn from_env() -> Result<Self, String> {
        let home = crate::wm::agent_ident::home_dir().ok_or("HOME is not set to an absolute path")?;
        let bin = std::env::current_exe().map_err(|e| format!("cannot locate the bilterm binary: {e}"))?;
        let mut d = Self::under(&home, bin);
        let absolute = |k: &str| std::env::var_os(k).map(PathBuf::from).filter(|p| p.is_absolute());
        d.claude = absolute("CLAUDE_CONFIG_DIR").unwrap_or(d.claude);
        d.codex = absolute("CODEX_HOME").unwrap_or(d.codex);
        d.grok = absolute("GROK_HOME").unwrap_or(d.grok);
        Ok(d)
    }
}

/// Files of one agent's integration.
struct Target {
    /// The agent's configuration directory (its presence means the agent is in use).
    root: PathBuf,
    config: PathBuf,
    script: PathBuf,
}

fn target(agent: &str, d: &Dirs) -> Target {
    let (root, config, script_dir) = match agent {
        "claude" => (&d.claude, d.claude.join("settings.json"), d.claude.join("hooks")),
        "codex" => (&d.codex, d.codex.join("hooks.json"), d.codex.clone()),
        // A file of our own: grok reads every JSON file in its hooks directory.
        "grok" => (&d.grok, d.grok.join("hooks").join("bilterm.json"), d.grok.join("hooks")),
        _ => (&d.gemini, d.gemini.join("hooks.json"), d.gemini.join("hooks")),
    };
    Target { root: root.clone(), config, script: script_dir.join(SCRIPT) }
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The hook script: leaves at once outside bilterm, never fails the agent, and hands the hook's
/// JSON (stdin) to the binary, so no value from it passes through the shell.
fn script_text(agent: &str, bin: &Path) -> String {
    // Antigravity expects a JSON object on stdout.
    let reply = if agent == "agy" { "printf '{}\\n'\n" } else { "" };
    format!(
        "#!/bin/sh\n{MARKER}; `bilterm integration uninstall` removes it.\n\
         if [ -n \"${{BILTERM_SOCKET:-}}\" ] && [ -n \"${{BILTERM_PANE_ID:-}}\" ]; then\n\
         \x20 bin={}\n\
         \x20 [ -x \"$bin\" ] || bin=bilterm\n\
         \x20 \"$bin\" integration hook {agent} >/dev/null 2>&1 || :\n\
         else\n\
         \x20 cat >/dev/null 2>&1 || :\n\
         fi\n\
         {reply}exit 0\n",
        sh_quote(&bin.to_string_lossy()),
    )
}

fn command_for(t: &Target) -> String {
    format!("sh {}", sh_quote(&t.script.to_string_lossy()))
}

/// `{"type":"command","command":...,"timeout":10}`.
fn command_entry(command: &str) -> Node {
    Node::object([("type", Node::String("command".into())), ("command", Node::String(command.into())), ("timeout", Node::Number(10.into()))])
}

fn is_ours(entry: &Node) -> bool {
    entry.get("command").and_then(Node::as_str).is_some_and(|c| c.contains(SCRIPT))
}

/// Removes our command entries from a list of entries, or of `{"hooks": [...]}` groups (dropping
/// a group only when removing ours emptied it). Returns whether anything was removed.
fn strip_list(list: &mut Vec<Node>) -> bool {
    let mut removed = false;
    list.retain_mut(|item| {
        if is_ours(item) {
            removed = true;
            return false;
        }
        if let Node::Object(m) = item
            && let Some((_, Node::Array(inner))) = m.iter_mut().find(|(k, _)| k == "hooks")
        {
            let before = inner.len();
            inner.retain(|e| !is_ours(e));
            if inner.len() != before {
                removed = true;
                return !inner.is_empty();
            }
        }
        true
    });
    removed
}

/// Removes our entries from every event of an `{event: [...]}` object, and events that emptied.
fn strip_events(events: &mut Node) -> bool {
    let Node::Object(m) = events else { return false };
    let mut removed = false;
    m.retain_mut(|(_, v)| match v {
        Node::Array(list) => {
            let ours = strip_list(list);
            removed |= ours;
            !(ours && list.is_empty())
        }
        _ => true,
    });
    removed
}

/// The object holding the events: `hooks` (claude, codex, grok) or our named hook set (agy).
fn events_key(agent: &str) -> &'static str {
    if agent == "agy" { "bilterm" } else { "hooks" }
}

fn event_name(agent: &str) -> &'static str {
    if agent == "agy" { "PreInvocation" } else { "SessionStart" }
}

/// `config` without our entries (and without the containers that only held them).
fn without_ours(agent: &str, config: &Node) -> Node {
    let mut out = config.clone();
    let key = events_key(agent);
    let mut emptied = false;
    if let Some(events) = out.get(key).cloned() {
        let mut events = events;
        if strip_events(&mut events) {
            emptied = events == Node::Object(Vec::new());
            if let Some(slot) = out.entry(key, Node::Null) {
                *slot = events;
            }
        }
    }
    if emptied {
        out.remove(key);
    }
    out
}

/// Whether `config` holds exactly the entry we would install.
fn has_entry(agent: &str, config: &Node, command: &str) -> bool {
    let Some(Node::Array(list)) = config.get(events_key(agent)).and_then(|e| e.get(event_name(agent))) else { return false };
    list.iter().any(|item| {
        let inner = match item.get("hooks") {
            Some(Node::Array(a)) => a.as_slice(),
            _ => std::slice::from_ref(item),
        };
        inner.iter().any(|e| e.get("command").and_then(Node::as_str) == Some(command))
    })
}

/// `config` with our entry added (replacing a stale one of ours).
fn with_ours(agent: &str, config: &Node, command: &str) -> Result<Node, String> {
    if has_entry(agent, config, command) {
        return Ok(config.clone());
    }
    let mut out = without_ours(agent, config);
    let entry = command_entry(command);
    let entry = if agent == "agy" { entry } else { Node::object([("hooks", Node::Array(vec![entry]))]) };
    let list = out
        .entry(events_key(agent), Node::Object(Vec::new()))
        .and_then(|e| e.entry(event_name(agent), Node::Array(Vec::new())));
    match list {
        Some(Node::Array(list)) => list.push(entry),
        _ => return Err("unexpected layout: not editing it".to_string()),
    }
    Ok(out)
}

fn load(path: &Path) -> Result<Option<Node>, String> {
    let at = |e: String| format!("{}: {e} (left unchanged)", path.display());
    files::read(path)
        .map_err(|e| at(e.to_string()))?
        .map(|t| match Node::parse(&t) {
            Ok(n @ Node::Object(_)) => Ok(n),
            Ok(_) => Err(at("not a JSON object".to_string())),
            Err(e) => Err(at(format!("not valid JSON: {e}"))),
        })
        .transpose()
}

fn save(path: &Path, text: &str, mode: u32, backup: bool) -> Result<(), String> {
    files::write(path, text, mode, backup).map_err(|e| format!("{}: {e}", path.display()))
}

/// `true` when the script file is one bilterm wrote.
fn is_our_script(path: &Path) -> bool {
    files::read(path).ok().flatten().is_some_and(|t| t.contains(MARKER))
}

fn install(agent: &str, d: &Dirs) -> Result<String, String> {
    let t = target(agent, d);
    let old = load(&t.config)?;
    let empty = Node::Object(Vec::new());
    let command = command_for(&t);
    let new = with_ours(agent, old.as_ref().unwrap_or(&empty), &command).map_err(|e| format!("{}: {e}", t.config.display()))?;
    let script = script_text(agent, &d.bin);
    let script_current = files::read(&t.script).ok().flatten().as_deref() == Some(script.as_str());
    if !script_current {
        if t.script.exists() && !is_our_script(&t.script) {
            return Err(format!("{}: exists and is not a bilterm script (left unchanged)", t.script.display()));
        }
        save(&t.script, &script, 0o700, false)?;
    }
    let changed = old.as_ref() != Some(&new);
    if changed {
        save(&t.config, &new.to_pretty()?, 0o600, true)?;
    }
    let state = if changed || !script_current { "installed" } else { "already installed" };
    let note = if agent == "codex" {
        " (codex runs it only with `hooks = true` under [features] in config.toml, and asks you to trust it)"
    } else {
        ""
    };
    Ok(format!("{agent}: {state} in {}{note}", t.config.display()))
}

fn uninstall(agent: &str, d: &Dirs) -> Result<String, String> {
    let t = target(agent, d);
    let mut removed = false;
    if let Some(old) = load(&t.config)? {
        let new = without_ours(agent, &old);
        if new != old {
            removed = true;
            if agent == "grok" && new == Node::Object(Vec::new()) {
                std::fs::remove_file(&t.config).map_err(|e| format!("{}: {e}", t.config.display()))?;
            } else {
                save(&t.config, &new.to_pretty()?, 0o600, true)?;
            }
        }
    }
    if is_our_script(&t.script) {
        removed = true;
        std::fs::remove_file(&t.script).map_err(|e| format!("{}: {e}", t.script.display()))?;
    }
    Ok(format!("{agent}: {}", if removed { "removed" } else { "not installed" }))
}

fn status(agent: &str, d: &Dirs) -> Result<String, String> {
    let t = target(agent, d);
    if !t.root.is_dir() {
        return Ok(format!("{agent}: not installed (no {})", t.root.display()));
    }
    let entry = load(&t.config)?.is_some_and(|c| has_entry(agent, &c, &command_for(&t)));
    let current = files::read(&t.script).ok().flatten().is_some_and(|s| s == script_text(agent, &d.bin));
    let state = match (entry, is_our_script(&t.script)) {
        (true, true) if current => "current",
        (true, true) => "outdated (run install again)",
        (false, false) => "not installed",
        _ => "incomplete (run install again)",
    };
    Ok(format!("{agent}: {state} ({})", t.config.display()))
}

pub const USAGE: &str = "Usage: bilterm integration install|uninstall|status [claude|codex|grok|agy|antigravity-cli]\n\
Adds (or removes) a session-start hook in the agent's own configuration so bilterm can resume the exact conversation.\n\
Without an agent: install covers every agent whose configuration directory exists.";

/// Runs `integration <args>` against `d`. Returns the text to print and the exit code.
pub fn run(args: &[String], d: &Dirs) -> (String, i32) {
    let (verb, agent) = match args {
        [v] => (v.as_str(), None),
        [v, a] => (v.as_str(), Some(if a == "antigravity-cli" { "agy" } else { a.as_str() })),
        _ => return (USAGE.to_string(), 2),
    };
    if !matches!(verb, "install" | "uninstall" | "status") {
        return (USAGE.to_string(), 2);
    }
    if agent.is_some_and(|a| !AGENTS.contains(&a)) {
        return (format!("unknown agent\n{USAGE}"), 2);
    }
    if cfg!(windows) && verb == "install" {
        return ("bilterm: hook integration needs a POSIX shell; not supported on Windows".to_string(), 1);
    }
    let mut lines = Vec::new();
    let mut code = 0;
    for a in AGENTS.iter().copied().filter(|a| agent.is_none_or(|w| w == *a)) {
        let result = match verb {
            "install" if agent.is_none() && !target(a, d).root.is_dir() => Ok(format!("{a}: skipped (not set up here)")),
            "install" => install(a, d),
            "uninstall" => uninstall(a, d),
            _ => status(a, d),
        };
        lines.push(result.unwrap_or_else(|e| {
            code = 1;
            format!("{a}: error: {e}")
        }));
    }
    (lines.join("\n"), code)
}

#[cfg(all(test, unix))]
mod tests;
