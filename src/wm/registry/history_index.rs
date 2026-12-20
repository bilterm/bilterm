//! Incremental mtime-cached index over `<history_dir>/sessions/*/history.log` (Spec 2).
//!
//! Confines directory names via `secure_fs::validate_safe_name`, refuses symlinks via
//! `symlink_metadata` (and `O_NOFOLLOW` on Unix), bounds per-file reads to
//! `HISTORY_INDEX_FILE_BYTES_CAP` and `DEFAULT_HISTORY_LOAD_LIMIT` tail records, and drops/counts
//! secret-looking lines via `pane::redact::classify` before caching so secrets never enter
//! memory, UI, or RPC.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::SystemTime;

use super::types::{
    CMD_CAP, FindKind, FindRow, HistoryRow, NAME_CAP, Origin, Recency, ResultSource, RowData,
    SAVED_SESSIONS_CAP, Transport,
};
use crate::pane::history_store::{
    DEFAULT_HISTORY_LOAD_LIMIT, parse_history_record, session_history_path,
};
use crate::pane::redact::{Exclusion, classify};
use crate::secure_fs::validate_safe_name;
use crate::vt::sanitize_display;

/// Per-file tail byte budget when loading a session's `history.log`.
pub const HISTORY_INDEX_FILE_BYTES_CAP: u64 = 2 * 1024 * 1024;
/// Maximum total rows emitted across all indexed sessions in one query.
pub const HISTORY_INDEX_TOTAL_CAP: usize = 80_000;
const PATH_CAP: usize = 256;

#[derive(Clone, Debug)]
struct CachedHistoryEntry {
    seq: u64,
    command: String,
    command_lc: String,
    cwd: Option<String>,
    host: Option<String>,
    transport: Transport,
    exit_code: Option<i32>,
    timestamp: String,
}

#[derive(Clone, Debug)]
struct SessionCache {
    mtime: Option<SystemTime>,
    byte_len: u64,
    path_shown: String,
    entries: Vec<CachedHistoryEntry>,
    masked: usize,
}

/// Incremental, mtime-keyed cache of redacted commands across saved session `history.log` files.
#[derive(Debug, Default)]
pub struct CrossSessionHistoryIndex {
    sessions: HashMap<String, SessionCache>,
    last_disk_reads: usize,
}

fn transport_from_str(raw: Option<&str>) -> Transport {
    match raw {
        Some("ssh") => Transport::Ssh,
        Some("tmux") => Transport::Tmux,
        Some("ssh-tmux") => Transport::SshTmux,
        _ => Transport::Local,
    }
}

pub(crate) fn open_regular_nofollow(path: &Path) -> Option<fs::File> {
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let file = opts.open(path).ok()?;
    file.metadata().ok()?.file_type().is_file().then_some(file)
}

fn read_tail_text(path: &Path, byte_len: u64) -> Option<String> {
    let mut file = open_regular_nofollow(path)?;
    let mut bytes = Vec::new();
    if byte_len > HISTORY_INDEX_FILE_BYTES_CAP {
        file.seek(SeekFrom::Start(byte_len - HISTORY_INDEX_FILE_BYTES_CAP)).ok()?;
        file.take(HISTORY_INDEX_FILE_BYTES_CAP).read_to_end(&mut bytes).ok()?;
        let lossy = String::from_utf8_lossy(&bytes);
        let body = lossy.split_once('\n').map_or("", |(_, rest)| rest);
        return Some(body.to_string());
    }
    file.take(HISTORY_INDEX_FILE_BYTES_CAP).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn load_session_cache(path: &Path, mtime: Option<SystemTime>, byte_len: u64) -> Option<SessionCache> {
    let text = read_tail_text(path, byte_len)?;
    let parsed: Vec<_> = text.lines().filter_map(parse_history_record).collect();
    let start = parsed.len().saturating_sub(DEFAULT_HISTORY_LOAD_LIMIT);
    let mut entries = Vec::with_capacity(parsed.len().saturating_sub(start));
    let mut masked = 0usize;
    for (i, rec) in parsed.into_iter().enumerate().skip(start) {
        match classify(&rec.entry.command) {
            Some(Exclusion::Secret) => masked += 1,
            Some(_) => {}
            None => {
                let command = sanitize_display(&rec.entry.command, CMD_CAP);
                if command.is_empty() {
                    continue;
                }
                let command_lc = command.to_lowercase();
                let cwd = rec
                    .cwd
                    .as_deref()
                    .map(|c| sanitize_display(c, PATH_CAP))
                    .filter(|c| !c.is_empty());
                let host = rec
                    .host
                    .as_deref()
                    .map(|h| sanitize_display(h, NAME_CAP))
                    .filter(|h| !h.is_empty());
                entries.push(CachedHistoryEntry {
                    seq: i as u64,
                    command,
                    command_lc,
                    cwd,
                    host,
                    transport: transport_from_str(rec.transport.as_deref()),
                    exit_code: rec.exit_code,
                    timestamp: sanitize_display(&rec.entry.timestamp, NAME_CAP),
                });
            }
        }
    }
    Some(SessionCache {
        mtime,
        byte_len,
        path_shown: sanitize_display(&path.to_string_lossy(), PATH_CAP),
        entries,
        masked,
    })
}

impl CrossSessionHistoryIndex {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.sessions.clear();
        self.last_disk_reads = 0;
    }

    pub fn cached_session_count(&self) -> usize {
        self.sessions.len()
    }

    pub fn last_disk_reads(&self) -> usize {
        self.last_disk_reads
    }

    fn refresh_one(&mut self, base: &Path, name: &str) {
        if base.as_os_str().is_empty() || validate_safe_name(name).is_err() {
            self.sessions.remove(name);
            return;
        }
        let dir_path = base.join("sessions").join(name);
        // symlink_metadata never follows symlinks into outside directories.
        let Ok(dir_meta) = fs::symlink_metadata(&dir_path) else {
            self.sessions.remove(name);
            return;
        };
        if !dir_meta.file_type().is_dir() {
            self.sessions.remove(name);
            return;
        }
        let log_path = session_history_path(base, name);
        let Ok(meta) = fs::symlink_metadata(&log_path) else {
            self.sessions.remove(name);
            return;
        };
        if !meta.file_type().is_file() {
            self.sessions.remove(name);
            return;
        }
        let mtime = meta.modified().ok();
        let byte_len = meta.len();
        let hit = self
            .sessions
            .get(name)
            .is_some_and(|c| c.mtime == mtime && c.byte_len == byte_len);
        if hit {
            return;
        }
        self.last_disk_reads += 1;
        if let Some(cache) = load_session_cache(&log_path, mtime, byte_len) {
            self.sessions.insert(name.to_string(), cache);
        } else {
            self.sessions.remove(name);
        }
    }

    fn refresh(&mut self, base: &Path) {
        self.last_disk_reads = 0;
        if base.as_os_str().is_empty() {
            self.sessions.clear();
            return;
        }
        let Ok(read_dir) = fs::read_dir(base.join("sessions")) else {
            self.sessions.clear();
            return;
        };
        let mut names: Vec<String> = Vec::new();
        for entry in read_dir.flatten().take(SAVED_SESSIONS_CAP * 4) {
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if validate_safe_name(&name).is_err() {
                continue;
            }
            // symlink_metadata never follows symlinks into outside directories.
            let Ok(dir_meta) = fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if !dir_meta.file_type().is_dir() {
                continue;
            }
            names.push(name);
        }
        names.sort();
        names.truncate(SAVED_SESSIONS_CAP);
        let live_names: HashSet<&str> = names.iter().map(String::as_str).collect();
        self.sessions.retain(|k, _| live_names.contains(k.as_str()));

        for name in &names {
            self.refresh_one(base, name);
        }
    }

    /// Returns redacted `HistoryLog` rows across all valid sessions except `skip_session`.
    pub fn candidates(
        &mut self,
        base: &Path,
        skip_session: Option<&str>,
        masked: &mut usize,
    ) -> Vec<FindRow> {
        self.refresh(base);
        let mut keys: Vec<&String> = self.sessions.keys().collect();
        keys.sort();
        let mut rows = Vec::new();
        for name in keys {
            if skip_session.is_some_and(|s| s == name.as_str()) {
                continue;
            }
            let cache = &self.sessions[name];
            *masked = masked.saturating_add(cache.masked);
            for entry in cache.entries.iter().rev() {
                if rows.len() >= HISTORY_INDEX_TOTAL_CAP {
                    return rows;
                }
                let mut row = FindRow::empty(FindKind::History);
                row.source = ResultSource {
                    origin: Origin::HistoryLog,
                    name: name.clone(),
                    path: Some(cache.path_shown.clone()),
                };
                row.session = name.clone();
                row.transport = entry.transport;
                row.host = entry.host.clone();
                row.order = entry.seq;
                row.id = format!("history:{name}/{}", entry.seq);
                let mut parts = vec![
                    name.clone(),
                    entry.host.clone().unwrap_or_else(|| "local".to_string()),
                ];
                parts.extend(entry.cwd.clone());
                if let Some(code) = entry.exit_code {
                    parts.push(format!("exit {code}"));
                }
                row.detail = parts.join(" ");
                row.label = entry.command.clone();
                row.snippet = Some(entry.command.clone());
                row.haystack = [
                    name.as_str(),
                    entry.command.as_str(),
                    entry.host.as_deref().unwrap_or(""),
                    entry.cwd.as_deref().unwrap_or(""),
                ]
                .join(" ");
                row.data = RowData::History(HistoryRow {
                    seq: entry.seq,
                    pane: None,
                    cwd: entry.cwd.clone(),
                    command: entry.command.clone(),
                    exit_code: entry.exit_code,
                    duration_ms: None,
                    at: Recency::Logged(entry.timestamp.clone()),
                });
                rows.push(row);
            }
        }
        rows
    }

    /// Maps each session (or only `only_session`, without evicting other cached sessions) whose
    /// redacted `history.log` contains `needle_lc` to its newest matching command.
    pub fn matching_sessions_scoped(
        &mut self,
        base: &Path,
        needle_lc: &str,
        only_session: Option<&str>,
        masked: &mut usize,
    ) -> HashMap<String, String> {
        let mut out = HashMap::new();
        if needle_lc.is_empty() {
            return out;
        }
        if let Some(sess) = only_session {
            self.last_disk_reads = 0;
            self.refresh_one(base, sess);
            if let Some(cache) = self.sessions.get(sess) {
                *masked = masked.saturating_add(cache.masked);
                if let Some(hit) = cache.entries.iter().rev().find(|e| e.command_lc.contains(needle_lc)) {
                    out.insert(sess.to_string(), hit.command.clone());
                }
            }
            return out;
        }
        self.refresh(base);
        for (name, cache) in &self.sessions {
            *masked = masked.saturating_add(cache.masked);
            if let Some(hit) = cache.entries.iter().rev().find(|e| e.command_lc.contains(needle_lc)) {
                out.insert(name.clone(), hit.command.clone());
            }
        }
        out
    }

    /// Maps each session whose redacted `history.log` contains `needle_lc` to its newest matching command.
    pub fn matching_sessions(
        &mut self,
        base: &Path,
        needle_lc: &str,
        masked: &mut usize,
    ) -> HashMap<String, String> {
        self.matching_sessions_scoped(base, needle_lc, None, masked)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn write_log(base: &Path, session: &str, lines: &[&str]) {
        let dir = base.join("sessions").join(session);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("history.log"), format!("{}\n", lines.join("\n"))).unwrap();
    }

    #[test]
    fn indexes_multiple_sessions_uses_mtime_cache_and_skips_active() {
        let tmp = TempDir::new().unwrap();
        write_log(
            tmp.path(),
            "alpha",
            &["[2026-12-19T10:00:00Z | session=alpha | run=r1 | pane=1 | cwd=/srv/alpha] cargo test --workspace"],
        );
        write_log(
            tmp.path(),
            "beta",
            &["[2026-12-19T10:01:00Z | session=beta | run=r2 | pane=2] kubectl rollout status auth-api"],
        );
        let mut idx = CrossSessionHistoryIndex::new();
        let mut masked = 0;
        let first = idx.candidates(tmp.path(), Some("alpha"), &mut masked);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].session, "beta");
        assert_eq!(first[0].source.origin, Origin::HistoryLog);
        assert_eq!(idx.last_disk_reads(), 2, "initial refresh caches alpha and beta without evicting skipped");

        let second = idx.candidates(tmp.path(), Some("alpha"), &mut masked);
        assert_eq!(second.len(), 1);
        assert_eq!(idx.last_disk_reads(), 0, "unchanged log must hit mtime cache");

        // Alternating matching_sessions and skipped candidates must not thrash alpha.
        let hits = idx.matching_sessions(tmp.path(), "cargo", &mut masked);
        assert!(hits.contains_key("alpha"));
        assert_eq!(idx.last_disk_reads(), 0);
        let third = idx.candidates(tmp.path(), Some("alpha"), &mut masked);
        assert_eq!(third.len(), 1);
        assert_eq!(idx.last_disk_reads(), 0);

        // Scoped single-session lookup must not evict beta.
        let scoped = idx.matching_sessions_scoped(tmp.path(), "cargo", Some("alpha"), &mut masked);
        assert_eq!(scoped.len(), 1);
        assert!(scoped.contains_key("alpha"));
        assert_eq!(idx.cached_session_count(), 2);
        assert_eq!(idx.last_disk_reads(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn scoped_lookup_rejects_symlinked_parent_session_dir() {
        let tmp = TempDir::new().unwrap();
        let target_dir = tmp.path().join("outside-sess");
        fs::create_dir_all(&target_dir).unwrap();
        fs::write(
            target_dir.join("history.log"),
            "[2026-12-19T10:00:00Z | session=symdir | run=r1 | pane=1] echo secret_escape\n",
        )
        .unwrap();
        fs::create_dir_all(tmp.path().join("sessions")).unwrap();
        std::os::unix::fs::symlink(&target_dir, tmp.path().join("sessions").join("symdir")).unwrap();

        let mut idx = CrossSessionHistoryIndex::new();
        let mut masked = 0;
        assert!(
            idx.matching_sessions_scoped(tmp.path(), "secret_escape", Some("symdir"), &mut masked)
                .is_empty()
        );
    }

    #[test]
    fn redacts_secrets_and_rejects_unsafe_session_names_and_symlinks() {
        let tmp = TempDir::new().unwrap();
        write_log(
            tmp.path(),
            "safe_1",
            &[
                "[2026-12-19T10:00:00Z | session=safe_1 | run=r1 | pane=1] export API_TOKEN=hunter2-secret-value",
                "[2026-12-19T10:00:01Z | session=safe_1 | run=r1 | pane=1] git status",
            ],
        );
        write_log(
            tmp.path(),
            "bad.dot",
            &["[2026-12-19T10:00:00Z | session=bad.dot | run=r1 | pane=1] echo skipped"],
        );
        #[cfg(unix)]
        {
            let target = tmp.path().join("outside.log");
            fs::write(&target, "[2026-12-19T10:00:00Z | session=sym | run=r1 | pane=1] echo sym\n").unwrap();
            let sym_dir = tmp.path().join("sessions").join("sym");
            fs::create_dir_all(&sym_dir).unwrap();
            std::os::unix::fs::symlink(&target, sym_dir.join("history.log")).unwrap();
        }
        let mut idx = CrossSessionHistoryIndex::new();
        let mut masked = 0;
        let rows = idx.candidates(tmp.path(), None, &mut masked);
        assert_eq!(masked, 1);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].label, "git status");
        assert!(!format!("{rows:?}").contains("hunter2"));
    }

    #[test]
    fn matching_sessions_finds_phrase_and_ignores_secrets() {
        let tmp = TempDir::new().unwrap();
        write_log(
            tmp.path(),
            "auth-api",
            &[
                "[2026-12-19T10:00:00Z | session=auth-api | run=r1 | pane=1] curl https://auth.internal/health",
                "[2026-12-19T10:00:01Z | session=auth-api | run=r1 | pane=1] mysql -psupersecret",
            ],
        );
        let mut idx = CrossSessionHistoryIndex::new();
        let mut masked = 0;
        let hits = idx.matching_sessions(tmp.path(), "health", &mut masked);
        assert_eq!(hits.get("auth-api").map(String::as_str), Some("curl https://auth.internal/health"));
        assert_eq!(masked, 1);
        let mut secret_masked = 0;
        let secret_hits = idx.matching_sessions(tmp.path(), "supersecret", &mut secret_masked);
        assert!(secret_hits.is_empty());
        assert_eq!(secret_masked, 1);
    }

    #[test]
    fn clear_evicts_cached_sessions_and_resets_stats() {
        let tmp = TempDir::new().unwrap();
        write_log(
            tmp.path(),
            "one",
            &["[2026-12-19T10:00:00Z | session=one | run=r1 | pane=1] ls -la"],
        );
        let mut idx = CrossSessionHistoryIndex::new();
        let mut masked = 0;
        assert_eq!(idx.candidates(tmp.path(), None, &mut masked).len(), 1);
        assert_eq!(idx.cached_session_count(), 1);
        assert_eq!(idx.last_disk_reads(), 1);
        idx.clear();
        assert_eq!(idx.cached_session_count(), 0);
        assert_eq!(idx.last_disk_reads(), 0);
    }
}
