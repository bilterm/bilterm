//! Quit must stop only the UI: when an interactive workspace is dropped, its live terminals are
//! handed to a background session host (`daemon::quit_handoff`) instead of being hung up.

use super::WindowManager;

impl WindowManager {
    /// Marks this workspace as the interactive UI's: on drop, live PTYs move to a background host
    /// rather than receiving SIGHUP. Daemons and headless/test workspaces never call this.
    pub fn keep_sessions_on_exit(&mut self, on: bool) {
        self.keep_sessions_on_exit = on;
    }

    /// `:quit --end`: this quit ends every terminal instead of keeping them in a background host.
    pub fn end_sessions_on_exit(&mut self) {
        self.keep_sessions_on_exit = false;
        self.end_requested = true;
    }

    /// True once (then cleared) after `:quit --end` ran: a thin-client host ends itself and every
    /// terminal; plain `:quit` never sets it (it only detaches the client).
    pub fn take_end_requested(&mut self) -> bool {
        std::mem::take(&mut self.end_requested)
    }

    /// Whether quitting now would hand the live terminals to a background host.
    pub fn keeps_sessions_on_exit(&self) -> bool {
        self.keep_sessions_on_exit
    }

    /// Lets this interactive workspace receive a live session transfer (auto-reattach).
    pub fn set_transfer_receiver(&mut self, on: bool) {
        self.transfer_receiver = on;
    }

    #[cfg(unix)]
    /// Sessions a quit hand-off cannot keep although programs still run in them, with the number
    /// of those programs.
    pub fn sessions_closed_by_quit(&self) -> Vec<(String, usize)> {
        let active = &self.config.history_session;
        let background = self.window_manage.background_sessions.iter().filter(|(n, _)| *n != active);
        std::iter::once((active, &self.panes))
            .chain(background.map(|(n, bg)| (n, &bg.panes)))
            .filter_map(|(name, panes)| {
                let live = panes.values().filter(|p| p.can_transfer()).count();
                (live > 0 && live < panes.len()).then(|| (name.clone(), live))
            })
            .collect()
    }

    #[cfg(unix)]
    /// Live sessions whose windows all own a transferable local PTY (a session with an exited or
    /// remote window cannot be moved whole and keeps the old close behaviour).
    pub fn transferable_session_names(&self) -> Vec<String> {
        let active = &self.config.history_session;
        let mut out = Vec::new();
        if !self.panes.is_empty() && self.panes.values().all(|p| p.can_transfer()) {
            out.push(active.clone());
        }
        for (name, bg) in &self.window_manage.background_sessions {
            if name != active && !bg.panes.is_empty() && bg.panes.values().all(|p| p.can_transfer()) {
                out.push(name.clone());
            }
        }
        out
    }
}

impl Drop for WindowManager {
    fn drop(&mut self) {
        // Before any child is signalled (the panes drop after this). A panic is a crash: the
        // last checkpoint and the running marker stay for recovery.
        if std::thread::panicking() {
            return;
        }
        let _ = self.flush_font_persist(std::time::Instant::now(), true);
        let may_clear = self.write_final_snapshot();
        if !self.keep_sessions_on_exit {
            if may_clear {
                self.clear_run_marker();
            }
            return;
        }
        self.keep_sessions_on_exit = false;
        let Ok(dir) = crate::daemon::supervisor::resolve_runtime_dir() else {
            if may_clear {
                self.clear_run_marker();
            }
            return;
        };
        #[cfg(unix)]
        for (name, programs) in self.sessions_closed_by_quit() {
            eprintln!("bilterm: session '{name}' has an exited or remote window and cannot be kept; {programs} running program(s) in it will be closed");
        }
        match crate::daemon::quit_handoff::hand_off_sessions(self, &dir) {
            Ok(Some(r)) => {
                let held = self.final_snapshot_held(&r.pids);
                if may_clear && held {
                    self.clear_run_marker();
                }
                eprintln!(
                    "[bilterm: UI closed; {} terminal(s) in {} session(s) keep running in daemon '{d}' - `bilterm attach {d}` to resume, `bilterm daemon stop {d}` to end them]",
                    r.panes, r.sessions.len(), d = r.daemon
                );
            }
            Ok(None) => {
                if may_clear {
                    self.clear_run_marker();
                }
            }
            Err(e) => {
                if may_clear {
                    self.clear_run_marker();
                }
                eprintln!("bilterm: could not keep sessions running ({e}); terminals will be closed");
            }
        }
    }
}
