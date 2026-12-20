//! `bilterm attach-proxy` end to end with the REAL binary and piped (non-TTY) stdio: it finds or
//! starts the per-user host, relays the v2 attach protocol between stdin/stdout and the host's
//! attach socket, exits 0 when stdin closes and leaves the host running. With `--no-start` and
//! no host it fails with EXIT_IO and prints nothing on stdout.
//!
//! Each test uses its own runtime dir and HOME/XDG sandbox (never the real ~/.config or
//! ~/.local/state); `Sandbox::drop` stops the host and SIGKILLs anything still tagged with that
//! runtime dir.
#![cfg(unix)]

mod common;

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use bilterm::attach::client::EXIT_IO;
use bilterm::attach::frame::{Direction, FrameReader, ATTACH_PROTO_VERSION};
use bilterm::attach::msg::{ClientKind, ClientMsg, HostMsg, Role};

const EXE: &str = env!("CARGO_BIN_EXE_bilterm");

struct Sandbox {
    rt: PathBuf,
    home: PathBuf,
}

impl Sandbox {
    fn new(tag: &str) -> Self {
        let root = common::short_root().join(format!("bt-proxy-{tag}-{}", bilterm::secure_fs::unique_suffix()));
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
fn proxy_relays_the_v2_handshake_and_exits_cleanly_leaving_the_host_running() {
    let sb = Sandbox::new("relay");
    let mut child = sb.cmd(&["attach-proxy"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    // Every byte the proxy prints goes through this channel, so the whole of stdout is checked.
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    let reader = std::thread::spawn(move || {
        let mut buf = [0u8; 16 * 1024];
        while let Ok(n) = stdout.read(&mut buf) {
            if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let mut frames = FrameReader::new(Direction::HostToClient);
    let mut pending = std::collections::VecDeque::new();
    let mut next_msg = |what: &str| -> HostMsg {
        let end = Instant::now() + Duration::from_secs(60);
        loop {
            if let Some(f) = pending.pop_front() {
                match HostMsg::decode(&f) {
                    Ok(m) => return m,
                    Err(bilterm::attach::msg::MsgError::UnknownType(_)) => continue,
                    Err(e) => panic!("bad host message: {e:?}"),
                }
            }
            let left = end.saturating_duration_since(Instant::now());
            let chunk = rx.recv_timeout(left).unwrap_or_else(|_| panic!("timeout waiting for {what}"));
            pending.extend(frames.push_all(&chunk).expect("stdout carries only attach frames"));
        }
    };

    let send = |w: &mut std::process::ChildStdin, m: &ClientMsg| {
        w.write_all(&m.encode().unwrap()).unwrap();
        w.flush().unwrap();
    };
    send(
        &mut stdin,
        &ClientMsg::Hello {
            proto_min: 1,
            proto_max: ATTACH_PROTO_VERSION,
            client_kind: ClientKind::Tui,
            client_name: "proxy-e2e".into(),
            caps: vec!["compose".into()],
        },
    );
    let HostMsg::HelloOk { proto, caps, host_pid, .. } = next_msg("HelloOk") else { panic!("expected HelloOk") };
    assert!(proto >= 2 && caps.iter().any(|c| c == "compose"), "v2 compose host (proto {proto}, caps {caps:?})");
    send(&mut stdin, &ClientMsg::ClientInfo { info: bilterm::thin::term::client_info() });
    send(&mut stdin, &ClientMsg::Attach { session: "@screen".into(), role: Role::Rw, cols: 80, rows: 24, pane_filter: None, scope: None, window: None });
    // A screen frame arrives through the relay.
    loop {
        match next_msg("a screen frame") {
            HostMsg::Layout { .. } | HostMsg::Snapshot { .. } | HostMsg::Delta { .. } => break,
            HostMsg::Error { code, message } => panic!("host error {code:?}: {message}"),
            _ => {}
        }
    }

    // Close stdin: the proxy half-closes, drains, and exits 0.
    drop(stdin);
    let code = wait_exit(&mut child, Duration::from_secs(30));
    let mut err = String::new();
    let _ = child.stderr.take().unwrap().read_to_string(&mut err);
    assert_eq!(code, Some(0), "proxy exit code; stderr: {err}");
    drop(rx);
    let _ = reader.join();
    // Quitting the proxy never touches the host.
    assert!(alive(host_pid), "host {host_pid} still running after the proxy exited");
    assert_eq!(sb.host_pid(), Some(host_pid));
}

#[test]
fn no_start_without_a_host_is_exit_io_and_silent_on_stdout() {
    let sb = Sandbox::new("nostart");
    let out = sb.cmd(&["attach-proxy", "--no-start"]).stdin(Stdio::null()).output().unwrap();
    assert_eq!(out.status.code(), Some(EXIT_IO), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    assert!(out.stdout.is_empty(), "stdout must stay empty, got {:?}", out.stdout);
    assert!(!out.stderr.is_empty(), "a one-line diagnostic on stderr");
    assert!(sb.host_pid().is_none(), "--no-start never starts a host");
}

#[test]
fn bad_host_name_is_a_usage_error() {
    let sb = Sandbox::new("usage");
    let out = sb.cmd(&["attach-proxy", "--host", "../x"]).stdin(Stdio::null()).output().unwrap();
    assert_eq!(out.status.code(), Some(bilterm::attach::client::EXIT_USAGE));
    assert!(out.stdout.is_empty());
}
