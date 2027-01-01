//! Generation-suffixed session host naming and registry (I3a of `docs/plans/session-isolation.md`).
//!
//! Maps logical session names to unique, generation-suffixed host names (`s-<slug>-<gen>`) so a
//! replacement host can start immediately after an old host is killed or abandoned (kernel D-state
//! holding `flock`) without colliding on lock or socket paths.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::daemon::heartbeat::live_entry_status;
use crate::daemon::lock::now_ms;
use crate::daemon::registry::{DaemonRegistry, DaemonRegistryEntry};
use crate::secure_fs::{ensure_private_dir, validate_safe_name, write_private_file};

/// Maximum length of a generated session host name.
///
/// Leaves ample room for `<runtime_dir>/host-<host>.takeover.sock` (19 fixed bytes) and
/// `<runtime_dir>/daemons/daemon-<host>.sock` (20 fixed bytes) within the 103-byte Unix socket
/// path limit while always passing [`validate_safe_name`] (`<= 64`).
pub const MAX_HOST_NAME_LEN: usize = 48;

const SESSIONS_DIR_NAME: &str = "sessions";
const HASH_HEX_LEN: usize = 16;

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn validate_session_name(session: &str) -> Result<(), String> {
    if session.is_empty() {
        return Err("session name cannot be empty".to_string());
    }
    if session.chars().any(char::is_control) {
        return Err("session name cannot contain control characters".to_string());
    }
    Ok(())
}

fn is_lower_hex_16(s: &str) -> bool {
    s.len() == HASH_HEX_LEN && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn has_hash_suffix(s: &str) -> bool {
    if let Some(rest) = s.strip_prefix('h')
        && is_lower_hex_16(rest)
    {
        return true;
    }
    s.rsplit_once("-h").is_some_and(|(_, tail)| is_lower_hex_16(tail))
}

fn is_clean_identifier(s: &str) -> bool {
    s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Converts arbitrary characters into an ASCII `[a-zA-Z0-9_-]` slug with trimmed separators.
fn sanitize_slug(session: &str) -> String {
    let mut out = String::with_capacity(session.len());
    let mut last_dash = true;
    for ch in session.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch);
            last_dash = false;
        } else if ch == '-' || !last_dash {
            out.push('-');
            last_dash = true;
        }
    }
    out.trim_matches(['-', '_']).to_string()
}

/// Computes the generation-suffixed daemon host name for `(session, generation)`.
///
/// - Simple clean identifiers that fit within [`MAX_HOST_NAME_LEN`] produce `s-<session>-<gen>`.
/// - Names that contain non-identifier characters, look like a hashed suffix, or exceed the
///   length budget append a deterministic 64-bit FNV-1a hex suffix: `s-<slug>-h<16hex>-<gen>`
///   (or `s-h<16hex>-<gen>` when no slug budget remains or the slug is empty).
///
/// Rejects `generation == 0`, empty names, and names containing control characters.
pub fn session_host_name(session: &str, generation: u64) -> Result<String, String> {
    validate_session_name(session)?;
    if generation == 0 {
        return Err("generation must be >= 1".to_string());
    }

    let gen_str = generation.to_string();
    if is_clean_identifier(session) && !has_hash_suffix(session) {
        let direct = format!("s-{session}-{gen_str}");
        if direct.len() <= MAX_HOST_NAME_LEN && validate_safe_name(&direct).is_ok() {
            return Ok(direct);
        }
    }

    let hash = format!("{:016x}", fnv1a_64(session.as_bytes()));
    let slug = sanitize_slug(session);
    // Fixed bytes: "s-" (2) + "-h" (2) + hash (16) + "-" (1) + gen_str
    let fixed_with_slug = 2 + 2 + HASH_HEX_LEN + 1 + gen_str.len();
    let slug_budget = MAX_HOST_NAME_LEN.saturating_sub(fixed_with_slug);
    let slug_part = slug[..slug.len().min(slug_budget)].trim_end_matches(['-', '_']);

    let host = if slug_part.is_empty() {
        format!("s-h{hash}-{gen_str}")
    } else {
        format!("s-{slug_part}-h{hash}-{gen_str}")
    };
    if host.len() > MAX_HOST_NAME_LEN {
        return Err(format!("generated host name '{host}' exceeds {MAX_HOST_NAME_LEN} bytes"));
    }
    validate_safe_name(&host)?;
    Ok(host)
}

/// Parses a non-hashed session host name of the form `s-<session>-<gen>`.
///
/// Returns `None` for hashed forms (`s-<slug>-h<16hex>-<gen>` or `s-h<16hex>-<gen>`), where the
/// original session name is not invertible from the FNV-1a digest, and for invalid identifiers or
/// generation `0` / leading zeros.
pub fn parse_session_host_name(host: &str) -> Option<(String, u64)> {
    if host.len() > MAX_HOST_NAME_LEN || validate_safe_name(host).is_err() {
        return None;
    }
    let rest = host.strip_prefix("s-")?;
    let (session, gen_str) = rest.rsplit_once('-')?;
    if session.is_empty() || gen_str.is_empty() || !gen_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if has_hash_suffix(session) {
        return None;
    }
    let generation = gen_str.parse::<u64>().ok()?;
    if generation == 0 || generation.to_string() != gen_str {
        return None;
    }
    Some((session.to_string(), generation))
}

fn session_file_key(session: &str) -> Result<String, String> {
    validate_session_name(session)?;
    if is_clean_identifier(session)
        && !has_hash_suffix(session)
        && session.len() <= 64
        && validate_safe_name(session).is_ok()
    {
        return Ok(session.to_string());
    }
    let slug = sanitize_slug(session);
    let hash = format!("{:016x}", fnv1a_64(session.as_bytes()));
    // "-h" (2) + hash (16) = 18; leaves 46 bytes within validate_safe_name's 64-byte limit.
    let slug_part = slug[..slug.len().min(46)].trim_end_matches(['-', '_']);
    let key = if slug_part.is_empty() {
        format!("h{hash}")
    } else {
        format!("{slug_part}-h{hash}")
    };
    validate_safe_name(&key)?;
    Ok(key)
}

/// Persisted mapping from a logical session name to its current generation-suffixed host.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionHostRecord {
    pub session: String,
    pub host: String,
    pub generation: u64,
    pub updated_at_ms: u64,
}

/// Reconciled view of a session host combining its persisted record with live registry state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionHostView {
    pub session: String,
    pub host: String,
    pub generation: u64,
    pub pid: Option<u32>,
    pub state: String,
    pub last_heartbeat_ms: Option<u64>,
}

/// File-backed registry stored under `<runtime_dir>/sessions/<key>.json` (`0700`/`0600`).
pub struct SessionRegistry;

impl SessionRegistry {
    fn sessions_dir(runtime_dir: &Path) -> PathBuf {
        runtime_dir.join(SESSIONS_DIR_NAME)
    }

    fn record_path_unchecked(runtime_dir: &Path, session: &str) -> io::Result<PathBuf> {
        let key = session_file_key(session)
            .map_err(|e| io::Error::new(ErrorKind::InvalidInput, format!("invalid session name: {e}")))?;
        Ok(Self::sessions_dir(runtime_dir).join(format!("{key}.json")))
    }

    /// Resolves `<runtime_dir>/sessions/<key>.json`, ensuring the `sessions` directory is `0700`.
    pub fn record_path_in(runtime_dir: &Path, session: &str) -> io::Result<PathBuf> {
        let key = session_file_key(session)
            .map_err(|e| io::Error::new(ErrorKind::InvalidInput, format!("invalid session name: {e}")))?;
        let dir = Self::sessions_dir(runtime_dir);
        ensure_private_dir(&dir)?;
        Ok(dir.join(format!("{key}.json")))
    }

    /// Reads the persisted [`SessionHostRecord`] for `session`, or `Ok(None)` if absent.
    pub fn get(runtime_dir: &Path, session: &str) -> io::Result<Option<SessionHostRecord>> {
        let path = Self::record_path_unchecked(runtime_dir, session)?;
        match fs::read_to_string(&path) {
            Ok(content) => {
                let rec: SessionHostRecord = serde_json::from_str(&content)
                    .map_err(|e| io::Error::new(ErrorKind::InvalidData, format!("invalid session record: {e}")))?;
                Ok(Some(rec))
            }
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Atomically persists `record` under `<runtime_dir>/sessions/<key>.json` (`0600`).
    pub fn upsert(runtime_dir: &Path, record: &SessionHostRecord) -> io::Result<()> {
        if record.generation == 0 {
            return Err(io::Error::new(ErrorKind::InvalidInput, "generation must be >= 1"));
        }
        validate_safe_name(&record.host)
            .map_err(|e| io::Error::new(ErrorKind::InvalidInput, format!("invalid host name: {e}")))?;
        let path = Self::record_path_in(runtime_dir, &record.session)?;
        let json = serde_json::to_vec(record)
            .map_err(|e| io::Error::new(ErrorKind::InvalidData, e))?;
        write_private_file(&path, &json)
    }

    /// Lists all recorded sessions reconciled against [`DaemonRegistry::list_active`].
    pub fn list_views(runtime_dir: &Path) -> io::Result<Vec<SessionHostView>> {
        let dir = Self::sessions_dir(runtime_dir);
        let read_dir = match fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };

        let active = DaemonRegistry::list_active(runtime_dir);
        let now = now_ms();
        let mut views = Vec::new();
        for entry in read_dir.flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let Ok(content) = fs::read_to_string(&path) else {
                continue;
            };
            let Ok(rec) = serde_json::from_str::<SessionHostRecord>(&content) else {
                continue;
            };
            let matched = active.iter().find(|e| e.name == rec.host);
            let (pid, state, last_heartbeat_ms) = match matched {
                Some(e) => (
                    Some(e.pid),
                    live_entry_status(e.last_heartbeat_ms, e.abandoned, now).to_string(),
                    (e.last_heartbeat_ms != 0).then_some(e.last_heartbeat_ms),
                ),
                None => (None, "stopped".to_string(), None),
            };
            views.push(SessionHostView {
                session: rec.session,
                host: rec.host,
                generation: rec.generation,
                pid,
                state,
                last_heartbeat_ms,
            });
        }
        views.sort_by(|a, b| a.session.cmp(&b.session));
        Ok(views)
    }

    /// Removes the persisted record for `session`. Returns `true` if a file was removed.
    pub fn remove(runtime_dir: &Path, session: &str) -> io::Result<bool> {
        let path = Self::record_path_unchecked(runtime_dir, session)?;
        match fs::symlink_metadata(&path) {
            Ok(_) => {
                fs::remove_file(&path)?;
                Ok(true)
            }
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Computes the next monotonic generation for `session`.
    ///
    /// Scans both the persisted session record and every raw `<runtime_dir>/daemons/*.json`
    /// file (including `abandoned` entries still holding a kernel `flock`), returning
    /// `max(recorded_gen, matching_daemon_gen, 0) + 1`. Does not prune any daemon entries.
    pub fn next_generation(runtime_dir: &Path, session: &str) -> io::Result<u64> {
        let mut max_gen = Self::get(runtime_dir, session)?.map_or(0, |r| r.generation);

        if let Ok(read_dir) = fs::read_dir(runtime_dir.join("daemons")) {
            for entry in read_dir.flatten() {
                let path = entry.path();
                if path.extension().and_then(|s| s.to_str()) != Some("json") {
                    continue;
                }
                let Ok(content) = fs::read_to_string(&path) else {
                    continue;
                };
                let Ok(item) = DaemonRegistryEntry::from_json(&content) else {
                    continue;
                };
                if let Some(g) = matching_daemon_generation(&item, session) {
                    max_gen = max_gen.max(g);
                }
            }
        }

        Ok(max_gen.saturating_add(1))
    }
}

fn matching_daemon_generation(item: &DaemonRegistryEntry, session: &str) -> Option<u64> {
    if item.session_name.as_deref() == Some(session) {
        return item
            .generation
            .or_else(|| parse_session_host_name(&item.name).map(|(_, g)| g));
    }
    if item.session_name.is_none() {
        if let Some((parsed_session, g)) = parse_session_host_name(&item.name)
            && parsed_session == session
        {
            return Some(item.generation.unwrap_or(g));
        }
        if let Some(g) = item
            .generation
            .or_else(|| {
                item.name
                    .rsplit_once('-')
                    .and_then(|(_, s)| s.parse::<u64>().ok())
                    .filter(|&n| n > 0)
            })
            && session_host_name(session, g).ok().as_deref() == Some(item.name.as_str())
        {
            return Some(g);
        }
    }
    None
}
