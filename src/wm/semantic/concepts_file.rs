//! The optional user concepts file (extra synonym groups), `<config dir>/semantic/concepts.txt`.
//!
//! One group per line, terms joined by `~` (`deploy~ship~release`), `#` comments. Read through
//! `secure_fs` rules: the file must be a regular file (no symlink), owned by the current user and
//! not group- or world-writable; only the first [`MAX_FILE_BYTES`] are read and at most
//! [`MAX_USER_LINES`] groups used. A bad line is skipped, never fatal; a missing, unreadable or
//! refused file means the built-in table. The parsed table is cached and reloaded when the file's
//! mtime or size changes, so editing the file takes effect without a restart.

use super::concepts::{Concepts, MAX_USER_LINES};
use crate::secure_fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

/// Largest part of the file that is read.
pub const MAX_FILE_BYTES: u64 = 64 * 1024;

/// `<config dir>/semantic/concepts.txt` (`XDG_CONFIG_HOME` or `~/.config`, then `bilterm`).
pub fn default_path() -> Option<PathBuf> {
    crate::ui::file_browser::user_config_dir().map(|d| d.join("semantic").join("concepts.txt"))
}

/// Reads and parses `path`; `None` when the file is absent or refused.
pub fn load_at(path: &Path) -> Option<Concepts> {
    read_capped(path).map(|text| Concepts::with_user_lenient(&text).0)
}

fn read_capped(path: &Path) -> Option<String> {
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let file = opts.open(path).ok()?;
    let md = file.metadata().ok()?;
    if !md.is_file() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if md.uid() != secure_fs::current_euid() || md.mode() & 0o022 != 0 {
            return None;
        }
    }
    let mut buf = Vec::new();
    file.take(MAX_FILE_BYTES).read_to_end(&mut buf).ok()?;
    let mut text = String::from_utf8_lossy(&buf).into_owned();
    if md.len() > MAX_FILE_BYTES {
        // drop the possibly cut last line
        if let Some(i) = text.rfind('\n') {
            text.truncate(i);
        }
    }
    Some(text)
}

/// Writes the file atomically: private (0700) directory, 0600 file, temp file then rename.
pub fn save_at(path: &Path, text: &str) -> std::io::Result<()> {
    if text.len() as u64 > MAX_FILE_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "concepts file too large",
        ));
    }
    if let Some(dir) = path.parent() {
        if let Some(grand) = dir.parent() {
            secure_fs::create_private_dir_all(grand)?;
        }
        secure_fs::ensure_private_dir(dir)?;
    }
    secure_fs::write_private_file(path, text.as_bytes())
}

type Stamp = Option<(SystemTime, u64)>;

/// Cache of one parsed file, keyed by path and (mtime, size).
#[derive(Default)]
pub struct ConceptsCache {
    path: Option<PathBuf>,
    stamp: Stamp,
    table: Option<Arc<Concepts>>,
}

fn stamp_of(path: &Path) -> Stamp {
    let md = std::fs::symlink_metadata(path).ok()?;
    Some((md.modified().ok()?, md.len()))
}

fn builtin_arc() -> Arc<Concepts> {
    static B: OnceLock<Arc<Concepts>> = OnceLock::new();
    B.get_or_init(|| Arc::new(Concepts::builtin())).clone()
}

impl ConceptsCache {
    /// The table for `path` (built-in only when `path` is None, absent or refused); re-parsed only
    /// when the path or its stamp changed.
    pub fn get(&mut self, path: Option<&Path>) -> Arc<Concepts> {
        let Some(path) = path else {
            return builtin_arc();
        };
        let stamp = stamp_of(path);
        if self.path.as_deref() == Some(path) && self.stamp == stamp && self.table.is_some() {
            return self.table.clone().unwrap_or_else(builtin_arc);
        }
        let table = match stamp {
            None => builtin_arc(),
            Some(_) => load_at(path).map_or_else(builtin_arc, Arc::new),
        };
        self.path = Some(path.to_path_buf());
        self.stamp = stamp;
        self.table = Some(table.clone());
        table
    }
}

/// The process-wide table for the default path (what `:sem`, `:go` and `@phrase` targets use).
pub fn current() -> Arc<Concepts> {
    static CACHE: Mutex<Option<ConceptsCache>> = Mutex::new(None);
    let path = default_path();
    let mut g = CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    g.get_or_insert_with(ConceptsCache::default)
        .get(path.as_deref())
}

/// Number of user lines accepted at most (for docs and tests).
pub const MAX_GROUPS: usize = MAX_USER_LINES;

#[cfg(test)]
#[path = "concepts_file_tests.rs"]
mod tests;
