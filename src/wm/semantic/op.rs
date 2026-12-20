//! `SemOp`: the one vocabulary every surface lowers to (`Action::Semantic`, UNI-R01).
//!
//! Colon (`:sem resolve|explain @x`, `:go @x`), CLI (`bilterm sem ...`), RPC (`sem.resolve`) and
//! MCP (`bilterm_sem_resolve`) all build the same op through [`SemOp::new`], so a phrase is
//! trimmed, stripped of one leading `@` and capped identically everywhere.
//!
//! Policy (plan, "Ambiguity policy"): focus may proceed on an `Ambiguous` outcome (and says so),
//! but an *acting* command (send text, close, kill) must refuse `Ambiguous` and list the candidates.
//! S2 has no acting command, so `Go` is the only op that moves anything.

use super::{MAX_QUERY_BYTES, normalize::truncate_bytes};

/// Structured attribute filters for [`SemOp::ResolveExt`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SemFilter {
    pub tool: Option<String>,
    pub state: Option<String>,
    pub session: Option<String>,
    pub cwd: Option<String>,
    pub cmd: Option<String>,
    pub hist: Option<String>,
    pub daemon: Option<String>,
}

impl SemFilter {
    /// True when no structured filter field is set.
    pub fn is_empty(&self) -> bool {
        self.tool.is_none()
            && self.state.is_none()
            && self.session.is_none()
            && self.cwd.is_none()
            && self.cmd.is_none()
            && self.hist.is_none()
            && self.daemon.is_none()
    }
}

/// Source-scope and filter options for [`SemOp::ResolveExt`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemOptions {
    pub include_parked: bool,
    pub include_daemons: bool,
    pub include_all_history: bool,
    pub filter: SemFilter,
}

impl Default for SemOptions {
    fn default() -> Self {
        Self {
            include_parked: true,
            include_daemons: true,
            include_all_history: true,
            filter: SemFilter::default(),
        }
    }
}

/// What to do with a semantic phrase.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SemOp {
    /// Ranked targets, read-only.
    Resolve(String),
    /// Like `Resolve`, plus the normalised query tokens and the facts each hit was matched on.
    Explain(String),
    /// Focus the top hit (`Unique`, or `Ambiguous` with a status-line note naming the choice).
    Go(String),
    /// Extended semantic op with haystack source-scope toggles and structured filters.
    ResolveExt {
        mode: String,
        phrase: String,
        opts: Box<SemOptions>,
    },
    /// `:alias NAME|clear`: set or clear the alias of one pane (`pane` None = the active pane).
    /// `name` None clears. Validated by `alias::validate_alias` before anything is stored.
    Alias { name: Option<String>, pane: Option<usize> },
}

fn push_flag(out: &mut String, flag: &str, value: &str) {
    out.push(' ');
    out.push_str(flag);
    out.push(' ');
    if value.is_empty()
        || value
            .chars()
            .any(|c| c.is_whitespace() || c == '"' || c == '\\')
    {
        out.push('"');
        for c in value.chars() {
            if c == '"' || c == '\\' {
                out.push('\\');
            }
            out.push(c);
        }
        out.push('"');
    } else {
        out.push_str(value);
    }
}

/// The phrase without its `@`: trimmed, one leading `@` removed, capped at [`MAX_QUERY_BYTES`].
pub fn clean_phrase(raw: &str) -> Result<String, String> {
    let t = raw.trim();
    let t = t.strip_prefix('@').unwrap_or(t).trim();
    if t.is_empty() {
        return Err("missing phrase (for example @build or @claude bilterm)".to_string());
    }
    Ok(truncate_bytes(t, MAX_QUERY_BYTES).to_string())
}

impl SemOp {
    /// `mode` is `resolve`, `explain` or `go`.
    pub fn new(mode: &str, phrase: &str) -> Result<Self, String> {
        let p = clean_phrase(phrase)?;
        match mode {
            "resolve" => Ok(Self::Resolve(p)),
            "explain" => Ok(Self::Explain(p)),
            "go" => Ok(Self::Go(p)),
            other => Err(format!("unknown mode '{other}' (resolve, explain or go)")),
        }
    }

    /// The `:colon` text that parses back to this op.
    pub fn colon_form(&self) -> String {
        match self {
            Self::Resolve(p) => format!(":sem resolve @{p}"),
            Self::Explain(p) => format!(":sem explain @{p}"),
            Self::Go(p) => format!(":go @{p}"),
            Self::ResolveExt { mode, phrase, opts } => {
                let mut s = if phrase.is_empty() {
                    format!(":sem {mode}")
                } else {
                    format!(":sem {mode} @{phrase}")
                };
                if !opts.include_parked {
                    s.push_str(" --no-parked");
                }
                if !opts.include_daemons {
                    s.push_str(" --no-daemons");
                }
                if !opts.include_all_history {
                    s.push_str(" --no-all-history");
                }
                if let Some(v) = &opts.filter.tool {
                    push_flag(&mut s, "--tool", v);
                }
                if let Some(v) = &opts.filter.state {
                    push_flag(&mut s, "--state", v);
                }
                if let Some(v) = &opts.filter.session {
                    push_flag(&mut s, "--session", v);
                }
                if let Some(v) = &opts.filter.cwd {
                    push_flag(&mut s, "--cwd", v);
                }
                if let Some(v) = &opts.filter.cmd {
                    push_flag(&mut s, "--cmd", v);
                }
                if let Some(v) = &opts.filter.hist {
                    push_flag(&mut s, "--hist", v);
                }
                if let Some(v) = &opts.filter.daemon {
                    push_flag(&mut s, "--daemon", v);
                }
                s
            }
            Self::Alias { name, pane } => {
                let n = name.as_deref().unwrap_or("clear");
                match pane {
                    Some(id) => format!(":alias {n} --pane {id}"),
                    None => format!(":alias {n}"),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_ext_colon_form_and_defaults() {
        let def = SemOptions::default();
        assert!(def.include_parked && def.include_daemons && def.include_all_history);
        assert!(def.filter.is_empty());

        let op = SemOp::ResolveExt {
            mode: "resolve".to_string(),
            phrase: "auth".to_string(),
            opts: Box::new(SemOptions {
                include_parked: false,
                include_daemons: true,
                include_all_history: false,
                filter: SemFilter {
                    tool: Some("grok-build".to_string()),
                    state: Some("blocked".to_string()),
                    hist: Some("cargo test".to_string()),
                    ..Default::default()
                },
            }),
        };
        let colon = op.colon_form();
        assert!(colon.starts_with(":sem resolve @auth"));
        assert!(colon.contains("--no-parked"));
        assert!(!colon.contains("--no-daemons"));
        assert!(colon.contains("--no-all-history"));
        assert!(colon.contains("--tool grok-build"));
        assert!(colon.contains("--state blocked"));
        assert!(colon.contains("--hist \"cargo test\""));
    }
}
