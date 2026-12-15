//! End to end with the REAL `bilterm` binary on a pseudo-terminal: quit keeps the shells in a
//! background host, the next start brings back the very same shell (pid unchanged), `--fresh` /
//! `auto_reattach = false` opt out, and `:quit --end` ends the terminals instead of keeping them.
#![cfg(unix)]

mod common;

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use bilterm::api::JsonValue;
use bilterm::daemon::auto_reattach::discover_kept_hosts;
use portable_pty::{native_pty_system, Child, CommandBuilder, PtySize};

const EXE: &str = env!("CARGO_BIN_EXE_bilterm");

/// A private temp root for one test. Dropping it (also on panic) reaps everything the test started:
/// keepers detach with `setsid`, so killing the UI child alone never reaches them.
struct Env {
    root: PathBuf,
    rt: PathBuf,
    home: PathBuf,
}

impl Env {
    fn new(tag: &str) -> Self {
        let root = common::short_root().join(format!("bt-e2e-{tag}-{}", bilterm::secure_fs::unique_suffix()));
        bilterm::secure_fs::create_private_dir_all(&root).unwrap();
        let rt = root.join("rt");
        let home = root.join("home");
        bilterm::secure_fs::create_private_dir_all(&rt).unwrap();
        bilterm::secure_fs::create_private_dir_all(&home).unwrap();
        common::write_scripted_ui_config(&home, "");
        Self { root, rt, home }
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        // Normal protocol first: ask each registered keeper to stop.
        for k in kept_names(self) {
            let _ = Command::new(EXE).args(["daemon", "stop", &k, "--force"]).env("BILTERM_RUNTIME_DIR", &self.rt).output();
        }
        // Last resort: SIGKILL only processes provably ours, i.e. whose environment points into this
        // test's unique root (keepers, their shells, a stray UI). Bilterm itself never does this.
        let mine = std::process::id();
        for _ in 0..50 {
            let pids = pids_in_root(&self.root, mine);
            if pids.is_empty() {
                break;
            }
            for p in pids {
                unsafe { libc::kill(p as i32, libc::SIGKILL) };
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Pids (other than `mine`) with an environment value equal to `root` or under it.
fn pids_in_root(root: &std::path::Path, mine: u32) -> Vec<u32> {
    let root = root.as_os_str().as_encoded_bytes();
    common::procs::all_pids()
        .into_iter()
        .filter(|&p| p != mine)
        .filter(|&p| {
            let Some(env) = common::procs::environ(p) else { return false };
            env.iter().any(|kv| {
                let Some(i) = kv.iter().position(|b| *b == b'=') else { return false };
                let v = &kv[i + 1..];
                v.starts_with(root) && (v.len() == root.len() || v[root.len()] == b'/')
            })
        })
        .collect()
}

struct Ui {
    child: Box<dyn Child + Send + Sync>,
    writer: Box<dyn Write + Send>,
    _master: Box<dyn portable_pty::MasterPty + Send>,
}

fn start_ui(env: &Env, extra: &[&str]) -> Ui {
    let pair = native_pty_system().openpty(PtySize { rows: 30, cols: 100, pixel_width: 0, pixel_height: 0 }).unwrap();
    let mut cmd = CommandBuilder::new(EXE);
    // The in-process UI's quit hand-off is under test; a bare `--tui` would be the thin client.
    cmd.arg("--tui");
    cmd.arg("--in-process");
    for a in extra {
        cmd.arg(a);
    }
    cmd.env("BILTERM_RUNTIME_DIR", &env.rt);
    for k in ["HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"] {
        cmd.env(k, &env.home);
    }
    cmd.env("SHELL", "/bin/sh");
    cmd.env("TERM", "xterm-256color");
    cmd.env("BILTERM_GUI", "0");
    let child = pair.slave.spawn_command(cmd).unwrap();
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader().unwrap();
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        while reader.read(&mut buf).is_ok_and(|n| n > 0) {}
    });
    let writer = pair.master.take_writer().unwrap();
    Ui { child, writer, _master: pair.master }
}

impl Ui {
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

    fn pid(&self) -> u32 {
        self.child.process_id().unwrap()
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
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

fn kept_names(env: &Env) -> Vec<String> {
    let mut v: Vec<String> = discover_kept_hosts(&env.rt).into_iter().map(|h| h.name).collect();
    v.sort();
    v
}

/// Child pid of the keeper's active window (`daemon.host_state`).
fn kept_shell(env: &Env, name: &str) -> Option<u32> {
    let o = Command::new(EXE).args(["ctl", "--daemon-name", name, "daemon.host_state", "{}"]).env("BILTERM_RUNTIME_DIR", &env.rt).output().ok()?;
    let v = JsonValue::parse(String::from_utf8_lossy(&o.stdout).trim())?;
    let r = v.get("result").cloned().unwrap_or(v);
    let JsonValue::Array(panes) = r.get("state")?.get("panes")?.clone() else { return None };
    panes.first()?.get("child_pid")?.as_i64().map(|n| n as u32)
}

/// `kept_names` order (lexicographic), so pids of different lengths compare correctly.
fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

fn only_new_keeper(env: &Env, old: &[String]) -> String {
    let mut name = String::new();
    wait_for("a new keeper", || {
        let now: Vec<String> = kept_names(env).into_iter().filter(|n| !old.contains(n)).collect();
        if let [n] = now.as_slice() {
            name = n.clone();
        }
        !name.is_empty()
    });
    name
}

fn first_start_then_quit(env: &Env) -> (String, u32) {
    let before = kept_names(env);
    let mut ui = start_ui(env, &[]);
    std::thread::sleep(Duration::from_secs(3));
    ui.send(b":quit!\r");
    ui.wait_exit();
    let k = only_new_keeper(env, &before);
    let mut shell = None;
    wait_for("keeper shell pid", || {
        shell = kept_shell(env, &k);
        shell.is_some()
    });
    (k, shell.unwrap())
}

#[test]
fn quit_then_start_returns_to_the_same_shell_and_keeps_a_single_keeper() {
    let env = Env::new("cycle");
    let (k1, shell) = first_start_then_quit(&env);
    assert!(alive(shell));

    // Second start: reattaches (the consumed keeper retires), shell pid unchanged.
    let mut ui = start_ui(&env, &[]);
    wait_for("the old keeper to hand over and retire", || !kept_names(&env).contains(&k1));
    assert!(alive(shell), "the shell was never signalled");
    std::thread::sleep(Duration::from_secs(1));
    ui.send(b":quit!\r");
    ui.wait_exit();

    // Quitting again produces exactly one keeper again, holding the very same shell.
    let k2 = only_new_keeper(&env, &[]);
    assert_ne!(k1, k2);
    assert_eq!(kept_names(&env), vec![k2.clone()], "no accumulation");
    wait_for("same shell in the new keeper", || kept_shell(&env, &k2) == Some(shell));
    assert!(alive(shell));
}

/// `(pid, BILTERM_SOCKET)` as the UI's active shell reports them itself. Asking the shell (not
/// procfs) works everywhere: macOS hides the environment of platform binaries such as `/bin/sh`.
fn shell_reports_socket(env: &Env, ui: &mut Ui, tag: &str) -> (u32, PathBuf) {
    let out = env.home.join(format!("sock-{tag}.txt"));
    ui.send(format!("printf '%s %s\\n' \"$$\" \"$BILTERM_SOCKET\" > {}\r", out.display()).as_bytes());
    let mut got = None;
    wait_for("the shell to report its pid and BILTERM_SOCKET", || {
        let text = std::fs::read_to_string(&out).unwrap_or_default();
        got = text.strip_suffix('\n').and_then(|l| l.split_once(' ')).and_then(|(p, s)| Some((p.parse().ok()?, PathBuf::from(s))));
        got.is_some()
    });
    got.unwrap()
}

/// `bilterm ctl workspace.status` with only the shell's original `BILTERM_SOCKET`.
fn ctl_with_env_socket(env: &Env, sock: &std::path::Path) -> String {
    let o = Command::new(EXE)
        .args(["ctl", "workspace.status", "{}"])
        .env("BILTERM_SOCKET", sock)
        .env("BILTERM_RUNTIME_DIR", &env.rt)
        .env_remove("BILTERM_DAEMON")
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr)
}

#[test]
fn shells_original_socket_env_reaches_the_live_ui_after_every_quit_and_reattach() {
    let env = Env::new("sock");
    let mut ui = start_ui(&env, &[]);
    std::thread::sleep(Duration::from_secs(3));
    let (first_shell, sock) = shell_reports_socket(&env, &mut ui, "a");
    assert!(common::procs::children(ui.pid()).contains(&first_shell), "the first UI's shell is its child");
    assert!(sock.parent().is_some_and(|p| p.ends_with("stable")), "shells get the stable path, got {sock:?}");
    wait_for("UI A serves the shell's path", || ctl_with_env_socket(&env, &sock).contains("pane_count"));
    ui.send(b":quit!\r");
    ui.wait_exit();
    let k1 = only_new_keeper(&env, &[]);
    let mut shell = None;
    wait_for("keeper shell pid", || {
        shell = kept_shell(&env, &k1);
        shell.is_some()
    });
    let shell = shell.unwrap();
    assert_eq!(shell, first_shell, "the keeper holds the UI's own shell");
    assert!(!ctl_with_env_socket(&env, &sock).contains("pane_count"), "no UI is running, the path is stale");

    // Two further generations: the very same env value keeps working every time.
    let mut prev = vec![k1];
    for generation in 0..2 {
        let mut ui = start_ui(&env, &[]);
        wait_for("the previous keeper to retire", || !prev.iter().any(|k| kept_names(&env).contains(k)));
        wait_for("the new UI serves the shell's original path", || ctl_with_env_socket(&env, &sock).contains("pane_count"));
        assert!(alive(shell));
        let (pid, now) = shell_reports_socket(&env, &mut ui, &format!("g{generation}"));
        assert_eq!((pid, now.as_path()), (shell, sock.as_path()), "the same shell keeps its original environment");
        ui.send(b":quit!\r");
        ui.wait_exit();
        prev = vec![only_new_keeper(&env, &[])];
    }
}

#[test]
fn fresh_and_config_opt_out_and_quit_end_terminates() {
    let env = Env::new("opt");
    let (k1, s1) = first_start_then_quit(&env);

    // --fresh: the keeper is left alone and a second keeper appears on quit.
    let mut ui = start_ui(&env, &["--fresh"]);
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(kept_names(&env), vec![k1.clone()], "--fresh must not consume the keeper");
    ui.send(b":quit!\r");
    ui.wait_exit();
    let k2 = only_new_keeper(&env, std::slice::from_ref(&k1));
    let mut s2 = None;
    wait_for("second keeper shell", || {
        s2 = kept_shell(&env, &k2);
        s2.is_some()
    });
    let s2 = s2.unwrap();
    assert_ne!(s1, s2);

    // auto_reattach = false behaves the same, and `:quit --end` ends the UI's own terminals.
    common::write_scripted_ui_config(&env.home, "auto_reattach = false\n");
    let mut ui = start_ui(&env, &[]);
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(kept_names(&env), sorted(vec![k1.clone(), k2.clone()]), "config opt-out must not consume a keeper");
    let children: Vec<u32> = common::procs::children(ui.pid());
    ui.send(b":quit --end\r");
    ui.wait_exit();
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(kept_names(&env), sorted(vec![k1.clone(), k2.clone()]), "`:quit --end` must not start a keeper");
    for c in &children {
        wait_for("the ended terminal's shell to exit", || !alive(*c));
    }
    common::write_scripted_ui_config(&env.home, "");

    // Every keeper is adopted now; `:quit --end` ends all of the adopted terminals.
    let mut ui = start_ui(&env, &[]);
    wait_for("all keepers consumed", || kept_names(&env).is_empty());
    std::thread::sleep(Duration::from_secs(1));
    assert!(alive(s1) && alive(s2), "adopting signals nothing");
    ui.send(b":quit --end\r");
    ui.wait_exit();
    wait_for("the adopted shells to end", || !alive(s1) && !alive(s2));
    assert!(kept_names(&env).is_empty(), "`:quit --end` keeps nothing");
}

