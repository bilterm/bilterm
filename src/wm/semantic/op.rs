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

/// What to do with a semantic phrase.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SemOp {
    /// Ranked targets, read-only.
    Resolve(String),
    /// Like `Resolve`, plus the normalised query tokens and the facts each hit was matched on.
    Explain(String),
    /// Focus the top hit (`Unique`, or `Ambiguous` with a status-line note naming the choice).
    Go(String),
    /// `:alias NAME|clear`: set or clear the alias of one pane (`pane` None = the active pane).
    /// `name` None clears. Validated by `alias::validate_alias` before anything is stored.
    Alias { name: Option<String>, pane: Option<usize> },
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
