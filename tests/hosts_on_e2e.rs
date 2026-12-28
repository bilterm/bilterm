//! Phase 72 (cross-host control) end to end with the REAL binary.
//!
//! "Machine A" (the local daemon) links to "machine B" (a second daemon in its own runtime dir).
//! `BILTERM_HOSTS_COMMAND` replaces `ssh -T DEST bilterm rpc-proxy` with
//! `env BILTERM_RUNTIME_DIR=<B> ... bilterm rpc-proxy --no-start`, so the real `rpc-proxy`,
//! control socket and peer-credential check run and no listener is added. `--no-start` is needed
//! because a template gets no automatic `--no-start` on reconnect.
//!
//! Each test owns two sandboxes; `Node::drop` stops its daemon and SIGKILLs only the processes
//! tagged with its own runtime dir. Declare the remote before the local one so the local daemon
//! (and its link's `rpc-proxy` children) goes first.
//!
//! `bilterm ctl`, `pane` and `agent` print the JSON-RPC reply and exit 0 also for an error reply,
//! so failures are asserted on the reply envelope, not on the exit status.
#![cfg(unix)]

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use bilterm::api::JsonValue;

const EXE: &str = env!("CARGO_BIN_EXE_bilterm");

struct Node {
    root: tempfile::TempDir,
    rt: PathBuf,
    home: PathBuf,
}

impl Node {
    fn new() -> Self {
        let root = common::short_tempdir();
        let (rt, home, bin) = (root.path().join("rt"), root.path().join("home"), root.path().join("bin"));
        for d in [&rt, &home, &bin] {
            bilterm::secure_fs::create_private_dir_all(d).unwrap();
        }
        // Silent audio players, so `say` never makes a sound and does not depend on the machine.
        for name in ["afplay", "paplay"] {
            std::fs::write(bin.join(name), "#!/bin/sh\nexit 0\n").unwrap();
            std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        Self { root, rt, home }
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(EXE);
        c.args(args).stdin(Stdio::null()).env("BILTERM_RUNTIME_DIR", &self.rt);
        for k in ["HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"] {
            c.env(k, &self.home);
        }
        let path = std::env::var_os("PATH").unwrap_or_default();
        let path = std::env::join_paths(std::iter::once(self.root.path().join("bin")).chain(std::env::split_paths(&path))).unwrap();
        c.env("PATH", path).env("SHELL", "/bin/sh").env("BILTERM_GUI", "0").env("BILTERM_RELAUNCHED", "1").env("BILTERM_DAEMON", "main");
        for k in ["BILTERM_SOCKET", "BILTERM_TOKEN_FILE", "BILTERM_PANE_ID", "BILTERM_INSTANCE_PID", "BILTERM_HOSTS_COMMAND", "TMUX"] {
            c.env_remove(k);
        }
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        common::run_with_deadline(self.cmd(args), common::PROCESS_DEADLINE)
    }

    /// `bilterm <args>` whose stdout is one JSON-RPC reply.
    fn reply(&self, args: &[&str]) -> JsonValue {
        let out = self.run(args);
        let text = common::stdout_of(&out);
        JsonValue::parse(text.trim()).unwrap_or_else(|| panic!("{args:?}: not JSON: {text:?}; stderr: {}", common::stderr_of(&out)))
    }

    fn ctl(&self, args: &[&str]) -> JsonValue {
        let mut all = vec!["ctl"];
        all.extend_from_slice(args);
        self.reply(&all)
    }

    /// Starts daemon `main`; `hosts_command` is set on this start only, never on the test process.
    fn start(&self, hosts_command: Option<&str>) {
        let mut c = self.cmd(&["daemon", "start", "main"]);
        if let Some(t) = hosts_command {
            c.env("BILTERM_HOSTS_COMMAND", t);
        }
        let out = common::run_with_deadline(c, common::PROCESS_DEADLINE);
        assert!(out.status.success(), "daemon start: {} {}", common::stdout_of(&out), common::stderr_of(&out));
        let ready = common::wait_until(common::PROCESS_DEADLINE, || {
            let out = common::stdout_of(&self.run(&["ctl", "daemon.status"]));
            self.sock().exists() && JsonValue::parse(out.trim()).is_some_and(|v| v.get("result").is_some())
        });
        assert!(ready, "daemon 'main' never answered");
    }

    fn sock(&self) -> PathBuf {
        self.rt.join("daemons/daemon-main.sock")
    }

    fn host_pid(&self) -> u32 {
        let raw = std::fs::read_to_string(self.rt.join("daemons/daemon-main.lock")).expect("daemon lock");
        bilterm::daemon::supervisor::DaemonLockRecord::from_json(&raw).expect("lock record").pid
    }

    fn write_config(&self, text: &str) {
        let dir = self.home.join("bilterm");
        bilterm::secure_fs::create_private_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.toml"), text).unwrap();
    }

    fn link_state(&self) -> Option<String> {
        let v = self.ctl(&["hosts.list"]);
        let hosts = v.get("result")?.get("hosts")?.as_array()?;
        let host = hosts.iter().find(|h| h.get("name").and_then(JsonValue::as_str) == Some("box"))?;
        host.get("state").and_then(JsonValue::as_str).map(str::to_string)
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        let mut stop = self.cmd(&["daemon", "stop", "main", "--force"]);
        stop.stdout(Stdio::null()).stderr(Stdio::null());
        let _ = stop.status();
        let entry = format!("BILTERM_RUNTIME_DIR={}", self.rt.display());
        common::wait_until(common::PROCESS_DEADLINE, || {
            let left = common::procs::pids_with_env_entry(entry.as_bytes());
            for &p in &left {
                // SAFETY: only processes carrying this sandbox's unique runtime dir.
                unsafe { libc::kill(p as i32, libc::SIGKILL) };
            }
            left.into_iter().all(|p| !common::procs::alive(p))
        });
    }
}

/// `(remote, local)` with link `box` (tag `gpu`) up through `[hosts] autoconnect`.
fn linked(allow_config_write: bool) -> (Node, Node) {
    let remote = Node::new();
    remote.start(None);
    let local = Node::new();
    local.write_config(&format!(
        "[api]\nallow_config_write = {allow_config_write}\n[hosts]\nautoconnect = [\"box\"]\n\
         [remotes.box]\nname = \"box\"\ndestination = \"box\"\ntags = [\"gpu\"]\n"
    ));
    let (rt, home) = (remote.rt.display(), remote.home.display());
    for p in [rt.to_string(), home.to_string(), EXE.to_string()] {
        assert!(!p.contains(char::is_whitespace), "BILTERM_HOSTS_COMMAND is split on whitespace; move the checkout / target dir: {p}");
    }
    let template = format!(
        "/usr/bin/env BILTERM_RUNTIME_DIR={rt} HOME={home} XDG_CONFIG_HOME={home} XDG_STATE_HOME={home} XDG_DATA_HOME={home} {EXE} rpc-proxy --no-start"
    );
    local.start(Some(&template));
    assert!(common::wait_until(common::PROCESS_DEADLINE, || local.link_state().as_deref() == Some("up")), "link never came up");
    (remote, local)
}

fn result(v: &JsonValue) -> &JsonValue {
    v.get("result").unwrap_or_else(|| panic!("expected a result: {}", v.to_json_string()))
}

fn error(v: &JsonValue) -> &str {
    v.get("error")
        .and_then(|e| e.get("message"))
        .and_then(JsonValue::as_str)
        .unwrap_or_else(|| panic!("expected an error: {}", v.to_json_string()))
}

fn text<'a>(v: &'a JsonValue, key: &str) -> &'a str {
    v.get(key).and_then(JsonValue::as_str).unwrap_or_else(|| panic!("no '{key}' in {}", v.to_json_string()))
}

fn pid(v: &JsonValue) -> u32 {
    v.get("pid").and_then(JsonValue::as_i64).unwrap_or_else(|| panic!("no pid in {}", v.to_json_string())) as u32
}

/// The single per-host entry of a tag reply.
fn only_entry(v: &JsonValue) -> &JsonValue {
    let entries = result(v).get("results").and_then(JsonValue::as_array).expect("results");
    assert_eq!(entries.len(), 1, "{}", v.to_json_string());
    assert_eq!(text(&entries[0], "host"), "box");
    &entries[0]
}

/// The instance prefixes of every `pane_key` in a `pane list` reply.
fn instances(v: &JsonValue) -> Vec<String> {
    let panes = result(v).get("panes").and_then(JsonValue::as_array).expect("panes");
    assert!(!panes.is_empty(), "no panes: {}", v.to_json_string());
    panes.iter().map(|p| text(p, "pane_key").split('.').next().unwrap().to_string()).collect()
}

/// `agent list` rows without the running `since_ms` clock.
fn agents(v: &JsonValue) -> Vec<String> {
    let rows = result(v).get("data").and_then(|d| d.get("agents")).and_then(JsonValue::as_array).expect("agents");
    rows.iter()
        .map(|r| match r {
            JsonValue::Object(m) => {
                let mut m = m.clone();
                m.remove("since_ms");
                JsonValue::Object(m).to_json_string()
            }
            other => other.to_json_string(),
        })
        .collect()
}

#[test]
fn on_runs_on_the_linked_daemon_not_this_one() {
    let (remote, local) = linked(true);
    let v = local.ctl(&["--on", "box", "daemon.status"]);
    assert_eq!(pid(result(&v)), remote.host_pid());
    assert_ne!(remote.host_pid(), local.host_pid());
    // Isolation: each daemon answers on a socket under its own runtime dir.
    assert_eq!(text(result(&v), "socket_path"), remote.sock().to_str().unwrap());
    let here = local.ctl(&["daemon.status"]);
    assert_eq!(text(result(&here), "socket_path"), local.sock().to_str().unwrap());
    assert_eq!(pid(result(&here)), local.host_pid());
}

#[test]
fn tag_fan_out_and_cli_subcommands_reach_the_linked_daemon() {
    let (remote, local) = linked(true);
    let v = local.ctl(&["--on", "@gpu", "daemon.status"]);
    let entry = only_entry(&v);
    assert_eq!(entry.get("ok").and_then(JsonValue::as_bool), Some(true));
    assert_eq!(pid(entry.get("result").expect("result")), remote.host_pid());

    let there = instances(&remote.reply(&["pane", "list"]));
    let here = instances(&local.reply(&["pane", "list"]));
    let forwarded = instances(&local.reply(&["pane", "list", "--on", "box"]));
    assert_eq!(forwarded, there);
    assert_ne!(forwarded, here);

    let forwarded = agents(&local.reply(&["agent", "list", "--on", "box"]));
    assert_eq!(forwarded, agents(&remote.reply(&["agent", "list"])));

    // `say --on` and `ctl --on .. speech.say` take the same path. The message text depends on
    // whether the first utterance is still queued, so compare the voice.
    let spoken = |v: &JsonValue| (text(result(v), "voice").to_string(), text(result(v), "message").starts_with("say: "));
    let say = local.reply(&["say", "--on", "box", "hello"]);
    let ctl = local.ctl(&["--on", "box", "speech.say", "{\"text\":\"hello\"}"]);
    assert_eq!(spoken(&say), spoken(&ctl));
}

#[test]
fn host_prefixed_selector_forwards_and_mistyped_prefix_stays_local() {
    let (remote, local) = linked(true);
    let sent = remote.ctl(&["pane.send", "{\"selector\":\"p1\",\"text\":\"echo BT_ON_REMOTE\\n\"}"]);
    assert!(sent.get("result").is_some(), "{}", sent.to_json_string());
    let marked = |v: &JsonValue| result(v).to_json_string().contains("BT_ON_REMOTE");
    assert!(common::wait_until(common::PROCESS_DEADLINE, || marked(&remote.ctl(&["pane.read", "{\"selector\":\"p1\"}"]))));
    assert!(marked(&local.ctl(&["pane.read", "{\"selector\":\"box:p1\"}"])), "box:p1 is answered by the remote");
    assert!(!marked(&local.ctl(&["pane.read", "{\"selector\":\"p1\"}"])), "p1 stays local");
    // Documented precedence: a mistyped host name is resolved on this host.
    let v = local.ctl(&["pane.read", "{\"selector\":\"bx:p1\"}"]);
    assert!(error(&v).contains("bx:p1"), "{}", error(&v));
}

#[test]
fn async_ticket_is_polled_to_done() {
    let (remote, local) = linked(true);
    let v = local.ctl(&["hosts.call", "{\"name\":\"@gpu\",\"method\":\"daemon.status\",\"async\":true}"]);
    assert_eq!(result(&v).get("hosts").map(JsonValue::to_json_string).as_deref(), Some("[\"box\"]"));
    let poll = format!("{{\"ticket\":\"{}\"}}", text(result(&v), "ticket"));
    let mut done = JsonValue::obj([("pending", JsonValue::Bool(true))]);
    let finished = common::wait_until(common::PROCESS_DEADLINE, || {
        done = local.ctl(&["hosts.result", &poll]);
        result(&done).get("state").and_then(JsonValue::as_str) == Some("done")
    });
    assert!(finished, "ticket never finished: {}", done.to_json_string());
    let entry = only_entry(&done);
    assert_eq!(entry.get("ok").and_then(JsonValue::as_bool), Some(true));
    assert_eq!(pid(entry.get("result").expect("result")), remote.host_pid());
    let unknown = local.ctl(&["hosts.result", "{\"ticket\":\"00\"}"]);
    assert!(error(&unknown).contains("unknown or expired ticket"));
}

#[test]
fn unknown_host_and_tag_matching_no_link_are_errors() {
    let (_remote, local) = linked(true);
    let v = local.ctl(&["--on", "ghost", "workspace.status"]);
    assert!(error(&v).contains("no host link named ghost"), "{}", error(&v));
    // Owner decision: an empty tag match is an error, never an empty `results` array.
    for v in [local.ctl(&["--on", "@none", "workspace.status"]), local.reply(&["say", "--on", "@none", "hi"])] {
        assert!(v.get("result").is_none());
        assert!(error(&v).contains("no host links tagged @none"), "{}", error(&v));
    }
}

#[test]
fn stopped_remote_is_a_per_host_failure_in_a_tag_result() {
    let (remote, local) = linked(true);
    let stopped = remote.run(&["daemon", "stop", "main", "--force"]);
    assert!(stopped.status.success(), "{}", common::stderr_of(&stopped));
    assert!(common::wait_until(common::PROCESS_DEADLINE, || local.link_state().is_some_and(|s| s != "up")), "link stayed up");

    let v = local.ctl(&["--on", "@gpu", "workspace.status"]);
    let entry = only_entry(&v);
    assert_eq!(entry.get("ok").and_then(JsonValue::as_bool), Some(false));
    assert!(!text(entry, "error").is_empty());
    for v in [local.ctl(&["--on", "box", "workspace.status"]), local.ctl(&["pane.read", "{\"selector\":\"box:p1\"}"])] {
        assert!(v.get("result").is_none(), "never answered locally: {}", v.to_json_string());
        assert!(error(&v).contains("box"), "{}", error(&v));
    }
}

#[test]
fn ctl_without_allow_config_write_is_refused_but_reads_work() {
    let (_remote, local) = linked(false);
    for args in [
        &["--on", "box", "workspace.status"][..],
        &["hosts.call", "{\"name\":\"box\",\"method\":\"workspace.status\"}"],
        &["pane.read", "{\"selector\":\"box:p1\"}"],
    ] {
        let v = local.ctl(args);
        assert!(error(&v).contains("allow_config_write"), "{args:?}: {}", error(&v));
    }
    assert_eq!(local.link_state().as_deref(), Some("up"), "hosts.list is a read");
    let v = local.ctl(&["hosts.result", "{\"ticket\":\"00\"}"]);
    assert!(error(&v).contains("unknown or expired ticket") && !error(&v).contains("allow_config_write"), "{}", error(&v));
}

/// `(unix listener basenames, TCP listener count)` of `pid`.
#[cfg(target_os = "linux")]
fn listeners(pid: u32) -> (Vec<String>, usize) {
    use std::collections::HashSet;
    let inodes: HashSet<String> = std::fs::read_dir(format!("/proc/{pid}/fd"))
        .expect("fd dir")
        .flatten()
        .filter_map(|e| std::fs::read_link(e.path()).ok())
        .filter_map(|t| t.to_str()?.strip_prefix("socket:[")?.strip_suffix(']').map(str::to_string))
        .collect();
    let mut unix: Vec<String> = std::fs::read_to_string("/proc/net/unix")
        .expect("/proc/net/unix")
        .lines()
        .filter_map(|l| {
            // Num RefCount Protocol Flags Type St Inode [Path]; flags 00010000 = listening.
            let f: Vec<&str> = l.split_whitespace().collect();
            (f.len() >= 7 && f[3] == "00010000" && inodes.contains(f[6]))
                .then(|| f.get(7).map_or("", |p| p.rsplit('/').next().unwrap_or(p)).to_string())
        })
        .collect();
    unix.sort();
    let tcp = ["/proc/net/tcp", "/proc/net/tcp6"]
        .iter()
        .filter_map(|p| std::fs::read_to_string(p).ok())
        .flat_map(|s| s.lines().skip(1).map(str::to_string).collect::<Vec<_>>())
        .filter(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            f.len() > 9 && f[3] == "0A" && inodes.contains(f[9])
        })
        .count();
    (unix, tcp)
}

/// The linked daemon listens on nothing the unlinked one lacks (the remote is the baseline: both
/// are started the same way).
#[cfg(target_os = "linux")]
#[test]
fn linking_adds_no_listener() {
    let (remote, local) = linked(true);
    let (here, here_tcp) = listeners(local.host_pid());
    let (there, _) = listeners(remote.host_pid());
    assert!(!there.is_empty(), "the control socket must show up as a listener");
    assert_eq!(here_tcp, 0);
    assert_eq!(here, there);
}

#[cfg(not(target_os = "linux"))]
#[test]
fn linking_adds_no_listener() {
    common::skip("listening sockets are read from /proc (Linux only)");
}
