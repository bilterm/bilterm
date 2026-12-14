//! The final snapshot of a clean end, and resuming it (R5). Child module of `resilience`.
//!
//! The snapshot is taken while the children are still alive, written synchronously (after the
//! background writer has drained, so no older checkpoint lands on top) and tagged
//! `quit_reason = "clean-quit"`. Only a snapshot with that tag is resumed by a normal start.

use super::*;
use crate::config::restore::RestoreMode;

/// A window whose program has already ended keeps the command and conversation `previous` knew.
pub(super) fn keep_ended(
    panes: &std::collections::BTreeMap<crate::pane::PaneId, crate::pane::CompositePane>,
    snap: &mut SavedWorkspaceSession,
    previous: Option<&SavedWorkspaceSession>,
) {
    for sp in &mut snap.panes {
        let ended = panes.get(&sp.id).is_some_and(|p| p.has_exited() || p.held_exited_shell().is_some());
        if let Some(old) = previous.filter(|_| ended).and_then(|s| s.panes.iter().find(|o| o.id == sp.id)) {
            sp.running_command = sp.running_command.take().or_else(|| old.running_command.clone());
            sp.agent = sp.agent.take().or_else(|| old.agent.clone());
        }
    }
}

/// Value of `quit_reason` on a final snapshot.
pub(in crate::wm) const CLEAN_QUIT: &str = "clean-quit";

impl WindowManager {
    /// Turns `snap` into a final snapshot: tagged, not mid-wave, and a window whose program has
    /// already ended keeps the command and conversation `previous` knew for it.
    pub(in crate::wm) fn mark_clean_quit(&self, snap: &mut SavedWorkspaceSession, previous: Option<&SavedWorkspaceSession>) {
        snap.quit_reason = Some(CLEAN_QUIT.to_string());
        snap.mid_wave = false;
        keep_ended(&self.panes, snap, previous);
    }

    /// Writes the final snapshot once, for the workspace that owns its session. Skipped when
    /// every terminal has ended by itself: that is an intentional end, not something to resume.
    ///
    /// Returns whether the running marker may be removed. A timed-out checkpoint writer or a
    /// failed write returns false and leaves the marker. A snapshot already on disk returns true.
    pub fn write_final_snapshot(&mut self) -> bool {
        if !self.resilience.owns_session || self.resilience.join_abandoned {
            return false;
        }
        if self.resilience.final_snapshot.is_some() {
            return true;
        }
        if !self.join_checkpoint_writer() {
            self.resilience.join_abandoned = true;
            return false;
        }
        self.write_final_restore_set();
        if self.resilience.last_session_ended || (self.all_panes_exited() && !self.is_session_empty()) {
            return true;
        }
        let Some(path) = self.checkpoint_path() else { return true };
        let previous = read_with_backup(&path, &|t| parse_session(t).is_some()).ok().and_then(|(t, _)| parse_session(&t));
        let mut snap = Box::new(self.snapshot_session(&sanitize(&self.config.history_session)));
        self.mark_clean_quit(&mut snap, previous.as_ref());
        if !write_snapshot(&path, &snap) {
            return false;
        }
        self.resilience.final_snapshot = Some((path, snap));
        true
    }

    /// Drops the checkpoint sender and waits up to 2 s for the writer to finish.
    fn join_checkpoint_writer(&mut self) -> bool {
        self.resilience.worker = None;
        let Some(handle) = self.resilience.worker_thread.take() else { return true };
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().name("checkpoint-join".into()).spawn(move || {
            let _ = handle.join();
            let _ = tx.send(());
        });
        if spawned.is_err() {
            return false;
        }
        rx.recv_timeout(std::time::Duration::from_secs(2)).is_ok()
    }

    /// Records the processes a quit hand-off kept running, so they are not started a second time.
    /// False when there is no snapshot to update or the write fails (the marker must stay).
    pub(in crate::wm) fn final_snapshot_held(&mut self, pids: &[u32]) -> bool {
        let Some((path, snap)) = self.resilience.final_snapshot.as_mut() else { return false };
        snap.held_pids = pids.to_vec();
        if !write_snapshot(path, snap) {
            return false;
        }
        self.restore_set_held(pids);
        true
    }

    /// Restores the final snapshot of the previous run, if it left one and its terminals ended.
    pub(super) fn resume_clean_quit(&mut self, sess: &str) -> Option<String> {
        if self.config.restore.mode == RestoreMode::Off {
            return None;
        }
        let path = self.checkpoint_path()?;
        let (text, _) = read_with_backup(&path, &|t| parse_session(t).is_some()).ok()?;
        let snap = parse_session(&text).filter(|s| s.quit_reason.as_deref() == Some(CLEAN_QUIT))?;
        let age = std::fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        // After a reboot the saved pids mean nothing.
        if still_held(&snap, age) {
            return None;
        }
        // Nothing was reattached or restored, so the windows here are untouched startup shells.
        let panes = self.apply_saved_session_snapshot(&snap);
        Some(format!("Resumed session '{sess}' from the last quit: {panes} pane(s) (:restore status)"))
    }
}

#[cfg(test)]
thread_local! {
    static HOST_ALIVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Test hook: a live kept session host, without reading the user's runtime directory.
#[cfg(test)]
pub(in crate::wm) fn set_host_alive_for_test(on: bool) {
    HOST_ALIVE.with(|c| c.set(on));
}

fn session_host_alive() -> bool {
    #[cfg(test)]
    {
        HOST_ALIVE.with(|c| c.get())
    }
    #[cfg(all(not(test), unix))]
    {
        let Ok(dir) = crate::daemon::supervisor::resolve_runtime_dir() else { return false };
        !crate::daemon::auto_reattach::discover_kept_hosts(&dir).is_empty()
    }
    // Kept session hosts are Unix only.
    #[cfg(all(not(test), not(unix)))]
    {
        false
    }
}

/// Whether the programs of `snap` (saved `age` ago) still run in a background host.
pub(super) fn still_held(snap: &SavedWorkspaceSession, age: Option<std::time::Duration>) -> bool {
    // After a reboot the saved pids mean nothing.
    let rebooted = matches!((age, crate::wm::restore_sys::uptime_secs()), (Some(a), Some(u)) if a.as_secs() > u);
    if rebooted {
        return false;
    }
    if snap.held_pids.iter().any(|p| crate::daemon::supervisor::check_pid_alive(*p)) {
        return true;
    }
    // A clean quit that recorded no pids still owns them when a kept host is alive.
    snap.quit_reason.as_deref() == Some(CLEAN_QUIT) && snap.held_pids.is_empty() && session_host_alive()
}

fn write_snapshot(path: &Path, snap: &SavedWorkspaceSession) -> bool {
    if let Some(dir) = path.parent() {
        let _ = crate::secure_fs::create_private_dir_all(dir);
    }
    let done = toml::to_string_pretty(snap)
        .map_err(|e| e.to_string())
        .and_then(|t| write_private_file_durable(path, t.as_bytes()).map_err(|e| e.to_string()));
    if let Err(e) = &done {
        tracing::warn!(error = %e, "final snapshot write failed");
    }
    done.is_ok()
}
