//! Keeper adoption into the per-user host `main` (thin-client plan PR 7), REAL binary on ptys:
//! an in-process UI quits (its shells move to `kept-<pid>`), then `--thin` starts or finds `main`
//! and `main` adopts the keeper. Same shell and background-process PIDs, nothing signalled (a
//! `trap` recorder in the shell), the shell's old `BILTERM_SOCKET` path keeps answering (now
//! served by `main`), name collisions get a suffix, and an in-process start while `main` runs
//! leaves `main` alone.
//!
//! Every daemon, keeper, shell and UI these tests start is reaped by `Rig::drop` (stop by name,
//! then SIGKILL anything still carrying this runtime dir in its environment).
#![cfg(unix)]

mod common;

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use bilterm::api::JsonValue;
use bilterm::daemon::auto_reattach::discover_kept_hosts;
use portable_pty::{native_pty_system, Child, CommandBuilder, PtySize};

const EXE: &str = env!("CARGO_BIN_EXE_bilterm");

struct Rig {
    rt: PathBuf,
    /// `XDG_RUNTIME_DIR` of every process here: in-process UIs keep their stable links in it.
    xdg: PathBuf,
    home: PathBuf,
    extra_pids: Vec<u32>,
}

impl Rig {
    fn new(tag: &str) -> Self {
        let root = common::short_root().join(format!("bt-adopt-{tag}-{}", bilterm::secure_fs::unique_suffix()));
        bilterm::secure_fs::create_private_dir_all(&root).unwrap();
        let (rt, home, xdg) = (root.join("rt"), root.join("home"), root.join("xdg"));
        for d in [&rt, &home, &xdg] {
            bilterm::secure_fs::create_private_dir_all(d).unwrap();
        }
        common::write_scripted_ui_config(&home, "");
        Self { rt, xdg, home, extra_pids: Vec::new() }
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(EXE);
        c.args(args).env("BILTERM_RUNTIME_DIR", &self.rt).env("XDG_RUNTIME_DIR", &self.xdg).env_remove("BILTERM_DAEMON").env_remove("BILTERM_SOCKET");
        c
    }

    fn kept(&self) -> Vec<String> {
        let mut v: Vec<String> = discover_kept_hosts(&self.rt).into_iter().map(|h| h.name).collect();
        v.sort();
        v
    }

    /// Child pids of a host's panes (`daemon.host_state`).
    fn shells(&self, daemon: &str) -> Vec<u32> {
        let Ok(o) = self.cmd(&["ctl", "--daemon-name", daemon, "daemon.host_state", "{}"]).output() else { return vec![] };
        let Some(v) = JsonValue::parse(String::from_utf8_lossy(&o.stdout).trim()) else { return vec![] };
        let r = v.get("result").cloned().unwrap_or(v);
        let Some(JsonValue::Array(panes)) = r.get("state").and_then(|s| s.get("panes")).cloned() else { return vec![] };
        panes.iter().filter_map(|p| p.get("child_pid")?.as_i64().map(|n| n as u32)).collect()
    }

    fn tagged_pids(&self) -> Vec<u32> {
        common::procs::pids_with_env_entry(format!("BILTERM_RUNTIME_DIR={}", self.rt.display()).as_bytes())
    }

    fn start(&self, args: &[&str]) -> Term {
        Term::start(self, args)
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = self.cmd(&["daemon", "stop", "main", "--force"]).output();
        for k in self.kept() {
            let _ = self.cmd(&["daemon", "stop", &k, "--force"]).output();
        }
        for _ in 0..3 {
            for p in self.tagged_pids().into_iter().chain(self.extra_pids.iter().copied()) {
                unsafe { libc::kill(p as i32, libc::SIGKILL) };
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = std::fs::remove_dir_all(self.rt.parent().unwrap());
    }
}

/// A bilterm on a pty (in-process or `--thin`); killed on drop.
struct Term {
    child: Box<dyn Child + Send + Sync>,
    writer: Box<dyn Write + Send>,
    _master: Box<dyn portable_pty::MasterPty + Send>,
}

impl Term {
    fn start(rig: &Rig, args: &[&str]) -> Self {
        let pair = native_pty_system().openpty(PtySize { rows: 30, cols: 100, pixel_width: 0, pixel_height: 0 }).unwrap();
        let mut cmd = CommandBuilder::new(EXE);
        for a in args {
            cmd.arg(a);
        }
        cmd.env("BILTERM_RUNTIME_DIR", &rig.rt);
        cmd.env("XDG_RUNTIME_DIR", &rig.xdg);
        for k in ["HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"] {
            cmd.env(k, &rig.home);
        }
        cmd.env("SHELL", "/bin/sh");
        cmd.env("TERM", "xterm-256color");
        cmd.env("BILTERM_GUI", "0");
        cmd.env("PATH", format!("{}:{}", rig.home.join("bin").display(), std::env::var("PATH").unwrap_or_default()));
        cmd.env("RUST_LOG", "bilterm=info");
        cmd.cwd(&rig.home);
        cmd.env_remove("BILTERM_DAEMON");
        cmd.env_remove("BILTERM_SOCKET");
        let child = pair.slave.spawn_command(cmd).unwrap();
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().unwrap();
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            while reader.read(&mut buf).is_ok_and(|n| n > 0) {}
        });
        let writer = pair.master.take_writer().unwrap();
        Self { child, writer, _master: pair.master }
    }

    fn send(&mut self, bytes: &[u8]) {
        self.writer.write_all(bytes).unwrap();
        self.writer.flush().unwrap();
    }

    fn wait_exit(&mut self) {
        let end = Instant::now() + Duration::from_secs(60);
        while self.child.try_wait().unwrap().is_none() {
            assert!(Instant::now() < end, "the UI did not exit");
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

impl Drop for Term {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !f() {
        assert!(Instant::now() < end, "timeout waiting for {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn alive(pid: u32) -> bool {
    common::procs::alive(pid)
}

fn wait_file(path: &Path) -> String {
    let mut out = String::new();
    wait_for(&format!("{} to be written", path.display()), || {
        out = std::fs::read_to_string(path).unwrap_or_default();
        out.trim().parse::<u32>().is_ok()
    });
    out.trim().to_string()
}

/// Reads `<pid> <BILTERM_SOCKET>` as a shell wrote it about itself. Asking the shell (not procfs)
/// works everywhere: macOS hides the environment of platform binaries such as `/bin/sh`.
fn read_shell_report(path: &Path) -> (u32, PathBuf) {
    let mut got = None;
    wait_for(&format!("{} to be written", path.display()), || {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        got = text.strip_suffix('\n').and_then(|l| l.split_once(' ')).and_then(|(p, s)| Some((p.parse().ok()?, PathBuf::from(s))));
        got.is_some()
    });
    got.unwrap()
}

/// Pid of the running host `main` (its daemon lock record).
fn main_pid(rig: &Rig) -> Option<u32> {
    let raw = std::fs::read_to_string(rig.rt.join("daemons/daemon-main.lock")).ok()?;
    bilterm::daemon::supervisor::DaemonLockRecord::from_json(&raw).ok().map(|r| r.pid).filter(|p| alive(*p))
}

/// True when `holder` owns the PTY master of `shell`'s controlling terminal. Works for any
/// session, active or not.
fn holds_pty_of(holder: u32, shell: u32) -> bool {
    common::procs::holds_pty_of(holder, shell)
}

/// Stable-dir listing and host log tail, for failure messages.
fn diag(rig: &Rig) -> String {
    let ls = Command::new("ls").arg("-lR").arg(&rig.xdg).arg(rig.rt.join("stable")).output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    let log = rig.cmd(&["daemon", "logs", "main", "-n", "30"]).output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    let list = rig.cmd(&["daemon", "list"]).output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    let ui_log = Command::new("sh").arg("-c").arg(format!("find {} -name 'bilterm.log*' | xargs tail -n 15", rig.home.display())).output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    format!("daemons:\n{list}\nstable dir:\n{ls}\nhost log:\n{log}\nui log:\n{ui_log}")
}

fn ctl_via_socket(rig: &Rig, sock: &Path) -> String {
    let o = rig.cmd(&["ctl", "workspace.status", "{}"]).env("BILTERM_SOCKET", sock).output().unwrap();
    String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr)
}

/// In-process UI: arms a signal recorder, starts a long background process, quits (handoff to a
/// `kept-<pid>` keeper). Returns `(keeper, shell pid, background process pid, recorder path,
/// the shell's own BILTERM_SOCKET)`.
fn inprocess_run_and_quit(rig: &mut Rig, tag: &str, args: &[&str]) -> (String, u32, u32, PathBuf, PathBuf) {
    let before = rig.kept();
    let mut ui = rig.start(args);
    std::thread::sleep(Duration::from_secs(3));
    let rec = rig.home.join(format!("signals-{tag}.txt"));
    let bg = rig.home.join(format!("bg-{tag}.pid"));
    ui.send(format!("trap 'echo SIG >> {}' HUP INT TERM QUIT USR1 USR2 PIPE\r", rec.display()).as_bytes());
    std::thread::sleep(Duration::from_millis(300));
    ui.send(format!("sleep 3000 & echo $! > {}\r", bg.display()).as_bytes());
    let bg_pid: u32 = wait_file(&bg).parse().unwrap();
    rig.extra_pids.push(bg_pid);
    let report = rig.home.join(format!("sock-{tag}.txt"));
    ui.send(format!("printf '%s %s\\n' \"$$\" \"$BILTERM_SOCKET\" > {}\r", report.display()).as_bytes());
    let (reported_shell, sock) = read_shell_report(&report);
    ui.send(b":quit!\r");
    ui.wait_exit();
    let mut keeper = String::new();
    wait_for("the keeper", || {
        let now: Vec<String> = rig.kept().into_iter().filter(|n| !before.contains(n)).collect();
        if let [k] = now.as_slice() {
            keeper = k.clone();
        }
        !keeper.is_empty()
    });
    let mut shell = None;
    wait_for("the keeper's shell", || {
        shell = rig.shells(&keeper).first().copied();
        shell.is_some()
    });
    let shell = shell.unwrap();
    rig.extra_pids.push(shell);
    assert_eq!(shell, reported_shell, "the keeper holds the shell that reported its socket");
    (keeper, shell, bg_pid, rec, sock)
}

#[test]
fn inprocess_quit_then_thin_start_adopts_the_keeper_into_main_with_the_same_pids() {
    let mut rig = Rig::new("first");
    let (keeper, shell, bg, rec, old_sock) = inprocess_run_and_quit(&mut rig, "a", &["--in-process"]);
    assert!(old_sock.parent().is_some_and(|p| p.ends_with("stable")), "stable path, got {old_sock:?}");
    assert!(alive(shell) && alive(bg));

    // The first thin start creates `main`, which adopts the keeper while loading.
    let _thin = rig.start(&["--thin"]);
    wait_for("the keeper to hand over and retire", || !rig.kept().contains(&keeper));
    wait_for("main to own the shell", || rig.shells("main").contains(&shell));
    assert!(holds_pty_of(main_pid(&rig).unwrap(), shell), "main holds the adopted terminal");
    assert!(alive(shell) && alive(bg), "adoption signals nothing");
    assert!(!rec.exists(), "no signal reached the shell: {:?}", std::fs::read_to_string(&rec));
    // The old UI's control-socket path now reaches `main` (stable alias degenerates to a constant).
    let end = Instant::now() + Duration::from_secs(20);
    while !ctl_via_socket(&rig, &old_sock).contains("pane_count") {
        assert!(Instant::now() < end, "the shell's original BILTERM_SOCKET {old_sock:?} does not answer\n{}", diag(&rig));
        std::thread::sleep(Duration::from_millis(200));
    }
    // New panes in `main` get the constant host path, which also answers.
    let hosted = bilterm::api::stable_socket::hosted_primary(&rig.rt, "main").unwrap();
    assert!(ctl_via_socket(&rig, &hosted).contains("pane_count"), "constant hosted path answers");
    assert_eq!(rig.shells("main").iter().filter(|p| **p == shell).count(), 1);
}

#[test]
fn running_main_pulls_a_new_keeper_on_thin_launch_with_a_session_suffix_and_inprocess_start_leaves_main_alone() {
    let mut rig = Rig::new("running");
    // `main` is up with its own shell first.
    let thin1 = rig.start(&["--thin"]);
    wait_for("main's shell", || !rig.shells("main").is_empty());
    let main_shell = rig.shells("main")[0];
    rig.extra_pids.push(main_shell);

    // An in-process UI (explicit) runs beside it, adopts nothing from `main`, and keeps on quit.
    let (keeper, shell, bg, rec, old_sock) = inprocess_run_and_quit(&mut rig, "b", &["--in-process"]);
    assert_eq!(rig.shells("main"), vec![main_shell], "the in-process UI did not touch main");
    assert!(alive(main_shell));

    // Another thin launch finds `main` running and has it adopt the keeper (`default` -> `default-2`).
    let _thin2 = rig.start(&["--thin"]);
    let end = Instant::now() + Duration::from_secs(40);
    while rig.kept().contains(&keeper) {
        assert!(Instant::now() < end, "the keeper did not retire\n{}", diag(&rig));
        std::thread::sleep(Duration::from_millis(200));
    }
    let host = main_pid(&rig).expect("main is running");
    wait_for("main to hold both shells' terminals", || holds_pty_of(host, shell) && holds_pty_of(host, main_shell));
    assert!(alive(shell) && alive(bg) && alive(main_shell), "nothing was signalled");
    assert!(!rec.exists(), "no signal reached the kept shell: {:?}", std::fs::read_to_string(&rec));
    let log = rig.cmd(&["daemon", "logs", "main", "-n", "50"]).output().unwrap();
    let log = String::from_utf8_lossy(&log.stdout);
    assert!(log.contains("default-2"), "the colliding session name was suffixed: {log}");
    wait_for("the old path to reach main", || ctl_via_socket(&rig, &old_sock).contains("pane_count"));
    drop(thin1);
}

/// An `ssh` stand-in first on `PATH`: records its pid, then echoes like a connected session.
fn fake_ssh(rig: &Rig) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let bin = rig.home.join("bin");
    bilterm::secure_fs::create_private_dir_all(&bin).unwrap();
    let pid_file = rig.home.join("ssh.pid");
    std::fs::write(bin.join("ssh"), format!("#!/bin/sh\necho $$ > '{}'\nexec cat\n", pid_file.display())).unwrap();
    std::fs::set_permissions(bin.join("ssh"), std::fs::Permissions::from_mode(0o700)).unwrap();
    pid_file
}

/// `main` shows an `:ssh` pane to `box` in its active session.
fn shows_ssh_pane(rig: &Rig) -> bool {
    let Ok(o) = rig.cmd(&["ctl", "--daemon-name", "main", "workspace.view_model", "{}"]).output() else { return false };
    let text = String::from_utf8_lossy(&o.stdout);
    text.contains(r#""mode":"ssh""#) && text.contains(r#""targetHost":"box""#)
}

#[test]
fn an_ssh_pane_survives_ui_quit_keeper_adoption_and_a_live_host_restart() {
    let mut rig = Rig::new("ssh");
    let ssh_pid_file = fake_ssh(&rig);
    let mut ui = rig.start(&["--in-process"]);
    std::thread::sleep(Duration::from_secs(3));
    let report = rig.home.join("sock-ssh.txt");
    ui.send(format!("printf '%s %s\\n' \"$$\" \"$BILTERM_SOCKET\" > {}\r", report.display()).as_bytes());
    let (shell, sock) = read_shell_report(&report);
    rig.extra_pids.push(shell);
    let o = rig.cmd(&["ctl", "wm.command", r#"{"command":":ssh me@box"}"#]).env("BILTERM_SOCKET", &sock).output().unwrap();
    let ssh: u32 = wait_file(&ssh_pid_file).parse().unwrap_or_else(|_| panic!("no ssh: {o:?}"));
    rig.extra_pids.push(ssh);

    // The terminal window is closed under the UI.
    unsafe { libc::kill(ui.child.process_id().unwrap() as i32, libc::SIGHUP) };
    ui.wait_exit();
    wait_for("a keeper holding the shell and the ssh pane", || {
        rig.kept().iter().any(|k| {
            let held = rig.shells(k);
            held.contains(&shell) && held.contains(&ssh)
        })
    });
    assert!(alive(shell) && alive(ssh), "quitting signals nothing");

    let _thin = rig.start(&["--thin"]);
    wait_for("main to own both", || {
        let held = rig.shells("main");
        held.contains(&shell) && held.contains(&ssh)
    });
    assert!(shows_ssh_pane(&rig), "still an ssh pane after adoption\n{}", diag(&rig));

    let old = main_pid(&rig).expect("main is running");
    let mut restart = rig.cmd(&["daemon", "restart", "--live", "main"]);
    for k in ["HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"] {
        restart.env(k, &rig.home);
    }
    let out = restart.env("SHELL", "/bin/sh").output().unwrap();
    assert!(out.status.success(), "live restart refused: {out:?}\n{}", diag(&rig));
    wait_for("the new host to own both", || {
        main_pid(&rig).is_some_and(|p| p != old && holds_pty_of(p, ssh) && holds_pty_of(p, shell))
    });
    assert!(alive(shell) && alive(ssh), "same processes");
    assert!(shows_ssh_pane(&rig), "still an ssh pane after the restart");
}
