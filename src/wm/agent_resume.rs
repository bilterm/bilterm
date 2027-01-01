//! Resume command lines for agent CLIs (R2): the typed command plus an exact session id become
//! the argv that reopens that conversation.
//!
//! Pure and table-tested. The typed line is rebuilt, not replayed: the continue / resume /
//! conversation flags and any prompt argument are dropped (a prompt would be sent again), the
//! other flags (`--model X`, `--mode accept-edits`) are kept, and the agent's own resume form is
//! appended. Without an id there is no safe guess, so the caller parks the pane.
//!
//! Flag tables come from each CLI's `--help` (docs/plans/session-restore-resume.md section 2).
//! `gemini` is deliberately absent: its `--resume` takes an index or `latest`, not an id.

use crate::wm::agent_ident::valid_id;

/// How an agent spells "resume this conversation".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    /// `<prog> <flags> --resume <id>`
    ResumeFlag,
    /// `<prog> <flags> --conversation <id>`
    ConversationFlag,
    /// `<prog> <flags> resume <id>`
    Subcommand,
    /// `<prog> <flags> --session <id>`
    SessionFlag,
}

struct Adapter {
    id: &'static str,
    form: Form,
    /// Flags that take a value, which stays attached to its flag.
    value_flags: &'static [&'static str],
    /// Value flags that swallow every following non-flag word.
    variadic: &'static [&'static str],
    /// Print / one-shot flags: such a line cannot be resumed interactively.
    oneshot: &'static [&'static str],
    /// Words that start a different command (`claude mcp add`), never a prompt.
    subcommands: &'static [&'static str],
}

const ADAPTERS: &[Adapter] = &[
    Adapter {
        id: "claude",
        form: Form::ResumeFlag,
        value_flags: &[
            "--model", "--permission-mode", "--effort", "--settings", "--name", "-n", "--agent", "--agents", "--system-prompt",
            "--append-system-prompt", "--output-format", "--input-format", "--max-turns", "--session-id", "--setting-sources",
            "--fallback-model", "--plugin-dir", "--ide-dir", "--mcp-debug",
        ],
        variadic: &["--add-dir", "--allowedTools", "--allowed-tools", "--disallowedTools", "--disallowed-tools", "--mcp-config", "--tools"],
        oneshot: &["-p", "--print"],
        subcommands: &["mcp", "config", "update", "doctor", "install", "migrate-installer", "setup-token", "plugin", "agents", "auth"],
    },
    Adapter {
        id: "agy",
        form: Form::ConversationFlag,
        value_flags: &[
            "--model", "-m", "--mode", "--workspace", "-w", "--profile", "--config", "-C", "--cwd", "--agent", "--effort", "--project",
            "--settings", "--add-dir", "--log-file", "--json-schema", "--hub-port", "--output-format", "--input-format",
            "--print-timeout",
        ],
        variadic: &[],
        oneshot: &["-p", "--print", "--prompt"],
        subcommands: &[
            "login", "logout", "update", "mcp", "config", "doctor", "install", "acp", "agent", "agents", "agentview", "changelog",
            "conversations", "help", "mic-serve", "models", "plugin", "plugins", "remote-control", "server", "usage",
        ],
    },
    Adapter {
        id: "cursor-agent",
        form: Form::ResumeFlag,
        value_flags: &["--model", "-m", "--workspace", "--output-format", "--api-key", "-H", "--header", "--sandbox"],
        variadic: &[],
        oneshot: &["-p", "--print"],
        subcommands: &["login", "logout", "status", "update", "mcp", "ls", "install-shell-integration", "about", "agent", "create-chat"],
    },
    Adapter {
        id: "grok",
        form: Form::ResumeFlag,
        value_flags: &["--model", "-m", "--mode", "--cwd", "-d", "--directory", "--effort", "--permission-mode"],
        variadic: &[],
        oneshot: &["-p", "--print", "--prompt"],
        subcommands: &["login", "logout", "update", "mcp", "config", "doctor", "build", "sessions", "models"],
    },
    Adapter {
        id: "pi",
        form: Form::SessionFlag,
        value_flags: &[
            "--provider", "--model", "--api-key", "--system-prompt", "--append-system-prompt", "--mode", "--session-dir", "--name", "-n",
            "--models", "--tools", "-t", "--exclude-tools", "-xt", "--thinking", "--extension", "-e", "--skill", "--prompt-template",
            "--theme", "--use-theme",
        ],
        variadic: &[],
        oneshot: &["-p", "--print", "--export", "--list-models"],
        subcommands: &["install", "remove", "uninstall", "update", "list", "config", "auth"],
    },
    Adapter {
        id: "opencode",
        form: Form::SessionFlag,
        value_flags: &["--model", "-m", "--agent", "--port", "--hostname", "--log-level", "--mdns-domain"],
        variadic: &[],
        oneshot: &["--prompt"],
        subcommands: &[
            "run", "serve", "web", "auth", "upgrade", "uninstall", "models", "export", "import", "stats", "github", "agent", "mcp",
            "session", "attach", "acp", "completion", "debug",
        ],
    },
    Adapter {
        id: "codex",
        form: Form::Subcommand,
        value_flags: &["--model", "-m", "--profile", "-p", "--sandbox", "-s", "--ask-for-approval", "-a", "--cd", "-C", "--config", "-c", "--image", "-i", "--oss-provider"],
        variadic: &[],
        oneshot: &[],
        subcommands: &["exec", "e", "login", "logout", "mcp", "proto", "completion", "apply", "cloud", "review", "app", "features", "sandbox", "debug"],
    },
];

fn adapter(agent: &str) -> Option<&'static Adapter> {
    ADAPTERS.iter().find(|a| a.id == agent).or_else(|| {
        let canonical = crate::wm::agent_registry::by_program(agent)?.id;
        ADAPTERS.iter().find(|a| a.id == canonical)
    })
}

/// Agents this module can resume.
pub fn supports(agent: &str) -> bool {
    adapter(agent).is_some()
}

/// Splits a typed line into words the way a POSIX shell would for quotes and backslashes.
/// `None` for an unterminated quote or any shell metacharacter outside quotes (pipes,
/// redirects, `;`, `&`, `$`, backticks, globs) -- such a line is not a plain command.
pub(crate) fn split_words(line: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut has = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {
                if has {
                    words.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            '\'' => {
                has = true;
                loop {
                    match chars.next()? {
                        '\'' => break,
                        ch => cur.push(ch),
                    }
                }
            }
            '"' => {
                has = true;
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => match chars.next()? {
                            e @ ('"' | '\\' | '$' | '`') => cur.push(e),
                            other => {
                                cur.push('\\');
                                cur.push(other);
                            }
                        },
                        '$' | '`' => return None,
                        ch => cur.push(ch),
                    }
                }
            }
            '\\' => {
                has = true;
                cur.push(chars.next()?);
            }
            '|' | ';' | '&' | '<' | '>' | '`' | '$' | '(' | ')' | '*' | '?' | '[' | '{' | '#' | '!' => return None,
            ch => {
                has = true;
                cur.push(ch);
            }
        }
    }
    if has {
        words.push(cur);
    }
    Some(words)
}

/// Shell-quotes one word: bare when safe, else single-quoted with `'` escaped.
pub fn quote(word: &str) -> String {
    if let Some(rest) = word.strip_prefix("~/") {
        return format!("~/{}", quote(rest));
    }
    let safe = !word.is_empty() && word.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | ':' | ',' | '=' | '@' | '%' | '+'));
    if safe { word.to_string() } else { format!("'{}'", word.replace('\'', "'\\''")) }
}

/// A typed command taken apart: leading `VAR=value` words, the program word, and the rest.
struct Parsed {
    prefix: Vec<String>,
    program: String,
    kept: Vec<String>,
    /// The typed line asked for a one-shot run or another subcommand.
    unresumable: bool,
}

fn is_env_assign(w: &str) -> bool {
    w.split_once('=').is_some_and(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !k.starts_with(|c: char| c.is_ascii_digit()))
}

const WRAPPERS: &[&str] = &["env", "command", "exec", "nohup", "time", "sudo", "doas", "nice"];

fn word_base(word: &str) -> String {
    let base = word.rsplit(['/', '\\']).next().unwrap_or(word);
    base.strip_suffix(".exe").unwrap_or(base).to_ascii_lowercase()
}

fn parse(a: &Adapter, typed: &str) -> Option<Parsed> {
    let words = split_words(typed.trim())?;
    let mut it = words.into_iter().peekable();
    let mut prefix = Vec::new();
    while it.peek().is_some_and(|w| is_env_assign(w)) {
        prefix.push(it.next()?);
    }
    // Wrappers (`env`, `exec`, `sudo`) are not the agent. A following dash-word is the wrapper's
    // flag; a following plain word that is not the agent (`sudo -u user claude`) cannot be rebuilt.
    let program = loop {
        let w = it.next()?;
        if is_env_assign(&w) {
            prefix.push(w);
            continue;
        }
        let base = word_base(&w);
        if WRAPPERS.contains(&base.as_str()) {
            while it.peek().is_some_and(|n| n.starts_with('-')) {
                it.next();
            }
            continue;
        }
        let known = crate::wm::agent_registry::by_program(&base);
        if base == a.id || known.is_some_and(|k| k.id == a.id) {
            break w;
        }
        return None;
    };
    let mut kept: Vec<String> = Vec::new();
    let mut unresumable = false;
    let mut first_positional = true;
    while let Some(w) = it.next() {
        let (flag, inline) = match w.split_once('=') {
            Some((f, _)) if f.starts_with('-') => (f, true),
            _ => (w.as_str(), false),
        };
        if a.oneshot.contains(&flag) && a.id != "codex" {
            unresumable = true;
        }
        // Flags that pick or continue a conversation: dropped with their value.
        if matches!(flag, "-c" | "--continue") && a.id != "codex" {
            continue;
        }
        let session_flag = matches!(a.form, Form::SessionFlag) && matches!(flag, "--session" | "--session-id" | "--fork" | "-s");
        if matches!(flag, "-r" | "--resume" | "--conversation") || session_flag {
            if !inline && it.peek().is_some_and(|n| !n.starts_with('-')) {
                it.next();
            }
            continue;
        }
        // agy `-i` / `--prompt-interactive` carries the first prompt: dropped with its value, as a
        // prompt would be sent again.
        if a.id == "agy" && matches!(flag, "-i" | "--prompt-interactive") {
            if !inline && it.peek().is_some_and(|n| !n.starts_with('-')) {
                it.next();
            }
            continue;
        }
        if a.id == "claude" && flag == "--session-id" {
            // Would force a fixed id on a resumed conversation.
            if !inline {
                it.next();
            }
            continue;
        }
        if flag.starts_with('-') {
            kept.push(w.clone());
            if !inline && a.value_flags.contains(&flag) {
                if let Some(v) = it.next() {
                    kept.push(v);
                }
            } else if !inline && a.variadic.contains(&flag) {
                while it.peek().is_some_and(|n| !n.starts_with('-')) {
                    kept.extend(it.next());
                }
            }
            continue;
        }
        // A positional word: a subcommand, `codex resume`, or a prompt (dropped).
        if first_positional {
            first_positional = false;
            if a.id == "codex" && matches!(w.as_str(), "resume" | "r") {
                // `codex resume --last` / `codex resume <old id>`: replaced by our own id.
                continue;
            }
            if a.subcommands.contains(&w.as_str()) {
                unresumable = true;
            }
        }
    }
    if a.id == "codex" {
        kept.retain(|k| k != "--last" && k != "--all");
    }
    Some(Parsed { prefix, program, kept, unresumable })
}

/// The user flags worth keeping on a resume (`--model X`, `--mode accept-edits`), as typed.
/// Empty for an unknown agent or a line that cannot be resumed.
pub fn resume_flags(agent: &str, typed: &str) -> Vec<String> {
    let Some(a) = adapter(agent) else { return Vec::new() };
    match parse(a, typed) {
        Some(p) if !p.unresumable => p.kept,
        _ => Vec::new(),
    }
}

/// The command line that resumes conversation `id` of `agent`, rebuilt from the `typed` line.
/// `None` when the agent has no adapter, the id is not a plain identifier, or the line is not a
/// plain interactive launch (one-shot `-p`, another subcommand, shell metacharacters).
pub fn resume_command(agent: &str, typed: &str, id: &str) -> Option<String> {
    resume_command_in(agent, typed, id, None)
}

/// [`resume_command`] in a profile: `env` is the directory variable and its value, which
/// replaces any assignment of it in the typed line.
pub fn resume_command_in(agent: &str, typed: &str, id: &str, env: Option<(&str, &str)>) -> Option<String> {
    let a = adapter(agent)?;
    if !valid_id(id) {
        return None;
    }
    let mut out = rebuild(a, typed, env)?;
    match a.form {
        Form::ResumeFlag => out.extend(["--resume".to_string(), id.to_string()]),
        Form::ConversationFlag => out.extend(["--conversation".to_string(), id.to_string()]),
        Form::Subcommand => out.extend(["resume".to_string(), id.to_string()]),
        Form::SessionFlag => out.extend(["--session".to_string(), id.to_string()]),
    }
    Some(out.join(" "))
}

/// The `typed` launch rebuilt with `env` set, without any conversation flag or prompt.
pub fn launch_command_in(agent: &str, typed: &str, env: (&str, &str)) -> Option<String> {
    rebuild(adapter(agent)?, typed, Some(env)).map(|w| w.join(" "))
}

/// Quoted words of the rebuilt launch: assignments, program, kept flags.
fn rebuild(a: &Adapter, typed: &str, env: Option<(&str, &str)>) -> Option<Vec<String>> {
    let p = parse(a, typed)?;
    if p.unresumable || p.program.is_empty() {
        return None;
    }
    let replaced = |w: &str| env.is_some_and(|(var, _)| w.split_once('=').is_some_and(|(k, _)| k == var));
    let mut out: Vec<String> = env.map(|(k, v)| format!("{k}={}", quote(v))).into_iter().collect();
    out.extend(p.prefix.iter().filter(|w| !replaced(w)).map(|w| quote_assign(w)));
    out.push(quote(&p.program));
    out.extend(p.kept.iter().map(|w| quote(w)));
    Some(out)
}

/// Quotes the value part of `VAR=value`.
fn quote_assign(w: &str) -> String {
    match w.split_once('=') {
        Some((k, v)) => format!("{k}={}", quote(v)),
        None => quote(w),
    }
}

#[cfg(test)]
#[path = "agent_resume_tests.rs"]
mod tests;
