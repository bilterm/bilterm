//! Executor for `Action::Explorer` / `:explorer` (3X1).

use crate::action::ExplorerOp;
use crate::wm::WindowManager;

/// Applies `op`; never quits. The status line gets a one-line summary, `command_data` the
/// session list as text (one line per session, windows indented), the no-JS fallback for the
/// explorer page.
pub fn execute_explorer_action(wm: &mut WindowManager, op: &ExplorerOp) -> bool {
    let msg = match op {
        ExplorerOp::List => {
            let sessions = wm.explorer_sessions();
            let mut text = String::new();
            for s in &sessions {
                let state = if s.active { "active" } else if s.live { "live" } else { "saved" };
                text.push_str(&format!("{} [{state}]\n", s.name));
                for w in &s.windows {
                    text.push_str(&format!("  {}{} {}\n", if w.focused { "*" } else { " " }, w.id, w.title));
                }
            }
            wm.set_command_data(text);
            let windows: usize = sessions.iter().map(|s| s.windows.len()).sum();
            format!("Explorer: {} sessions, {windows} windows", sessions.len())
        }
        ExplorerOp::Open { external } => match wm.explorer_open(*external) {
            Ok(m) => m,
            Err(e) => {
                wm.record_automation_error(e.clone());
                format!("Explorer: {e}")
            }
        },
        ExplorerOp::Focus { session, window } => match wm.explorer_focus(session, *window) {
            Ok(m) => m,
            Err(e) => {
                wm.record_automation_error(e.clone());
                format!("Explorer: {e}")
            }
        },
    };
    wm.active_pane_mut().set_status_message(Some(msg));
    false
}
