//! Session Isolation I3c integration tests:
//! - #350 transfer guardrails (`transferable_check`, enumerated non-transferable panes, never
//!   committing before `Msg::Adopted`, refusing `takeover` on non-pristine receivers).
//! - `migrate_sessions_to_per_session_hosts`: per-session host creation, PID/content preservation,
//!   `SessionRegistry` + `stable_socket` updates, source retirement ONLY after the last session
//!   transfers and verifies, and keeping failed sessions intact with visible errors.
//! - Surface parity (`UNI-R01`) across colon, palette, help, keymap, menubar, CLI, RPC, and MCP.
#![cfg(unix)]

mod common;

use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use bilterm::action::{Action, DaemonSupervisorOp};
use bilterm::api::stable_socket;
use bilterm::api::{AutomationControlPlane, JsonValue, RPC_METHODS};
use bilterm::cli::daemon_cmd::{parse_daemon_args, DaemonCmd};
use bilterm::colon_command::parse_colon_command;
use bilterm::daemon::list_view::row_for;
use bilterm::daemon::restart_live::migrate_sessions_to_per_session_hosts_exe;
use bilterm::daemon::session_registry::SessionRegistry;
use bilterm::daemon::supervisor::{kill_or_abandon_daemon, FORCE_STOP_WAIT};
use bilterm::daemon::transfer::wire::{self, Msg};
use bilterm::daemon::transfer::{serve_connection, transfer_sessions, SocketKind, TransferListener, TransferOpts};
use bilterm::input::keymap::resolve_daemon_subchord;
use bilterm::pane::handover::NonTransferableReason;
use bilterm::ui::menu_model::MENUBAR_CATEGORIES;
use bilterm::ui::modals::{HELP_LINES, PALETTE_CATALOG};
use bilterm::wm::session_transfer::format_non_transferable;
use bilterm::wm::WindowManager;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

const EXE: &str = env!("CARGO_BIN_EXE_bilterm");
const WAIT: Duration = Duration::from_secs(30);

fn private_tempdir() -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt;
    let d = common::short_tempdir();
    std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o700)).expect("chmod 0700");
    d
}

struct Cleanup {
    runtime_dir: PathBuf,
    hosts: Vec<String>,
    children: Vec<Child>,
    shell_pids: Vec<u32>,
}

impl Cleanup {
    fn new(runtime_dir: PathBuf) -> Self {
        Self { runtime_dir, hosts: Vec::new(), children: Vec::new(), shell_pids: Vec::new() }
    }

    fn track_host(&mut self, name: impl Into<String>) {
        self.hosts.push(name.into());
    }

    fn track_child(&mut self, child: Child) {
        self.children.push(child);
    }

    fn track_shell(&mut self, pid: u32) {
        self.shell_pids.push(pid);
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        for &pid in &self.shell_pids {
            unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
        }
        for host in self.hosts.iter().rev() {
            let _ = kill_or_abandon_daemon(&self.runtime_dir, host, true, FORCE_STOP_WAIT);
        }
        for child in &mut self.children {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn run_cli(dir: &Path, args: &[&str]) -> (String, i32) {
    let o = Command::new(EXE)
        .args(args)
        .env("BILTERM_RUNTIME_DIR", dir)
        .env("HOME", dir)
        .env("XDG_CONFIG_HOME", dir)
        .env("SHELL", "/bin/sh")
        .output()
        .expect("run bilterm");
    (
        String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr),
        o.status.code().unwrap_or(-1),
    )
}

fn ctl(dir: &Path, name: &str, method: &str, params: &str) -> Option<JsonValue> {
    let (out, _) = run_cli(dir, &["ctl", "--daemon-name", name, method, params]);
    JsonValue::parse(out.trim())
}

fn screen(dir: &Path, name: &str) -> String {
    let Some(v) = ctl(dir, name, "pane.read", "{}") else { return String::new() };
    let r = v.get("result").cloned().unwrap_or(v);
    match r.get("lines") {
        Some(JsonValue::Array(a)) => a.iter().filter_map(|l| l.as_str()).map(str::trim_end).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

fn shell_pid(text: &str) -> Option<u32> {
    let i = text.rfind("PID=")? + 4;
    let d: String = text[i..].chars().take_while(char::is_ascii_digit).collect();
    d.parse().ok().filter(|&p| p > 1)
}

fn pid_alive(pid: u32) -> bool {
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
}

fn spawn_host(dir: &Path, name: &str) -> Child {
    common::write_scripted_ui_config(dir, "");
    Command::new(EXE)
        .args(["--headless", "--host-ptys", "--name", name])
        .env("BILTERM_RUNTIME_DIR", dir)
        .env("HOME", dir)
        .env("XDG_CONFIG_HOME", dir)
        .env("SHELL", "/bin/sh")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn host")
}

fn wait_host_ready(dir: &Path, name: &str, expected_pid: u32) {
    assert!(
        common::wait_until(WAIT, || {
            let r = row_for(dir, name);
            r.status == "running"
                && r.pid == Some(expected_pid)
                && ctl(dir, name, "workspace.status", "{}").is_some()
        }),
        "host '{name}' (PID {expected_pid}) did not become ready"
    );
}

#[test]
fn transferable_check_enumerates_all_non_transferable_panes_without_mutating() {
    // Headless model-only workspace with multiple sessions and panes.
    let mut headless = WindowManager::new_headless(24, 80);
    headless.apply(Action::SplitHorizontal).expect("split");
    let _ = headless.create_new_session(Some("beta"), false);
    let names = headless.live_session_names();
    let bad = headless.transferable_check(&names).expect_err("model-only panes are not transferable");
    assert_eq!(bad.len(), 3, "every non-transferable pane across all sessions must be listed: {bad:?}");
    assert!(bad.iter().all(|b| b.reason == NonTransferableReason::ModelOnly));
    let msg = format_non_transferable(&bad);
    assert!(msg.contains("beta") && msg.contains("default") && msg.contains("model-only"), "{msg}");

    // Real PTY host where one session's pane exited (PtyEvent::Exited observed on the pane before
    // reap) while another session stays live: stage_transfer must fail BEFORE releasing any PTY
    // and enumerate the exited pane with `NonTransferableReason::Exited`.
    let mut host = WindowManager::new_host(24, 80).expect("host");
    let live_pid = host.session_window_dump("default")[0].1.expect("live shell pid");
    host.create_new_session(Some("exited"), false).expect("exited session");
    let exited_pid = host.session_window_dump("exited")[0].1.expect("exited shell pid");
    unsafe { libc::kill(exited_pid as libc::pid_t, libc::SIGKILL) };
    assert!(
        common::wait_until(Duration::from_secs(10), || {
            host.active_pane_mut().poll_pty_events();
            host.transferable_check(&["default".to_string(), "exited".to_string()]).is_err()
        }),
        "exited session pane should enter exited state"
    );
    let bad = host
        .transferable_check(&["default".to_string(), "exited".to_string()])
        .expect_err("exited pane");
    assert_eq!(bad.len(), 1, "{bad:?}");
    assert_eq!(bad[0].session, "exited");
    assert_eq!(bad[0].reason, NonTransferableReason::Exited);
    let err = host
        .stage_transfer(&["default".to_string(), "exited".to_string()])
        .err()
        .expect("stage_transfer refuses");
    assert!(err.contains("exited") && err.contains(&format!("window {}", bad[0].pane_id)), "{err}");
    assert!(pid_alive(live_pid), "live pane in the other session must stay untouched");
    unsafe { libc::kill(live_pid as libc::pid_t, libc::SIGKILL) };
}

#[test]
fn never_commits_before_msg_adopted_on_direct_call_or_dropped_receiver() {
    // 1. Direct commit_transfer / commit_transfer_on_exit without Msg::Adopted must roll back.
    let mut wm = WindowManager::new_host(24, 80).expect("host");
    wm.set_host_name("src");
    wm.create_new_session(Some("work"), false).expect("work session");
    let pid = wm.session_window_dump("work")[0].1.expect("shell pid");

    let staged = wm.stage_transfer(&["work".to_string()]).expect("stage");
    assert!(!staged.is_adopted(), "newly staged transfer must not be marked adopted");
    wm.commit_transfer(staged);
    assert!(wm.live_session_names().contains(&"work".to_string()), "session must remain after un-adopted commit_transfer");
    assert!(pid_alive(pid), "shell must remain alive after rollback");

    let staged2 = wm.stage_transfer(&["work".to_string()]).expect("stage 2");
    wm.commit_transfer_on_exit(staged2);
    assert!(wm.live_session_names().contains(&"work".to_string()), "session must remain after un-adopted commit_transfer_on_exit");
    assert!(pid_alive(pid), "shell must remain alive after exit rollback");

    // 2. Wire protocol: receiver sends Ready, receives Commit, then drops without Msg::Adopted.
    let tmp = private_tempdir();
    let sock = tmp.path().join("drop.sock");
    let listener = UnixListener::bind(&sock).expect("bind");
    let srv = std::thread::spawn(move || {
        let (mut s, _) = listener.accept().expect("accept");
        let (_offer, _fds) = wire::recv_offer(&mut s).expect("recv offer");
        wire::write_msg(&mut s, &Msg::Ready).expect("ready");
        assert_eq!(wire::read_msg(&mut s).expect("commit"), Msg::Commit);
        // Drop without sending Msg::Adopted.
    });
    let err = transfer_sessions(
        &mut wm,
        &["work".to_string()],
        &sock,
        false,
        TransferOpts { ready_timeout: Duration::from_secs(5), adopt_timeout: Duration::from_secs(5) },
    )
    .expect_err("must fail without Msg::Adopted");
    srv.join().expect("server thread");
    assert!(err.contains("no adoption confirmation"), "{err}");
    assert!(wm.live_session_names().contains(&"work".to_string()), "work session must still be live on sender");
    assert!(pid_alive(pid), "shell must still be alive after missing Msg::Adopted");

    // Confirm reclaimed PTY still executes commands.
    wm.active_pane_mut().submit_command("echo STILL_ALIVE").expect("submit");
    assert!(
        common::wait_until(Duration::from_secs(10), || {
            wm.poll_all_ptys();
            let d = wm.session_window_dump("work");
            String::from_utf8_lossy(&d[0].2).contains("STILL_ALIVE")
        }),
        "reclaimed PTY must stay interactive"
    );
    for name in wm.live_session_names() {
        for (_, p, _) in wm.session_window_dump(&name) {
            if let Some(p) = p {
                unsafe { libc::kill(p as libc::pid_t, libc::SIGKILL) };
            }
        }
    }
}

#[test]
fn takeover_refuses_non_pristine_receiver_with_user_added_panes_or_sessions() {
    let tmp = private_tempdir();
    let rt = tmp.path();

    // Pristine receiver passes.
    let pristine = WindowManager::new_host(24, 80).expect("pristine");
    assert!(pristine.check_pristine_for_takeover().is_ok());

    // Case 1: receiver has a user-added split pane (2 panes).
    let mut receiver = WindowManager::new_host(24, 80).expect("receiver");
    receiver.apply(Action::SplitHorizontal).expect("split receiver");
    let check_err = receiver.check_pristine_for_takeover().expect_err("2 panes must not be pristine");
    assert!(check_err.contains("refusing takeover"), "{check_err}");

    // End-to-end over TransferListener(Takeover): sender must get Refused and keep its shell.
    let l = TransferListener::bind(rt, "dirty", SocketKind::Takeover).expect("bind");
    let sock = l.path().to_path_buf();
    let srv = std::thread::spawn(move || {
        let s = l.accept_blocking(Duration::from_secs(10)).expect("accept");
        let res = serve_connection(&mut receiver, s, SocketKind::Takeover);
        (res, receiver.window_count())
    });

    let mut sender = WindowManager::new_host(24, 80).expect("sender");
    sender.set_host_name("src");
    let sender_pid = sender.session_window_dump("default")[0].1.expect("sender pid");
    let xfer_err = transfer_sessions(&mut sender, &["default".to_string()], &sock, false, TransferOpts::default())
        .expect_err("takeover to non-pristine receiver must be refused");
    assert!(xfer_err.contains("refusing takeover"), "{xfer_err}");

    let (srv_res, recv_panes) = srv.join().expect("srv");
    assert!(srv_res.is_err(), "server must report refusal: {srv_res:?}");
    assert_eq!(recv_panes, 2, "receiver's user panes must remain untouched");
    assert!(pid_alive(sender_pid), "sender's shell must survive refusal");

    // Case 2: receiver has a background session.
    let mut with_bg = WindowManager::new_host(24, 80).expect("with_bg");
    with_bg.create_new_session(Some("extra"), false).expect("extra");
    let bg_err = with_bg.check_pristine_for_takeover().expect_err("background session must fail pristine check");
    assert!(bg_err.contains("background session"), "{bg_err}");

    // Case 3: receiver added pane #2 then closed pane #1 (1 pane left, but id=2 / next_pane_id=3).
    let mut churned = WindowManager::new_host(24, 80).expect("churned");
    churned.apply(Action::SplitHorizontal).expect("split churned");
    churned.apply(parse_colon_command(":focus 1").unwrap().unwrap()).expect("focus 1");
    churned.apply(parse_colon_command(":close").unwrap().unwrap()).expect("close 1");
    let churn_err = churned.check_pristine_for_takeover().expect_err("user-added pane id must fail pristine check");
    assert!(churn_err.contains("user-added pane"), "{churn_err}");

    // Case 4 (Critical #1 regression): post-install write_msg(Msg::Adopted) failure on a 1-pane
    // takeover must drop the adopted active PTY via `uninstall_transfer` AND mark the receiver
    // non-pristine so `takeover_receive` aborts instead of looping with a split-brain fd.
    let (mut client_end, server_end) = std::os::unix::net::UnixStream::pair().expect("socketpair");
    let mut takeover_recv = WindowManager::new_host(24, 80).expect("takeover_recv");
    let staged = sender.stage_transfer(&["default".to_string()]).expect("stage 1-pane");
    let offer = wire::Offer {
        version: wire::XFER_VERSION,
        writer_version: "test".into(),
        sessions: staged.sessions.clone(),
        retire: false,
        director_paused: false,
    };
    let fds = staged.raw_fds();
    let srv_handle = std::thread::spawn(move || {
        let res = serve_connection(&mut takeover_recv, server_end, SocketKind::Takeover);
        (res, takeover_recv.is_session_empty(), takeover_recv.check_pristine_for_takeover().is_err())
    });
    wire::send_offer(&mut client_end, &offer, &fds).expect("send offer");
    assert_eq!(wire::read_msg(&mut client_end).expect("ready"), Msg::Ready);
    wire::write_msg(&mut client_end, &Msg::Commit).expect("commit");
    // Drop client immediately so receiver's `write_msg(Msg::Adopted)` hits EPIPE/ECONNRESET.
    drop(client_end);
    sender.rollback_transfer(staged);
    let (res, is_empty, not_pristine) = srv_handle.join().expect("srv_handle");
    assert!(res.is_err(), "dropped sender before Adopted must return Err: {res:?}");
    assert!(is_empty, "uninstall_transfer must replace active adopted session with inert placeholder");
    assert!(not_pristine, "receiver must no longer pass check_pristine_for_takeover after uninstall");

    unsafe { libc::kill(sender_pid as libc::pid_t, libc::SIGKILL) };
}

#[test]
fn migrate_sessions_to_per_session_hosts_updates_registry_stable_socket_and_retires_source() {
    let tmp = private_tempdir();
    let rt = tmp.path();
    let mut cleanup = Cleanup::new(rt.to_path_buf());

    let mut shared = spawn_host(rt, "shared");
    let shared_pid = shared.id();
    cleanup.track_host("shared");
    wait_host_ready(rt, "shared", shared_pid);

    // Start identifiable shell in default session.
    assert!(ctl(rt, "shared", "pane.exec", r#"{"command":"echo PID=$$.; echo MARK=DEFAULT; cat"}"#).is_some());
    let mut default_shell = None;
    assert!(common::wait_until(WAIT, || {
        let s = screen(rt, "shared");
        if s.contains("MARK=DEFAULT") {
            default_shell = shell_pid(&s);
        }
        default_shell.is_some()
    }));
    let default_shell = default_shell.unwrap();
    cleanup.track_shell(default_shell);

    // Create a second session `work` and start a distinct shell there.
    assert!(ctl(rt, "shared", "wm.command", r#"{"command":":session new work"}"#).is_some());
    assert!(ctl(rt, "shared", "pane.exec", r#"{"command":"echo PID=$$.; echo MARK=WORK; cat"}"#).is_some());
    let mut work_shell = None;
    assert!(common::wait_until(WAIT, || {
        let s = screen(rt, "shared");
        if s.contains("MARK=WORK") {
            work_shell = shell_pid(&s);
        }
        work_shell.is_some()
    }));
    let work_shell = work_shell.unwrap();
    cleanup.track_shell(work_shell);
    assert_ne!(default_shell, work_shell);

    let report = migrate_sessions_to_per_session_hosts_exe(Path::new(EXE), None, rt, "shared", None, true)
        .expect("migration succeeds");
    for m in &report.migrated {
        cleanup.track_host(m.host.clone());
    }

    assert!(report.failed.is_empty(), "unexpected failures: {:?}", report.failed);
    assert!(report.skipped.is_empty(), "unexpected skips: {:?}", report.skipped);
    assert!(report.source_retired, "source must retire after all sessions verified");
    assert_eq!(report.migrated.len(), 2, "{:?}", report.migrated);

    // Source daemon exited cleanly (reap our child handle so zombie does not keep kill(0) alive).
    assert!(
        common::wait_until(Duration::from_secs(15), || {
            shared.try_wait().ok().flatten().is_some()
        }),
        "retired source host (PID {shared_pid}) must exit"
    );
    assert!(!pid_alive(shared_pid), "reaped source host (PID {shared_pid}) must be gone");

    // Both shells survived with unchanged PIDs and live on their dedicated per-session hosts.
    assert!(pid_alive(default_shell), "default shell must survive migration");
    assert!(pid_alive(work_shell), "work shell must survive migration");

    let m_def = report.migrated.iter().find(|m| m.session == "default").expect("default migrated");
    let m_work = report.migrated.iter().find(|m| m.session == "work").expect("work migrated");
    assert_eq!(m_def.host, "s-default-1");
    assert_eq!(m_work.host, "s-work-1");
    assert_eq!(m_def.generation, 1);
    assert_eq!(m_work.generation, 1);
    assert_ne!(m_def.pid, m_work.pid);

    assert!(
        common::wait_until(WAIT, || {
            let s = screen(rt, &m_def.host);
            s.contains("MARK=DEFAULT") && shell_pid(&s) == Some(default_shell)
        }),
        "s-default-1 must serve default session with same shell pid"
    );
    assert!(
        common::wait_until(WAIT, || {
            let s = screen(rt, &m_work.host);
            s.contains("MARK=WORK") && shell_pid(&s) == Some(work_shell)
        }),
        "s-work-1 must serve work session with same shell pid"
    );

    // SessionRegistry reflects both per-session hosts as running.
    let views = SessionRegistry::list_views(rt).expect("list_views");
    let v_def = views.iter().find(|v| v.session == "default").expect("default in SessionRegistry");
    let v_work = views.iter().find(|v| v.session == "work").expect("work in SessionRegistry");
    assert_eq!((v_def.host.as_str(), v_def.generation, v_def.state.as_str()), ("s-default-1", 1, "running"));
    assert_eq!((v_work.host.as_str(), v_work.generation, v_work.state.as_str()), ("s-work-1", 1, "running"));

    // stable_socket links exist and point at the new hosts' control sockets.
    let def_link = stable_socket::session_primary(rt, "default").expect("session_primary default");
    let work_link = stable_socket::session_primary(rt, "work").expect("session_primary work");
    let shared_link = stable_socket::hosted_primary(rt, "shared").expect("hosted_primary shared");
    assert!(std::fs::read_link(&def_link).unwrap().ends_with("daemon-s-default-1.sock"));
    assert!(std::fs::read_link(&work_link).unwrap().ends_with("daemon-s-work-1.sock"));
    // `work` was the active session on `shared` when migration ran, so `host-shared.sock` repoints there.
    assert!(
        std::fs::read_link(&shared_link).unwrap().ends_with("daemon-s-work-1.sock"),
        "retired source stable alias should repoint to formerly active migrated host"
    );
}

#[test]
fn migrate_keeps_failed_session_intact_and_preserves_source_host() {
    let tmp = private_tempdir();
    let rt = tmp.path();
    let mut cleanup = Cleanup::new(rt.to_path_buf());

    let mix = spawn_host(rt, "mix");
    let mix_pid = mix.id();
    cleanup.track_child(mix);
    cleanup.track_host("mix");
    wait_host_ready(rt, "mix", mix_pid);

    // `default`: live shell.
    assert!(ctl(rt, "mix", "pane.exec", r#"{"command":"echo PID=$$.; echo MARK=GOOD; cat"}"#).is_some());
    let mut good_shell = None;
    assert!(common::wait_until(WAIT, || {
        let s = screen(rt, "mix");
        if s.contains("MARK=GOOD") {
            good_shell = shell_pid(&s);
        }
        good_shell.is_some()
    }));
    let good_shell = good_shell.unwrap();
    cleanup.track_shell(good_shell);

    // `broken`: second session whose single final pane exits via `exec true` while
    // `:session on-empty keep` keeps the empty placeholder pane in the session (non-transferable).
    assert!(ctl(rt, "mix", "wm.command", r#"{"command":":session on-empty keep"}"#).is_some());
    assert!(ctl(rt, "mix", "wm.command", r#"{"command":":session new broken"}"#).is_some());
    assert!(ctl(rt, "mix", "pane.exec", r#"{"command":"exec true"}"#).is_some());
    // Wait until `broken` transitions to its empty-session placeholder (`pane.list` has 0 real panes).
    assert!(
        common::wait_until(Duration::from_secs(15), || {
            let Some(v) = ctl(rt, "mix", "pane.list", "{}") else { return false };
            let r = v.get("result").cloned().unwrap_or(v);
            r.get("panes").and_then(|p| p.as_array()).is_some_and(|arr| arr.is_empty())
        }),
        "session 'broken' should transition to empty non-transferable placeholder"
    );

    let report = migrate_sessions_to_per_session_hosts_exe(Path::new(EXE), None, rt, "mix", None, true)
        .expect("partial migration returns report");
    for m in &report.migrated {
        cleanup.track_host(m.host.clone());
    }

    // `default` migrated; `broken` failed cleanly (pre-commit) and stayed intact on `mix`; `mix` NOT retired.
    assert_eq!(report.migrated.len(), 1, "{:?}", report.migrated);
    assert_eq!(report.migrated[0].session, "default");
    assert_eq!(report.failed.len(), 1, "{:?}", report.failed);
    assert_eq!(report.failed[0].session, "broken");
    assert!(!report.failed[0].post_commit, "non-transferable failure must be pre-commit");
    assert!(report.failed[0].target_host.is_none());
    assert!(
        report.failed[0].error.contains("model-only") && report.failed[0].error.contains("live local PTY"),
        "visible error must explain the non-transferable pane: {}",
        report.failed[0].error
    );
    assert!(!report.source_retired, "source MUST NOT retire when any session failed");
    assert!(pid_alive(mix_pid), "source host 'mix' must stay running");
    assert!(pid_alive(good_shell), "migrated shell must stay alive");
    // Confirm `broken` is still listed as a live session on `mix`.
    let ws = ctl(rt, "mix", "workspace.list", "{}").expect("workspace.list on mix");
    assert!(ws.to_json_string().contains("\"broken\""), "broken session must remain on mix: {ws:?}");

    // `host-mix.sock` still points to `mix` (not repointed because `mix` did not retire).
    let mix_link = stable_socket::hosted_primary(rt, "mix").expect("hosted_primary mix");
    assert!(std::fs::read_link(&mix_link).unwrap().ends_with("daemon-mix.sock"));

    // No orphan `s-broken-1` host or registry record was left behind.
    assert!(SessionRegistry::get(rt, "broken").expect("get").is_none());
    assert_eq!(row_for(rt, "s-broken-1").status, "stopped");
}

#[test]
fn migrate_subset_keeps_source_and_skips_already_per_session_host() {
    let tmp = private_tempdir();
    let rt = tmp.path();
    let mut cleanup = Cleanup::new(rt.to_path_buf());

    let sub = spawn_host(rt, "sub");
    let sub_pid = sub.id();
    cleanup.track_child(sub);
    cleanup.track_host("sub");
    wait_host_ready(rt, "sub", sub_pid);

    assert!(ctl(rt, "sub", "wm.command", r#"{"command":":session new extra"}"#).is_some());
    assert!(ctl(rt, "sub", "pane.exec", r#"{"command":"echo PID=$$.; echo MARK=EXTRA; cat"}"#).is_some());
    let mut extra_shell = None;
    assert!(common::wait_until(WAIT, || {
        let s = screen(rt, "sub");
        if s.contains("MARK=EXTRA") {
            extra_shell = shell_pid(&s);
        }
        extra_shell.is_some()
    }));
    let extra_shell = extra_shell.unwrap();
    cleanup.track_shell(extra_shell);

    // Migrate only `extra` even with retire_source=true: `sub` still owns `default` so must stay.
    let subset = vec!["extra".to_string()];
    let report = migrate_sessions_to_per_session_hosts_exe(Path::new(EXE), None, rt, "sub", Some(&subset), true)
        .expect("subset migration");
    for m in &report.migrated {
        cleanup.track_host(m.host.clone());
    }
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert_eq!(report.migrated.len(), 1);
    assert_eq!(report.migrated[0].host, "s-extra-1");
    assert!(!report.source_retired, "subset migration must not retire source");
    assert!(pid_alive(sub_pid), "source must stay running for remaining 'default' session");
    assert!(pid_alive(extra_shell), "migrated shell must stay alive");

    // Re-running migration on `s-extra-1` itself skips `extra` (already on its per-session host).
    let repeat = migrate_sessions_to_per_session_hosts_exe(Path::new(EXE), None, rt, "s-extra-1", None, true)
        .expect("repeat migration");
    for m in &repeat.migrated {
        cleanup.track_host(m.host.clone());
    }
    assert!(repeat.failed.is_empty(), "{:?}", repeat.failed);
    assert!(repeat.migrated.is_empty(), "{:?}", repeat.migrated);
    assert_eq!(repeat.skipped, vec!["extra".to_string()]);
    assert!(!repeat.source_retired, "already-isolated host must not retire");
    assert!(pid_alive(extra_shell), "shell must stay alive after no-op skip");
}

#[test]
fn surface_parity_migrate_and_transfer_across_all_surfaces() {
    let expected = Action::DaemonSupervisor(DaemonSupervisorOp::MigrateSessions {
        source: None,
        sessions: Vec::new(),
        keep_source: false,
    });

    // Colon commands (:daemon migrate and :session migrate).
    assert_eq!(parse_colon_command(":daemon migrate"), Some(Ok(expected.clone())));
    assert_eq!(parse_colon_command(":session migrate"), Some(Ok(expected.clone())));
    assert_eq!(
        parse_colon_command(":daemon migrate main --session work --keep-source"),
        Some(Ok(Action::DaemonSupervisor(DaemonSupervisorOp::MigrateSessions {
            source: Some("main".into()),
            sessions: vec!["work".into()],
            keep_source: true,
        })))
    );

    // Keymap: reachable leader chord `Ctrl+X Delete` (verified through `handle_wm_key_event`),
    // plus sub-chord table entries.
    assert_eq!(resolve_daemon_subchord(KeyCode::Char('m')), Some(expected.clone()));
    assert_eq!(
        resolve_daemon_subchord(KeyCode::Char('r')),
        Some(Action::DaemonSupervisor(DaemonSupervisorOp::RestartLive { name: None }))
    );
    let mut wm = WindowManager::new_headless(24, 80);
    let leader_res = bilterm::input::handle_wm_key_event(
        &mut wm,
        KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL),
    );
    assert!(leader_res.is_ok());
    let migrate_res = bilterm::input::handle_wm_key_event(
        &mut wm,
        KeyEvent::new(KeyCode::Delete, KeyModifiers::NONE),
    );
    assert!(migrate_res.is_ok());
    // Executing `:daemon migrate` on a headless test workspace sets command data with a structured status.
    let data = wm.take_command_data().expect("Ctrl+X Delete must execute MigrateSessions");
    assert!(data.contains("\"status\""), "expected structured migrate result, got: {data}");

    // Palette & Help.
    assert!(
        PALETTE_CATALOG.iter().any(|(cmd, key, _)| *cmd == ":daemon migrate" && *key == "Ctrl+X Delete"),
        "palette missing :daemon migrate with Ctrl+X Delete"
    );
    assert!(HELP_LINES.iter().any(|(k, _)| k.contains("migrate")), "help missing migrate");

    // Menu bar (Mouse path in GUI & TUI).
    let daemon_cat = MENUBAR_CATEGORIES.iter().find(|c| c.title == "Daemon").expect("Daemon menu");
    let migrate_item = daemon_cat.items.iter().find(|i| i.command == ":daemon migrate").expect("Migrate menu item");
    assert_eq!(parse_colon_command(migrate_item.command), Some(Ok(expected)));
    assert!(daemon_cat.items.iter().any(|i| i.command == ":daemon restart --live"));

    // CLI parser.
    let cli_args: Vec<String> = ["migrate", "main", "--session", "work", "--keep-source", "--json"]
        .into_iter()
        .map(String::from)
        .collect();
    assert_eq!(
        parse_daemon_args(&cli_args, None),
        Ok(DaemonCmd::Migrate {
            source: "main".into(),
            sessions: vec!["work".into()],
            keep_source: true,
            json: true,
        })
    );

    // RPC & malformed-input rejection.
    assert!(RPC_METHODS.contains(&"daemon.migrate"), "RPC_METHODS missing daemon.migrate");
    assert!(RPC_METHODS.contains(&"session.transfer"), "RPC_METHODS missing session.transfer");
    assert!(RPC_METHODS.contains(&"daemon.restart"), "RPC_METHODS missing daemon.restart");

    let mut plane = AutomationControlPlane::new_headless(24, 80);
    let bad_src = plane.handle_jsonrpc_line(r#"{"jsonrpc":"2.0","id":1,"method":"daemon.migrate","params":{"source":123}}"#);
    assert!(bad_src.contains("error"), "{bad_src}");
    let bad_sess = plane.handle_jsonrpc_line(r#"{"jsonrpc":"2.0","id":2,"method":"daemon.migrate","params":{"sessions":"not-array"}}"#);
    assert!(bad_sess.contains("error"), "{bad_sess}");
    let bad_keep = plane.handle_jsonrpc_line(r#"{"jsonrpc":"2.0","id":3,"method":"daemon.migrate","params":{"keep_source":"yes"}}"#);
    assert!(bad_keep.contains("error"), "{bad_keep}");

    // MCP: verify `bilterm_daemon` schema specifically lists `migrate` AND `tools/call` routes it.
    let tools = AutomationControlPlane::mcp_tools_list();
    let daemon_tool = tools
        .get("tools")
        .and_then(JsonValue::as_array)
        .expect("tools array")
        .iter()
        .find(|t| t.get("name").and_then(JsonValue::as_str) == Some("bilterm_daemon"))
        .expect("bilterm_daemon tool");
    assert!(daemon_tool.to_json_string().contains("migrate"), "bilterm_daemon schema missing migrate");
    let mcp_call = plane
        .handle_mcp_line(r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"bilterm_daemon","arguments":{"action":"migrate","source":123}}}"#)
        .expect("mcp reply");
    assert!(
        mcp_call.contains("'source' must be a string"),
        "MCP bilterm_daemon migrate must route to rpc_daemon_migrate: {mcp_call}"
    );
}
