//! What a checkpoint keeps of a window's shell history, and the process facts recorded with it.
//!
//! The saved history is bounded on save and again on load (`session_history_limit` entries per
//! window, newest kept, each clipped to [`HISTORY_LINE_CAP`] bytes). A line that looks like it
//! holds a secret is dropped (`pane::redact::classify`), so a session file never carries one.

use crate::pane::redact::{Exclusion, classify};

/// Longest saved history line in bytes.
pub const HISTORY_LINE_CAP: usize = 4096;

/// The newest `limit` lines of `history`, secrets dropped and long lines clipped.
pub fn bounded_history(history: &[String], limit: usize) -> Vec<String> {
    let mut kept: Vec<String> = history
        .iter()
        .rev()
        .filter(|l| classify(l) != Some(Exclusion::Secret))
        .take(limit)
        .map(|l| clip_line(l))
        .collect();
    kept.reverse();
    kept
}

fn clip_line(line: &str) -> String {
    if line.len() <= HISTORY_LINE_CAP {
        return line.to_string();
    }
    let mut n = HISTORY_LINE_CAP;
    while !line.is_char_boundary(n) {
        n -= 1;
    }
    line[..n].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_lines_kept_secrets_dropped_long_lines_clipped() {
        let h: Vec<String> = ["one", "export API_KEY=sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789", "two", "three"].iter().map(|s| s.to_string()).collect();
        assert_eq!(bounded_history(&h, 2), vec!["two", "three"]);
        assert_eq!(bounded_history(&h, 10), vec!["one", "two", "three"]);
        assert!(bounded_history(&h, 0).is_empty());
        let long = vec!["é".repeat(HISTORY_LINE_CAP)];
        let out = bounded_history(&long, 1);
        assert!(out[0].len() <= HISTORY_LINE_CAP && out[0].chars().all(|c| c == 'é'));
    }

    #[test]
    fn checkpoint_bounds_history_on_save_and_on_load_and_keeps_process_facts() {
        use crate::wm::WindowManager;
        let mut wm = WindowManager::new_headless(24, 80);
        wm.config_mut().session_history_limit = 3;
        let id = wm.active_pane_mut().id();
        let many: Vec<String> = (0..10).map(|i| format!("cmd{i}")).collect();
        wm.active_pane_mut().prompt_mut().history = many.clone();
        let snap = wm.snapshot_session("hist");
        let saved = snap.panes.iter().find(|p| p.id == id).unwrap();
        assert_eq!(saved.history, vec!["cmd7", "cmd8", "cmd9"], "bounded on save");
        assert!(!saved.cwd.is_empty(), "cwd is part of the checkpoint");
        // Load side: a file written with a larger cap (or by hand) is cut to this build's cap.
        let mut big = snap.clone();
        big.panes[0].history = many;
        let toml = toml::to_string(&big).unwrap();
        let back: crate::wm::session::SavedWorkspaceSession = toml::from_str(&toml).unwrap();
        assert_eq!(back.panes[0].history.len(), 10);
        let mut wm2 = WindowManager::new_headless(24, 80);
        wm2.config_mut().session_history_limit = 4;
        wm2.apply_saved_session_snapshot(&back);
        let hist = wm2.pane_mut(back.panes[0].id).unwrap().prompt().history.clone();
        assert!(hist.len() <= 4, "bounded on load: {hist:?}");
    }
}
