//! Regressions from the second restore trial (bugs 3, 4 and 6): a live transfer keeps what ran in
//! each pane, `daemon start main` starts a real session host, and an RPC `:quit` ends the app.
#![cfg(unix)]

mod common;

use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use bilterm::api::AutomationControlPlane;
use bilterm::daemon::transfer::{serve_connection, transfer_sessions, SocketKind, TransferListener, TransferOpts};
use bilterm::pane::{IdSource, SavedAgent};
use bilterm::wm::WindowManager;

fn tmp_dir(tag: &str) -> PathBuf {
    let d = common::short_root().join(format!("bt-r7-{tag}-{}", bilterm::secure_fs::unique_suffix()));
    bilterm::secure_fs::create_private_dir_all(&d).unwrap();
    d
}

/// Bug 3: the receiver of a transfer (a kept host, then the reattaching UI) must still know the
/// command and conversation of every pane, or the next quit snapshot restores nothing.
#[test]
fn transfer_keeps_running_command_and_agent() {
    let dir = tmp_dir("xfer");
    let (path_tx, path_rx) = mpsc::channel();
    let (snap_tx, snap_rx) = mpsc::channel();
    let d = dir.clone();
    let recv = std::thread::spawn(move || {
        let mut wm = WindowManager::new_host(24, 80).expect("receiver host");
        let l = TransferListener::bind(&d, "recv", SocketKind::Accept).expect("bind");
        path_tx.send(l.path().to_path_buf()).unwrap();
        let end = Instant::now() + Duration::from_secs(30);
        while Instant::now() < end {
            if let Some(s) = l.poll_accept() {
                let _ = serve_connection(&mut wm, s, SocketKind::Accept);
                wm.switch_or_create_session("work").expect("switch");
                let snap = wm.snapshot_session("work");
                let _ = snap_tx.send(snap.panes.iter().map(|p| (p.running_command.clone(), p.agent.clone())).collect::<Vec<_>>());
                return;
            }
            wm.poll_all_ptys();
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    let path = path_rx.recv().unwrap();
    let mut wm = WindowManager::new_host(24, 80).expect("sender host");
    wm.set_host_name("sender");
    wm.create_new_session(Some("work"), false).expect("session");
    wm.active_pane_mut().submit_command("sleep 30").expect("submit");
    let agent = SavedAgent { agent: "claude".into(), session_id: Some("sid-claude-w01-0000".into()), id_source: IdSource::Pidfile, ..SavedAgent::default() };
    wm.active_pane_mut().seed_saved_agent(Some(agent.clone()));
    let rep = transfer_sessions(&mut wm, &["work".into()], &path, false, TransferOpts::default()).expect("transfer");
    let got = snap_rx.recv_timeout(Duration::from_secs(20)).expect("receiver snapshot");
    recv.join().unwrap();
    for pid in rep.pids {
        unsafe { libc::kill(pid as i32, libc::SIGKILL) };
    }
    assert_eq!(got, vec![(Some("sleep 30".to_string()), Some(agent))]);
}

/// Bug 6: `wm.command :quit` over RPC reported `quit` but the foreground app never left.
#[test]
fn rpc_quit_asks_the_app_to_leave() {
    let mut plane = AutomationControlPlane::new(WindowManager::new_headless(24, 80), ratatui::layout::Rect::new(0, 0, 80, 24));
    // With a single window the exit guard intercepts `:quit`, as it does for a typed one.
    plane.handle_jsonrpc_line(r#"{"jsonrpc":"2.0","id":1,"method":"wm.command","params":{"command":":new"}}"#);
    assert!(!plane.wm.quit_requested());
    let reply = plane.handle_jsonrpc_line(r#"{"jsonrpc":"2.0","id":1,"method":"wm.command","params":{"command":":quit"}}"#);
    assert!(reply.contains("\"quit\""), "{reply}");
    assert!(plane.wm.quit_requested());
}

struct Rig {
    rt: PathBuf,
    xdg: PathBuf,
}

impl Rig {
    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_bilterm"));
        c.args(args).env("BILTERM_RUNTIME_DIR", &self.rt).env("XDG_RUNTIME_DIR", &self.xdg).env_remove("BILTERM_DAEMON").env_remove("BILTERM_SOCKET");
        c
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = self.cmd(&["daemon", "stop", "main", "--force"]).output();
    }
}

/// Bug 4: a plain `daemon start main` made a host with no PTYs and no recovery.
#[test]
fn daemon_start_main_is_a_session_host() {
    let root = tmp_dir("main");
    let (rt, xdg) = (root.join("rt"), root.join("xdg"));
    for d in [&rt, &xdg] {
        bilterm::secure_fs::create_private_dir_all(d).unwrap();
    }
    let rig = Rig { rt, xdg };
    let out = rig.cmd(&["daemon", "start", "main"]).output().expect("run");
    assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let st = rig.cmd(&["ctl", "--daemon-name", "main", "workspace.status"]).output().expect("ctl");
    let text = String::from_utf8_lossy(&st.stdout).replace(' ', "");
    assert!(text.contains("\"host_ptys\":true"), "{text}");
}

/// Bug 6 (second part): a host that took sessions over applied `default_layout_mode` on top of
/// their layout, so a Stacked workspace came back Tiled after a keeper reattach.
#[test]
fn takeover_host_keeps_the_layout_it_received() {
    use bilterm::wm::WorkspaceLayoutMode;
    let cfg = bilterm::config::BiltermConfig { default_layout_mode: "tiled".into(), ..Default::default() };
    let mut wm = WindowManager::new_host(24, 80).expect("host");
    wm.set_layout_mode(WorkspaceLayoutMode::Stacked);
    wm.apply_host_config_with(cfg.clone(), true);
    assert_eq!(wm.layout_mode(), WorkspaceLayoutMode::Stacked);
    wm.apply_host_config_with(cfg, false);
    assert_eq!(wm.layout_mode(), WorkspaceLayoutMode::Tiled, "a fresh host still starts in the configured layout");
}
