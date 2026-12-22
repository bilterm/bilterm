//! `bilterm rpc-proxy` end to end with the REAL binary and piped (non-TTY) stdio: it finds or
//! starts the per-user host, relays line-delimited JSON-RPC between stdin/stdout and the host's
//! control socket, exits 0 when stdin closes and leaves the host running. With `--no-start` and
//! no host it fails with EXIT_IO and prints nothing on stdout.
//!
//! Each test uses its own runtime dir and HOME/XDG sandbox (never the real ~/.config or
//! ~/.local/state); `Sandbox::drop` stops the host and SIGKILLs anything still tagged with that
//! runtime dir.
#![cfg(unix)]

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use bilterm::api::JsonValue;
use bilterm::attach::client::{EXIT_IO, EXIT_USAGE};

const EXE: &str = env!("CARGO_BIN_EXE_bilterm");

struct Sandbox {
    rt: PathBuf,
    home: PathBuf,
}

impl Sandbox {
    fn new(tag: &str) -> Self {
        let root = common::short_root().join(format!("bt-rpc-proxy-{tag}-{}", bilterm::secure_fs::unique_suffix()));
        let (rt, home) = (root.join("rt"), root.join("home"));
        bilterm::secure_fs::create_private_dir_all(&rt).unwrap();
        bilterm::secure_fs::create_private_dir_all(&home).unwrap();
        Self { rt, home }
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(EXE);
        c.args(args).env("BILTERM_RUNTIME_DIR", &self.rt);
        for k in ["HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"] {
            c.env(k, &self.home);
        }
        c.env("SHELL", "/bin/sh").env("BILTERM_GUI", "0").env_remove("BILTERM_DAEMON").env_remove("BILTERM_SOCKET");
        c
    }

    fn host_pid(&self) -> Option<u32> {
        let raw = std::fs::read_to_string(self.rt.join("daemons/daemon-main.lock")).ok()?;
        bilterm::daemon::supervisor::DaemonLockRecord::from_json(&raw).ok().map(|r| r.pid).filter(|p| alive(*p))
    }

    fn tagged_pids(&self) -> Vec<u32> {
        let needle = format!("BILTERM_RUNTIME_DIR={}", self.rt.display()).into_bytes();
        let me = std::process::id();
        let mut out = Vec::new();
        for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
            let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else { continue };
            if pid == me {
                continue;
            }
            let Ok(env) = std::fs::read(e.path().join("environ")) else { continue };
            if env.split(|b| *b == 0).any(|kv| kv == needle.as_slice()) {
                out.push(pid);
            }
        }
        out
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = self.cmd(&["daemon", "stop", "main", "--force"]).output();
        for _ in 0..3 {
            for p in self.tagged_pids() {
                unsafe { libc::kill(p as i32, libc::SIGKILL) };
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = std::fs::remove_dir_all(self.rt.parent().unwrap());
    }
}

fn alive(pid: u32) -> bool {
    if unsafe { libc::kill(pid as i32, 0) } != 0 {
        return false;
    }
    std::fs::read_to_string(format!("/proc/{pid}/stat")).map_or(true, |s| !s.contains(") Z "))
}

fn wait_exit(child: &mut std::process::Child, within: Duration) -> Option<i32> {
    let end = Instant::now() + within;
    while Instant::now() < end {
        if let Some(st) = child.try_wait().unwrap() {
            return st.code();
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

#[test]
fn rpc_proxy_relays_workspace_status_and_leaves_host_running() {
    let sb = Sandbox::new("relay");
    let mut child = sb.cmd(&["rpc-proxy"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    stdin.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"workspace.status\",\"params\":{}}\n").unwrap();
    stdin.flush().unwrap();

    let mut line = String::new();
    let n = stdout.read_line(&mut line).expect("read JSON-RPC reply");
    if n == 0 {
        let mut err = String::new();
        let _ = child.stderr.take().unwrap().read_to_string(&mut err);
        panic!("expected a JSON-RPC reply line on stdout; stderr: {err}");
    }
    let reply = JsonValue::parse(&line).unwrap_or_else(|| panic!("stdout must be valid JSON-RPC, got: {line:?}"));
    assert_eq!(reply.get("id").and_then(JsonValue::as_i64), Some(1));
    let res = reply.get("result").unwrap_or_else(|| panic!("expected result, got: {line}"));
    assert!(res.get("panes").is_some(), "workspace.status missing panes: {line}");
    assert!(res.get("session").and_then(JsonValue::as_str).is_some(), "workspace.status missing session: {line}");
    assert!(res.get("sessions").is_some(), "workspace.status missing sessions: {line}");

    let host_pid = sb.host_pid().expect("host lock should exist after rpc-proxy started it");

    drop(stdin);
    let code = wait_exit(&mut child, Duration::from_secs(30));
    let mut err = String::new();
    let _ = child.stderr.take().unwrap().read_to_string(&mut err);
    assert_eq!(code, Some(0), "rpc-proxy exit code; stderr: {err}");
    assert!(alive(host_pid), "host {host_pid} must keep running after rpc-proxy exits");
}

#[test]
fn rpc_proxy_no_start_without_a_host_is_exit_io_and_silent_on_stdout() {
    let sb = Sandbox::new("nostart");
    let out = sb.cmd(&["rpc-proxy", "--no-start"]).stdin(Stdio::null()).output().unwrap();
    assert_eq!(out.status.code(), Some(EXIT_IO), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    assert!(out.stdout.is_empty(), "stdout must stay empty, got {:?}", out.stdout);
    assert!(!out.stderr.is_empty(), "a one-line diagnostic on stderr");
    assert!(sb.host_pid().is_none(), "--no-start never starts a host");
}

#[test]
fn rpc_proxy_bad_host_name_is_a_usage_error() {
    let sb = Sandbox::new("usage");
    let out = sb.cmd(&["rpc-proxy", "--host", "../x"]).stdin(Stdio::null()).output().unwrap();
    assert_eq!(out.status.code(), Some(EXIT_USAGE));
    assert!(out.stdout.is_empty());
}
