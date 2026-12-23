//! Where the thin client's host is and how the client reaches it (pure parsing, every platform):
//!
//! * `Local` (default): the per-user host `main` on this machine, found or started via [`super::ensure`].
//! * `--socket PATH`: an attach socket you name (for example the local end of `ssh -L`); no host is
//!   started and the local crash-loop bookkeeping does not apply.
//! * `--remote [USER@]HOST`: spawns `ssh ... HOST bilterm attach-proxy` and speaks the attach
//!   protocol over the child's stdin/stdout. The remote side finds or starts its own `main`.
//!
//! The remote command is an argv, never a shell line: `BILTERM_REMOTE_COMMAND` is split on
//! whitespace and the token `{dest}` is replaced by the destination (no `{dest}`: it is not added).
//! On a reconnect, `--no-start` is appended when the argv runs `attach-proxy` (default or template).

use std::path::PathBuf;

/// Overrides the default `ssh` command used by `--remote` (argv template, `{dest}` token).
pub const REMOTE_COMMAND_ENV: &str = "BILTERM_REMOTE_COMMAND";
/// Template token replaced by the `--remote` destination.
pub const DEST_TOKEN: &str = "{dest}";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Transport {
    Local,
    Socket(PathBuf),
    Remote(String),
}

/// Adds the capabilities that hold only when client and host share a machine. `--socket` does not
/// count: the socket may be forwarded from somewhere else.
pub fn add_local_caps(caps: &mut Vec<String>, transport: &Transport) {
    if *transport == Transport::Local {
        caps.push(crate::attach::sideband::CAP_OPEN_PATH_LOCAL.to_string());
    }
}

/// Whether `args` name a transport flag (`--remote`, `--socket`, also in `--flag=value` form).
pub fn has_transport_flag(args: &[String]) -> bool {
    args.iter().any(|a| ["--remote", "--socket"].iter().any(|f| a == f || a.strip_prefix(f).is_some_and(|r| r.starts_with('='))))
}

fn flag_value(args: &[String], flag: &str) -> Result<Option<String>, String> {
    let mut found = None;
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        let v = if a == flag {
            i += 1;
            Some(args.get(i).cloned().ok_or_else(|| format!("{flag} needs a value"))?)
        } else {
            a.strip_prefix(flag).and_then(|r| r.strip_prefix('=')).map(str::to_string)
        };
        if let Some(v) = v {
            if found.is_some() {
                return Err(format!("{flag} given more than once"));
            }
            found = Some(v);
        }
        i += 1;
    }
    Ok(found)
}

/// Checks a `--remote` destination: non-empty, no leading `-` (it would be read as an `ssh`
/// option), no whitespace or control characters.
pub fn validate_dest(dest: &str) -> Result<(), String> {
    crate::remote::validate_destination(dest).map_err(|e| e.to_string().trim_start_matches("Configuration error: ").to_string())
}

/// Scoped attach flags parsed from thin-client arguments (`--session`, `--window`, `--pane`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScopeArgs {
    pub scope: Option<crate::attach::scope::AttachScope>,
    pub window: Option<String>,
}

/// Validates `--session`, `--window`, and `--pane` values and resolves conflicts into [`ScopeArgs`].
pub(crate) fn assemble_scope(
    session: Option<String>,
    window: Option<String>,
    pane: Option<String>,
) -> Result<ScopeArgs, String> {
    use crate::attach::scope::{parse_pane_list, parse_window_coord, AttachScope, ScopeError};
    if let Some(ref s) = session {
        if s.starts_with('-') {
            return Err(format!("invalid session name '{s}'"));
        }
        crate::secure_fs::validate_safe_name(s)
            .map_err(|e| format!("invalid session name '{s}': {e}"))?;
    }
    if window.is_some() && pane.is_some() {
        return Err(ScopeError::ConflictingSelectors.to_string());
    }
    if let Some(w) = window {
        let parsed = parse_window_coord(&w).map_err(|e| e.to_string())?;
        if let (Some(ws), Some(ss)) = (parsed.session.as_deref(), session.as_deref())
            && ws != ss
        {
            return Err(ScopeError::ConflictingSelectors.to_string());
        }
        return Ok(ScopeArgs { scope: session.map(AttachScope::Session), window: Some(w) });
    }
    if let Some(p) = pane {
        let panes = parse_pane_list(&p)?;
        return Ok(ScopeArgs { scope: Some(AttachScope::Panes { session, panes }), window: None });
    }
    Ok(ScopeArgs { scope: session.map(AttachScope::Session), window: None })
}

/// Parses `--session`, `--window`, and `--pane` (supporting `--flag=value`) from thin-client args.
pub fn parse_scope_args(args: &[String]) -> Result<ScopeArgs, String> {
    let session = flag_value(args, "--session")?;
    let window = flag_value(args, "--window")?;
    let pane = flag_value(args, "--pane")?;
    assemble_scope(session, window, pane)
}

/// Parses `--remote DEST` / `--socket PATH` (mutually exclusive) from the launch arguments.
pub fn parse(args: &[String]) -> Result<Transport, String> {
    let remote = flag_value(args, "--remote")?;
    let socket = flag_value(args, "--socket")?;
    match (remote, socket) {
        (Some(_), Some(_)) => Err("--remote and --socket are mutually exclusive".into()),
        (Some(dest), None) => validate_dest(&dest).map(|()| Transport::Remote(dest)),
        (None, Some(p)) if p.is_empty() || p.starts_with('-') => Err("--socket needs a socket path".into()),
        (None, Some(p)) => Ok(Transport::Socket(PathBuf::from(p))),
        (None, None) => Ok(Transport::Local),
    }
}

/// Per-host ssh settings from a `[remotes.<name>]` profile (all optional).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteOpts {
    pub port: Option<u16>,
    pub identity_file: Option<String>,
    /// Remote `bilterm` binary; `None` searches `PATH` plus the usual install dirs.
    pub bilterm_path: Option<String>,
}

/// Dirs a non-interactive ssh `PATH` usually lacks but `cargo install`, `~/.local` and Homebrew use.
const REMOTE_EXTRA_PATH: &str = "$HOME/.cargo/bin:$HOME/.local/bin:/usr/local/bin:/opt/homebrew/bin";

/// A remote binary path must survive the remote shell unquoted: no whitespace, quotes, `$`, `;` ...
pub fn validate_bilterm_path(p: &str) -> Result<(), String> {
    if p.is_empty() || p.chars().any(|c| c.is_whitespace() || c.is_control() || "'\"`$;&|<>()*?[]{}!#\\".contains(c)) {
        return Err(format!("invalid bilterm_path {p:?}: no whitespace, quotes or shell characters"));
    }
    Ok(())
}

/// Resolves `--remote NAME`: a `[remotes.NAME]` profile gives the real destination and its ssh
/// settings; any other value is used as the destination itself.
pub fn resolve_profile(name: &str, remotes: &std::collections::BTreeMap<String, crate::remote::RemoteHostProfile>) -> (String, RemoteOpts) {
    match remotes.get(name) {
        Some(p) => (p.destination.clone(), RemoteOpts { port: p.port, identity_file: p.identity_file.clone(), bilterm_path: p.bilterm_path.clone() }),
        None => (name.to_string(), RemoteOpts::default()),
    }
}

/// The default remote command: `ssh -T` with keep-alives (a dead link is noticed in ~45 s),
/// `--` before the destination, then `bilterm attach-proxy` on the remote side (found on `PATH`
/// plus `~/.cargo/bin`, `~/.local/bin`, `/usr/local/bin`, `/opt/homebrew/bin`, or at
/// `bilterm_path`). A `reconnect` adds `BatchMode=yes` (the terminal is in raw mode: never
/// prompt) and `--no-start` (only the launch may start the remote host; after `:quit --end`
/// nothing must bring it back).
pub fn default_remote_argv(dest: &str, reconnect: bool, opts: &RemoteOpts) -> Vec<String> {
    proxy_argv("attach-proxy", dest, reconnect, reconnect, opts)
}

/// `ssh ... DEST bilterm <sub>` (`sub` = `attach-proxy` or `rpc-proxy`). `batch` adds
/// `BatchMode=yes` (nobody can answer a prompt); `no_start` adds `--no-start`.
pub fn proxy_argv(sub: &str, dest: &str, batch: bool, no_start: bool, opts: &RemoteOpts) -> Vec<String> {
    let mut v: Vec<String> = ["ssh", "-T", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=3"].map(String::from).to_vec();
    if batch {
        v.extend(["-o".to_string(), "BatchMode=yes".to_string()]);
    }
    if let Some(p) = opts.port {
        v.extend(["-p".to_string(), p.to_string()]);
    }
    if let Some(i) = opts.identity_file.as_deref().filter(|i| !i.starts_with('-')) {
        v.extend(["-i".to_string(), i.to_string()]);
    }
    v.extend(["--".to_string(), dest.to_string()]);
    let tail = if no_start { " --no-start" } else { "" };
    match opts.bilterm_path.as_deref() {
        Some(p) => {
            v.extend([p.to_string(), sub.to_string()]);
            if no_start {
                v.push("--no-start".to_string());
            }
        }
        // One argument for the remote login shell (sh, bash, zsh, fish and csh all take it).
        None => v.push(format!("sh -c 'PATH=\"$PATH:{REMOTE_EXTRA_PATH}\"; export PATH; exec bilterm {sub}{tail}'")),
    }
    v
}

/// Expands a whitespace-split argv template: each `{dest}` token becomes `dest`.
pub fn expand_template(template: &str, dest: &str) -> Result<Vec<String>, String> {
    let argv: Vec<String> = template.split_whitespace().map(|t| if t == DEST_TOKEN { dest.to_string() } else { t.to_string() }).collect();
    if argv.is_empty() {
        return Err(format!("{REMOTE_COMMAND_ENV} is empty"));
    }
    Ok(argv)
}

/// The command to run for `--remote dest`: the template (env) when set and non-blank, else ssh.
pub fn remote_argv(dest: &str, template: Option<&str>, reconnect: bool, opts: &RemoteOpts) -> Result<Vec<String>, String> {
    validate_dest(dest)?;
    if let Some(p) = opts.bilterm_path.as_deref() {
        validate_bilterm_path(p)?;
    }
    match template.filter(|t| !t.trim().is_empty()) {
        Some(t) => expand_template(t, dest).map(|mut argv| {
            // A template that runs `attach-proxy` gets the same reconnect rule as the default.
            if reconnect && argv.iter().any(|a| a == "attach-proxy") && !argv.iter().any(|a| a == "--no-start") {
                argv.push("--no-start".to_string());
            }
            argv
        }),
        None => Ok(default_remote_argv(dest, reconnect, opts)),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_the_local_transport_offers_local_file_opens() {
        for (t, want) in [
            (super::Transport::Local, true),
            (super::Transport::Socket("/s".into()), false),
            (super::Transport::Remote("h".into()), false),
        ] {
            let mut caps = Vec::new();
            super::add_local_caps(&mut caps, &t);
            assert_eq!(caps.iter().any(|c| c == crate::attach::sideband::CAP_OPEN_PATH_LOCAL), want, "{t:?}");
        }
    }

    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn dest_validation_blocks_option_and_whitespace_injection() {
        for ok in ["host", "user@host", "user@host.example.com", "alias-1", "[::1]", "h:22"] {
            assert!(validate_dest(ok).is_ok(), "{ok}");
        }
        for bad in ["", "-oProxyCommand=x", "-", "host name", "host\tx", "host\nx", "a\u{1b}b", " host"] {
            assert!(validate_dest(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn transport_flags_parse_and_are_mutually_exclusive() {
        assert_eq!(parse(&v(&["--thin"])), Ok(Transport::Local));
        assert_eq!(parse(&v(&["--remote", "u@h"])), Ok(Transport::Remote("u@h".into())));
        assert_eq!(parse(&v(&["--remote=h"])), Ok(Transport::Remote("h".into())));
        assert_eq!(parse(&v(&["--socket", "/x/y.sock"])), Ok(Transport::Socket("/x/y.sock".into())));
        assert_eq!(parse(&v(&["--socket=/s"])), Ok(Transport::Socket("/s".into())));
        assert!(parse(&v(&["--remote", "h", "--socket", "/s"])).unwrap_err().contains("mutually exclusive"));
        assert!(parse(&v(&["--remote"])).unwrap_err().contains("needs a value"));
        assert!(parse(&v(&["--socket"])).is_err());
        assert!(parse(&v(&["--socket", "--remote"])).is_err());
        assert!(parse(&v(&["--remote", "--socket", "/s"])).is_err(), "a flag is never taken as the destination");
        assert!(parse(&v(&["--remote", "-oProxyCommand=sh"])).is_err());
        assert!(parse(&v(&["--remote", "a", "--remote", "b"])).unwrap_err().contains("more than once"));
        assert!(has_transport_flag(&v(&["--remote", "h"])) && has_transport_flag(&v(&["--socket=/s"])));
        assert!(!has_transport_flag(&v(&["--thin", "--remotes"])));
    }

    #[test]
    fn template_expands_whole_dest_tokens_only() {
        assert_eq!(expand_template("ssh -p 2222 {dest} bilterm attach-proxy", "u@h").unwrap(), v(&["ssh", "-p", "2222", "u@h", "bilterm", "attach-proxy"]));
        assert_eq!(expand_template("  /opt/bilterm   attach-proxy ", "h").unwrap(), v(&["/opt/bilterm", "attach-proxy"]), "no {{dest}}: not appended");
        assert_eq!(expand_template("x u@{dest}", "h").unwrap(), v(&["x", "u@{dest}"]), "only a whole token is replaced");
        assert!(expand_template("   ", "h").is_err());
    }

    #[test]
    fn remote_argv_defaults_to_ssh_with_double_dash_before_the_dest() {
        let o = RemoteOpts::default();
        let a = remote_argv("u@h", None, false, &o).unwrap();
        assert_eq!(&a[..8], &v(&["ssh", "-T", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=3", "--", "u@h"])[..]);
        assert!(a[8].starts_with("sh -c 'PATH=") && a[8].contains(".cargo/bin") && a[8].ends_with("exec bilterm attach-proxy'"), "{a:?}");
        let b = remote_argv("h", Some(" "), true, &o).unwrap();
        assert!(b.windows(2).any(|w| w == ["-o", "BatchMode=yes"]) && b.iter().position(|x| x == "--") < b.iter().position(|x| x == "h"));
        assert!(b.last().unwrap().ends_with("attach-proxy --no-start'"), "a reconnect never starts the remote host");
        assert_eq!(remote_argv("h", Some("relay {dest}"), true, &o).unwrap(), v(&["relay", "h"]));
        assert_eq!(remote_argv("h", Some("ssh -p 2 {dest} bilterm attach-proxy"), true, &o).unwrap().last().map(String::as_str), Some("--no-start"));
        assert_eq!(remote_argv("h", Some("ssh {dest} bilterm attach-proxy"), false, &o).unwrap().last().map(String::as_str), Some("attach-proxy"), "the launch may start the host");
        assert_eq!(remote_argv("h", Some("bilterm attach-proxy --no-start"), true, &o).unwrap().iter().filter(|a| *a == "--no-start").count(), 1);
        assert!(remote_argv("-x", Some("relay {dest}"), false, &o).is_err(), "validated even with a template");
    }

    #[test]
    fn profile_supplies_destination_port_identity_and_binary() {
        let mut remotes = std::collections::BTreeMap::new();
        let mut p = crate::remote::RemoteHostProfile::new("monster", "me@monster.lan");
        p.port = Some(2222);
        p.identity_file = Some("/k/id".into());
        p.bilterm_path = Some("/opt/bt/bilterm".into());
        remotes.insert("monster".to_string(), p);
        let (dest, o) = resolve_profile("monster", &remotes);
        assert_eq!(dest, "me@monster.lan");
        let a = remote_argv(&dest, None, true, &o).unwrap();
        assert_eq!(a[a.len() - 3..], v(&["/opt/bt/bilterm", "attach-proxy", "--no-start"])[..]);
        assert!(a.windows(2).any(|w| w == ["-p", "2222"]) && a.windows(2).any(|w| w == ["-i", "/k/id"]));
        assert!(a.iter().position(|x| x == "-p") < a.iter().position(|x| x == "--"), "ssh options come before `--`");
        assert_eq!(resolve_profile("u@other", &remotes), ("u@other".to_string(), RemoteOpts::default()));
    }

    #[test]
    fn bilterm_path_rejects_shell_metacharacters() {
        assert!(validate_bilterm_path("/opt/bt/bilterm").is_ok() && validate_bilterm_path("~/bin/bilterm").is_ok());
        for bad in ["", "a b", "a;b", "$(x)", "a'b", "a|b", "a\nb"] {
            assert!(validate_bilterm_path(bad).is_err(), "{bad:?}");
        }
        let o = RemoteOpts { bilterm_path: Some("x;y".into()), ..Default::default() };
        assert!(remote_argv("h", None, false, &o).is_err());
    }

    #[test]
    fn scope_args_parse_and_reject_conflicts() {
        use crate::attach::scope::AttachScope;
        assert_eq!(parse_scope_args(&v(&["--thin"])).unwrap(), ScopeArgs::default());
        assert_eq!(
            parse_scope_args(&v(&["--remote", "box", "--session", "ops"])).unwrap().scope,
            Some(AttachScope::Session("ops".into()))
        );
        assert_eq!(
            parse_scope_args(&v(&["--remote=box", "--session=ops", "--pane=2,4"])).unwrap().scope,
            Some(AttachScope::Panes { session: Some("ops".into()), panes: vec![2, 4] })
        );
        assert_eq!(
            parse_scope_args(&v(&["--thin", "--window", "w1:ops"])).unwrap().window.as_deref(),
            Some("w1:ops")
        );
        assert!(parse_scope_args(&v(&["--thin", "--pane", "2", "--window", "w1:ops"])).is_err());
        assert!(parse_scope_args(&v(&["--thin", "--session", "../bad"])).is_err());
    }
}
