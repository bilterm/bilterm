//! Session carousel (`:session next|prev [all]`, `Ctrl+F6` / `Ctrl+Shift+F6`): picks the next or
//! previous entry of the drawer's WORKSPACES list and hands it to the named switch.

use crate::action::Action;
use crate::wm::layout_profile::sanitize_profile_name;
use crate::wm::WindowManager;

impl WindowManager {
    /// Switches to the session after (`forward`) or before the active one in the drawer order,
    /// wrapping. Only running sessions are visited unless `all`; a saved one then starts as
    /// `:session switch` starts it. Returns `false`: it never quits.
    pub(crate) fn cycle_session(&mut self, forward: bool, all: bool) -> bool {
        let order = self.ordered_sessions_with_active();
        let active = sanitize_profile_name(&self.config.history_session);
        let len = order.len();
        let at = order.iter().position(|n| *n == active);
        // With the active session missing, start just outside the list.
        let start = at.unwrap_or(if forward { len.saturating_sub(1) } else { 0 });
        let steps = if at.is_some() { len.saturating_sub(1) } else { len };
        let target = (1..=steps)
            .map(|k| if forward { (start + k) % len } else { (start + len - k) % len })
            // A name the named switch would rewrite cannot be reached through it.
            .find(|&i| {
                sanitize_profile_name(&order[i]) == order[i] && (all || self.runs_in_background(&order[i]))
            });
        let Some(i) = target else {
            let saved = order.iter().filter(|n| **n != active).count();
            let msg = if !all && saved > 0 {
                let dir = if forward { "next" } else { "prev" };
                format!("No other running session ({saved} saved: :session {dir} all)")
            } else {
                "No other session to switch to".to_string()
            };
            self.active_pane_mut().set_status_message(Some(msg));
            return false;
        };
        let name = &order[i];
        // The relative command is already in the script recording; the switch it runs must not be.
        let recording = std::mem::replace(&mut self.script_studio_mut().recording, false);
        let switched = self.apply(Action::SessionTreeCommand(format!("switch {name}")));
        self.script_studio_mut().recording = recording;
        if let Err(e) = switched {
            self.active_pane_mut().set_status_message(Some(format!("Session switch error: {e}")));
        } else if sanitize_profile_name(&self.config.history_session) == *name {
            // A refused or failed switch keeps its own message.
            let msg = format!("session {}/{len}: {name}", i + 1);
            self.active_pane_mut().set_status_message(Some(msg));
        }
        false
    }

    /// Parked in the background with a program still running (waiting for a restore does not count).
    fn runs_in_background(&self, name: &str) -> bool {
        self.window_manage.background_sessions.iter().any(|(key, bg)| {
            sanitize_profile_name(key) == name && bg.panes.values().any(|p| !p.has_exited())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headless() -> (WindowManager, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let mut wm = WindowManager::new_headless(30, 100);
        wm.config.session_dir = Some(dir.path().to_str().unwrap().to_string());
        wm.config.history_session = "alpha".to_string();
        (wm, dir)
    }

    #[test]
    fn runs_exactly_the_named_switch_action() {
        let (mut wm, _dir) = headless();
        wm.apply(Action::SessionTreeCommand("new beta".into())).unwrap();
        wm.action_trace = Some(Vec::new());
        wm.apply(Action::SessionCycle { forward: true, all: false }).unwrap();
        let trace = wm.action_trace.take().unwrap();
        let named = format!("{:?}", Action::SessionTreeCommand("switch alpha".into()));
        assert_eq!(trace[1..], [named]);
    }

    #[test]
    fn a_session_waiting_for_restore_is_skipped_unless_all() {
        let (mut wm, _dir) = headless();
        let snap = wm.snapshot_session("later");
        wm.window_manage.pending_restore.insert("later".into(), snap);
        wm.apply(Action::SessionCycle { forward: true, all: false }).unwrap();
        assert_eq!(wm.config.history_session, "alpha");
        wm.apply(Action::SessionCycle { forward: true, all: true }).unwrap();
        assert_eq!(wm.config.history_session, "later");
    }
}
