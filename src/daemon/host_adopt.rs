//! Keeper adoption into the per-user host `main` (thin-client plan, PR 7; unix).
//!
//! The in-process UI hands its live terminals to a `kept-<pid>` keeper on quit
//! (`daemon::quit_handoff`). The supervised host `main` then adopts those keepers so sessions the
//! old UI kept appear in `main` with the same PIDs and nothing signalled:
//!
//! - **host start**: [`host_started`] pulls every live keeper into the fresh host (the same pull
//!   protocol the in-process UI uses, `daemon::auto_reattach`), unless `auto_reattach = false`;
//! - **host already running**: the thin client calls [`adopt_into_running_host`] while it holds
//!   the ensure lock; each keeper pushes its sessions to the host's accept socket
//!   (`session.transfer {to: main}`), colliding session names get `-2`, `-3`, ... as always.
//!
//! Shells keep the control-socket path their old UI exported. Hosted, that lineage degenerates to
//! a constant: every old path is a symlink to the host's control socket (`api::stable_socket`),
//! and new shells receive `<runtime>/stable/host-<name>.sock`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::auto_reattach::{discover_kept_hosts, reattach_to_kept_host_opts, KEPT_PREFIX};
use crate::wm::WindowManager;

/// The one host that adopts keepers.
pub const ADOPTING_HOST: &str = "main";
const ADOPT_RPC_WAIT: Duration = Duration::from_secs(30);
/// How long to wait for an emptied keeper to exit, so the next adopter never asks it again.
const RETIRE_WAIT: Duration = Duration::from_secs(5);

/// Waits (bounded) until the named keepers are gone from the registry: a keeper retires shortly
/// after its transfer, and a retiring keeper asked again would hand over its fresh empty session.
fn wait_retired(runtime_dir: &Path, names: Vec<String>) {
    let end = std::time::Instant::now() + RETIRE_WAIT;
    while std::time::Instant::now() < end && discover_kept_hosts(runtime_dir).iter().any(|k| names.contains(&k.name)) {
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Control socket of host `name` (the path stable aliases point at).
pub fn host_control_socket(runtime_dir: &Path, name: &str) -> Option<PathBuf> {
    super::process::session_daemon_socket_path_in(runtime_dir, name).ok()
}

/// Announces the stable control socket before any pane is spawned, so the first shells inherit
/// `BILTERM_SOCKET`. A keeper (`kept-*`) announces nothing: its shells keep the path their
/// previous UI exported. Returns the path children receive.
pub fn announce_before_panes(runtime_dir: &Path, name: &str, host_socket: &Path) -> Option<PathBuf> {
    if name.starts_with(KEPT_PREFIX) {
        return None;
    }
    crate::api::stable_socket::announce_hosted(runtime_dir, name, host_socket)
}

/// A session host finished loading its workspace. Announces the constant stable socket to its
/// shells (`host_socket`: its unix control socket, `None` for a TCP-only host) and, for `main`,
/// adopts live keepers. `pristine`: the workspace is the untouched startup one (no journal
/// restore, no takeover); `took_over`: sessions arrived by live restart, adopt nothing. Returns a status note when something was adopted or failed.
pub fn host_started(wm: &mut WindowManager, runtime_dir: &Path, name: &str, host_socket: Option<&Path>, pristine: bool, took_over: bool) -> Option<String> {
    // A keeper is a transient holder: its shells keep their old paths, it announces nothing.
    if let Some(sock) = host_socket.filter(|_| !name.starts_with(KEPT_PREFIX)) {
        let _ = announce_before_panes(runtime_dir, name, sock);
    }
    if took_over || name != ADOPTING_HOST || !wm.config().auto_reattach {
        return None;
    }
    wm.set_host_name(name);
    match reattach_to_kept_host_opts(wm, runtime_dir, pristine) {
        Ok(Some(r)) => {
            wait_retired(runtime_dir, r.adopted.iter().map(|a| a.host.clone()).collect());
            tracing::info!(sessions = ?r.sessions(), panes = r.panes(), "adopted kept hosts");
            Some(r.message())
        }
        Ok(None) => None,
        Err(e) => {
            tracing::warn!(error = %e, "could not adopt kept hosts");
            Some(format!("Could not adopt kept host(s) ({e}); they keep running: bilterm attach <name>"))
        }
    }
}

/// Asks every live keeper to push its sessions into the running host `name`, then points the
/// keeper's old control-socket paths at the host. A keeper that fails is left untouched.
/// Returns `(keeper, Ok(()) | Err(why))` per keeper tried.
pub fn adopt_into_running_host(runtime_dir: &Path, name: &str) -> Vec<(String, Result<(), String>)> {
    let Some(target) = host_control_socket(runtime_dir, name) else { return Vec::new() };
    let params = format!("{{\"all\":true,\"to\":{name:?},\"takeover\":false,\"retire\":true}}");
    discover_kept_hosts(runtime_dir)
        .into_iter()
        .map(|k| {
            let r = super::restart_live::rpc_call(&k.socket, "session.transfer", &params, ADOPT_RPC_WAIT).map(|_| {
                crate::api::stable_socket::link_keeper_aliases(runtime_dir, &k.name, &target);
                wait_retired(runtime_dir, vec![k.name.clone()]);
            });
            (k.name, r)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_keeper_announces_nothing() {
        assert!(announce_before_panes(Path::new("/nowhere"), "kept-9", Path::new("/nowhere/s.sock")).is_none());
    }

    #[test]
    fn main_announces_the_socket_before_the_first_host_pane() {
        let src = include_str!("../main.rs");
        let announce = src.find("announce_before_panes").expect("host startup announces the socket");
        let takeover = src.find("takeover_receive(").expect("takeover");
        let spawn = src.find("WindowManager::new_host").expect("host spawns");
        assert!(announce < takeover && announce < spawn, "panes must inherit BILTERM_SOCKET");
    }
}
