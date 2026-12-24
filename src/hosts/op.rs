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
    /// One JSON-RPC call on the remote host, or on every host with a tag (`name` = `@tag`).
    /// `params` is a JSON text (`{}` when empty); `async_call` returns a ticket instead of waiting.
    Call { name: String, method: String, params: String, async_call: bool },
    /// Poll the ticket of an async call.
    Result(String),
}

pub const USAGE: &str = "Usage: :hosts [list|connect <name|dest> [as <name>]|disconnect <name>|reconnect <name>|call [--async] <name|@tag> <method> [json-params]|result <ticket>]";

impl HostsOp {
    /// Canonical colon form (round-trips through the parser).
    pub fn colon_form(&self) -> String {
        match self {
            Self::List => ":hosts list".into(),
            Self::Connect { target, as_name: None } => format!(":hosts connect {target}"),
            Self::Connect { target, as_name: Some(n) } => format!(":hosts connect {target} as {n}"),
            Self::Disconnect(n) => format!(":hosts disconnect {n}"),
            Self::Reconnect(n) => format!(":hosts reconnect {n}"),
            Self::Call { name, method, params, async_call } => {
                let flag = if *async_call { "--async " } else { "" };
                format!(":hosts call {flag}{name} {method} {params}")
            }
            Self::Result(ticket) => format!(":hosts result {ticket}"),
        }
    }

    /// Parses the line after `:` (`hosts ...`). The `call` params are the rest of the line as
    /// typed: joining the split words again would change spaces inside JSON strings.
    pub fn parse_line(line: &str) -> Result<Self, String> {
        let words: Vec<&str> = line.split_whitespace().skip(1).collect();
        let mut op = Self::parse(&words)?;
        if let Self::Call { params, async_call, .. } = &mut op
            && words.len() > 3 + usize::from(*async_call)
        {
            let mut tail = line;
            // Skip `hosts call [--async] NAME METHOD`.
            for _ in 0..4 + usize::from(*async_call) {
                tail = tail.trim_start();
                tail = &tail[tail.find(char::is_whitespace).unwrap_or(tail.len())..];
            }
            *params = tail.trim_start().to_string();
        }
        Ok(op)
    }

    fn call(name: &str, method: &str, rest: &[&str], async_call: bool) -> Self {
        let params = if rest.is_empty() { "{}".into() } else { rest.join(" ") };
        Self::Call { name: name.into(), method: method.into(), params, async_call }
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
            ["call"] => Self::Call { name: String::new(), method: String::new(), params: "{}".into(), async_call: false },
            ["result"] => Self::Result(String::new()),
            ["result", t] => Self::Result((*t).into()),
            ["connect", t] => Self::Connect { target: (*t).into(), as_name: None },
            ["connect", t, "as", n] => Self::Connect { target: (*t).into(), as_name: Some((*n).into()) },
            ["disconnect", n] => Self::Disconnect((*n).into()),
            ["reconnect", n] => Self::Reconnect((*n).into()),
            ["call", "--async", n, m, rest @ ..] => Self::call(n, m, rest, true),
            ["call", "--async", ..] => return Err(bad()),
            ["call", n, m, rest @ ..] => Self::call(n, m, rest, false),
            _ => return Err(bad()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn call_params_keep_their_spacing() {
        let json = "{\"v\":\"a    b\",  \"t\":\"x\ty\"}";
        for line in [format!(":hosts call m1 a.b {json}"), format!("  :hosts  call\tm1   a.b   {json}  ")] {
            let action = crate::colon_command::parse_colon_command(&line).unwrap().unwrap();
            let want = HostsOp::Call { name: "m1".into(), method: "a.b".into(), params: json.into(), async_call: false };
            assert_eq!(action, crate::action::Action::Hosts(want), "{line:?}");
        }
        let line = format!(":hosts  call --async  @gpu a.b   {json}");
        let want = HostsOp::Call { name: "@gpu".into(), method: "a.b".into(), params: json.into(), async_call: true };
        assert_eq!(crate::colon_command::parse_colon_command(&line).unwrap().unwrap(), crate::action::Action::Hosts(want));
    }

    #[test]
    fn parse_round_trips_through_colon_form() {
        for line in [":hosts list", ":hosts connect monster", ":hosts connect me@h as m1", ":hosts disconnect m1", ":hosts reconnect m1", ":hosts call m1 workspace.status {\"a\":1}", ":hosts call @gpu a.b {}", ":hosts call --async @gpu a.b {}", ":hosts call --async m1 a.b {\"a\":1}", ":hosts result 00ff"] {
            let words: Vec<&str> = line.split_whitespace().skip(1).collect();
            let op = HostsOp::parse(&words).unwrap();
            assert_eq!(op.colon_form(), line);
        }
        assert_eq!(HostsOp::parse(&[]).unwrap(), HostsOp::List);
        assert!(HostsOp::parse(&["bogus"]).is_err() && HostsOp::parse(&["connect", "a", "b"]).is_err() && HostsOp::parse(&["call", "x"]).is_err());
        assert!(HostsOp::parse(&["call", "--async"]).is_err() && HostsOp::parse(&["call", "--async", "x"]).is_err() && HostsOp::parse(&["result", "a", "b"]).is_err());
    }
}
