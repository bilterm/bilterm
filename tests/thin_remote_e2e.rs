//! Thin client over other transports, end to end with the REAL binary on a pseudo-terminal:
//! `--socket PATH` attaches to a running host's attach socket and Ctrl-Q detaches with the host
//! still alive; `--remote HOST` runs the remote command (here `bilterm attach-proxy` directly, via
//! `BILTERM_REMOTE_COMMAND`, standing in for `ssh HOST bilterm attach-proxy`) and speaks the attach
//! protocol over its stdin/stdout, shows where it is attached, surfaces the command's stderr when
//! it fails, and `:quit --end` ends the host.
#![cfg(unix)]

mod common;

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use portable_pty::{native_pty_system, Child, CommandBuilder, PtySize};

const EXE: &str = env!("CARGO_BIN_EXE_bilterm");
const ROWS: u16 = 30;
const COLS: u16 = 100;

/// A private runtime dir and home; `Drop` stops host `main` and SIGKILLs anything still
/// carrying this runtime dir in its environment (host, supervisor, shells, relays).
struct Rig {
    rt: PathBuf,
    home: PathBuf,
}

impl Rig {
    fn new(tag: &str) -> Self {
        let root = common::short_root().join(format!("bt-trem-{tag}-{}", bilterm::secure_fs::unique_suffix()));
        let (rt, home) = (root.join("rt"), root.join("home"));
        bilterm::secure_fs::create_private_dir_all(&rt).unwrap();
        bilterm::secure_fs::create_private_dir_all(&home).unwrap();
        common::write_scripted_ui_config(&home, "");
        Self { rt, home }
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(EXE);
        c.args(args).env("BILTERM_RUNTIME_DIR", &self.rt).env("HOME", &self.home).env_remove("BILTERM_DAEMON").env_remove("BILTERM_SOCKET");
        c
    }

    fn attach_sock(&self) -> PathBuf {
        bilterm::attach::listener::attach_socket_path_in(&self.rt, "main").unwrap()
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

    /// `bilterm` on a pty with `args` (no `--thin` unless given) and extra environment.
    fn client(&self, args: &[&str], env: &[(&str, &str)]) -> Thin {
        Thin::spawn(self, args, env)
    }

    /// Starts host `main` the ordinary way (a local `--thin` launch), then detaches.
    fn start_host(&self) -> u32 {
        let mut t = self.client(&["--thin"], &[]);
        ready(&t);
        type_marker(&mut t, 12345);
        detach(&mut t);
        self.host_pid().expect("a host is running")
    }
}

impl Drop for Rig {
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

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !f() {
        assert!(Instant::now() < end, "timeout waiting for {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

struct Thin {
    child: Box<dyn Child + Send + Sync>,
    writer: Box<dyn Write + Send>,
    _master: Box<dyn portable_pty::MasterPty + Send>,
    parser: Arc<Mutex<vt100_ctt::Parser>>,
    raw: Arc<Mutex<Vec<u8>>>,
}

impl Thin {
    fn spawn(rig: &Rig, args: &[&str], env: &[(&str, &str)]) -> Self {
        let pair = native_pty_system().openpty(PtySize { rows: ROWS, cols: COLS, pixel_width: 0, pixel_height: 0 }).unwrap();
        let mut cmd = CommandBuilder::new(EXE);
        for a in args {
            cmd.arg(a);
        }
        cmd.env("BILTERM_RUNTIME_DIR", &rig.rt);
        for k in ["HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"] {
            cmd.env(k, &rig.home);
        }
        cmd.env("SHELL", "/bin/sh");
        cmd.env("TERM", "xterm-256color");
        cmd.env("BILTERM_GUI", "0");
        cmd.env_remove("BILTERM_DAEMON");
        cmd.env_remove("BILTERM_REMOTE_COMMAND");
        for (k, v) in env {
            cmd.env(k, v);
        }
        let child = pair.slave.spawn_command(cmd).unwrap();
        drop(pair.slave);
        let parser = Arc::new(Mutex::new(vt100_ctt::Parser::new(ROWS, COLS, 0)));
        let raw = Arc::new(Mutex::new(Vec::new()));
        let mut reader = pair.master.try_clone_reader().unwrap();
        let (p, r) = (parser.clone(), raw.clone());
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                p.lock().unwrap().process(&buf[..n]);
                r.lock().unwrap().extend_from_slice(&buf[..n]);
            }
        });
        let writer = pair.master.take_writer().unwrap();
        Self { child, writer, _master: pair.master, parser, raw }
    }

    fn send(&mut self, bytes: &[u8]) {
        self.writer.write_all(bytes).unwrap();
        self.writer.flush().unwrap();
    }

    fn screen(&self) -> String {
        self.parser.lock().unwrap().screen().contents()
    }

    fn raw_text(&self) -> String {
        String::from_utf8_lossy(&self.raw.lock().unwrap()).to_string()
    }

    fn wait_screen(&self, what: &str, f: impl Fn(&str) -> bool) {
        let end = Instant::now() + Duration::from_secs(60);
        loop {
            let s = self.screen();
            if f(&s) {
                return;
            }
            assert!(Instant::now() < end, "timeout waiting for {what}; screen:\n{s}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Waits for `needle` in everything the client wrote (its stderr included).
    fn wait_raw(&self, needle: &str) -> String {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            let t = self.raw_text();
            if t.contains(needle) || Instant::now() > end {
                return t;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn wait_exit(&mut self) -> u32 {
        let end = Instant::now() + Duration::from_secs(60);
        loop {
            if let Some(s) = self.child.try_wait().ok().flatten() {
                return s.exit_code();
            }
            assert!(Instant::now() < end, "the client did not exit; screen:\n{}", self.screen());
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

impl Drop for Thin {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

fn ready(t: &Thin) {
    t.wait_screen("the composed workspace", |s| s.contains("bilterm") || s.lines().filter(|l| !l.trim().is_empty()).count() > 3);
}

fn type_marker(t: &mut Thin, value: u32) -> String {
    let mark = format!("M{value}");
    let (a, b) = (format!("M{}", value / 100), format!("{:02}", value % 100));
    t.send(format!("A={a}; B={b}; printf '\\n\\n\\n\\n\\n\\n\\n\\n%s\\n' $A$B\r").as_bytes());
    t.wait_screen(&mark, |s| s.contains(&mark));
    mark
}

/// Ctrl-Q then "quit client" in the Exit Guard: the client detaches and exits 0.
fn detach(t: &mut Thin) {
    t.send(&[0x11]);
    t.wait_screen("the exit guard", |s| s.to_lowercase().contains("quit client") || s.to_lowercase().contains("detach"));
    t.send(b"q");
    assert_eq!(t.wait_exit(), 0);
}

/// `--remote` through the real proxy: what `ssh HOST bilterm attach-proxy ARGS` runs remotely.
fn proxy_command(args: &str) -> String {
    format!("{EXE} attach-proxy {args}").trim_end().to_string()
}

#[test]
fn transport_flags_conflict_is_a_usage_error() {
    let rig = Rig::new("usage");
    let mut t = rig.client(&["--remote", "h", "--socket", "/nowhere.sock"], &[]);
    assert_eq!(t.wait_exit(), 2);
    let text = t.wait_raw("mutually exclusive");
    assert!(text.contains("mutually exclusive"), "{text}");
    let mut t = rig.client(&["--remote", "-oProxyCommand=false"], &[]);
    assert_eq!(t.wait_exit(), 2, "an option-looking destination is refused before anything runs");
    assert!(rig.host_pid().is_none(), "nothing was started");
}

#[test]
fn socket_attaches_to_a_running_host_and_quit_detaches() {
    let rig = Rig::new("sock");
    let host = rig.start_host();
    let sock = rig.attach_sock();
    // No `--thin`: `--socket` selects the thin client by itself.
    let mut t = rig.client(&["--socket", sock.to_str().unwrap()], &[]);
    t.wait_screen("the same workspace over --socket", |s| s.contains("M12345"));
    type_marker(&mut t, 23456);
    detach(&mut t);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(rig.host_pid(), Some(host), "the host keeps running after a detach");
    let mut t = rig.client(&["--thin"], &[]);
    t.wait_screen("what was typed over --socket", |s| s.contains("M23456"));
    detach(&mut t);
    // A socket that is not there: clear error, nothing started.
    let mut t = rig.client(&["--socket", "/nonexistent-bt/attach.sock"], &[]);
    assert_eq!(t.wait_exit(), 1);
    let text = t.wait_raw("cannot attach");
    assert!(text.contains("cannot attach"), "{text}");
}

#[test]
fn remote_proxy_attaches_names_the_host_and_quit_end_ends_it() {
    let rig = Rig::new("remote");
    let host = rig.start_host();
    let cmd = proxy_command("");
    let env = [("BILTERM_REMOTE_COMMAND", cmd.as_str())];
    let mut t = rig.client(&["--remote", "fakehost"], &env);
    t.wait_screen("the remote attach notice", |s| s.contains("host main on fakehost"));
    t.wait_screen("the workspace over the proxy", |s| s.contains("M12345"));
    type_marker(&mut t, 34567);
    detach(&mut t);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(rig.host_pid(), Some(host), "a detach over --remote leaves the host running");

    let mut t = rig.client(&["--remote", "fakehost"], &env);
    t.wait_screen("the same workspace again", |s| s.contains("M34567"));
    // Open the command bar first: keys typed before it is up would reach the shell instead.
    t.send(b":");
    t.wait_screen("the command bar", |s| s.contains("Command"));
    t.send(b"quit --end\r");
    assert_eq!(t.wait_exit(), 0);
    wait_for("the host to end", || !alive(host));
}

#[test]
fn a_failing_remote_command_shows_its_stderr() {
    // `--no-start` with no host: the proxy exits 1 and says why on stderr.
    let rig = Rig::new("rfail");
    let cmd = proxy_command("--no-start");
    let mut t = rig.client(&["--remote", "nohost"], &[("BILTERM_REMOTE_COMMAND", cmd.as_str())]);
    assert_eq!(t.wait_exit(), 1);
    let text = t.wait_raw("bilterm attach-proxy:");
    assert!(text.contains("host main on nohost") && text.contains("bilterm attach-proxy:"), "{text}");
    assert!(rig.host_pid().is_none(), "nothing was started");
}
