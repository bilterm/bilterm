//! The wall history file: private (`0600`), atomic writes, newest [`MAX_HISTORY`] messages.
//!
//! Several bilterm processes may share the file, so a write re-reads it and applies only what this
//! process created, changed or deleted. A damaged file is set aside and never fatal.

use std::path::{Path, PathBuf};

use super::{DeliveryState, MAX_HISTORY, WallMessage, clean_text};
use crate::wm::WindowManager;

/// Larger files are not ours (500 messages of 4 KiB are far smaller).
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// The history file next to the sessions directory `sessions`.
pub fn history_file_in(sessions: &Path) -> PathBuf {
    sessions.parent().map_or_else(|| sessions.to_path_buf(), Path::to_path_buf).join("wall").join("history.json")
}

/// Reads the file. A missing file is empty; a damaged one is renamed aside and reported.
fn read(path: &Path) -> (Vec<WallMessage>, Option<String>) {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Vec::new(), None),
        Err(e) => return (Vec::new(), Some(format!("wall history not readable: {e}"))),
    };
    let parsed = if meta.is_file() && meta.len() <= MAX_FILE_BYTES {
        std::fs::read(path).ok().and_then(|b| serde_json::from_slice::<Vec<WallMessage>>(&b).ok())
    } else {
        None
    };
    match parsed {
        Some(mut list) => {
            // The file is data: nothing in it may reach the screen unfiltered.
            for m in &mut list {
                m.text = clean_text(&m.text);
                m.sender = clean_text(&m.sender).replace('\n', " ");
                for d in &mut m.deliveries {
                    d.name = clean_text(&d.name).replace('\n', " ");
                    d.session = clean_text(&d.session).replace('\n', " ");
                    if let DeliveryState::Skipped(r) | DeliveryState::Failed(r) = &mut d.state {
                        *r = clean_text(r).replace('\n', " ");
                    }
                }
            }
            (list, None)
        }
        None => {
            let aside = path.with_extension(format!("corrupt-{}", crate::secure_fs::unique_suffix()));
            let msg = match std::fs::rename(path, &aside) {
                Ok(()) => "wall history was damaged and has been set aside".to_string(),
                Err(e) => format!("wall history is damaged and could not be set aside: {e}"),
            };
            (Vec::new(), Some(msg))
        }
    }
}

fn write(path: &Path, list: &[WallMessage]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        crate::secure_fs::create_private_dir_all(dir)?;
    }
    let bytes = serde_json::to_vec(list).map_err(std::io::Error::other)?;
    crate::secure_fs::write_private_file(path, &bytes)
}

fn trim(list: &mut Vec<WallMessage>) {
    list.sort_by_key(|m| (m.id, m.ts_ms));
    let extra = list.len().saturating_sub(MAX_HISTORY);
    list.drain(..extra);
}

impl WindowManager {
    /// `None` for model-only (test) workspaces without a session directory: nothing is written.
    pub(crate) fn wall_history_path(&self) -> Option<PathBuf> {
        if self.model_only_panes() && self.config().session_dir.is_none() {
            return None;
        }
        self.resolve_session_dir().ok().map(|d| history_file_in(&d))
    }

    /// Reads the history once, on first use. Deliveries that were waiting when it was written are
    /// not resumed: they show as cancelled.
    pub fn wall_load(&mut self) {
        if self.wall.loaded {
            return;
        }
        self.wall.loaded = true;
        let Some(path) = self.wall_history_path() else { return };
        let (mut list, warning) = read(&path);
        for m in &mut list {
            for d in &mut m.deliveries {
                if d.state.is_waiting() {
                    d.state = DeliveryState::Cancelled;
                }
            }
        }
        trim(&mut list);
        self.wall.history = list;
        self.wall.warning = warning;
    }

    /// Messages, oldest first.
    pub fn wall_history(&self) -> &[WallMessage] {
        &self.wall.history
    }

    /// Why the history could not be read or written.
    pub fn wall_warning(&self) -> Option<&str> {
        self.wall.warning.as_deref()
    }

    /// The id for a new message: above everything here and on disk.
    pub(crate) fn wall_next_id(&mut self) -> u64 {
        self.wall_load();
        let mem = self.wall.history.iter().map(|m| m.id).max().unwrap_or(0);
        let disk = self.wall_history_path().map_or(0, |p| read(&p).0.iter().map(|m| m.id).max().unwrap_or(0));
        mem.max(disk) + 1
    }

    pub(crate) fn wall_push(&mut self, msg: WallMessage) {
        self.wall.created.insert(msg.id);
        self.wall.history.push(msg);
        trim(&mut self.wall.history);
    }

    /// Writes pending changes; a failure is kept as the warning and retried at the next change.
    pub(crate) fn wall_flush(&mut self) {
        let w = &self.wall;
        if w.created.is_empty() && w.changed.is_empty() && w.removed.is_empty() {
            return;
        }
        let Some(path) = self.wall_history_path() else {
            self.wall.created.clear();
            self.wall.changed.clear();
            self.wall.removed.clear();
            return;
        };
        let (mut disk, damaged) = read(&path);
        let rebuild = damaged.is_some();
        disk.retain(|m| !self.wall.removed.contains(&m.id));
        for m in &self.wall.history {
            match disk.iter_mut().find(|d| d.id == m.id) {
                Some(slot) if self.wall.changed.contains(&m.id) || self.wall.created.contains(&m.id) => *slot = m.clone(),
                Some(_) => {}
                // Missing on disk and not new: another process deleted it.
                None if rebuild || self.wall.created.contains(&m.id) => disk.push(m.clone()),
                None => {}
            }
        }
        trim(&mut disk);
        match write(&path, &disk) {
            Ok(()) => {
                self.wall.created.clear();
                self.wall.changed.clear();
                self.wall.removed.clear();
                self.wall.warning = damaged;
            }
            Err(e) => self.wall.warning = Some(format!("wall history not saved: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wm::wall::{WallDelivery, WallScope, WaitReason};

    fn wm_in(dir: &Path) -> WindowManager {
        let mut wm = WindowManager::new_headless(30, 100);
        wm.config_mut().session_dir = Some(dir.join("sessions").to_string_lossy().into_owned());
        wm
    }

    fn msg(id: u64, state: DeliveryState) -> WallMessage {
        WallMessage {
            id,
            ts_ms: id,
            sender: "operator".into(),
            text: format!("m{id}"),
            scope: WallScope::Everyone,
            from_api: false,
            deliveries: vec![WallDelivery { session: "s".into(), pane: 1, name: "a".into(), agent: None, state, spawn_gen: Some(1) }],
        }
    }

    #[test]
    fn the_file_is_private_and_survives_a_restart_without_resuming() {
        let dir = tempfile::tempdir().unwrap();
        let mut wm = wm_in(dir.path());
        wm.wall_load();
        wm.wall_push(msg(1, DeliveryState::Waiting(WaitReason::Working)));
        wm.wall_flush();
        let path = wm.wall_history_path().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let mut again = wm_in(dir.path());
        again.wall_load();
        assert_eq!(again.wall_history().len(), 1);
        assert_eq!(again.wall_history()[0].deliveries[0].state, DeliveryState::Cancelled);
        assert_eq!(again.wall_history()[0].deliveries[0].spawn_gen, None);
    }

    #[test]
    fn a_damaged_file_is_set_aside_and_never_fatal() {
        for bad in [&b"{not json"[..], &[0xff, 0xfe, 0x00][..], &b"{\"a\":1}"[..]] {
            let dir = tempfile::tempdir().unwrap();
            let mut wm = wm_in(dir.path());
            let path = wm.wall_history_path().unwrap();
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, bad).unwrap();
            wm.wall_load();
            assert!(wm.wall_history().is_empty());
            assert!(wm.wall_warning().unwrap().contains("set aside"));
            assert!(!path.exists());
            assert_eq!(std::fs::read_dir(path.parent().unwrap()).unwrap().count(), 1, "kept aside");
            wm.wall_push(msg(1, DeliveryState::Noticed));
            wm.wall_flush();
            assert!(path.exists());
        }
    }

    #[test]
    fn newest_500_kept_and_another_process_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = wm_in(dir.path());
        let mut b = wm_in(dir.path());
        a.wall_load();
        b.wall_load();
        let id = a.wall_next_id();
        a.wall_push(msg(id, DeliveryState::Noticed));
        a.wall_flush();
        let id2 = b.wall_next_id();
        assert!(id2 > id);
        b.wall_push(msg(id2, DeliveryState::Noticed));
        b.wall_flush();
        let mut c = wm_in(dir.path());
        c.wall_load();
        assert_eq!(c.wall_history().len(), 2);
        for i in 0..(MAX_HISTORY as u64 + 5) {
            c.wall_push(msg(10 + i, DeliveryState::Noticed));
        }
        c.wall_flush();
        let mut d = wm_in(dir.path());
        d.wall_load();
        assert_eq!(d.wall_history().len(), MAX_HISTORY);
        assert_eq!(d.wall_history().last().unwrap().id, 10 + MAX_HISTORY as u64 + 4);
    }
}
