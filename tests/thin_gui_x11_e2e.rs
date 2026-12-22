//! GUI thin client (`bilterm --thin-gui`, plan step 11e) end to end on a real X server (Xvfb):
//! the window attaches to host `main`, typed keys (real X input through XTEST) reach the host's
//! shell, the font zoom stays in the window, and after `kill -9` of the client a relaunch paints
//! the same screen from the same host and shell. What the window painted is read through the
//! `BILTERM_THIN_GUI_TEXT_DUMP` seam. Skipped (visibly) when Xvfb or xdotool is missing.
//! Plan step 11d: a host canvas scene is painted as a pixel surface in the window, and a host
//! `:fontsize` reaches the window as a font notice.
#![cfg(target_os = "linux")]

mod common;

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use bilterm::api::JsonValue;

const EXE: &str = env!("CARGO_BIN_EXE_bilterm");

struct Xvfb {
    child: Child,
    display: String,
}

impl Xvfb {
    fn start() -> Option<Self> {
        let mut child = Command::new("Xvfb")
            .args(["-displayfd", "1", "-screen", "0", "1280x800x24", "-nolisten", "tcp"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut line = String::new();
        BufReader::new(child.stdout.take()?).read_line(&mut line).ok()?;
        let n: u32 = line.trim().parse().ok()?;
        Some(Self { child, display: format!(":{n}") })
    }
}

impl Drop for Xvfb {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Rig {
    rt: PathBuf,
    home: PathBuf,
    x: Xvfb,
}

impl Rig {
    fn new(x: Xvfb) -> Self {
        let root = common::short_root().join(format!("bt-tgui-{}", bilterm::secure_fs::unique_suffix()));
        let (rt, home) = (root.join("rt"), root.join("home"));
        bilterm::secure_fs::create_private_dir_all(&rt).unwrap();
        bilterm::secure_fs::create_private_dir_all(&home).unwrap();
        Self { rt, home, x }
    }

    fn cmd(&self, program: &str) -> Command {
        let mut c = Command::new(program);
        c.env("BILTERM_RUNTIME_DIR", &self.rt).env("DISPLAY", &self.x.display).env_remove("BILTERM_DAEMON").env_remove("BILTERM_SOCKET");
        for k in ["HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"] {
            c.env(k, &self.home);
        }
        c.env("SHELL", "/bin/sh").env("TERM", "xterm-256color").stdin(Stdio::null());
        c
    }

    fn start_gui(&self, dump: &Path) -> Child {
        self.start_gui_with(dump, &[])
    }

    fn start_gui_with(&self, dump: &Path, extra: &[&str]) -> Child {
        self.cmd(EXE).arg("--thin-gui").args(extra).env("BILTERM_THIN_GUI_TEXT_DUMP", dump).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap()
    }

    fn xdotool(&self, args: &[&str]) -> String {
        let o = self.cmd("xdotool").args(args).output().unwrap();
        String::from_utf8_lossy(&o.stdout).into_owned()
    }

    /// Runs a colon command on the host (`wm.command` over `ctl`).
    fn host_command(&self, cmd: &str) {
        let params = format!("{{\"command\":\"{cmd}\"}}");
        let o = self.cmd(EXE).args(["ctl", "--daemon-name", "main", "wm.command", &params]).output().unwrap();
        assert!(o.status.success(), "{cmd}: {}", String::from_utf8_lossy(&o.stderr));
    }

    fn host_pid(&self) -> Option<u32> {
        let raw = std::fs::read_to_string(self.rt.join("daemons/daemon-main.lock")).ok()?;
        let pid = bilterm::daemon::supervisor::DaemonLockRecord::from_json(&raw).ok()?.pid;
        alive(pid).then_some(pid)
    }

    fn shells(&self) -> Vec<u32> {
        let Ok(o) = self.cmd(EXE).args(["ctl", "--daemon-name", "main", "daemon.host_state", "{}"]).output() else { return vec![] };
        let Some(v) = JsonValue::parse(String::from_utf8_lossy(&o.stdout).trim()) else { return vec![] };
        let r = v.get("result").cloned().unwrap_or(v);
        let Some(JsonValue::Array(panes)) = r.get("state").and_then(|s| s.get("panes")).cloned() else { return vec![] };
        panes.iter().filter_map(|p| p.get("child_pid")?.as_i64().map(|n| n as u32)).collect()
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

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = self.cmd(EXE).args(["daemon", "stop", "main", "--force"]).output();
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

fn wait_for(what: &str, mut f: impl FnMut() -> bool, show: impl Fn() -> String) {
    let end = Instant::now() + Duration::from_secs(60);
    while !f() {
        assert!(Instant::now() < end, "timeout waiting for {what}; painted:\n{}", show());
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

/// A `key=value` field of the dump's status line.
fn field(p: &Path, key: &str) -> Option<String> {
    let text = read(p);
    let line = text.lines().find(|l| l.starts_with("zoom="))?.to_string();
    line.split(' ').find_map(|kv| kv.strip_prefix(&format!("{key}=")).map(str::to_string))
}

fn painted_cells(p: &Path) -> usize {
    read(p).split("\n--\n").next().unwrap_or_default().chars().filter(|c| !c.is_whitespace()).count()
}

/// Focuses the bilterm window (no window manager under Xvfb) and returns its id.
fn focus(rig: &Rig) -> String {
    let id = rig.xdotool(&["search", "--sync", "--name", "bilterm"]).lines().next().unwrap_or_default().to_string();
    assert!(!id.is_empty(), "the bilterm window is mapped");
    rig.xdotool(&["windowfocus", "--sync", &id]);
    id
}

#[test]
fn typed_keys_reach_the_host_zoom_stays_local_and_kill9_relaunch_paints_the_same_screen() {
    if !common::has_program("xdotool") {
        return common::skip("xdotool is not installed");
    }
    let Some(x) = Xvfb::start() else { return common::skip("Xvfb is not installed or did not start") };
    let rig = Rig::new(x);
    let dump1 = rig.rt.join("painted-1.txt");
    let mut c1 = rig.start_gui(&dump1);
    wait_for("the first composed frame", || painted_cells(&dump1) > 20, || read(&dump1));
    wait_for("the host's shell", || !rig.shells().is_empty(), || read(&dump1));
    let (host, shell) = (rig.host_pid().expect("a host is running"), rig.shells()[0]);
    assert!(read(&dump1).contains("zoom=100 "), "starts at the configured scale:\n{}", read(&dump1));

    focus(&rig);
    // The marker never appears in what is typed (the shell joins it); blank lines first scroll
    // the answer out from under the floating command prompt.
    rig.xdotool(&["type", "--delay", "20", "A=M111; B=11; printf '\\n\\n\\n\\n\\n\\n\\n\\n%s\\n' $A$B"]);
    rig.xdotool(&["key", "Return"]);
    wait_for("the marker typed through the window", || read(&dump1).contains("M11111"), || read(&dump1));

    let cell_before = read(&dump1).lines().find(|l| l.starts_with("zoom=")).unwrap_or_default().to_string();
    rig.xdotool(&["key", "ctrl+equal"]);
    wait_for("the window's own zoom", || read(&dump1).contains("zoom=110 "), || read(&dump1));
    let cell_after = read(&dump1).lines().find(|l| l.starts_with("zoom=")).unwrap_or_default().to_string();
    assert_ne!(cell_before.split(' ').nth(1), cell_after.split(' ').nth(1), "a bigger font is a bigger cell: {cell_before} -> {cell_after}");
    assert_eq!(rig.host_pid(), Some(host));

    unsafe { libc::kill(c1.id() as i32, libc::SIGKILL) };
    let _ = c1.wait();
    std::thread::sleep(Duration::from_millis(300));
    assert!(alive(host) && alive(shell), "host and shell survive a SIGKILLed GUI client");

    let dump2 = rig.rt.join("painted-2.txt");
    let mut c2 = rig.start_gui(&dump2);
    wait_for("the same screen after relaunch", || read(&dump2).contains("M11111"), || read(&dump2));
    assert_eq!(rig.host_pid(), Some(host), "same host");
    assert_eq!(rig.shells(), vec![shell], "same shell, no new one");
    assert!(read(&dump2).contains("zoom=100 "), "a new window starts unzoomed: the zoom was never the host's");

    // 11d: a canvas scene drawn on the host is painted by the window as a pixel surface.
    assert_eq!(field(&dump2, "surfaces").as_deref(), Some("0"), "no pixels before the scene:\n{}", read(&dump2));
    rig.host_command(":canvas circle 12 12 6 fill");
    wait_for("the host scene painted as a surface", || field(&dump2, "surfaces").and_then(|n| n.parse::<usize>().ok()).is_some_and(|n| n >= 1), || read(&dump2));
    // 11d: `:fontsize` at the host is a font notice the window applies to its own font.
    rig.host_command(":fontsize 120%");
    wait_for("the host font notice applied", || read(&dump2).contains("zoom=120 "), || read(&dump2));
    assert_eq!(rig.host_pid(), Some(host));
    let _ = c2.kill();
    let _ = c2.wait();
}

#[test]
fn a_session_scoped_window_on_an_explicit_socket_shows_that_session_only() {
    if !common::has_program("xdotool") {
        return common::skip("xdotool is not installed");
    }
    let Some(x) = Xvfb::start() else { return common::skip("Xvfb is not installed or did not start") };
    let rig = Rig::new(x);
    let full = rig.rt.join("painted-full.txt");
    let mut c1 = rig.start_gui(&full);
    wait_for("the first composed frame", || painted_cells(&full) > 20, || read(&full));
    wait_for("the host's shell", || !rig.shells().is_empty(), || read(&full));
    let host = rig.host_pid().expect("a host is running");

    focus(&rig);
    rig.xdotool(&["type", "--delay", "20", "A=S222; B=22; printf '\\n\\n\\n\\n\\n\\n\\n\\n%s\\n' $A$B"]);
    rig.xdotool(&["key", "Return"]);
    wait_for("the marker in session default", || read(&full).contains("S22222"), || read(&full));

    // A new active session parks `default`; the full window follows the host to `front`.
    rig.host_command(":session new front");
    wait_for("the full window on the new session", || !read(&full).contains("S22222"), || read(&full));

    let sock = bilterm::attach::listener::attach_socket_path_in(&rig.rt, "main").unwrap();
    let scoped = rig.rt.join("painted-scoped.txt");
    let mut c2 = rig.start_gui_with(&scoped, &["--socket", sock.to_str().unwrap(), "--session", "default"]);
    wait_for("the parked session in the scoped window", || read(&scoped).contains("S22222"), || read(&scoped));
    assert!(!read(&full).contains("S22222"), "the scoped attach did not switch the host's active session:\n{}", read(&full));
    assert_eq!(rig.host_pid(), Some(host), "the scoped window used the running host, not a new one");

    for c in [&mut c1, &mut c2] {
        let _ = c.kill();
        let _ = c.wait();
    }
}

#[test]
fn thin_gui_refuses_remote_with_a_usage_error() {
    let home = common::short_root().join(format!("bt-tgui-remote-{}", bilterm::secure_fs::unique_suffix()));
    let mut cmd = Command::new(EXE);
    cmd.args(["--thin-gui", "--remote", "box"]).env("BILTERM_RUNTIME_DIR", home.join("rt")).env("DISPLAY", ":0").stdin(Stdio::null());
    for k in ["HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"] {
        cmd.env(k, &home);
    }
    let o = cmd.output().unwrap();
    let _ = std::fs::remove_dir_all(&home);
    assert_eq!(o.status.code(), Some(bilterm::attach::client::EXIT_USAGE), "stderr: {}", String::from_utf8_lossy(&o.stderr));
    assert!(String::from_utf8_lossy(&o.stderr).contains("--remote"));
}
