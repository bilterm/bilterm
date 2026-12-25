//! Windows of saved-only sessions, listed under their session row when it is unfolded
//! (`:drawer expand all`, `Right`). Read from the in-memory snapshot or the saved layout file;
//! a file above [`SAVED_FILE_CAP`] bytes, a symlink or a malformed file lists nothing.

use std::io::Read;

use crate::pane::PaneId;
use crate::wm::WindowManager;
use crate::wm::session::SavedWorkspaceSession;

/// Largest saved layout read for the drawer.
const SAVED_FILE_CAP: u64 = 4 * 1024 * 1024;
/// Most windows listed per saved session.
const WINDOWS_PER_SESSION_CAP: usize = 64;

impl WindowManager {
    /// `(id, title)` of each window of the saved session `name`, in its saved window order.
    pub(crate) fn saved_session_windows(&self, name: &str) -> Vec<(PaneId, String)> {
        self.drawer.cached_saved_windows(name, || {
            let snap = self.layout_profiles_mem.get(name).cloned().or_else(|| self.read_saved_snapshot(name));
            snap.map(|s| windows_of(&s)).unwrap_or_default()
        })
    }

    fn read_saved_snapshot(&self, name: &str) -> Option<SavedWorkspaceSession> {
        let path = self.resolve_session_dir().ok()?.join(format!("{name}.toml"));
        let meta = std::fs::symlink_metadata(&path).ok()?;
        if !meta.file_type().is_file() || meta.len() > SAVED_FILE_CAP {
            return None;
        }
        let mut raw = String::new();
        std::fs::File::open(&path).ok()?.take(SAVED_FILE_CAP).read_to_string(&mut raw).ok()?;
        toml::from_str(&raw).ok()
    }

    /// Whether `name` is neither the active session nor a parked one (so it is saved only).
    pub(crate) fn is_saved_only_session(&self, name: &str) -> bool {
        name != self.config.history_session && !self.window_manage.background_sessions.contains_key(name)
    }
}

fn windows_of(s: &SavedWorkspaceSession) -> Vec<(PaneId, String)> {
    let mut ids: Vec<PaneId> = Vec::new();
    for id in s.window_order.iter().copied().chain(s.split_tree.leaves()).chain(s.panes.iter().map(|p| p.id)) {
        if s.panes.iter().any(|p| p.id == id) && !ids.contains(&id) {
            ids.push(id);
        }
    }
    ids.into_iter()
        .take(WINDOWS_PER_SESSION_CAP)
        .filter_map(|id| s.panes.iter().find(|p| p.id == id).map(|p| (id, p.title.clone())))
        .collect()
}
