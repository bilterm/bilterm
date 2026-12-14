//! `:hosts ...` verbs (one enum lowered to `Action::Hosts`; keys, colon grammar and the
//! `hosts.*` RPC methods all reach `WindowManager::apply` through it).

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostsOp {
    /// Show every link and its state.
    List,
    /// Open a link to a `[remotes.NAME]` profile, or to `DEST` (then the link is named `as_name`).
    Connect { target: String, as_name: Option<String> },
    /// Close a link (the remote host keeps running).
    Disconnect(String),
    /// Drop and reopen a link now (resets the backoff).
    Reconnect(String),
    /// One JSON-RPC call on the remote host. `params` is a JSON text (`{}` when empty).
    Call { name: String, method: String, params: String },
}

pub const USAGE: &str = "Usage: :hosts [list|connect <name|dest> [as <name>]|disconnect <name>|reconnect <name>|call <name> <method> [json-params]]";

impl HostsOp {
    /// Canonical colon form (round-trips through the parser).
    pub fn colon_form(&self) -> String {
        match self {
            Self::List => ":hosts list".into(),
            Self::Connect { target, as_name: None } => format!(":hosts connect {target}"),
            Self::Connect { target, as_name: Some(n) } => format!(":hosts connect {target} as {n}"),
            Self::Disconnect(n) => format!(":hosts disconnect {n}"),
            Self::Reconnect(n) => format!(":hosts reconnect {n}"),
            Self::Call { name, method, params } => format!(":hosts call {name} {method} {params}"),
        }
    }

    /// Parses the words after `:hosts`.
    pub fn parse(args: &[&str]) -> Result<Self, String> {
        let bad = || USAGE.to_string();
        Ok(match args {
            [] | ["list"] => Self::List,
            // Bare verbs (palette prompt entries) parse; the empty argument errors at execute time.
            ["connect"] => Self::Connect { target: String::new(), as_name: None },
            ["disconnect"] => Self::Disconnect(String::new()),
            ["reconnect"] => Self::Reconnect(String::new()),
            ["call"] => Self::Call { name: String::new(), method: String::new(), params: "{}".into() },
            ["connect", t] => Self::Connect { target: (*t).into(), as_name: None },
            ["connect", t, "as", n] => Self::Connect { target: (*t).into(), as_name: Some((*n).into()) },
            ["disconnect", n] => Self::Disconnect((*n).into()),
            ["reconnect", n] => Self::Reconnect((*n).into()),
            ["call", n, m] => Self::Call { name: (*n).into(), method: (*m).into(), params: "{}".into() },
            ["call", n, m, rest @ ..] => Self::Call { name: (*n).into(), method: (*m).into(), params: rest.join(" ") },
            _ => return Err(bad()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_round_trips_through_colon_form() {
        for line in [":hosts list", ":hosts connect monster", ":hosts connect me@h as m1", ":hosts disconnect m1", ":hosts reconnect m1", ":hosts call m1 workspace.status {\"a\":1}"] {
            let words: Vec<&str> = line.split_whitespace().skip(1).collect();
            let op = HostsOp::parse(&words).unwrap();
            assert_eq!(op.colon_form(), line);
        }
        assert_eq!(HostsOp::parse(&[]).unwrap(), HostsOp::List);
        assert!(HostsOp::parse(&["bogus"]).is_err() && HostsOp::parse(&["connect", "a", "b"]).is_err() && HostsOp::parse(&["call", "x"]).is_err());
    }
}
