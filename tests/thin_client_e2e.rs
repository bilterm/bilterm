//! Thin TUI client (`bilterm --thin`, thin-client plan PR 5) end to end with the REAL binary on a
//! pseudo-terminal: the client owns no terminals, so killing it, closing its terminal or quitting
//! it never touches the host or its shells; `:quit --end` ends the host; concurrent launches
//! share one host; the client reconnects when the host restarts; an old/unreachable host is a
//! clear error, never a competing in-process UI.
//!
//! Every test registers its runtime dir with `Rig`, whose `Drop` stops the host and SIGKILLs any
//! process that still carries that runtime dir in its environment (hosts, supervisors, shells),
//! so a failing test cannot leave orphans behind.
#![cfg(unix)]

mod common;

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bilterm::api::JsonValue;
use portable_pty::{native_pty_system, Child, CommandBuilder, PtySize};

const EXE: &str = env!("CARGO_BIN_EXE_bilterm");
const ROWS: u16 = 30;
const COLS: u16 = 100;

struct Rig {
    rt: PathBuf,
    home: PathBuf,
    /// `SHELL` for the host's panes.
    shell: PathBuf,
}

impl Rig {
    fn new(tag: &str) -> Self {
        let root = common::short_root().join(format!("bt-thin-{tag}-{}", bilterm::secure_fs::unique_suffix()));
        bilterm::secure_fs::create_private_dir_all(&root).unwrap();
        let (rt, home) = (root.join("rt"), root.join("home"));
        bilterm::secure_fs::create_private_dir_all(&rt).unwrap();
        bilterm::secure_fs::create_private_dir_all(&home).unwrap();
        Self { rt, home, shell: PathBuf::from("/bin/sh") }
    }

    /// A rig whose shell is Bash invoked as `sh` (what `/bin/sh` is on Arch and Fedora): Readline,
    /// POSIX mode, no `OSC 133` integration. `None` when the box has no Bash.
    fn with_bash_as_sh(tag: &str) -> Option<Self> {
        let bash = ["/bin/bash", "/usr/bin/bash"].into_iter().map(PathBuf::from).find(|p| p.exists())?;
        let mut rig = Self::new(tag);
        let bin = rig.home.join("bin");
        bilterm::secure_fs::create_private_dir_all(&bin).unwrap();
        std::os::unix::fs::symlink(bash, bin.join("sh")).unwrap();
        rig.shell = bin.join("sh");
        Some(rig)
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(EXE);
        c.args(args).env("BILTERM_RUNTIME_DIR", &self.rt).env_remove("BILTERM_DAEMON").env_remove("BILTERM_SOCKET");
        c
    }

    fn lock_pid(&self) -> Option<u32> {
        let raw = std::fs::read_to_string(self.rt.join("daemons/daemon-main.lock")).ok()?;
        bilterm::daemon::supervisor::DaemonLockRecord::from_json(&raw).ok().map(|r| r.pid)
    }

    /// Host pid, only while a process really holds the lock.
    fn host_pid(&self) -> Option<u32> {
        self.lock_pid().filter(|p| alive(*p))
    }

    /// Child pids of the host's panes (`daemon.host_state`).
    fn shells(&self) -> Vec<u32> {
        let Some(o) = common::stdout_within(self.cmd(&["ctl", "--daemon-name", "main", "daemon.host_state", "{}"]), common::PROCESS_DEADLINE) else { return vec![] };
        let Some(v) = JsonValue::parse(String::from_utf8_lossy(&o).trim()) else { return vec![] };
        let r = v.get("result").cloned().unwrap_or(v);
        let Some(JsonValue::Array(panes)) = r.get("state").and_then(|s| s.get("panes")).cloned() else { return vec![] };
        panes.iter().filter_map(|p| p.get("child_pid")?.as_i64().map(|n| n as u32)).collect()
    }

    fn start_thin(&self, extra: &[&str]) -> Thin {
        Thin::start(self, extra)
    }

    /// Processes (other than this test) whose environment names this runtime dir.
    fn tagged_pids(&self) -> Vec<u32> {
        common::procs::pids_with_env_entry(format!("BILTERM_RUNTIME_DIR={}", self.rt.display()).as_bytes())
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = common::stdout_within(self.cmd(&["daemon", "stop", "main", "--force"]), common::PROCESS_DEADLINE);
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
    // A zombie still answers kill(0); treat it as gone.
    common::procs::alive(pid)
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !f() {
        assert!(Instant::now() < end, "timeout waiting for {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// A `bilterm --thin` running on a pty; its screen is tracked by a vt100 parser.
struct Thin {
    child: Box<dyn Child + Send + Sync>,
    writer: Box<dyn Write + Send>,
    master: Option<Box<dyn portable_pty::MasterPty + Send>>,
    parser: Arc<Mutex<vt100_ctt::Parser>>,
    raw: Arc<Mutex<Vec<u8>>>,
}

impl Thin {
    fn start(rig: &Rig, extra: &[&str]) -> Self {
        Self::spawn(rig, true, extra)
    }

    fn spawn(rig: &Rig, thin_flag: bool, extra: &[&str]) -> Self {
        Self::spawn_env(rig, thin_flag, extra, &[], &[])
    }

    /// As [`Self::spawn`] with extra environment (`set`) and variables removed (`unset`).
    fn spawn_env(rig: &Rig, thin_flag: bool, extra: &[&str], set: &[(&str, &str)], unset: &[&str]) -> Self {
        let pair = native_pty_system().openpty(PtySize { rows: ROWS, cols: COLS, pixel_width: 0, pixel_height: 0 }).unwrap();
        let mut cmd = CommandBuilder::new(EXE);
        if thin_flag {
            cmd.arg("--thin");
        }
        for a in extra {
            cmd.arg(a);
        }
        cmd.env("BILTERM_RUNTIME_DIR", &rig.rt);
        for k in ["HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"] {
            cmd.env(k, &rig.home);
        }
        cmd.env("SHELL", &rig.shell);
        cmd.env("TERM", "xterm-256color");
        cmd.env("BILTERM_GUI", "0");
        cmd.env_remove("BILTERM_DAEMON");
        for (k, v) in set {
            cmd.env(k, v);
        }
        for k in unset {
            cmd.env_remove(k);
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
        Self { child, writer, master: Some(pair.master), parser, raw }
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

    fn pid(&self) -> u32 {
        self.child.process_id().unwrap()
    }

    fn exit_code(&mut self) -> Option<u32> {
        self.child.try_wait().ok().flatten().map(|s| s.exit_code())
    }

    fn wait_exit(&mut self) -> u32 {
        let end = Instant::now() + Duration::from_secs(60);
        loop {
            if let Some(c) = self.exit_code() {
                return c;
            }
            assert!(Instant::now() < end, "the thin client did not exit; screen:\n{}", self.screen());
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Closes the terminal (the master side), as closing a terminal window does.
    fn close_terminal(&mut self) {
        self.master = None;
        let w: Box<dyn Write + Send> = Box::new(std::io::sink());
        self.writer = w;
    }
}

impl Drop for Thin {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

fn ready(t: &Thin) {
    let pid = t.pid();
    t.wait_screen("the composed workspace", |s| {
        // A client that exited (e.g. `bilterm: timed out ... host`) has "bilterm" on screen too:
        // report its last screen here instead of a later, misleading "the host's shell" timeout.
        assert!(alive(pid), "the thin client exited before its workspace was up; screen:\n{s}");
        s.contains("bilterm") || s.lines().filter(|l| !l.trim().is_empty()).count() > 3
    });
}

/// Has the shell compute `M<value>` (the literal never appears in what was typed) and waits for
/// the answer on screen. Blank lines first scroll the answer out from under the command prompt.
fn type_marker(t: &mut Thin, value: u32) -> String {
    let mark = format!("M{value}");
    let (a, b) = (format!("M{}", value / 100), format!("{:02}", value % 100));
    t.send(format!("A={a}; B={b}; printf '\\n\\n\\n\\n\\n\\n\\n\\n%s\\n' $A$B\r").as_bytes());
    t.wait_screen(&mark, |s| s.contains(&mark));
    mark
}

#[test]
fn punctuation_and_shifted_keys_reach_the_prompt_intact() {
    let rig = Rig::new("punct");
    let mut t = rig.start_thin(&[]);
    ready(&t);
    let typed = "echo (a)[b]{c}<d>|e;f&g~!@#%^*_+=:,.?/";
    t.send(typed.as_bytes());
    t.wait_screen("the typed punctuation", |s| s.contains(typed));
}

fn first_run(rig: &Rig, value: u32) -> (Thin, u32, u32) {
    let mut t = rig.start_thin(&[]);
    ready(&t);
    wait_for("the host's shell", || !rig.shells().is_empty());
    type_marker(&mut t, value);
    let host = rig.host_pid().expect("a host is running");
    (t, host, rig.shells()[0])
}

#[test]
fn sigkilled_client_leaves_everything_and_relaunch_shows_the_same_screen_and_pids() {
    let rig = Rig::new("kill9");
    let (mut t1, host, shell) = first_run(&rig, 11111);
    assert_eq!(rig.shells().len(), 1, "one shell, owned by the host");
    assert!(
        !common::procs::children(t1.pid()).contains(&shell),
        "the client never spawns a shell itself"
    );
    unsafe { libc::kill(t1.pid() as i32, libc::SIGKILL) };
    t1.wait_exit();
    assert!(alive(host) && alive(shell), "host and shell survive a SIGKILLed client");
    assert_eq!(rig.host_pid(), Some(host));

    let t2 = rig.start_thin(&[]);
    t2.wait_screen("the same screen", |s| s.contains("M11111"));
    assert_eq!(rig.host_pid(), Some(host), "same host");
    assert_eq!(rig.shells(), vec![shell], "same child PIDs, no new shell");
    assert_eq!(rig.tagged_pids().iter().filter(|p| **p == t2.pid()).count(), 1);
}

#[test]
fn closing_the_terminal_leaves_host_and_shell_running() {
    let rig = Rig::new("hup");
    let (mut t, host, shell) = first_run(&rig, 22222);
    t.close_terminal();
    // Closing a terminal window hangs up its session: the kernel sends the session leader SIGHUP.
    unsafe { libc::kill(t.pid() as i32, libc::SIGHUP) };
    t.wait_exit();
    std::thread::sleep(Duration::from_millis(500));
    assert!(alive(host) && alive(shell), "a closed terminal only ends the client");
    let t2 = rig.start_thin(&[]);
    t2.wait_screen("the same screen", |s| s.contains("M22222"));
    assert_eq!(rig.shells(), vec![shell]);
}

#[test]
fn quit_detaches_without_signalling_anything() {
    let rig = Rig::new("quit");
    let (mut t, host, shell) = first_run(&rig, 33333);
    // Trap recorder: any signal the shell receives is appended to a file.
    let rec = rig.home.join("signals.txt");
    t.send(format!("trap 'echo SIG >> {}' HUP INT TERM QUIT USR1 USR2 PIPE\r", rec.display()).as_bytes());
    std::thread::sleep(Duration::from_millis(500));
    // Ctrl-Q opens the Exit Guard on the last pane; `q` answers "quit client" = detach.
    t.send(&[0x11]);
    t.wait_screen("the exit guard", |s| s.to_lowercase().contains("quit client") || s.to_lowercase().contains("detach"));
    t.send(b"q");
    assert_eq!(t.wait_exit(), 0, "a quit exits the client cleanly");
    std::thread::sleep(Duration::from_secs(1));
    assert!(alive(host) && alive(shell), "quit detaches only");
    assert!(!rec.exists(), "nothing was signalled: {:?}", std::fs::read_to_string(&rec));
    assert_eq!(rig.shells(), vec![shell]);
    // And the workspace is still there.
    let t2 = rig.start_thin(&[]);
    t2.wait_screen("the same screen", |s| s.contains("M33333"));
}

#[test]
fn quit_end_ends_the_host_and_every_terminal() {
    let rig = Rig::new("end");
    let (mut t, host, shell) = first_run(&rig, 44444);
    t.send(b":quit --end\r");
    assert_eq!(t.wait_exit(), 0);
    wait_for("the host to end", || !alive(host));
    wait_for("the shell to end", || !alive(shell));
    wait_for("no bilterm process left for this runtime dir", || rig.tagged_pids().is_empty());
}

#[test]
fn concurrent_launches_share_one_host() {
    let rig = Rig::new("race");
    let mut clients: Vec<Thin> = (0..3).map(|_| rig.start_thin(&[])).collect();
    for c in &clients {
        ready(c);
    }
    wait_for("the shell", || !rig.shells().is_empty());
    let supervisors = rig
        .tagged_pids()
        .into_iter()
        .filter(|p| common::procs::argv(*p).is_some_and(|a| a.iter().any(|a| a == b"supervisor")))
        .count();
    assert_eq!(supervisors, 1, "exactly one supervisor, hence one host");
    assert_eq!(rig.shells().len(), 1, "one workspace, one shell");
    // The clients genuinely share the view: a marker typed in one appears in the others.
    let mark = type_marker(&mut clients[0], 77777);
    clients[1].wait_screen("the shared marker", |s| s.contains(&mark));
    clients[2].wait_screen("the shared marker", |s| s.contains(&mark));
}

#[test]
fn client_reconnects_when_the_host_restarts() {
    let rig = Rig::new("restart");
    let (mut t, host, _shell) = first_run(&rig, 55555);
    unsafe { libc::kill(host as i32, libc::SIGKILL) };
    wait_for("the supervisor to bring up a new host", || rig.host_pid().is_some_and(|p| p != host));
    assert!(t.exit_code().is_none(), "the client stays up while the host restarts");
    wait_for("a fresh shell", || !rig.shells().is_empty());
    // The client re-attached by itself: typing works again against the new host.
    // Keys typed while the client is still re-attaching are discarded by design: retry until one lands.
    let mark = "M66666".to_string();
    let end = Instant::now() + Duration::from_secs(60);
    while !t.screen().contains(&mark) {
        assert!(Instant::now() < end, "the client never recovered; screen:\n{}", t.screen());
        t.send(b"\x15A=M666; B=66; printf '\\n\\n\\n\\n\\n\\n\\n\\n%s\\n' $A$B\r");
        std::thread::sleep(Duration::from_secs(2));
    }
    assert!(t.exit_code().is_none());
}

/// The host journal lives under `$XDG_STATE_HOME/bilterm`, which this rig points at `home`.
fn journal_path(rig: &Rig) -> PathBuf {
    rig.home.join("bilterm/journals/host-main.journal.toml")
}

fn journal_text(rig: &Rig) -> String {
    std::fs::read_to_string(journal_path(rig)).unwrap_or_default()
}

/// Kills the host with SIGKILL and waits for the supervisor's replacement; returns its pid.
fn crash_host(rig: &Rig, host: u32) -> u32 {
    unsafe { libc::kill(host as i32, libc::SIGKILL) };
    wait_for("the supervisor to bring up a new host", || rig.host_pid().is_some_and(|p| p != host));
    rig.host_pid().unwrap()
}

#[test]
fn host_crash_restores_layout_cwd_and_scrollback_with_fresh_shells() {
    let rig = Rig::new("journal");
    let (mut t, host, _shell) = first_run(&rig, 77777);
    t.send(b":window split\r");
    wait_for("a second window", || rig.shells().len() == 2);
    std::thread::sleep(Duration::from_millis(500));
    t.send(b"cd /usr\r");
    wait_for("the journal to hold the scrollback, the cwd and both windows", || {
        let j = journal_text(&rig);
        j.contains("M77777") && j.contains("cwd = \"/usr\"") && j.matches("[[session.panes]]").count() == 2
    });
    let journal_mode = std::fs::metadata(journal_path(&rig)).unwrap();
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&journal_mode.permissions()) & 0o777, 0o600);
    let old_shells = rig.shells();

    let new_host = crash_host(&rig, host);
    assert_ne!(new_host, host);
    t.wait_screen("the host restarted notice", |s| s.contains("host restarted - shells are fresh, scrollback restored"));
    wait_for("two fresh shells", || {
        let now = rig.shells();
        now.len() == 2 && now.iter().all(|p| !old_shells.contains(p))
    });
    assert!(t.exit_code().is_none(), "the client stays up across the crash");
    // The new host rebuilt the workspace from the journal and journals it again: layout, cwd and
    // the old scrollback (which the fresh shell never printed) are all back.
    wait_for("the restored workspace in the new journal", || {
        let j = journal_text(&rig);
        j.contains("M77777") && j.contains("cwd = \"/usr\"") && j.matches("[[session.panes]]").count() == 2
    });
}

#[test]
fn quit_end_leaves_no_journal_and_the_next_start_is_fresh() {
    let rig = Rig::new("journal-end");
    let (mut t, host, _shell) = first_run(&rig, 88888);
    wait_for("a journal", || journal_text(&rig).contains("M88888"));
    t.send(b":quit --end\r");
    assert_eq!(t.wait_exit(), 0);
    wait_for("the host to end", || !alive(host));
    assert!(journal_text(&rig).is_empty(), "a clean end discards the journal");
    let mut t2 = rig.start_thin(&[]);
    ready(&t2);
    wait_for("a new host", || rig.host_pid().is_some_and(|p| p != host));
    std::thread::sleep(Duration::from_secs(1));
    let screen = t2.screen();
    assert!(!screen.contains("M88888") && !screen.contains("shells are fresh"), "nothing restored:\n{screen}");
    t2.send(b":quit --end\r");
    t2.wait_exit();
}

#[test]
fn crash_loop_stops_restarting_and_the_client_says_so() {
    use bilterm::daemon::supervise::{read_supervisor_record, SupState};
    let rig = Rig::new("breaker");
    let (mut t, mut host, _shell) = first_run(&rig, 99999);
    // The 5th crash inside the window trips the breaker (backoff 1+2+4+8 s between the first four).
    for _ in 0..4 {
        host = crash_host(&rig, host);
    }
    unsafe { libc::kill(host as i32, libc::SIGKILL) };
    wait_for("the breaker to trip", || read_supervisor_record(&rig.rt, "main").is_some_and(|r| r.state == SupState::Failed));
    std::thread::sleep(Duration::from_secs(3));
    assert!(rig.host_pid().is_none(), "no host is started after the breaker tripped");
    assert_ne!(t.wait_exit(), 0, "the client gives up loudly instead of waiting forever");
}

#[test]
fn a_host_without_attach_is_a_clear_error_and_never_an_in_process_ui() {
    let rig = Rig::new("noattach");
    // A pre-thin style host: PTY-owning but no attach listener.
    let o = rig.cmd(&["daemon", "start", "main", "--host-ptys", "--restart", "on-crash"]).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    wait_for("the host", || rig.host_pid().is_some());
    let mut t = rig.start_thin(&[]);
    let code = t.wait_exit();
    assert_ne!(code, 0);
    let out = t.raw_text();
    assert!(out.contains("not serving attach"), "clear message, got: {out}");
    assert_eq!(rig.shells().len(), 1, "no competing UI spawned a second shell: {:?}", rig.shells());
}

/// A host that only speaks protocol 1: a fake listener on the real socket paths.
#[test]
fn a_protocol_1_host_is_a_clear_error_and_never_an_in_process_ui() {
    use bilterm::attach::frame::{Direction, FrameReader};
    use bilterm::attach::msg::{ClientMsg, HostMsg};
    use std::os::unix::net::UnixListener;

    let rig = Rig::new("oldproto");
    let rpc = bilterm::daemon::process::session_daemon_socket_path_in(&rig.rt, "main").unwrap();
    let attach = bilterm::attach::listener::attach_socket_path_in(&rig.rt, "main").unwrap();
    // Hold the daemon lock like a live host would, so `ensure_host` finds "main" running.
    let lock = match bilterm::daemon::supervisor::acquire_lock(&rig.rt, "main", rpc.clone()).unwrap() {
        bilterm::daemon::supervisor::DaemonLockResult::Acquired(l) => l,
        other => panic!("{other:?}"),
    };
    let rpc_l = UnixListener::bind(&rpc).unwrap();
    let attach_l = UnixListener::bind(&attach).unwrap();
    for p in [&rpc, &attach] {
        std::fs::set_permissions(p, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    }
    std::thread::spawn(move || for _ in rpc_l.incoming() {});
    let said_hello_ok = Arc::new(Mutex::new(false));
    let flag = said_hello_ok.clone();
    std::thread::spawn(move || {
        for s in attach_l.incoming().flatten() {
            let mut s = s;
            let mut r = FrameReader::new(Direction::ClientToHost);
            let mut buf = [0u8; 4096];
            let mut n = s.read(&mut buf).unwrap_or(0);
            while n > 0 {
                let frames = r.push_all(&buf[..n]).unwrap_or_default();
                if frames.iter().any(|f| matches!(ClientMsg::decode(f), Ok(ClientMsg::Hello { .. }))) {
                    let ok = HostMsg::HelloOk { proto: 1, host_version: "3.4.4".into(), host_name: "main".into(), host_pid: std::process::id(), caps: vec![], sessions: vec![], client_id: 1 };
                    let _ = s.write_all(&ok.encode().unwrap());
                    *flag.lock().unwrap() = true;
                    break;
                }
                n = s.read(&mut buf).unwrap_or(0);
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    });
    let mut t = rig.start_thin(&[]);
    let code = t.wait_exit();
    assert_eq!(code, 3, "refused: host too old");
    let out = t.raw_text();
    assert!(out.contains("does not support the thin client"), "clear message, got: {out}");
    assert!(*said_hello_ok.lock().unwrap());
    assert!(rig.shells().is_empty());
    drop(lock);
}

/// Screen text with whitespace collapsed, so a wrapped notice reads as one sentence.
fn flat(t: &Thin) -> String {
    t.screen().split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn the_host_log_is_private_receives_host_output_and_daemon_logs_reads_it() {
    use std::os::unix::fs::PermissionsExt;
    let rig = Rig::new("log");
    let t = rig.start_thin(&[]);
    ready(&t);
    wait_for("the host", || rig.host_pid().is_some());
    let log = rig.rt.join("logs/host-main.log");
    wait_for("the host log", || std::fs::read_to_string(&log).is_ok_and(|s| s.contains("host 'main'") && s.contains("attach listening")));
    assert_eq!(std::fs::metadata(&log).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(std::fs::metadata(rig.rt.join("logs")).unwrap().permissions().mode() & 0o777, 0o700);
    let body = std::fs::read_to_string(&log).unwrap();
    assert!(body.contains("supervisor: host started"), "supervisor notes are in the same file: {body}");
    let o = rig.cmd(&["daemon", "logs", "-n", "50"]).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(String::from_utf8_lossy(&o.stdout).contains("attach listening"), "daemon logs defaults to main");
    let none = rig.cmd(&["daemon", "logs", "nosuchhost"]).output().unwrap();
    assert_eq!(none.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&none.stderr).contains("no log for host 'nosuchhost'"));
}

#[test]
fn daemon_stop_main_ends_the_host_its_shells_and_the_client_like_quit_end() {
    let rig = Rig::new("stop");
    let (mut t, host, shell) = first_run(&rig, 88888);
    let o = rig.cmd(&["daemon", "stop", "main"]).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    wait_for("the host to end", || !alive(host));
    wait_for("the shell to end", || !alive(shell));
    assert_eq!(t.wait_exit(), 0, "the attached client sees the host end and exits cleanly");
    assert!(t.raw_text().contains("host ended"), "{}", t.raw_text());
    // The supervisor honours the deliberate stop: no respawn.
    std::thread::sleep(Duration::from_secs(2));
    assert!(rig.host_pid().is_none(), "stopped hosts stay stopped");
    wait_for("no bilterm process left for this runtime dir", || rig.tagged_pids().is_empty());
}

#[test]
fn ctl_without_a_target_prefers_the_running_main_host() {
    let rig = Rig::new("ctlmain");
    let t = rig.start_thin(&[]);
    ready(&t);
    wait_for("the host's shell", || !rig.shells().is_empty());
    // No --daemon-name and no BILTERM_SOCKET: the default target is `main`, not a model-only `default` daemon.
    let o = rig.cmd(&["ctl", "daemon.host_state", "{\"name\":\"main\"}"]).output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout).to_string();
    assert!(out.contains("child_pid"), "reached the host's panes: {out} / {}", String::from_utf8_lossy(&o.stderr));
    let list = rig.cmd(&["daemon", "list", "--json"]).output().unwrap();
    assert!(!String::from_utf8_lossy(&list.stdout).contains("\"default\""), "no `default` daemon was auto-started");
}

#[test]
fn many_simultaneous_launches_start_exactly_one_host() {
    let rig = Rig::new("race6");
    let barrier = Arc::new(std::sync::Barrier::new(6));
    let rig_ref = &rig;
    let clients: Vec<Thin> = std::thread::scope(|sc| {
        let hs: Vec<_> = (0..6)
            .map(|_| {
                let b = barrier.clone();
                sc.spawn(move || {
                    b.wait();
                    rig_ref.start_thin(&[])
                })
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for c in &clients {
        ready(c);
    }
    wait_for("the shell", || !rig.shells().is_empty());
    let supervisors = rig
        .tagged_pids()
        .into_iter()
        .filter(|p| common::procs::argv(*p).is_some_and(|a| a.iter().any(|a| a == b"supervisor")))
        .count();
    assert_eq!(supervisors, 1, "exactly one supervisor");
    assert_eq!(rig.shells().len(), 1, "exactly one shell");
    let starts = std::fs::read_to_string(rig.rt.join("logs/host-main.log")).unwrap_or_default().matches("supervisor: host started").count();
    assert_eq!(starts, 1, "the log records a single host start");
}

#[test]
fn a_host_crash_restart_shows_a_loud_notice_in_the_reattached_client() {
    let rig = Rig::new("crashnote");
    let (t, host, _shell) = first_run(&rig, 99991);
    unsafe { libc::kill(host as i32, libc::SIGKILL) };
    wait_for("the supervisor to bring up a new host", || rig.host_pid().is_some_and(|p| p != host));
    let end = Instant::now() + Duration::from_secs(60);
    while !flat(&t).contains("host restarted - shells are fresh") {
        assert!(Instant::now() < end, "no restart notice; screen:\n{}", t.screen());
        std::thread::sleep(Duration::from_millis(100));
    }
    // The supervisor appends its lines independently of the client's notice: give them time to land.
    let read_log = || std::fs::read_to_string(rig.rt.join("logs/host-main.log")).unwrap_or_default();
    let end = Instant::now() + Duration::from_secs(20);
    while !(read_log().matches("supervisor: host started").count() >= 2 && read_log().contains("supervisor: host exited")) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(100));
    }
    let log = read_log();
    assert_eq!(log.matches("supervisor: host started").count(), 2, "both host generations are in the log: {log}");
    assert!(log.contains("supervisor: host exited"), "{log}");
}

/// A fake compose-capable host of version `version` on the real socket paths: completes the
/// handshake and then just holds connections open. Returns the lock a live host would hold.
fn fake_compose_host(rig: &Rig, version: &'static str) -> bilterm::daemon::supervisor::DaemonLock {
    use bilterm::attach::frame::{Direction, FrameReader};
    use bilterm::attach::msg::{ClientMsg, HostMsg};
    use std::os::unix::net::UnixListener;
    let rpc = bilterm::daemon::process::session_daemon_socket_path_in(&rig.rt, "main").unwrap();
    let attach = bilterm::attach::listener::attach_socket_path_in(&rig.rt, "main").unwrap();
    let lock = match bilterm::daemon::supervisor::acquire_lock(&rig.rt, "main", rpc.clone()).unwrap() {
        bilterm::daemon::supervisor::DaemonLockResult::Acquired(l) => l,
        other => panic!("{other:?}"),
    };
    let rpc_l = UnixListener::bind(&rpc).unwrap();
    let attach_l = UnixListener::bind(&attach).unwrap();
    for p in [&rpc, &attach] {
        std::fs::set_permissions(p, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    }
    std::thread::spawn(move || for _ in rpc_l.incoming() {});
    std::thread::spawn(move || {
        for s in attach_l.incoming().flatten() {
            std::thread::spawn(move || {
                let mut s = s;
                let mut r = FrameReader::new(Direction::ClientToHost);
                let mut buf = [0u8; 4096];
                loop {
                    let n = s.read(&mut buf).unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    for f in r.push_all(&buf[..n]).unwrap_or_default() {
                        if matches!(ClientMsg::decode(&f), Ok(ClientMsg::Hello { .. })) {
                            let ok = HostMsg::HelloOk { proto: 2, host_version: version.into(), host_name: "main".into(), host_pid: std::process::id(), caps: vec!["compose".into()], sessions: vec![], client_id: 1 };
                            let _ = s.write_all(&ok.encode().unwrap());
                        }
                    }
                }
            });
        }
    });
    lock
}

/// The skew matrix: a host older than, newer than and equal to this client. The client attaches
/// to all of them, explains the difference with the options, and never touches the host.
#[test]
fn version_skew_matrix_notices_name_the_options_and_never_touch_the_host() {
    let this: &'static str = bilterm::version_info::VERSION;
    let cases: [(&str, &str, &[&str]); 3] = [
        ("0.0.1", "skewold", &["host is older", "host v0.0.1", "daemon restart --live", "daemon stop main", "left running"]),
        ("999.0.0", "skewnew", &["host is newer", "Update this client", "daemon stop main", "left running"]),
        (this, "skewsame", &[]),
    ];
    for (host_version, tag, needles) in cases {
        let rig = Rig::new(tag);
        let lock = fake_compose_host(&rig, host_version);
        let mut t = rig.start_thin(&[]);
        if needles.is_empty() {
            std::thread::sleep(Duration::from_secs(3));
            assert!(t.exit_code().is_none(), "an equal build attaches quietly");
            assert!(!flat(&t).contains("host is "), "no skew notice for a matching host: {}", t.screen());
        } else {
            let end = Instant::now() + Duration::from_secs(30);
            while !needles.iter().all(|n| flat(&t).contains(n)) {
                assert!(Instant::now() < end, "{host_version}: missing notice parts {needles:?}; screen:\n{}", t.screen());
                std::thread::sleep(Duration::from_millis(100));
            }
            assert!(t.exit_code().is_none(), "a skewed host is not an error: the client keeps running");
        }
        assert!(rig.lock_pid().is_some_and(alive), "nothing signalled or ended the host");
        unsafe { libc::kill(t.pid() as i32, libc::SIGHUP) };
        t.wait_exit();
        drop(lock);
    }
}

#[test]
fn in_process_flag_beats_a_config_that_asks_for_thin() {
    // `--in-process` wins over a config that asks for thin: no host is started.
    let rig = Rig::new("inproc");
    let cfg = rig.home.join("bilterm");
    bilterm::secure_fs::create_private_dir_all(&cfg).unwrap();
    std::fs::write(cfg.join("config.toml"), "ui_mode = \"thin\"\n").unwrap();
    let mut t = rig.start_thin(&["--in-process"]);
    std::thread::sleep(Duration::from_secs(3));
    assert!(rig.host_pid().is_none(), "--in-process never starts the thin host");
    // Quit the in-process UI (it hands its shells to a keeper only if there is one; end them).
    t.send(b":quit --end\r");
    t.wait_exit();
}

#[test]
fn config_ui_mode_in_process_keeps_the_old_ui_for_a_bare_launch() {
    // PR 10 escape hatch: `ui_mode = "in-process"` and a bare launch: no host is started.
    let rig = Rig::new("cfgin");
    let cfg = rig.home.join("bilterm");
    bilterm::secure_fs::create_private_dir_all(&cfg).unwrap();
    std::fs::write(cfg.join("config.toml"), "ui_mode = \"in-process\"\n").unwrap();
    let mut t = Thin::spawn(&rig, false, &[]);
    std::thread::sleep(Duration::from_secs(3));
    assert!(rig.host_pid().is_none(), "ui_mode = \"in-process\" never starts the thin host");
    t.send(b":quit --end\r");
    t.wait_exit();
}

#[test]
fn bare_launch_is_the_thin_client_by_default() {
    // PR 10: no flag and no config -> the thin client (Unix).
    let rig = Rig::new("bare");
    let mut t = Thin::spawn(&rig, false, &[]);
    ready(&t);
    wait_for("the host", || rig.host_pid().is_some());
    t.send(b":quit --end\r");
    assert_eq!(t.wait_exit(), 0);
}

#[test]
fn tui_launch_is_the_thin_client_by_default() {
    // `--tui` only rules out the GUI: it counts as a bare launch, so it is the thin client (Unix).
    let rig = Rig::new("tui");
    let mut t = Thin::spawn(&rig, false, &["--tui"]);
    ready(&t);
    wait_for("the host", || rig.host_pid().is_some());
    t.send(b":quit --end\r");
    assert_eq!(t.wait_exit(), 0);
}

#[test]
fn tui_launch_honours_ui_mode_in_process() {
    let rig = Rig::new("tuiin");
    let cfg = rig.home.join("bilterm");
    bilterm::secure_fs::create_private_dir_all(&cfg).unwrap();
    std::fs::write(cfg.join("config.toml"), "ui_mode = \"in-process\"\n").unwrap();
    let mut t = Thin::spawn(&rig, false, &["--tui"]);
    std::thread::sleep(Duration::from_secs(3));
    assert!(rig.host_pid().is_none(), "--tui with ui_mode = \"in-process\" never starts the thin host");
    t.send(b":quit --end\r");
    t.wait_exit();
}

/// A GUI start that fails (no X display) falls back to `bilterm --tui` in the same terminal
/// (`launcher::fall_back_to_tui`), which is now the thin client like a bare launch.
#[cfg(target_os = "linux")]
#[test]
fn failed_gui_start_falls_back_to_the_thin_client() {
    let rig = Rig::new("guifail");
    let mut t = Thin::spawn_env(&rig, false, &["--gui"], &[], &["DISPLAY", "WAYLAND_DISPLAY"]);
    // `ready` would match the parent's "bilterm: native GUI unavailable" line: wait for the
    // relaunched client's composed status line instead (it is in raw mode by then).
    t.wait_screen("the relaunched client's workspace", |s| s.contains("Ready"));
    wait_for("the host", || rig.host_pid().is_some());
    t.send(b":quit --end\r");
    assert_eq!(t.wait_exit(), 0);
}

#[test]
fn config_ui_mode_thin_selects_the_thin_client() {
    let rig = Rig::new("cfg");
    let cfg = rig.home.join("bilterm");
    bilterm::secure_fs::create_private_dir_all(&cfg).unwrap();
    std::fs::write(cfg.join("config.toml"), "ui_mode = \"thin\"\n").unwrap();
    let mut t = Thin::spawn(&rig, false, &[]);
    ready(&t);
    wait_for("the host", || rig.host_pid().is_some());
    t.send(b":quit --end\r");
    assert_eq!(t.wait_exit(), 0);
}

// ---- PR 9: sideband (pixels, image paste, OSC 52) ---------------------------------------------

/// A 4x4 opaque red Kitty Graphics image drawn by the pane's shell, 6x3 cells (`printf` octal escapes).
fn draw_kitty_sample(t: &mut Thin) {
    let px: Vec<u8> = (0..16).flat_map(|_| [255u8, 0, 0, 255]).collect();
    let b64 = b64(&px);
    t.send(format!("clear; printf '\\033_Ga=T,f=32,s=4,v=4,c=6,r=3,i=3,q=2;{b64}\\033\\\\'\r").as_bytes());
}

fn b64(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            out.push(if i <= c.len() { A[((n >> shift) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// Ctrl-Q then "quit client" in the Exit Guard: the client detaches and exits 0.
fn detach(t: &mut Thin) {
    t.send(&[0x11]);
    t.wait_screen("the exit guard", |s| s.to_lowercase().contains("quit client") || s.to_lowercase().contains("detach"));
    t.send(b"q");
    assert_eq!(t.wait_exit(), 0);
}

/// Kitty APC uploads of the 4x4 sample the client wrote to its own terminal (real ESC bytes;
/// the echoed command line only ever shows `\033` as text).
fn kitty_uploads(t: &Thin) -> usize {
    t.raw_text().matches("\x1b_Ga=T,f=32,s=4,v=4,c=6,r=3,i=").count()
}

#[test]
fn kitty_graphic_from_a_pane_is_painted_as_pixels_only_when_the_client_opts_in() {
    let rig = Rig::new("kitty");
    // Default client: the graphic arrives as half-block cells only, never as terminal graphics.
    let mut plain = rig.start_thin(&[]);
    ready(&plain);
    wait_for("the host's shell", || !rig.shells().is_empty());
    draw_kitty_sample(&mut plain);
    plain.wait_screen("the half-block rendering", |s| s.contains('\u{2580}'));
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(kitty_uploads(&plain), 0, "no pixels without the opt-in");
    detach(&mut plain);

    // Opted-in client (`BILTERM_BROWSER_GFX=kitty`): the same placement is painted with the Kitty
    // Graphics Protocol over the cells, and removed again when the client exits.
    let mut pix = Thin::spawn_env(&rig, true, &[], &[("BILTERM_BROWSER_GFX", "kitty")], &[]);
    ready(&pix);
    wait_for("the kitty upload", || kitty_uploads(&pix) >= 1);
    let raw = pix.raw_text();
    let at = raw.find("\x1b_Ga=T,f=32,s=4,v=4,c=6,r=3,i=").unwrap();
    let id: u32 = raw[at..].split("i=").nth(1).unwrap().split(',').next().unwrap().parse().unwrap();
    assert!(id >= 0x4000_0000, "VT graphics use their own id space: {id:#x}");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(kitty_uploads(&pix), 1, "pixels are sent once, not per frame");
    detach(&mut pix);
    assert!(pix.raw_text().contains(&format!("\x1b_Ga=d,d=i,i={id},q=2")), "the client cleans its images up on exit");
}

#[test]
fn osc52_from_a_pane_reaches_the_client_terminal() {
    let rig = Rig::new("osc52");
    let mut t = rig.start_thin(&[]);
    ready(&t);
    wait_for("the host's shell", || !rig.shells().is_empty());
    // "thin-pr9" base64 is dGhpbi1wcjk=.
    t.send(b"printf '\\033]52;c;dGhpbi1wcjk=\\007'\r");
    let end = Instant::now() + Duration::from_secs(30);
    while !t.raw_text().contains("\x1b]52;c;dGhpbi1wcjk=\x07") {
        assert!(Instant::now() < end, "OSC 52 never reached the client terminal");
        std::thread::sleep(Duration::from_millis(100));
    }
    // A read request is never forwarded (bilterm never leaks the clipboard to a pane).
    t.send(b"printf '\\033]52;c;?\\007'\r");
    std::thread::sleep(Duration::from_secs(1));
    assert!(!t.raw_text().contains("\x1b]52;c;?"));
}

/// Fake desktop clipboard: an `xclip` on `PATH` that reports `image/png` and prints `$BT_IMG`.
fn fake_clipboard(rig: &Rig, image: &[u8]) -> (String, String) {
    use std::os::unix::fs::PermissionsExt;
    let bin = rig.home.join("fakebin");
    bilterm::secure_fs::create_private_dir_all(&bin).unwrap();
    let img = rig.home.join("clip.png");
    std::fs::write(&img, image).unwrap();
    let script = "#!/bin/sh\ncase \"$*\" in\n  *TARGETS*) printf 'TARGETS\\nimage/png\\n' ;;\n  *image/png*) cat \"$BT_IMG\" ;;\n  *) exit 1 ;;\nesac\n";
    // macOS reads the pasteboard with `osascript` (`clipboard info` probe) and `pngpaste -`.
    let osascript = "#!/bin/sh\ncase \"$*\" in\n  *'clipboard info'*) printf '\\302\\253class PNGf\\302\\273, 100\\n' ;;\n  *) exit 1 ;;\nesac\n";
    let pngpaste = "#!/bin/sh\ncat \"$BT_IMG\"\n";
    for (name, body) in [("xclip", script), ("osascript", osascript), ("pngpaste", pngpaste)] {
        let x = bin.join(name);
        std::fs::write(&x, body).unwrap();
        std::fs::set_permissions(&x, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    (path, img.display().to_string())
}

fn png(w: u32, h: u32, pad: usize) -> Vec<u8> {
    let mut v = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    v.extend_from_slice(&w.to_be_bytes());
    v.extend_from_slice(&h.to_be_bytes());
    v.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    v.resize(v.len() + pad, 0);
    v
}

fn image_client(rig: &Rig, image: &[u8]) -> Thin {
    let (path, img) = fake_clipboard(rig, image);
    let xdg_rt = rig.home.join("xrt");
    bilterm::secure_fs::create_private_dir_all(&xdg_rt).unwrap();
    let xdg_rt = xdg_rt.display().to_string();
    // The automated-test markers would (rightly) keep bilterm off the real clipboard: drop them.
    let set = [("PATH", path.as_str()), ("BT_IMG", img.as_str()), ("DISPLAY", ":99"), ("XDG_RUNTIME_DIR", xdg_rt.as_str())];
    Thin::spawn_env(rig, true, &[], &set, &["WAYLAND_DISPLAY", "CARGO_TARGET_TMPDIR", "NEXTEST", "RUST_TEST_THREADS"])
}

#[test]
fn ctrl_v_uploads_the_client_clipboard_image_and_the_host_pastes_its_path() {
    use std::os::unix::fs::PermissionsExt;
    let rig = Rig::new("imgpaste");
    let image = png(64, 32, 100_000); // ~100 KB: several upload chunks
    let mut t = image_client(&rig, &image);
    ready(&t);
    wait_for("the host's shell", || !rig.shells().is_empty());
    let dest = rig.home.join("copied.png");
    t.send(b"cp ");
    std::thread::sleep(Duration::from_millis(300));
    t.send(&[0x16]); // Ctrl+V: the client uploads its clipboard image, the host pastes the stored path
    let store = rig.home.join("xrt/bilterm/clipboard-images");
    let stored = || std::fs::read_dir(&store).ok().and_then(|d| d.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "png")));
    wait_for("the stored image", || stored().is_some());
    let path = stored().unwrap();
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600, "stored privately");
    assert_eq!(std::fs::metadata(&store).unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(std::fs::read(&path).unwrap(), image, "byte-identical upload");
    // The path was pasted into the focused pane's input: completing the command copies the image.
    t.send(format!(" {}\r", dest.display()).as_bytes());
    wait_for("the shell to run the pasted path", || std::fs::read(&dest).is_ok_and(|b| b == image));
}

#[test]
fn an_oversize_clipboard_image_is_refused_on_the_client_and_nothing_is_pasted() {
    let rig = Rig::new("imgbig");
    let image = png(64, 32, 11 * 1024 * 1024); // over the 10 MiB default
    let mut t = image_client(&rig, &image);
    ready(&t);
    wait_for("the host's shell", || !rig.shells().is_empty());
    t.send(&[0x16]);
    t.wait_screen("the size-limit notice", |s| s.contains("exceeds the size limit"));
    std::thread::sleep(Duration::from_millis(500));
    assert!(!t.screen().contains("clipboard-images/"), "nothing pasted");
    assert!(!rig.home.join("xrt").read_dir().map(|d| d.flatten().any(|e| e.path().join("clipboard-images").exists())).unwrap_or(false), "nothing stored");
}

#[allow(dead_code)]
fn _paths(_: &Path) {}


/// Regression (om1, where `/bin/sh` is Bash): without shell integration nothing ever cleared the
/// "command executing" mark set on submit, so once Readline turned ECHO off at the next prompt the
/// pane latched `!ECHO LOCK` / Raw PTY and `:quit --end`, `:window split` and Ctrl-Q went to the shell.
#[test]
fn bash_as_sh_keeps_colon_commands_after_a_command() {
    let Some(rig) = Rig::with_bash_as_sh("bash-sh") else { return };
    let (mut t, host, _shell) = first_run(&rig, 99999);
    t.send(b":quit --end\r");
    assert_eq!(t.wait_exit(), 0);
    wait_for("the host to end", || !alive(host));
}
