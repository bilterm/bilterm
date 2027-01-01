//! Live Background Daemon Discovery & Metadata Registry (`DAEM-06`, `DAEM-07`, `SEC-R01..04`).
//!
//! Maintains `<runtime_dir>/daemons/<name>.json` records with automatic dead-peer pruning
//! and cross-daemon state reporting.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::api::json::JsonValue;
use crate::daemon::liveness::DaemonLiveness;
use crate::daemon::restart_policy::LastExit;
use crate::daemon::supervisor::{check_pid_alive, now_ms};
use crate::secure_fs::{ensure_private_dir, validate_safe_name, write_private_file};

/// Metadata record for a live background daemon instance.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonRegistryEntry {
    /// Unique instance ID, e.g. `"daem_01jcb89z..."`.
    pub id: String,
    /// Validated safe name, e.g. `"default"`, `"worker-1"`.
    pub name: String,
    /// OS process ID.
    pub pid: u32,
    /// `CARGO_PKG_VERSION` of the running daemon binary.
    pub version: String,
    /// Epoch timestamp when the daemon started (milliseconds).
    pub started_at_ms: u64,
    /// Path to the Unix domain socket.
    pub socket_path: PathBuf,
    /// Number of active sessions hosted by this daemon.
    pub sessions_count: usize,
    /// Total panes running across all sessions.
    pub panes_count: usize,
    /// Number of registered agents.
    pub agents_count: usize,
    /// Epoch timestamp of the last heartbeat (milliseconds).
    pub last_heartbeat_ms: u64,
    /// Resident bytes of the daemon, self-reported on each heartbeat (`None` = never sampled or
    /// unsupported platform). Optional so records written before P4/C1 still parse.
    #[serde(default)]
    pub rss_bytes: Option<u64>,
    /// How many times the supervisor respawned this host after a crash.
    #[serde(default)]
    pub restart_count: u32,
    /// How the previous incarnation of this host ended (from the supervisor), if it ever did.
    #[serde(default)]
    pub last_exit: Option<LastExit>,
    /// Hard memory limit in bytes (`None` = unlimited); enforced by the supervisor (P4/C2), filled from its record.
    #[serde(default)]
    pub limit_max_bytes: Option<u64>,
    /// Soft memory limit in bytes (`None` = none): throttle/warn only, never the sole limit.
    #[serde(default)]
    pub limit_high_bytes: Option<u64>,
    /// Whether this daemon owns real PTYs (`--host-ptys`). `None` = unknown (record from an older
    /// build); `Some(false)` = model-only: panes have no shell and cannot run commands.
    #[serde(default)]
    pub host_ptys: Option<bool>,
    /// True when a kill failed to reap the process (e.g. kernel D-state on a dead mount) and the
    /// registry abandoned it so a replacement can start without waiting.
    #[serde(default)]
    pub abandoned: bool,
    /// Logical session name served by this host (when assigned via session isolation naming).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_name: Option<String>,
    /// Monotonic host generation for `session_name` (starts at 1; increments past abandoned hosts).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation: Option<u64>,
}

impl DaemonRegistryEntry {
    /// Returns true if this entry corresponds to the current process.
    pub fn is_current(&self) -> bool {
        self.pid == std::process::id()
    }

    /// Serializes entry to compact JSON.
    pub fn to_json(&self) -> String {
        let mut map = BTreeMap::new();
        map.insert("id".to_string(), JsonValue::String(self.id.clone()));
        map.insert("name".to_string(), JsonValue::String(self.name.clone()));
        map.insert("pid".to_string(), JsonValue::Number(self.pid as i64));
        map.insert(
            "version".to_string(),
            JsonValue::String(self.version.clone()),
        );
        map.insert(
            "started_at_ms".to_string(),
            JsonValue::Number(self.started_at_ms as i64),
        );
        map.insert(
            "socket_path".to_string(),
            JsonValue::String(self.socket_path.to_string_lossy().into_owned()),
        );
        map.insert(
            "sessions_count".to_string(),
            JsonValue::Number(self.sessions_count as i64),
        );
        map.insert(
            "panes_count".to_string(),
            JsonValue::Number(self.panes_count as i64),
        );
        map.insert(
            "agents_count".to_string(),
            JsonValue::Number(self.agents_count as i64),
        );
        map.insert(
            "last_heartbeat_ms".to_string(),
            JsonValue::Number(self.last_heartbeat_ms as i64),
        );
        let opt = |v: Option<u64>| v.map_or(JsonValue::Null, |n| JsonValue::Number(n as i64));
        map.insert("rss_bytes".to_string(), opt(self.rss_bytes));
        map.insert("restart_count".to_string(), JsonValue::Number(i64::from(self.restart_count)));
        map.insert(
            "last_exit".to_string(),
            self.last_exit.as_ref().map_or(JsonValue::Null, crate::daemon::supervise::last_exit_to_json),
        );
        map.insert("limit_max_bytes".to_string(), opt(self.limit_max_bytes));
        map.insert("limit_high_bytes".to_string(), opt(self.limit_high_bytes));
        map.insert("host_ptys".to_string(), self.host_ptys.map_or(JsonValue::Null, JsonValue::Bool));
        map.insert("abandoned".to_string(), JsonValue::Bool(self.abandoned));
        if let Some(ref session_name) = self.session_name {
            map.insert("session_name".to_string(), JsonValue::String(session_name.clone()));
        }
        if let Some(generation) = self.generation.filter(|&g| g > 0 && g <= i64::MAX as u64) {
            map.insert("generation".to_string(), JsonValue::Number(generation as i64));
        }
        JsonValue::Object(map).to_json_string()
    }

    /// Deserializes an entry from JSON text.
    pub fn from_json(s: &str) -> Result<Self, String> {
        let val = JsonValue::parse(s).ok_or_else(|| "invalid json in registry entry".to_string())?;
        let id = val
            .get("id")
            .and_then(|v| v.as_str())
            .ok_or("missing id")?
            .to_string();
        let name = val
            .get("name")
            .and_then(|v| v.as_str())
            .ok_or("missing name")?
            .to_string();
        let pid = val
            .get("pid")
            .and_then(|v| v.as_i64())
            .ok_or("missing or invalid pid")? as u32;
        let version = val
            .get("version")
            .and_then(|v| v.as_str())
            .ok_or("missing version")?
            .to_string();
        let started_at_ms = val
            .get("started_at_ms")
            .and_then(|v| v.as_i64())
            .unwrap_or(0) as u64;
        let socket_path = val
            .get("socket_path")
            .and_then(|v| v.as_str())
            .map(PathBuf::from)
            .ok_or("missing socket_path")?;
        let sessions_count = val
            .get("sessions_count")
            .and_then(|v| v.as_i64())
            .unwrap_or(0) as usize;
        let panes_count = val
            .get("panes_count")
            .and_then(|v| v.as_i64())
            .unwrap_or(0) as usize;
        let agents_count = val
            .get("agents_count")
            .and_then(|v| v.as_i64())
            .unwrap_or(0) as usize;
        let last_heartbeat_ms = val
            .get("last_heartbeat_ms")
            .and_then(|v| v.as_i64())
            .unwrap_or(0) as u64;
        // P4/C1 fields are optional: records written by older builds simply lack them.
        let opt_u64 = |k: &str| val.get(k).and_then(|v| v.as_i64()).filter(|n| *n >= 0).map(|n| n as u64);

        Ok(Self {
            id,
            name,
            pid,
            version,
            started_at_ms,
            socket_path,
            sessions_count,
            panes_count,
            agents_count,
            last_heartbeat_ms,
            rss_bytes: opt_u64("rss_bytes"),
            restart_count: opt_u64("restart_count").unwrap_or(0).min(u64::from(u32::MAX)) as u32,
            last_exit: val.get("last_exit").and_then(crate::daemon::supervise::last_exit_from_json),
            limit_max_bytes: opt_u64("limit_max_bytes"),
            limit_high_bytes: opt_u64("limit_high_bytes"),
            host_ptys: val.get("host_ptys").and_then(JsonValue::as_bool),
            abandoned: val.get("abandoned").and_then(JsonValue::as_bool).unwrap_or(false),
            session_name: val.get("session_name").and_then(JsonValue::as_str).map(str::to_string),
            generation: opt_u64("generation").filter(|&g| g > 0 && g <= i64::MAX as u64),
        })
    }
}

/// Registry manager for discovering, registering, and pruning daemon metadata files.
pub struct DaemonRegistry;

impl DaemonRegistry {
    /// Resolves `<base_dir>/daemons/<name>.json`.
    pub fn entry_path_in(base_dir: &Path, name: &str) -> io::Result<PathBuf> {
        validate_safe_name(name).map_err(|e| {
            io::Error::new(ErrorKind::InvalidInput, format!("invalid daemon name: {e}"))
        })?;
        let dir = base_dir.join("daemons");
        ensure_private_dir(&dir)?;
        Ok(dir.join(format!("{name}.json")))
    }

    /// Registers or updates metadata for a daemon in `<base_dir>/daemons/<name>.json` atomically (0600).
    pub fn register(base_dir: &Path, entry: &DaemonRegistryEntry) -> io::Result<()> {
        if let Some(generation) = entry.generation
            && (generation == 0 || generation > i64::MAX as u64)
        {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                format!("invalid daemon generation {generation}; expected 1..={}", i64::MAX),
            ));
        }
        let path = Self::entry_path_in(base_dir, &entry.name)?;
        let json = entry.to_json();
        write_private_file(&path, json.as_bytes())
    }

    /// Updates the heartbeat timestamp and counts for a registered daemon.
    pub fn update_heartbeat(
        base_dir: &Path,
        name: &str,
        sessions: usize,
        panes: usize,
        agents: usize,
    ) -> io::Result<()> {
        let path = Self::entry_path_in(base_dir, name)?;
        let content = fs::read_to_string(&path)?;
        let mut entry = DaemonRegistryEntry::from_json(&content)
            .map_err(|e| io::Error::new(ErrorKind::InvalidData, e))?;

        entry.sessions_count = sessions;
        entry.panes_count = panes;
        entry.agents_count = agents;
        entry.last_heartbeat_ms = now_ms();

        write_private_file(&path, entry.to_json().as_bytes())
    }

    /// Heartbeat that also records the daemon's resident size (`daemon list` RSS column).
    /// A missing entry is not recreated (the daemon already unregistered).
    pub fn update_runtime_stats(base_dir: &Path, name: &str, rss_bytes: Option<u64>) -> io::Result<()> {
        Self::update_runtime_stats_at(base_dir, name, rss_bytes, now_ms())
    }

    /// Flushes `rss_bytes` and an explicit main-loop heartbeat timestamp (never synthesizing
    /// wall-clock time when the main loop is stalled). A missing entry is not recreated.
    pub fn update_runtime_stats_at(
        base_dir: &Path,
        name: &str,
        rss_bytes: Option<u64>,
        heartbeat_ms: u64,
    ) -> io::Result<()> {
        let path = Self::entry_path_in(base_dir, name)?;
        let content = fs::read_to_string(&path)?;
        let mut entry = DaemonRegistryEntry::from_json(&content)
            .map_err(|e| io::Error::new(ErrorKind::InvalidData, e))?;
        entry.rss_bytes = rss_bytes;
        entry.last_heartbeat_ms = heartbeat_ms;
        write_private_file(&path, entry.to_json().as_bytes())
    }

    /// Like [`Self::update_runtime_stats_at`], but refuses to overwrite an entry owned by a
    /// different PID (prevents a stale/exiting flusher from clobbering a replacement daemon).
    pub fn update_runtime_stats_for_pid(
        base_dir: &Path,
        name: &str,
        pid: u32,
        rss_bytes: Option<u64>,
        heartbeat_ms: u64,
    ) -> io::Result<()> {
        let path = Self::entry_path_in(base_dir, name)?;
        let content = fs::read_to_string(&path)?;
        let mut entry = DaemonRegistryEntry::from_json(&content)
            .map_err(|e| io::Error::new(ErrorKind::InvalidData, e))?;
        if entry.pid != pid {
            return Ok(());
        }
        entry.rss_bytes = rss_bytes;
        entry.last_heartbeat_ms = heartbeat_ms;
        write_private_file(&path, entry.to_json().as_bytes())
    }

    /// Marks an existing daemon entry as abandoned (e.g. stuck in kernel D-state after SIGKILL).
    pub fn mark_abandoned(base_dir: &Path, name: &str) -> io::Result<()> {
        let path = Self::entry_path_in(base_dir, name)?;
        let content = fs::read_to_string(&path)?;
        let mut entry = DaemonRegistryEntry::from_json(&content)
            .map_err(|e| io::Error::new(ErrorKind::InvalidData, e))?;
        entry.abandoned = true;
        write_private_file(&path, entry.to_json().as_bytes())
    }

    /// Marks daemon `rec.name` as abandoned, creating a registry entry from its lock record if
    /// the `.json` file was missing (so `list_active` never synthesizes it back as `"running"`).
    pub fn mark_abandoned_entry(
        base_dir: &Path,
        rec: &crate::daemon::supervisor::DaemonLockRecord,
    ) -> io::Result<()> {
        let path = Self::entry_path_in(base_dir, &rec.name)?;
        let mut entry = match fs::read_to_string(&path) {
            Ok(content) => DaemonRegistryEntry::from_json(&content)
                .map_err(|e| io::Error::new(ErrorKind::InvalidData, e))?,
            Err(e) if e.kind() == ErrorKind::NotFound => DaemonRegistryEntry {
                id: format!("daemon-{}-{}", rec.name, rec.pid),
                name: rec.name.clone(),
                pid: rec.pid,
                version: rec.version.clone(),
                started_at_ms: rec.started_at_ms,
                socket_path: rec.socket_path.clone(),
                sessions_count: 1,
                last_heartbeat_ms: 0,
                ..Default::default()
            },
            Err(e) => return Err(e),
        };
        entry.pid = rec.pid;
        entry.abandoned = true;
        write_private_file(&path, entry.to_json().as_bytes())
    }

    /// Scans `<base_dir>/daemons/*.json`, verifies process liveness, prunes dead entries,
    /// and returns all active daemons sorted by name.
    pub fn list_active(base_dir: &Path) -> Vec<DaemonRegistryEntry> {
        let dir = base_dir.join("daemons");
        let Ok(read_dir) = fs::read_dir(dir) else {
            return Vec::new();
        };

        let mut active = Vec::new();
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

            if Self::entry_is_live(base_dir, &item) {
                active.push(item);
            } else {
                // Prune dead peer (its lock record, if any, stays as crash evidence).
                let _ = fs::remove_file(&path);
                let _ = crate::daemon::process::probe_or_cleanup_stale_socket(&item.socket_path);
            }
        }

        Self::synthesize_from_locks_and_sockets(base_dir, &mut active);
        for e in &mut active {
            Self::overlay_runtime_facts(base_dir, e);
        }
        active.sort_by(|a, b| a.name.cmp(&b.name));
        active
    }

    /// Fills `restart_count` / `last_exit` from the supervisor's record and, for entries nobody
    /// has heartbeated (synthesized from a lock or socket), samples RSS from the live pid.
    fn overlay_runtime_facts(base_dir: &Path, e: &mut DaemonRegistryEntry) {
        if let Some(rec) = crate::daemon::supervise::read_supervisor_record(base_dir, &e.name) {
            e.restart_count = rec.restart_count;
            // The supervisor owns the limits it enforces; report those (P4 / C2).
            if rec.limit_max_bytes.is_some() {
                e.limit_max_bytes = rec.limit_max_bytes;
                e.limit_high_bytes = rec.limit_high_bytes;
            }
            if rec.last_exit.is_some() {
                e.last_exit = rec.last_exit;
            }
        }
        if e.rss_bytes.is_none() && e.pid > 1 {
            e.rss_bytes = crate::daemon::rss::rss_bytes_of(e.pid);
        }
    }

    /// Hosts whose supervisor reports them down but not finished: `restarting` (crash backoff,
    /// supervisor alive) and `failed` (crash-loop breaker tripped). Sorted by name.
    pub fn list_supervised_down(base_dir: &Path) -> Vec<crate::daemon::supervise::SupervisorRecord> {
        use crate::daemon::supervise::{read_supervisor_record, SupState};
        let Ok(read_dir) = fs::read_dir(base_dir.join("daemons")) else {
            return Vec::new();
        };
        let mut out: Vec<_> = read_dir
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("sup"))
            .filter_map(|p| p.file_stem().and_then(|s| s.to_str()).map(str::to_string))
            .filter_map(|name| read_supervisor_record(base_dir, &name))
            .filter(|r| match r.state {
                // The pid probe only gates display of a transient state; nothing is signaled.
                SupState::Backoff => check_pid_alive(r.supervisor_pid),
                SupState::Failed => true,
                SupState::Running | SupState::Stopped => false,
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    /// The lock decides when it has a record (held = live, unheld = crashed); a registry entry
    /// with no lock record falls back to the PID probe, which treats zombies as dead.
    fn entry_is_live(base_dir: &Path, item: &DaemonRegistryEntry) -> bool {
        match crate::daemon::liveness::daemon_liveness(base_dir, &item.name) {
            DaemonLiveness::Running(_) => true,
            DaemonLiveness::Crashed(_) => false,
            DaemonLiveness::Stopped => check_pid_alive(item.pid),
        }
    }

    /// Lock records left behind by daemons that died without cleaning up, sorted by name.
    pub fn list_crashed(base_dir: &Path) -> Vec<crate::daemon::supervisor::DaemonLockRecord> {
        let Ok(read_dir) = fs::read_dir(base_dir.join("daemons")) else {
            return Vec::new();
        };
        let mut out: Vec<_> = read_dir
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("lock"))
            .filter_map(|p| match crate::daemon::liveness::lock_liveness(&p) {
                DaemonLiveness::Crashed(rec) => Some(rec),
                _ => None,
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    /// Adds entries for live `daemon-*.lock` / `daemon-singleton.lock` records and live
    /// `daemon-*.sock` sockets that have no registry json yet (dedupes by name).
    fn synthesize_from_locks_and_sockets(base_dir: &Path, active: &mut Vec<DaemonRegistryEntry>) {
        let Ok(read_dir) = fs::read_dir(base_dir.join("daemons")) else {
            return;
        };
        let mut files: Vec<PathBuf> = read_dir.flatten().map(|e| e.path()).collect();
        files.sort();
        // Locks first (they carry a PID), then bare sockets.
        for path in &files {
            let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if !(fname.starts_with("daemon-") && fname.ends_with(".lock")) {
                continue;
            }
            let Ok(content) = fs::read_to_string(path) else {
                continue;
            };
            let Ok(rec) = crate::daemon::supervisor::DaemonLockRecord::from_json(&content) else {
                continue;
            };
            if !matches!(crate::daemon::liveness::lock_liveness(path), DaemonLiveness::Running(_))
                || active.iter().any(|e| e.name == rec.name)
            {
                continue;
            }
            active.push(DaemonRegistryEntry {
                id: format!("daemon-{}-{}", rec.name, rec.pid),
                name: rec.name,
                pid: rec.pid,
                version: rec.version,
                started_at_ms: rec.started_at_ms,
                socket_path: rec.socket_path,
                sessions_count: 1,
                panes_count: 0,
                agents_count: 0,
                last_heartbeat_ms: 0,
                ..Default::default()
            });
        }
        for path in &files {
            let Some(name) = path
                .file_name()
                .and_then(|s| s.to_str())
                .and_then(|f| f.strip_prefix("daemon-"))
                .and_then(|f| f.strip_suffix(".sock"))
            else {
                continue;
            };
            if active.iter().any(|e| e.name == name || e.socket_path == *path) {
                continue;
            }
            if !crate::daemon::process::probe_or_cleanup_stale_socket(path) {
                continue;
            }
            // The PID of a bare live socket comes from its peer credentials; 0 when unprovable.
            active.push(DaemonRegistryEntry {
                id: format!("daemon-{name}-sock"),
                name: name.to_string(),
                pid: crate::daemon::process::socket_owner_pid(path).unwrap_or(0),
                version: String::new(),
                started_at_ms: 0,
                socket_path: path.clone(),
                sessions_count: 1,
                panes_count: 0,
                agents_count: 0,
                last_heartbeat_ms: 0,
                ..Default::default()
            });
        }
    }

    /// Unregisters daemon `name`, removing its `.json` file.
    pub fn unregister(base_dir: &Path, name: &str) -> io::Result<()> {
        let path = Self::entry_path_in(base_dir, name)?;
        if fs::symlink_metadata(&path).is_ok() {
            fs::remove_file(&path)?;
        }
        Ok(())
    }

    /// Prunes all dead daemons in `<base_dir>/daemons/`, returning the count of pruned entries.
    pub fn prune_dead(base_dir: &Path) -> usize {
        let dir = base_dir.join("daemons");
        let Ok(read_dir) = fs::read_dir(dir) else {
            return 0;
        };

        let mut count = 0;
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

            if !Self::entry_is_live(base_dir, &item) {
                let _ = fs::remove_file(&path);
                let _ = crate::daemon::process::probe_or_cleanup_stale_socket(&item.socket_path);
                count += 1;
            }
        }
        // Acknowledge tripped crash-loop breakers (`failed` rows) as well.
        for rec in Self::list_supervised_down(base_dir) {
            if rec.state == crate::daemon::supervise::SupState::Failed {
                crate::daemon::supervise::clear_supervisor_record(base_dir, &rec.name);
                count += 1;
            }
        }
        count
    }
}

#[cfg(test)]
mod heartbeat_tests {
    use super::*;

    #[test]
    fn update_runtime_stats_at_preserves_explicit_heartbeat_and_mark_abandoned() {
        let t = crate::secure_fs::short_tempdir();
        let entry = DaemonRegistryEntry {
            id: "d1".into(),
            name: "h1".into(),
            pid: std::process::id(),
            version: "1.0".into(),
            started_at_ms: 1000,
            socket_path: t.path().join("h1.sock"),
            last_heartbeat_ms: 1000,
            ..Default::default()
        };
        DaemonRegistry::register(t.path(), &entry).unwrap();
        DaemonRegistry::update_runtime_stats_at(t.path(), "h1", Some(4096), 2500).unwrap();
        let raw = fs::read_to_string(DaemonRegistry::entry_path_in(t.path(), "h1").unwrap()).unwrap();
        let got = DaemonRegistryEntry::from_json(&raw).unwrap();
        assert_eq!(got.last_heartbeat_ms, 2500);
        assert_eq!(got.rss_bytes, Some(4096));
        assert!(!got.abandoned);

        DaemonRegistry::mark_abandoned(t.path(), "h1").unwrap();
        let raw = fs::read_to_string(DaemonRegistry::entry_path_in(t.path(), "h1").unwrap()).unwrap();
        let got = DaemonRegistryEntry::from_json(&raw).unwrap();
        assert!(got.abandoned);
    }

    #[test]
    fn legacy_entry_without_abandoned_field_defaults_false() {
        let legacy = r#"{"id":"d","name":"old","pid":42,"version":"1.0","socket_path":"/tmp/x.sock","last_heartbeat_ms":1234}"#;
        let got = DaemonRegistryEntry::from_json(legacy).unwrap();
        assert!(!got.abandoned);
        assert_eq!(got.last_heartbeat_ms, 1234);
    }

    #[test]
    fn update_runtime_stats_for_pid_ignores_stale_pid() {
        let t = crate::secure_fs::short_tempdir();
        let entry = DaemonRegistryEntry {
            id: "d2".into(),
            name: "h2".into(),
            pid: std::process::id(),
            version: "1.0".into(),
            started_at_ms: 1000,
            socket_path: t.path().join("h2.sock"),
            last_heartbeat_ms: 5000,
            ..Default::default()
        };
        DaemonRegistry::register(t.path(), &entry).unwrap();
        // Mismatched PID must be a no-op.
        DaemonRegistry::update_runtime_stats_for_pid(t.path(), "h2", std::process::id() + 1, Some(99), 1).unwrap();
        let raw = fs::read_to_string(DaemonRegistry::entry_path_in(t.path(), "h2").unwrap()).unwrap();
        let got = DaemonRegistryEntry::from_json(&raw).unwrap();
        assert_eq!(got.last_heartbeat_ms, 5000);
        assert_eq!(got.rss_bytes, None);
        // Matching PID updates normally.
        DaemonRegistry::update_runtime_stats_for_pid(t.path(), "h2", std::process::id(), Some(2048), 6000).unwrap();
        let raw = fs::read_to_string(DaemonRegistry::entry_path_in(t.path(), "h2").unwrap()).unwrap();
        let got = DaemonRegistryEntry::from_json(&raw).unwrap();
        assert_eq!(got.last_heartbeat_ms, 6000);
        assert_eq!(got.rss_bytes, Some(2048));
    }

    #[cfg(unix)]
    #[test]
    fn mark_abandoned_entry_creates_record_when_json_missing_and_synth_uses_zero_hb() {
        use crate::daemon::supervisor::{acquire_lock, DaemonLockResult};
        let t = crate::secure_fs::short_tempdir();
        let sock = t.path().join("nojson.sock");
        let DaemonLockResult::Acquired(lock) = acquire_lock(t.path(), "nojson", sock).unwrap() else {
            panic!("expected lock");
        };
        // Synthesized lock entry has unknown heartbeat (0), never synthetic now_ms().
        let listed = DaemonRegistry::list_active(t.path());
        let syn = listed.iter().find(|e| e.name == "nojson").expect("synthesized");
        assert_eq!(syn.last_heartbeat_ms, 0);
        assert!(!syn.abandoned);

        // Even with no .json file, mark_abandoned_entry creates one so list_active reports abandoned.
        let rec = lock.record().clone();
        let lock_path = lock.lock_path().to_path_buf();
        DaemonRegistry::mark_abandoned_entry(t.path(), &rec).unwrap();
        let listed = DaemonRegistry::list_active(t.path());
        let ab = listed.iter().find(|e| e.name == "nojson").expect("abandoned");
        assert!(ab.abandoned);
        assert_eq!(ab.pid, std::process::id());
        // Simulate kernel releasing flock on process exit (record remains, lock unheld -> Crashed).
        drop(lock);
        fs::write(&lock_path, rec.to_json()).unwrap();
        assert!(DaemonRegistry::list_active(t.path()).iter().all(|e| e.name != "nojson"));
    }
}
