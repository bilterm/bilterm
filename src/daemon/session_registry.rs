//! Generation-suffixed session host naming and registry (I3a of `docs/plans/session-isolation.md`).
//!
//! Maps logical session names to unique, generation-suffixed host names (`s-<slug>-<gen>`) so a
//! replacement host can start immediately after an old host is killed or abandoned (kernel D-state
//! holding `flock`) without colliding on lock or socket paths.

use std::fs::{self, File};
use std::io::{self, ErrorKind, Read};
#[cfg(unix)]
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::daemon::heartbeat::live_entry_status;
use crate::daemon::lock::{now_ms, DaemonLockRecord};
use crate::daemon::registry::{DaemonRegistry, DaemonRegistryEntry};
use crate::secure_fs::{ensure_private_dir, private_open_options, validate_safe_name, write_private_file};

/// Maximum length of a generated session host name.
///
/// Fixed path overhead including the leading `/`:
/// - `/host-<host>.takeover.sock` = 20 fixed bytes
/// - `/daemons/daemon-<host>.sock` = 21 fixed bytes
///
/// Keeping host names `<= 48` bytes fits realistic runtime dirs within the 103-byte Unix socket
/// path limit while always passing [`validate_safe_name`] (`<= 64`).
pub const MAX_HOST_NAME_LEN: usize = 48;

/// Maximum Unix domain socket path byte limit across Bilterm (macOS `sun_path` minus NUL).
pub const MAX_SOCKET_PATH_BYTES: usize = 103;

/// Maximum logical session name length in bytes.
pub const MAX_SESSION_NAME_BYTES: usize = 256;

/// Maximum representable host generation (`1..=i64::MAX` for symmetrical JSON round-tripping).
pub const MAX_GENERATION: u64 = i64::MAX as u64;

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

pub fn validate_session_name(session: &str) -> Result<(), String> {
    if session.is_empty() {
        return Err("session name cannot be empty".to_string());
    }
    if session.len() > MAX_SESSION_NAME_BYTES {
        return Err(format!(
            "session name exceeds maximum length of {MAX_SESSION_NAME_BYTES} bytes"
        ));
    }
    if session.chars().any(char::is_control) {
        return Err("session name cannot contain control characters".to_string());
    }
    Ok(())
}

pub fn validate_generation(generation: u64) -> Result<(), String> {
    if generation == 0 || generation > MAX_GENERATION {
        return Err(format!("generation must be in 1..={MAX_GENERATION}"));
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

/// Converts arbitrary characters into an ASCII `[a-zA-Z0-9_-]` slug bounded to `max_len` bytes.
fn sanitize_slug(session: &str, max_len: usize) -> String {
    if max_len == 0 {
        return String::new();
    }
    let mut out = String::with_capacity(session.len().min(max_len));
    let mut last_dash = true;
    for ch in session.chars() {
        if out.len() >= max_len {
            break;
        }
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
/// Rejects `generation` outside `1..=MAX_GENERATION`, empty/oversized (>256 B) names, and names
/// containing control characters.
pub fn session_host_name(session: &str, generation: u64) -> Result<String, String> {
    validate_session_name(session)?;
    validate_generation(generation)?;

    let gen_str = generation.to_string();
    if is_clean_identifier(session) && !has_hash_suffix(session) {
        let direct = format!("s-{session}-{gen_str}");
        if direct.len() <= MAX_HOST_NAME_LEN && validate_safe_name(&direct).is_ok() {
            return Ok(direct);
        }
    }

    let hash = format!("{:016x}", fnv1a_64(session.as_bytes()));
    // Fixed bytes: "s-" (2) + "-h" (2) + hash (16) + "-" (1) + gen_str
    let fixed_with_slug = 2 + 2 + HASH_HEX_LEN + 1 + gen_str.len();
    let slug_budget = MAX_HOST_NAME_LEN.saturating_sub(fixed_with_slug);
    let slug_part = sanitize_slug(session, slug_budget);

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

/// Validates that takeover and daemon socket paths for `(runtime_dir, host)` fit strictly below
/// [`MAX_SOCKET_PATH_BYTES`] (matching the `>= MAX_SOCKET_PATH_BYTES` check across listeners).
pub fn validate_host_socket_paths(runtime_dir: &Path, host: &str) -> Result<(), String> {
    validate_safe_name(host)?;
    let takeover = runtime_dir.join(format!("host-{host}.takeover.sock"));
    if takeover.as_os_str().len() >= MAX_SOCKET_PATH_BYTES {
        return Err(format!(
            "takeover socket path '{}' exceeds {MAX_SOCKET_PATH_BYTES} bytes",
            takeover.display()
        ));
    }
    let daemon = runtime_dir.join("daemons").join(format!("daemon-{host}.sock"));
    if daemon.as_os_str().len() >= MAX_SOCKET_PATH_BYTES {
        return Err(format!(
            "daemon socket path '{}' exceeds {MAX_SOCKET_PATH_BYTES} bytes",
            daemon.display()
        ));
    }
    Ok(())
}

/// Parses a non-hashed session host name of the form `s-<session>-<gen>`.
///
/// Returns `None` for hashed forms (`s-<slug>-h<16hex>-<gen>` or `s-h<16hex>-<gen>`), where the
/// original session name is not invertible from the FNV-1a digest, and for invalid identifiers,
/// generation outside `1..=MAX_GENERATION`, or leading zeros.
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
    if validate_generation(generation).is_err() || generation.to_string() != gen_str {
        return None;
    }
    Some((session.to_string(), generation))
}

/// Validates `--session-owner` and `--generation` flag values.
///
/// Rejects `--generation` without `--session-owner`, invalid session names, and generation values
/// outside `1..=MAX_GENERATION`.
pub fn parse_session_owner_args(
    session_owner: Option<&str>,
    generation_raw: Option<&str>,
) -> Result<Option<(String, Option<u64>)>, String> {
    match (session_owner, generation_raw) {
        (None, None) => Ok(None),
        (None, Some(_)) => Err("--generation requires --session-owner".to_string()),
        (Some(session), gen_raw) => {
            validate_session_name(session)?;
            let generation = match gen_raw {
                None => None,
                Some(raw) => {
                    let g = raw
                        .parse::<u64>()
                        .map_err(|_| format!("invalid --generation '{raw}': expected integer in 1..={MAX_GENERATION}"))?;
                    validate_generation(g)?;
                    Some(g)
                }
            };
            Ok(Some((session.to_string(), generation)))
        }
    }
}

/// Value-taking CLI flags skipped while scanning daemon argv for `--session-owner`/`--generation`.
const KNOWN_VALUE_FLAGS: &[&str] = &[
    "--name", "-s", "--session", "-l", "--listen", "--http", "--web-dir", "--cors-origin",
    "-t", "--token-file", "-S", "--snapshot-dir", "-p", "--playbook", "-g", "--gui-dump",
    "-P", "--profile", "-c", "--config", "-C", "--completions", "-o", "--output", "-b",
    "--backend", "-F", "--font", "--gui-font", "--font-size", "--gui-font-size", "--font-file",
    "--gui-font-file", "-T", "--theme", "--raw-fkeys", "--daemon-name", "--on",
    "--runtime-dir", "--restart", "--memory-max", "--memory-high", "--memory-soft",
];

/// Extracts and validates `--session-owner` / `--generation` from raw CLI arguments.
///
/// Parses sequentially in a single pass stopping at `--`, skips known value-taking flags, rejects
/// duplicate flags, rejects `--session-owner` / `--generation` outside `--headless/--daemon`,
/// rejects space-separated values starting with `-` (requiring `--session-owner=<val>` for
/// leading-`-` names so flag injection is impossible), rejects `--generation` without
/// `--session-owner`, and validates session name and generation bounds.
pub fn parse_session_owner_cli(args: &[String], daemon_mode: bool) -> Result<Option<(String, Option<u64>)>, String> {
    let mut owner_val: Option<&str> = None;
    let mut gen_val: Option<&str> = None;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--" {
            break;
        }
        if a == "--session-owner" {
            if owner_val.is_some() {
                return Err("duplicate --session-owner flag".to_string());
            }
            let val = args
                .get(i + 1)
                .map(String::as_str)
                .ok_or_else(|| "--session-owner requires a value".to_string())?;
            if val.starts_with('-') {
                return Err(format!(
                    "--session-owner value '{val}' starts with '-'; use --session-owner={val}"
                ));
            }
            owner_val = Some(val);
            i += 2;
            continue;
        }
        if let Some(val) = a.strip_prefix("--session-owner=") {
            if owner_val.is_some() {
                return Err("duplicate --session-owner flag".to_string());
            }
            owner_val = Some(val);
            i += 1;
            continue;
        }
        if a == "--generation" {
            if gen_val.is_some() {
                return Err("duplicate --generation flag".to_string());
            }
            let val = args
                .get(i + 1)
                .map(String::as_str)
                .ok_or_else(|| "--generation requires a value".to_string())?;
            if val.starts_with('-') {
                return Err(format!("invalid --generation '{val}': expected integer in 1..={MAX_GENERATION}"));
            }
            gen_val = Some(val);
            i += 2;
            continue;
        }
        if let Some(val) = a.strip_prefix("--generation=") {
            if gen_val.is_some() {
                return Err("duplicate --generation flag".to_string());
            }
            gen_val = Some(val);
            i += 1;
            continue;
        }
        if KNOWN_VALUE_FLAGS.contains(&a) {
            i += 2;
            continue;
        }
        i += 1;
    }
    if (owner_val.is_some() || gen_val.is_some()) && !daemon_mode {
        return Err("--session-owner/--generation require --headless/--daemon".to_string());
    }
    parse_session_owner_args(owner_val, gen_val)
}

pub(crate) fn session_file_key(session: &str) -> Result<String, String> {
    validate_session_name(session)?;
    if is_clean_identifier(session)
        && !has_hash_suffix(session)
        && session.len() <= 64
        && validate_safe_name(session).is_ok()
    {
        return Ok(session.to_string());
    }
    let hash = format!("{:016x}", fnv1a_64(session.as_bytes()));
    // "-h" (2) + hash (16) = 18; leaves 46 bytes within validate_safe_name's 64-byte limit.
    let slug_part = sanitize_slug(session, 46);
    let key = if slug_part.is_empty() {
        format!("h{hash}")
    } else {
        format!("{slug_part}-h{hash}")
    };
    validate_safe_name(&key)?;
    Ok(key)
}

fn verify_existing_private_dir(path: &Path) -> io::Result<bool> {
    let md = match fs::symlink_metadata(path) {
        Ok(md) => md,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    if md.file_type().is_symlink() || !md.is_dir() {
        return Err(io::Error::new(
            ErrorKind::PermissionDenied,
            format!("private dir target is not a real directory: {:?}", path),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let euid = crate::secure_fs::current_euid();
        if md.uid() != euid {
            return Err(io::Error::new(
                ErrorKind::PermissionDenied,
                format!("private dir {:?} owned by uid {}, expected {euid}", path, md.uid()),
            ));
        }
        if md.mode() & 0o077 != 0 {
            return Err(io::Error::new(
                ErrorKind::PermissionDenied,
                format!("private dir {:?} has unsafe mode {:o}; must be 0700", path, md.mode() & 0o777),
            ));
        }
    }
    Ok(true)
}

fn read_private_regular_file(path: &Path) -> io::Result<String> {
    let mut opts = private_open_options();
    opts.read(true);
    let mut file = opts.open(path)?;
    let md = file.metadata()?;
    if !md.is_file() {
        return Err(io::Error::new(
            ErrorKind::PermissionDenied,
            format!("target is not a regular file: {:?}", path),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let euid = crate::secure_fs::current_euid();
        if md.uid() != euid {
            return Err(io::Error::new(
                ErrorKind::PermissionDenied,
                format!("file {:?} owned by uid {}, expected {euid}", path, md.uid()),
            ));
        }
    }
    let mut content = String::new();
    file.read_to_string(&mut content)?;
    Ok(content)
}

/// Advisory per-session flock held across `SessionRegistry` read-modify-write transitions
/// (host spawning and abandonment). Automatically released on drop or process death.
pub struct SessionEnsureLock(File);

impl SessionEnsureLock {
    /// Acquires `<runtime_dir>/sessions/<key>.ensure.lock`, verifying regular-file ownership on
    /// Unix after open (with `O_NOFOLLOW`) to prevent symlink/non-file substitution.
    pub fn acquire(runtime_dir: &Path, session: &str, wait: Duration) -> io::Result<Self> {
        let key = session_file_key(session)
            .map_err(|e| io::Error::new(ErrorKind::InvalidInput, format!("invalid session name: {e}")))?;
        let dir = runtime_dir.join(SESSIONS_DIR_NAME);
        ensure_private_dir(&dir)?;
        let path = dir.join(format!("{key}.ensure.lock"));
        let mut opts = private_open_options();
        opts.read(true).write(true).create(true);
        let file = opts.open(&path)?;
        let md = file.metadata()?;
        if !md.is_file() {
            return Err(io::Error::new(
                ErrorKind::PermissionDenied,
                format!("session ensure lock is not a regular file: {:?}", path),
            ));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let euid = crate::secure_fs::current_euid();
            if md.uid() != euid {
                return Err(io::Error::new(
                    ErrorKind::PermissionDenied,
                    format!("session ensure lock {:?} owned by uid {}, expected {euid}", path, md.uid()),
                ));
            }
        }
        #[cfg(unix)]
        {
            let start = Instant::now();
            loop {
                // SAFETY: plain flock(2) on a descriptor this function owns.
                if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
                    return Ok(Self(file));
                }
                let err = io::Error::last_os_error();
                if err.raw_os_error() != Some(libc::EWOULDBLOCK) {
                    return Err(err);
                }
                if start.elapsed() > wait {
                    return Err(io::Error::new(
                        ErrorKind::TimedOut,
                        format!(
                            "timed out waiting for another bilterm to start host for session '{session}' (lock {})",
                            path.display()
                        ),
                    ));
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        }
        #[cfg(not(unix))]
        {
            let _ = wait;
            Ok(Self(file))
        }
    }
}

#[cfg(unix)]
impl Drop for SessionEnsureLock {
    fn drop(&mut self) {
        // SAFETY: unlocking the descriptor we hold (also released when the file closes).
        unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_UN) };
    }
}

const ABANDON_LOCK_WAIT: Duration = Duration::from_secs(20);

/// Persisted mapping from a logical session name to its current generation-suffixed host.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionHostRecord {
    pub session: String,
    pub host: String,
    pub generation: u64,
    pub updated_at_ms: u64,
    /// True once this generation was abandoned (e.g. stuck in kernel D-state after SIGKILL).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub abandoned: bool,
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
    /// Verifies `sessions/` ownership/mode, opens with `O_NOFOLLOW`, and rejects session mismatch.
    pub fn get(runtime_dir: &Path, session: &str) -> io::Result<Option<SessionHostRecord>> {
        let path = Self::record_path_unchecked(runtime_dir, session)?;
        if !verify_existing_private_dir(&Self::sessions_dir(runtime_dir))? {
            return Ok(None);
        }
        let content = match read_private_regular_file(&path) {
            Ok(c) => c,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let rec: SessionHostRecord = serde_json::from_str(&content)
            .map_err(|e| io::Error::new(ErrorKind::InvalidData, format!("invalid session record: {e}")))?;
        if rec.session != session {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                format!("session record mismatch: expected '{session}', found '{}'", rec.session),
            ));
        }
        Ok(Some(rec))
    }

    /// Atomically persists `record` under `<runtime_dir>/sessions/<key>.json` (`0600`).
    pub fn upsert(runtime_dir: &Path, record: &SessionHostRecord) -> io::Result<()> {
        validate_generation(record.generation)
            .map_err(|e| io::Error::new(ErrorKind::InvalidInput, e))?;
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
        if !verify_existing_private_dir(&dir)? {
            return Ok(Vec::new());
        }
        let read_dir = match fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };

        let active = DaemonRegistry::list_active(runtime_dir);
        let now = now_ms();
        let mut views = Vec::new();
        for entry in read_dir {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let content = match read_private_regular_file(&path) {
                Ok(c) => c,
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(e) => {
                    tracing::warn!(path = %path.display(), error = %e, "unreadable session record");
                    continue;
                }
            };
            let rec = match serde_json::from_str::<SessionHostRecord>(&content) {
                Ok(r) => r,
                Err(e) => {
                    tracing::warn!(path = %path.display(), error = %e, "corrupt session record");
                    continue;
                }
            };
            let matched = active.iter().find(|e| e.name == rec.host);
            let (pid, state, last_heartbeat_ms) = match matched {
                Some(e) => (
                    Some(e.pid),
                    live_entry_status(e.last_heartbeat_ms, e.abandoned || rec.abandoned, now).to_string(),
                    (e.last_heartbeat_ms != 0).then_some(e.last_heartbeat_ms),
                ),
                None if rec.abandoned => (None, "abandoned".to_string(), None),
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

    /// Marks the persisted record for `session` as `abandoned` iff it still points at `host`.
    /// Caller MUST already hold [`SessionEnsureLock`] for `session`.
    pub fn mark_host_abandoned_unlocked(
        runtime_dir: &Path,
        session: &str,
        host: &str,
    ) -> io::Result<bool> {
        let Some(mut rec) = Self::get(runtime_dir, session)? else {
            return Ok(false);
        };
        if rec.host != host || rec.abandoned {
            return Ok(false);
        }
        rec.abandoned = true;
        rec.updated_at_ms = now_ms();
        Self::upsert(runtime_dir, &rec)?;
        Ok(true)
    }

    /// Marks any session record pointing at `host` as `abandoned` without deleting it.
    /// Acquires each candidate session's [`SessionEnsureLock`] and re-reads before writing so a
    /// concurrent replacement (`s-<slug>-<gen+1>`) is never clobbered.
    /// Returns `true` if at least one record was updated.
    pub fn mark_host_abandoned(runtime_dir: &Path, host: &str) -> io::Result<bool> {
        let dir = Self::sessions_dir(runtime_dir);
        if !verify_existing_private_dir(&dir)? {
            return Ok(false);
        }
        let read_dir = match fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e),
        };
        let mut updated = false;
        for entry in read_dir {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let content = match read_private_regular_file(&path) {
                Ok(c) => c,
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(e) => {
                    tracing::warn!(path = %path.display(), error = %e, "unreadable session record during abandon");
                    continue;
                }
            };
            let rec = match serde_json::from_str::<SessionHostRecord>(&content) {
                Ok(r) => r,
                Err(e) => {
                    tracing::warn!(path = %path.display(), error = %e, "corrupt session record during abandon");
                    continue;
                }
            };
            if rec.host != host || rec.abandoned {
                continue;
            }
            let _lock = SessionEnsureLock::acquire(runtime_dir, &rec.session, ABANDON_LOCK_WAIT)?;
            if Self::mark_host_abandoned_unlocked(runtime_dir, &rec.session, host)? {
                updated = true;
            }
        }
        Ok(updated)
    }

    /// Removes the persisted record for `session`. Returns `true` if a file was removed.
    pub fn remove(runtime_dir: &Path, session: &str) -> io::Result<bool> {
        let path = Self::record_path_unchecked(runtime_dir, session)?;
        if !verify_existing_private_dir(&Self::sessions_dir(runtime_dir))? {
            return Ok(false);
        }
        match fs::symlink_metadata(&path) {
            Ok(md) if md.is_dir() => Err(io::Error::new(
                ErrorKind::PermissionDenied,
                format!("session record path is a directory: {:?}", path),
            )),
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
    /// Scans the persisted session record, every `<runtime_dir>/daemons/*.json` entry, and every
    /// `<runtime_dir>/daemons/*.lock` record (including `abandoned` entries still holding a kernel
    /// `flock`). Only ignores `ErrorKind::NotFound` on missing directories/files and returns
    /// `Err(InvalidData)` on generation overflow. Does not prune any daemon entries.
    pub fn next_generation(runtime_dir: &Path, session: &str) -> io::Result<u64> {
        let mut max_gen = Self::get(runtime_dir, session)?.map_or(0, |r| r.generation);

        let daemons_dir = runtime_dir.join("daemons");
        if verify_existing_private_dir(&daemons_dir)? {
            let read_dir = match fs::read_dir(&daemons_dir) {
                Ok(rd) => Some(rd),
                Err(e) if e.kind() == ErrorKind::NotFound => None,
                Err(e) => return Err(e),
            };
            if let Some(read_dir) = read_dir {
                for entry in read_dir {
                    let entry = entry?;
                    let path = entry.path();
                    let ext = path.extension().and_then(|s| s.to_str());
                    if ext != Some("json") && ext != Some("lock") {
                        continue;
                    }
                    let content = match read_private_regular_file(&path) {
                        Ok(c) => c,
                        Err(e) if e.kind() == ErrorKind::NotFound => continue,
                        Err(e) => return Err(e),
                    };
                    if ext == Some("json") {
                        if let Ok(item) = DaemonRegistryEntry::from_json(&content)
                            && let Some(g) = matching_daemon_generation(&item, session)
                        {
                            max_gen = max_gen.max(g);
                        }
                    } else if let Ok(rec) = DaemonLockRecord::from_json(&content)
                        && let Some(g) = parse_matching_generation(&rec.name, session)
                    {
                        max_gen = max_gen.max(g);
                    }
                }
            }
        }

        max_gen
            .checked_add(1)
            .filter(|&g| g <= MAX_GENERATION)
            .ok_or_else(|| {
                io::Error::new(
                    ErrorKind::InvalidData,
                    format!("generation overflow for session '{session}' (max {MAX_GENERATION})"),
                )
            })
    }
}

fn parse_matching_generation(name: &str, session: &str) -> Option<u64> {
    if let Some((parsed_session, g)) = parse_session_host_name(name)
        && parsed_session == session
    {
        return Some(g);
    }
    let (_, gen_str) = name.rsplit_once('-')?;
    let g = gen_str
        .parse::<u64>()
        .ok()
        .filter(|&n| validate_generation(n).is_ok())?;
    (session_host_name(session, g).ok().as_deref() == Some(name)).then_some(g)
}

fn matching_daemon_generation(item: &DaemonRegistryEntry, session: &str) -> Option<u64> {
    if item.session_name.as_deref() == Some(session) {
        return item
            .generation
            .filter(|&g| validate_generation(g).is_ok())
            .or_else(|| parse_matching_generation(&item.name, session));
    }
    if item.session_name.is_none() {
        if let Some(g) = item.generation.filter(|&g| validate_generation(g).is_ok())
            && (parse_session_host_name(&item.name).is_some_and(|(s, _)| s == session)
                || session_host_name(session, g).ok().as_deref() == Some(item.name.as_str()))
        {
            return Some(g);
        }
        return parse_matching_generation(&item.name, session);
    }
    None
}
