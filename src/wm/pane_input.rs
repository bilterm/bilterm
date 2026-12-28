//! Raw input from an attach client (`Action::PaneInputBytes`, plan T-A5).

use super::{PaneId, WindowManager};
use crate::pane::CompositePane;

/// The checks `pane.send` makes before it types into `pane`: read-only, browser window, and the
/// `!ECHO LOCK` password prompt (waived by `allow_echo`). `Ok` says the text is to be redacted.
pub(crate) fn injection_check(pane: &CompositePane, id: PaneId, allow_echo: bool) -> Result<bool, String> {
    if pane.is_read_only() {
        return Err(format!("pane #{id} is locked read-only (PROT)"));
    }
    if pane.is_browser_window() {
        return Err(format!("pane #{id} is a browser window, not a terminal"));
    }
    let redact = pane.is_injection_password_locked();
    if redact && !allow_echo {
        return Err(format!("pane #{id} is in !ECHO LOCK password prompt; set allow_echo_lock=true to override"));
    }
    Ok(redact)
}

impl WindowManager {
    /// Checks that raw bytes may be written to `pane` (exists, not locked read-only).
    pub fn pane_input_allowed(&self, pane: PaneId) -> Result<(), String> {
        match self.pane(pane) {
            None => Err(format!("pane #{pane} not found")),
            Some(p) if p.is_read_only() => Err(format!("pane #{pane} is locked read-only (PROT)")),
            Some(_) => Ok(()),
        }
    }

    /// Writes attach-client bytes to `pane`'s PTY. Refusals and write errors surface in the
    /// status line (the action path has no reply channel); the PROT lock is enforced here too.
    pub(crate) fn pane_input_bytes(&mut self, pane: PaneId, bytes: &[u8]) {
        let msg = match self.pane_input_allowed(pane) {
            Err(e) => Some(format!("Attach input rejected: {e}")),
            Ok(()) => {
                let err = self.pane_mut(pane).and_then(|p| p.write_input(bytes).err());
                if err.is_none() {
                    self.note_pane_message(pane, "attach", std::time::Instant::now());
                }
                err.map(|e| format!("Attach input error: {e}"))
            }
        };
        if let Some(m) = msg {
            self.active_pane_mut().set_status_message(Some(m));
        }
    }

    /// Checks whether raw bytes may be written to `pane` inside `session` (active or parked).
    pub fn pane_input_allowed_in_session(&self, session: &str, pane: PaneId) -> Result<(), String> {
        let target = if session == self.config.history_session {
            self.panes.get(&pane)
        } else {
            let Some(bg) = self.window_manage.background_sessions.get(session) else {
                return Err(format!("session '{session}' not found"));
            };
            bg.panes.get(&pane)
        };
        match target {
            None => Err(format!("pane #{pane} not found in session '{session}'")),
            Some(p) if p.is_read_only() => Err(format!("pane #{pane} is locked read-only (PROT)")),
            Some(_) => Ok(()),
        }
    }

    /// Routes raw bytes directly to `pane` in active or parked `session` without switching host focus.
    /// Honors `is_read_only()` and refreshes the line discipline (`!ECHO` guard).
    pub fn pane_input_bytes_in_session(&mut self, session: &str, pane: PaneId, bytes: &[u8]) -> Result<(), String> {
        self.pane_input_allowed_in_session(session, pane)?;
        if session == self.config.history_session {
            let p = self
                .panes
                .get_mut(&pane)
                .ok_or_else(|| format!("pane #{pane} not found in session '{session}'"))?;
            p.refresh_line_discipline();
            p.write_input(bytes).map_err(|e| format!("Attach input error: {e}"))?;
            self.note_pane_message(pane, "attach", std::time::Instant::now());
            return Ok(());
        }
        let bg = self
            .window_manage
            .background_sessions
            .get_mut(session)
            .ok_or_else(|| format!("session '{session}' not found"))?;
        let p = bg.panes.get_mut(&pane).ok_or_else(|| format!("pane #{pane} not found in session '{session}'"))?;
        p.refresh_line_discipline();
        p.write_input(bytes).map_err(|e| format!("Attach input error: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use crate::action::Action;
    use crate::wm::WindowManager;

    #[test]
    fn unknown_pane_is_refused_without_panic() {
        let mut wm = WindowManager::new_headless(24, 80);
        assert!(wm.pane_input_allowed(99).is_err());
        wm.apply(Action::PaneInputBytes { pane: 99, bytes: b"x".to_vec() }).unwrap();
        assert!(wm.pane_input_allowed(1).is_ok());
        // Headless panes have no PTY: the write is a no-op/err, never a panic.
        wm.apply(Action::PaneInputBytes { pane: 1, bytes: b"ls\r".to_vec() }).unwrap();
    }

    #[test]
    fn read_only_pane_refuses() {
        let mut wm = WindowManager::new_headless(24, 80);
        wm.pane_mut(1).unwrap().set_read_only(true);
        assert!(wm.pane_input_allowed(1).unwrap_err().contains("read-only"));
        wm.apply(Action::PaneInputBytes { pane: 1, bytes: b"x".to_vec() }).unwrap();
    }

    #[test]
    fn parked_session_input_is_scoped_and_honors_read_only() {
        let mut wm = WindowManager::new_headless(24, 80);
        let parked = wm.config().history_session.clone();
        let p2 = wm.split_focused(crate::wm::SplitDirection::Vertical).unwrap();
        wm.pane_mut(p2).unwrap().set_read_only(true);
        wm.switch_or_create_session("front").unwrap();
        assert!(wm.pane_input_allowed_in_session(&parked, 1).is_ok());
        assert!(wm.pane_input_allowed_in_session(&parked, p2).unwrap_err().contains("read-only"));
        assert!(wm.pane_input_allowed_in_session(&parked, 999).is_err());
        assert!(wm.pane_input_allowed_in_session("missing", 1).is_err());
        assert!(wm.pane_input_bytes_in_session(&parked, p2, b"x").is_err());
        assert_eq!(wm.config().history_session, "front");
    }
}
