//! `bilterm remote list|add|check`: manage and verify the machines `bilterm --remote NAME` can reach.
//!
//! * `list`: the `[remotes.<name>]` profiles in `config.toml`, then the `Host` aliases of `~/.ssh/config`.
//! * `add NAME DEST [--port N] [--identity FILE] [--bilterm-path PATH]`: appends a profile to the
//!   config (never rewrites it, so comments survive; refuses an existing name).
//! * `check NAME|DEST`: one ssh round trip that says whether the machine is reachable, has
//!   `bilterm`, and runs the same version, with a fix for each failure.
//!
//! `-c FILE` / `--config FILE` (before `remote` or among its arguments) replaces the default config.
//!
//! Runs before the tokio runtime and any TUI setup (plain blocking `std::process`).

use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use crate::remote::RemoteHostProfile;
use crate::thin::transport::{resolve_profile, validate_bilterm_path, validate_dest, RemoteOpts};

const USAGE: &str = "usage: bilterm remote list | add NAME DEST [--port N] [--identity FILE] [--bilterm-path PATH] | check NAME|DEST | attach NAME|DEST [--session S] [--window W] [--pane P[,P2]] [--ro]";

/// `remote`'s own arguments when `argv` is `[-c FILE | --config FILE | --config=FILE] remote ...`
/// (a leading config flag is moved behind them); `None` for any other command line.
pub fn subcommand_args(argv: &[String]) -> Option<Vec<String>> {
    let flag = match argv.first()?.as_str() {
        "remote" => 0,
        "-c" | "--config" => 2,
        a if a.starts_with("--config=") => 1,
        _ => return None,
    };
    (argv.get(flag)? == "remote").then(|| [&argv[flag + 1..], &argv[..flag]].concat())
}

/// Takes the config flag out of `args`: (the other arguments, the file it names).
fn split_config(args: &[String]) -> Result<(Vec<String>, Option<PathBuf>), String> {
    let (mut rest, mut path) = (Vec::new(), None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let file = match a.as_str() {
            "-c" | "--config" => it.next().map(String::as_str).unwrap_or_default(),
            _ => match a.strip_prefix("--config=") {
                Some(f) => f,
                None => {
                    rest.push(a.clone());
                    continue;
                }
            },
        };
        if file.is_empty() {
            return Err("--config needs a file".into());
        }
        path = Some(PathBuf::from(file));
    }
    Ok((rest, path))
}

/// The ` --config FILE` a suggested command needs to see the same profiles.
fn config_suffix(explicit: Option<&std::path::Path>) -> String {
    explicit.map_or_else(String::new, |p| format!(" --config {}", p.display()))
}

/// What to do when `check` finds no bilterm: a saved profile is edited (`add` refuses its name).
fn no_bilterm_fix(target: &str, dest: &str, saved: bool, path: &std::path::Path, suffix: &str) -> String {
    if saved {
        let key = if target.contains('.') { toml_str(target) } else { target.to_string() };
        return format!("set bilterm_path = \"/full/path/bilterm\" under [remotes.{key}] in {}", path.display());
    }
    // A destination such as `user@host` is not a valid profile name.
    let name = if validate_name(target).is_ok() { target } else { "NAME" };
    format!("bilterm remote add {name} {dest} --bilterm-path /full/path/bilterm{suffix}")
}

/// A profile name is a TOML key (quoted when it has a `.`) and a CLI word: letters, digits, `-`, `_`, `.`.
pub fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > 64 || name.starts_with('-') || !name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) {
        return Err(format!("invalid remote name {name:?}: use letters, digits, '-', '_' and '.'"));
    }
    Ok(())
}

fn toml_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The TOML table `remote add` appends (leading blank line included).
pub fn profile_toml(p: &RemoteHostProfile) -> String {
    // A bare `a.b` would be the nested table `a` -> `b`.
    let key = if p.name.contains('.') { toml_str(&p.name) } else { p.name.clone() };
    let mut t = format!("\n[remotes.{key}]\nname = {}\ndestination = {}\n", toml_str(&p.name), toml_str(&p.destination));
    if let Some(port) = p.port {
        t.push_str(&format!("port = {port}\n"));
    }
    if let Some(i) = &p.identity_file {
        t.push_str(&format!("identity_file = {}\n", toml_str(i)));
    }
    if let Some(b) = &p.bilterm_path {
        t.push_str(&format!("bilterm_path = {}\n", toml_str(b)));
    }
    t
}

/// Parses `add NAME DEST [flags]` into a profile.
pub fn parse_add(args: &[String]) -> Result<RemoteHostProfile, String> {
    let (name, dest) = match args {
        [n, d, ..] => (n, d),
        _ => return Err(USAGE.into()),
    };
    validate_name(name)?;
    validate_dest(dest)?;
    let mut p = RemoteHostProfile::new(name.as_str(), dest.as_str());
    let mut i = 2;
    while i < args.len() {
        let val = args.get(i + 1).ok_or_else(|| format!("{} needs a value", args[i]))?;
        match args[i].as_str() {
            "--port" => p.port = Some(val.parse::<u16>().ok().filter(|n| *n > 0).ok_or_else(|| format!("invalid port {val:?}"))?),
            "--identity" if !val.starts_with('-') && !val.chars().any(char::is_control) => p.identity_file = Some(val.clone()),
            "--identity" => return Err(format!("invalid identity file {val:?}")),
            "--bilterm-path" => {
                validate_bilterm_path(val)?;
                p.bilterm_path = Some(val.clone());
            }
            other => return Err(format!("unknown option {other}; {USAGE}")),
        }
        i += 2;
    }
    Ok(p)
}

/// The ssh command line `check` runs for a destination (argv, no shell on our side).
pub fn check_argv(dest: &str, opts: &RemoteOpts) -> Vec<String> {
    let mut v: Vec<String> = ["ssh", "-T", "-o", "ConnectTimeout=10"].map(String::from).to_vec();
    if let Some(p) = opts.port {
        v.extend(["-p".into(), p.to_string()]);
    }
    if let Some(i) = &opts.identity_file {
        v.extend(["-i".into(), i.clone()]);
    }
    v.extend(["--".into(), dest.into()]);
    let bin = opts.bilterm_path.as_deref().unwrap_or("bilterm");
    v.push(match opts.bilterm_path {
        Some(_) => format!("{bin} --version"),
        None => "sh -c 'PATH=\"$PATH:$HOME/.cargo/bin:$HOME/.local/bin:/usr/local/bin:/opt/homebrew/bin\"; export PATH; exec bilterm --version'".into(),
    });
    v
}

/// What `check` concludes from ssh's exit code and output.
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    Ok { remote_version: String, same: bool },
    SshFailed(String),
    NoBilterm,
    Other(i32, String),
}

pub fn judge(code: Option<i32>, stdout: &str, stderr: &str, local_version: &str) -> Verdict {
    match code {
        Some(0) => {
            let line = stdout.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
            Verdict::Ok { same: line.contains(local_version), remote_version: line }
        }
        Some(255) | None => Verdict::SshFailed(stderr.trim().to_string()),
        Some(127) => Verdict::NoBilterm,
        Some(c) => Verdict::Other(c, stderr.trim().to_string()),
    }
}

/// Most bytes kept from each output stream of `check`: the far side is untrusted.
const MAX_CHECK_OUTPUT: u64 = 64 * 1024;

/// Runs `cmd` to the end: (exit code, stdout, stderr), each stream capped. A stream that exceeds
/// the cap is closed, so a remote cannot make us buffer or wait on endless output.
fn capped_output(mut cmd: Command) -> std::io::Result<(Option<i32>, String, String)> {
    fn text(stream: Option<impl Read>) -> String {
        let mut buf = Vec::new();
        if let Some(s) = stream {
            let _ = s.take(MAX_CHECK_OUTPUT).read_to_end(&mut buf);
        }
        String::from_utf8_lossy(&buf).into_owned()
    }
    let mut child = cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let err = child.stderr.take();
    let err = std::thread::spawn(move || text(err));
    let out = text(child.stdout.take());
    Ok((child.wait()?.code(), out, err.join().unwrap_or_default()))
}

fn check(target: &str, remotes: &BTreeMap<String, RemoteHostProfile>, path: &std::path::Path, suffix: &str) -> i32 {
    let (dest, opts) = resolve_profile(target, remotes);
    if let Err(e) = validate_dest(&dest).and_then(|()| opts.bilterm_path.as_deref().map_or(Ok(()), validate_bilterm_path)) {
        eprintln!("bilterm remote: {e}");
        return 2;
    }
    println!("checking {target}{}", if dest != target { format!(" ({dest})") } else { String::new() });
    let argv = check_argv(&dest, &opts);
    // ssh prompts on the terminal itself; its stdout and stderr are captured.
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]).stdin(Stdio::inherit());
    let (code, stdout, stderr) = match capped_output(cmd) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("FAIL  cannot run ssh: {e}");
            return 1;
        }
    };
    let local = env!("CARGO_PKG_VERSION");
    match judge(code, &stdout, &stderr, local) {
        Verdict::Ok { remote_version, same } => {
            println!("ok    ssh works and bilterm is installed: {remote_version}");
            if !same {
                println!("warn  this machine runs {local}; versions differ (attach works across nearby versions; upgrade the older side if the client reports skew)");
            }
            println!("next  bilterm --remote {target}{suffix}");
            0
        }
        Verdict::SshFailed(e) => {
            eprintln!("FAIL  ssh could not connect: {e}");
            eprintln!("fix   check the name, network and key: `ssh {dest}` must log in. Unattended reconnects need an ssh agent or key (no password prompts).");
            1
        }
        Verdict::NoBilterm => {
            eprintln!("FAIL  ssh works but bilterm was not found on {dest}");
            let fix = no_bilterm_fix(target, &dest, remotes.contains_key(target), path, suffix);
            eprintln!("fix   install bilterm there, or if it lives elsewhere: {fix}");
            1
        }
        Verdict::Other(c, e) => {
            eprintln!("FAIL  remote command exited {c}: {e}");
            1
        }
    }
}

fn list(remotes: &BTreeMap<String, RemoteHostProfile>) -> i32 {
    println!("Profiles ({}):  bilterm --remote NAME", remotes.len());
    for (k, p) in remotes {
        let mut extra = String::new();
        if let Some(port) = p.port {
            extra.push_str(&format!(" port={port}"));
        }
        if let Some(b) = &p.bilterm_path {
            extra.push_str(&format!(" bilterm={b}"));
        }
        println!("  {k:<16} {}{extra}", p.destination);
    }
    let hosts: Vec<String> = crate::remote::discover_ssh_config_hosts().into_iter().filter(|h| !remotes.contains_key(h)).collect();
    println!("ssh config hosts ({}):  bilterm --remote HOST", hosts.len());
    for h in hosts {
        println!("  {h}");
    }
    0
}

fn add(p: &RemoteHostProfile, path: &std::path::Path, existing: &BTreeMap<String, RemoteHostProfile>) -> Result<(), String> {
    use std::io::Write;
    if existing.contains_key(&p.name) {
        return Err(format!("remote '{}' already exists in {}; edit it there", p.name, path.display()));
    }
    let cannot = |what: &str, e: std::io::Error| format!("cannot {what} {}: {e}", path.display());
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        crate::secure_fs::create_private_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    let old = match std::fs::read_to_string(path) {
        Ok(s) => Some(s),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(cannot("read", e)),
    };
    let mut block = profile_toml(p);
    if old.is_none() {
        // A config file ends fresh-install mode (main.rs), so keep that look explicitly.
        block.insert_str(0, "[appearance]\nprofile = \"obsidian\"\n");
    }
    // Never leave a file that does not load.
    crate::config::BiltermConfig::from_toml_str(&format!("{}{block}", old.as_deref().unwrap_or_default()))
        .map_err(|e| format!("not written: {} would no longer load: {e}", path.display()))?;
    let mut f = match old {
        Some(_) => std::fs::OpenOptions::new().append(true).open(path),
        None => crate::secure_fs::create_private_file(path),
    }
    .map_err(|e| cannot("open", e))?;
    f.write_all(block.as_bytes()).map_err(|e| cannot("write", e))
}

/// Parses `remote attach NAME|DEST [--session S] [--window W] [--pane P[,P2]] [--ro]` into
/// `thin::run` arguments (`--remote NAME|DEST ...`).
pub fn parse_remote_attach(args: &[String], explicit_config: Option<&std::path::Path>) -> Result<Vec<String>, String> {
    let mut target: Option<String> = None;
    let mut forwarded = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        match a.as_str() {
            "--ro" => forwarded.push(a.clone()),
            "--session" | "--window" | "--pane" => {
                let val = args.get(i + 1).ok_or_else(|| format!("{a} needs a value"))?;
                forwarded.push(a.clone());
                forwarded.push(val.clone());
                i += 1;
            }
            s if s.starts_with("--session=") || s.starts_with("--window=") || s.starts_with("--pane=") => {
                forwarded.push(a.clone());
            }
            s if s.starts_with('-') => return Err(format!("unknown option {s}; {USAGE}")),
            s => {
                if target.replace(s.to_string()).is_some() {
                    return Err(format!("only one remote target may be given; {USAGE}"));
                }
            }
        }
        i += 1;
    }
    let target = target.ok_or_else(|| USAGE.to_string())?;
    crate::thin::transport::parse_scope_args(&forwarded)?;
    let mut thin_args = vec!["--remote".to_string(), target];
    thin_args.extend(forwarded);
    if let Some(cfg) = explicit_config {
        thin_args.push("--config".to_string());
        thin_args.push(cfg.to_string_lossy().into_owned());
    }
    Ok(thin_args)
}

pub fn run_cli(rest: &[String]) -> i32 {
    let (rest, explicit) = match split_config(rest) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("bilterm remote: {e}");
            return 2;
        }
    };
    let suffix = config_suffix(explicit.as_deref());
    let Some(path) = explicit.as_deref().map(PathBuf::from).or_else(crate::config::BiltermConfig::default_path) else {
        eprintln!("bilterm remote: cannot locate the config directory (set HOME or XDG_CONFIG_HOME)");
        return 1;
    };
    let remotes = match crate::config::BiltermConfig::load(&path) {
        Ok(c) => c.map(|c| c.remotes).unwrap_or_default(),
        Err(e) => {
            eprintln!("bilterm remote: {}: {e}", path.display());
            return 1;
        }
    };
    match rest.first().map(String::as_str) {
        Some("list" | "ls") | None => list(&remotes),
        Some("add") => match parse_add(&rest[1..]).and_then(|p| add(&p, &path, &remotes).map(|()| p)) {
            Ok(p) => {
                println!("added remote '{}' ({}) to {}\nnext  bilterm remote check {0}{suffix}", p.name, p.destination, path.display());
                0
            }
            Err(e) => {
                eprintln!("bilterm remote: {e}");
                2
            }
        },
        Some("check") => match rest.get(1) {
            Some(t) => check(t, &remotes, &path, &suffix),
            None => {
                eprintln!("bilterm remote: {USAGE}");
                2
            }
        },
        Some("attach") => match parse_remote_attach(&rest[1..], explicit.as_deref()) {
            Ok(thin_args) => {
                let guard = crate::error::TerminalRestoreGuard::new();
                if let Err(e) = guard.install_panic_hook() {
                    eprintln!("bilterm remote: warning: failed to install panic hook: {e}");
                }
                let code = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                    Ok(rt) => rt.block_on(crate::thin::run(&thin_args)),
                    Err(e) => {
                        eprintln!("bilterm remote: cannot start runtime: {e}");
                        1
                    }
                };
                drop(guard);
                code
            }
            Err(e) => {
                eprintln!("bilterm remote: {e}");
                2
            }
        },
        Some(_) => {
            eprintln!("bilterm remote: {USAGE}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn add_parses_flags_and_rejects_bad_input() {
        let p = parse_add(&v(&["monster", "me@monster.lan", "--port", "2222", "--identity", "/k/id", "--bilterm-path", "/opt/bt/bilterm"])).unwrap();
        assert_eq!((p.port, p.identity_file.as_deref(), p.bilterm_path.as_deref()), (Some(2222), Some("/k/id"), Some("/opt/bt/bilterm")));
        for bad in [v(&["m"]), v(&["-x", "h"]), v(&["a b", "h"]), v(&["m", "-oProxyCommand=x"]), v(&["m", "h", "--port", "0"]), v(&["m", "h", "--port"]), v(&["m", "h", "--bilterm-path", "a;b"]), v(&["m", "h", "--wat", "1"])] {
            assert!(parse_add(&bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn profile_toml_round_trips_through_the_config() {
        let mut p = RemoteHostProfile::new("monster", "me@monster.lan");
        p.port = Some(2222);
        p.bilterm_path = Some("/opt/bt/bilterm".into());
        let cfg = crate::config::BiltermConfig::from_toml_str(&profile_toml(&p)).unwrap();
        assert_eq!(cfg.remotes["monster"].destination, "me@monster.lan");
        assert_eq!(cfg.remotes["monster"].port, Some(2222));
        assert_eq!(cfg.remotes["monster"].bilterm_path.as_deref(), Some("/opt/bt/bilterm"));
    }

    #[test]
    fn add_appends_without_touching_existing_text_and_refuses_duplicates() {
        let dir = std::env::temp_dir().join(format!("bt-remote-cli-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, "# my comment\n").unwrap();
        let p = RemoteHostProfile::new("monster", "monster");
        let mut existing = BTreeMap::new();
        add(&p, &path, &existing).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("# my comment\n") && text.contains("[remotes.monster]"));
        existing.insert("monster".into(), p.clone());
        assert!(add(&p, &path, &existing).unwrap_err().contains("already exists"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn add_never_leaves_an_unloadable_config() {
        let dir = std::env::temp_dir().join(format!("bt-remote-load-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, "").unwrap();
        for name in ["a.b", "a.c", "a"] {
            add(&RemoteHostProfile::new(name, "host"), &path, &BTreeMap::new()).unwrap();
        }
        let cfg = crate::config::BiltermConfig::load(&path).unwrap().unwrap();
        assert_eq!(cfg.remotes.keys().collect::<Vec<_>>(), ["a", "a.b", "a.c"]);

        let inline = "remotes = {}\n";
        std::fs::write(&path, inline).unwrap();
        assert!(add(&RemoteHostProfile::new("m", "m"), &path, &BTreeMap::new()).unwrap_err().contains("not written"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), inline);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn add_on_a_fresh_install_is_private_and_keeps_the_fresh_look() {
        let dir = std::env::temp_dir().join(format!("bt-remote-fresh-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let path = dir.join("bilterm").join("config.toml");
        add(&RemoteHostProfile::new("m", "m"), &path, &BTreeMap::new()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let cfg = crate::config::BiltermConfig::load(&path).unwrap().unwrap();
        assert_eq!(cfg.appearance, crate::config::BiltermConfig::fresh_install().appearance);
        assert!(cfg.remotes.contains_key("m"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn check_output_is_capped_on_both_streams() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "head -c 300000 /dev/zero; head -c 300000 /dev/zero >&2"]);
        let (_, out, err) = capped_output(cmd).unwrap();
        assert_eq!((out.len() as u64, err.len() as u64), (MAX_CHECK_OUTPUT, MAX_CHECK_OUTPUT));
    }

    #[test]
    fn check_verdicts_name_the_failure() {
        assert_eq!(judge(Some(0), "bilterm 3.7.0\n", "", "3.7.0"), Verdict::Ok { remote_version: "bilterm 3.7.0".into(), same: true });
        assert!(matches!(judge(Some(0), "bilterm 3.6.0\n", "", "3.7.0"), Verdict::Ok { same: false, .. }));
        assert!(matches!(judge(Some(255), "", "Permission denied\n", "x"), Verdict::SshFailed(e) if e == "Permission denied"));
        assert_eq!(judge(Some(127), "", "", "x"), Verdict::NoBilterm);
        assert!(matches!(judge(Some(3), "", "boom", "x"), Verdict::Other(3, _)));
    }

    #[test]
    fn check_argv_uses_profile_port_identity_and_binary() {
        let o = RemoteOpts { port: Some(22), identity_file: Some("/k".into()), bilterm_path: Some("/b/bilterm".into()) };
        let a = check_argv("h", &o);
        assert!(a.windows(2).any(|w| w == ["-p", "22"]) && a.windows(2).any(|w| w == ["-i", "/k"]));
        assert_eq!(a.last().map(String::as_str), Some("/b/bilterm --version"));
        assert!(check_argv("h", &RemoteOpts::default()).last().unwrap().contains(".cargo/bin"));
    }

    #[test]
    fn remote_attach_builds_thin_args_and_rejects_bad_scope() {
        assert_eq!(
            parse_remote_attach(&v(&["box", "--session", "ops", "--pane", "2,5", "--ro"]), None).unwrap(),
            v(&["--remote", "box", "--session", "ops", "--pane", "2,5", "--ro"])
        );
        assert_eq!(
            parse_remote_attach(&v(&["box", "--window=w1:ops"]), Some(std::path::Path::new("/tmp/c.toml"))).unwrap(),
            v(&["--remote", "box", "--window=w1:ops", "--config", "/tmp/c.toml"])
        );
        assert!(parse_remote_attach(&v(&[]), None).is_err());
        assert!(parse_remote_attach(&v(&["box", "--pane", "1", "--window", "w1:ops"]), None).is_err());
        assert!(parse_remote_attach(&v(&["box", "--session", "../evil"]), None).is_err());
        assert!(parse_remote_attach(&v(&["box", "--bogus"]), None).is_err());
    }
}
