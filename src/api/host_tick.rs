//! Session-host housekeeping for the headless daemon (P1): a daemon has no UI loop, so with
//! `--host-ptys` it must itself pump PTY output into the VT grids and keep the serializable host
//! state file current. Never runs unless the workspace is a host.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::json::JsonValue;
use super::rpc::AutomationControlPlane;
use crate::action::{Action, DaemonSupervisorOp};
use crate::daemon::host::{remove_host_state, write_host_state, HostState};

/// Pump interval for host PTYs.
pub const HOST_TICK: Duration = Duration::from_millis(25);
/// Minimum spacing between state-file rewrites. A burst of changes (e.g. a program retitling its
/// pane on every prompt) coalesces into at most one write per interval; the newest state always
/// lands on a later tick because the comparison runs every tick.
pub const HOST_PERSIST_MIN_INTERVAL: Duration = Duration::from_millis(500);

/// Where and what the host last persisted.
pub(super) struct HostPersist {
    name: String,
    path: PathBuf,
    last: Option<HostState>,
    last_attempt: Option<Instant>,
    min_interval: Duration,
}

impl HostPersist {
    /// Writes `state` if it differs from the last written one and the debounce window has
    /// elapsed. Returns true when a write was attempted.
    fn maybe_write(&mut self, state: HostState, now: Instant) -> bool {
        if self.last.as_ref() == Some(&state) {
            return false;
        }
        if self.last_attempt.is_some_and(|t| now.saturating_duration_since(t) < self.min_interval) {
            return false;
        }
        self.last_attempt = Some(now);
        match write_host_state(&self.path, &state) {
            Ok(()) => self.last = Some(state),
            Err(e) => tracing::warn!(error = %e, "host state write failed"),
        }
        true
    }
}

impl AutomationControlPlane {
    /// Persist the host's state record to `path` whenever it changes (debounced).
    pub fn with_host_state_file(mut self, name: &str, path: PathBuf) -> Self {
        self.host_persist = Some(HostPersist {
            name: name.to_string(),
            path,
            last: None,
            last_attempt: None,
            min_interval: HOST_PERSIST_MIN_INTERVAL,
        });
        self
    }

    /// Keeps a crash-recovery journal of this host's workspace (flushed periodically).
    pub fn with_host_journal(mut self, store: crate::wm::host_journal::HostJournalStore) -> Self {
        self.host_journal = Some(store);
        self
    }

    /// Accept live session transfers on `host-<name>.xfer.sock` (hosts only; unix).
    #[cfg(unix)]
    pub fn with_transfer_listener(mut self, runtime_dir: &std::path::Path, name: &str) -> Self {
        self.wm.set_host_name(name);
        match crate::daemon::transfer::TransferListener::bind(runtime_dir, name, crate::daemon::transfer::SocketKind::Accept) {
            Ok(l) => self.transfer_listener = Some(l),
            Err(e) => tracing::warn!(error = %e, "session transfer socket unavailable"),
        }
        self
    }

    /// True when the daemon must run [`Self::host_tick`] periodically.
    pub fn is_host(&self) -> bool {
        self.wm.is_host()
    }

    /// Pumps PTY output, then rewrites the host state file if it changed (debounced). Returns
    /// whether the workspace changed.
    pub fn host_tick(&mut self) -> bool {
        let drained = self.drain_attach_requests() | self.drain_compose_requests();
        let resized = self.attach_tick_pre();
        #[cfg(unix)]
        let transferred = self.serve_transfers();
        #[cfg(not(unix))]
        let transferred = false;
        let housekeeping = self.wm.ui_housekeeping_tick(Instant::now());
        if self.wm.config().director.enabled {
            if self.advisor_worker.is_none()
                && !self.wm.config().director.advisor_cmd.is_empty()
                && self.wm.config().director.validate().is_ok()
                && tokio::runtime::Handle::try_current().is_ok()
            {
                self.advisor_worker = crate::wm::director::advisor_worker::AdvisorWorker::spawn(
                    &self.wm.config().director,
                );
            }
            if let Some(worker) = self.advisor_worker.as_mut() {
                crate::wm::director::advisor_worker::pump_advisor_requests(&mut self.wm, worker);
                crate::wm::director::advisor_worker::drain_advisor_outcomes(&mut self.wm, worker);
            }
        }
        let changed = self.wm.poll_all_ptys() | drained | resized | transferred | housekeeping;
        self.drain_director_blocker_events();
        let composed = self.compose_publish();
        self.attach_publish();
        let changed = changed | composed;
        if let Some(p) = self.host_persist.as_mut() {
            let state = self.wm.host_state(&p.name);
            p.maybe_write(state, Instant::now());
        }
        if let Some(j) = self.host_journal.as_mut() {
            j.tick(&self.wm, Instant::now());
        }
        changed
    }

    /// Serves at most one pending incoming session transfer. Blocks for the exchange (bounded by
    /// the socket timeouts); the daemon is the single owner of its workspace, so this is also its
    /// quiesce.
    #[cfg(unix)]
    fn serve_transfers(&mut self) -> bool {
        let Some(l) = self.transfer_listener.as_ref() else { return false };
        let Some(stream) = l.poll_accept() else { return false };
        let kind = l.kind();
        match crate::daemon::transfer::serve_connection(&mut self.wm, stream, kind) {
            Ok(Some((names, _))) => {
                tracing::info!(sessions = ?names, "adopted transferred sessions");
                true
            }
            Ok(None) => false,
            Err(e) => {
                tracing::warn!(error = %e, "incoming session transfer failed");
                false
            }
        }
    }

    /// True once a retiring transfer finished and the reply had time to go out.
    pub fn retire_due(&self) -> bool {
        #[cfg(unix)]
        {
            self.wm.retire_due()
        }
        #[cfg(not(unix))]
        false
    }

    /// A host stopped by a signal (`daemon stop`, logout, reboot): keeps a final journal so the
    /// next start restores it. `:quit --end` and a retiring take-over use [`Self::host_shutdown`].
    pub fn host_stop(&mut self) {
        if let Some(mut j) = self.host_journal.take()
            && !j.finalize(&self.wm)
        {
            j.discard();
        }
        self.host_shutdown();
    }

    /// Clean shutdown: the host no longer owns anything, so its state file is removed rather than
    /// left behind as a stale record (a pending debounced write is moot once the file is gone).
    pub fn host_shutdown(&mut self) {
        // A deliberate end leaves nothing to recover: the next host starts fresh.
        if let Some(j) = self.host_journal.take() {
            j.discard();
        }
        if let Some(p) = self.host_persist.take() {
            remove_host_state(&p.path);
        }
        self.advisor_worker = None;
    }

    /// `daemon.host_state`: read-only report of a host's persisted state, lowered through
    /// `Action::Daemon(HostState)`. `name` defaults to this host, else `default`.
    pub(super) fn rpc_daemon_host_state(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        let name = params
            .get("name")
            .and_then(JsonValue::as_str)
            .map(str::to_string)
            .or_else(|| self.host_persist.as_ref().map(|p| p.name.clone()));
        self.apply_with_policy(
            Action::Daemon(DaemonSupervisorOp::HostState { name }),
            super::rpc::SnapshotPolicy::Trusted,
        )?;
        let data = self.wm.take_command_data().ok_or_else(|| "no host state data".to_string())?;
        JsonValue::parse(&data).ok_or_else(|| "invalid host state data".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_tick_persists_state_and_noop_when_not_host() {
        let plane = AutomationControlPlane::new_headless(24, 80);
        assert!(!plane.is_host());

        let dir = crate::secure_fs::short_test_root().join(format!("bt-hosttick-{}", crate::secure_fs::unique_suffix()));
        crate::secure_fs::create_private_dir_all(&dir).unwrap();
        let path = dir.join("host-t.state");
        let wm = crate::wm::WindowManager::new_host(24, 80).expect("spawn host pane");
        let mut plane = AutomationControlPlane::new(wm, ratatui::layout::Rect::new(0, 0, 80, 24))
            .with_host_state_file("t", path.clone());
        assert!(plane.is_host());
        plane.host_tick();
        let st = crate::daemon::host::read_host_state(&path).unwrap();
        assert_eq!(st.host_name, "t");
        assert_eq!(st.panes.len(), 1);
        assert!(st.panes[0].child_pid.is_some(), "host pane owns a real child");

        // Clean shutdown removes the file.
        plane.host_shutdown();
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn st(title: &str) -> HostState {
        use crate::daemon::host::{HostPaneRecord, PtyOwnership, HOST_STATE_VERSION};
        HostState {
            version: HOST_STATE_VERSION,
            host_name: "d".into(),
            host_pid: 1,
            ownership: PtyOwnership::Host,
            active_pane: 1,
            panes: vec![HostPaneRecord { id: 1, child_pid: None, rows: 24, cols: 80, title: title.into() }],
        }
    }

    #[test]
    fn persist_is_debounced_and_skips_unchanged() {
        let dir = crate::secure_fs::short_test_root().join(format!("bt-hostdb-{}", crate::secure_fs::unique_suffix()));
        crate::secure_fs::create_private_dir_all(&dir).unwrap();
        let path = dir.join("host-d.state");
        let mut p = HostPersist {
            name: "d".into(),
            path: path.clone(),
            last: None,
            last_attempt: None,
            min_interval: Duration::from_millis(500),
        };
        let t0 = Instant::now();
        assert!(p.maybe_write(st("a"), t0), "first write goes through");
        assert!(!p.maybe_write(st("a"), t0 + Duration::from_secs(5)), "unchanged content is never rewritten");
        // A burst of title changes inside the window is coalesced away...
        for i in 0..20 {
            assert!(!p.maybe_write(st(&format!("t{i}")), t0 + Duration::from_millis(10 + i)));
        }
        assert_eq!(crate::daemon::host::read_host_state(&path).unwrap().panes[0].title, "a");
        // ...and the newest state lands once the window has elapsed.
        assert!(p.maybe_write(st("t19"), t0 + Duration::from_millis(600)));
        assert_eq!(crate::daemon::host::read_host_state(&path).unwrap().panes[0].title, "t19");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn host_tick_skips_advisor_worker_when_director_disabled() {
        let mut plane = AutomationControlPlane::new_headless(24, 80);
        plane.wm.config_mut().director.enabled = false;
        plane.wm.config_mut().director.advisor_cmd = vec![
            "sh".to_string(),
            "-c".to_string(),
            "cat >/dev/null && printf '{\"proposals\":[]}'".to_string(),
        ];
        plane.host_tick();
        assert!(plane.advisor_worker.is_none());
    }
}
