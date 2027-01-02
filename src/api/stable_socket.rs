//! Stable control-socket path that survives quit and reattach (unix).
//!
//! A shell inherits `BILTERM_SOCKET` once, at spawn, and keeps it for as long as it lives. With a
//! per-process socket (`instances/<pid>.sock`) the value goes stale the moment the UI quits and a
//! new one reattaches the same shells. Instead every UI hands its children a *stable* path,
//! `<runtime>/stable/<id>.sock`, a symlink that the UI re-points at its live `instances/<pid>.sock`
//! when it binds (and removes again when it exits). The set of such paths a UI answers for is its
//! *lineage*:
//!
//! - the **primary** path new shells receive (generated once, then inherited from an adopted keeper
//!   so a chain of quit/reattach cycles keeps one path);
//! - **aliases**: every path earlier UIs handed out, including a pre-upgrade UI's
//!   `instances/<pid>.sock` (derived from the `kept-<pid>` keeper name when no alias file exists).
//!
//! On quit the UI writes `<runtime>/stable/<keeper>.aliases` (0600, one path per line) *before*
//! transferring terminals to the `kept-<pid>` host; the next UI reads and deletes it when it adopts
//! that keeper and links every path to itself. Nothing is signalled and no shell is touched, and a
//! failed adoption leaves the file for the next attempt. Only plain `<name>.sock` names directly
//! inside `<runtime>/stable` or `<runtime>/instances` are accepted from the file, and a path that
//! is already a real (non-symlink) file is never replaced.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Directory (0700) holding the stable symlinks and the per-keeper alias files.
pub const STABLE_DIR: &str = "stable";
/// Upper bound on aliases carried along a chain of reattaches.
const MAX_ALIASES: usize = 32;

#[derive(Default)]
struct State {
    /// Runtime dir the live socket and the lineage links live in.
    runtime: Option<PathBuf>,
    primary: Option<PathBuf>,
    aliases: Vec<PathBuf>,
    /// The live `instances/<pid>.sock` once bound.
    target: Option<PathBuf>,
    /// The primary was inherited from an adopted keeper (do not replace it again).
    inherited: bool,
}

static STATE: Mutex<State> = Mutex::new(State { runtime: None, primary: None, aliases: Vec::new(), target: None, inherited: false });

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// `<runtime>/stable`.
pub fn stable_dir(runtime: &Path) -> PathBuf {
    runtime.join(STABLE_DIR)
}

/// The path new children should receive as `BILTERM_SOCKET`, created on first use. `None` when the
/// private directory cannot be prepared (the caller falls back to the per-process socket).
pub fn announce_primary(runtime: &Path) -> Option<PathBuf> {
    let mut st = state();
    if let Some(p) = &st.primary {
        return Some(p.clone());
    }
    let dir = stable_dir(runtime);
    crate::secure_fs::ensure_private_dir(runtime).ok()?;
    crate::secure_fs::ensure_private_dir(&dir).ok()?;
    let id: String = crate::secure_fs::random_token_hex().ok()?.chars().take(16).collect();
    let p = dir.join(format!("s{id}.sock"));
    st.primary = Some(p.clone());
    st.runtime = Some(runtime.to_path_buf());
    Some(p)
}

/// Every path this process answers for (primary first).
pub fn lineage_paths() -> Vec<PathBuf> {
    let st = state();
    st.primary.iter().chain(st.aliases.iter()).cloned().collect()
}

/// Atomically points `link` at `target`. A real (non-symlink) file at `link` is never replaced.
fn link_to(link: &Path, target: &Path) -> bool {
    use std::os::unix::fs::symlink;
    if let Ok(meta) = std::fs::symlink_metadata(link) {
        if !meta.file_type().is_symlink() {
            return false;
        }
        if std::fs::read_link(link).is_ok_and(|t| t == target) {
            return true;
        }
    }
    let Some(parent) = link.parent() else { return false };
    let tmp = parent.join(format!(".lnk.{}", crate::secure_fs::unique_suffix()));
    if symlink(target, &tmp).is_err() {
        return false;
    }
    if std::fs::rename(&tmp, link).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    true
}

/// The live socket is bound: point every lineage path at it.
pub fn publish(target: &Path) {
    let paths = {
        let mut st = state();
        st.target = Some(target.to_path_buf());
        st.primary.iter().chain(st.aliases.iter()).cloned().collect::<Vec<_>>()
    };
    for p in paths {
        link_to(&p, target);
    }
}

/// The live socket is going away: remove the lineage links that point at it.
pub fn unpublish(target: &Path) {
    let paths = {
        let mut st = state();
        if st.target.as_deref() == Some(target) {
            st.target = None;
        }
        st.primary.iter().chain(st.aliases.iter()).cloned().collect::<Vec<_>>()
    };
    for p in paths {
        if std::fs::read_link(&p).is_ok_and(|t| t == target) {
            let _ = std::fs::remove_file(&p);
        }
    }
}

fn aliases_file(runtime: &Path, keeper: &str) -> Result<PathBuf, String> {
    crate::secure_fs::validate_safe_name(keeper)?;
    Ok(stable_dir(runtime).join(format!("{keeper}.aliases")))
}

/// Accepts only `<runtime>/{stable,instances}/<plain name>.sock`.
fn valid_alias(runtime: &Path, p: &Path) -> bool {
    let (Some(parent), Some(name)) = (p.parent(), p.file_name().and_then(|n| n.to_str())) else { return false };
    (parent == stable_dir(runtime) || parent == super::instance_registry::instances_dir(runtime))
        && name.ends_with(".sock")
        && name.len() > 5
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        && !name.starts_with('.')
}

/// Quit side: records the lineage for the keeper about to receive our terminals. Call before the
/// transfer; [`forget_keeper`] undoes it when the transfer fails.
pub fn record_for_keeper(runtime: &Path, keeper: &str) -> Result<(), String> {
    let file = aliases_file(runtime, keeper)?;
    crate::secure_fs::ensure_private_dir(&stable_dir(runtime)).map_err(|e| e.to_string())?;
    let live_rt = state().runtime.clone().unwrap_or_else(|| runtime.to_path_buf());
    let mut lines: Vec<PathBuf> = lineage_paths();
    lines.push(super::instance_registry::instance_socket_path(&live_rt, std::process::id()));
    lines.dedup();
    let body: String = lines.iter().map(|p| format!("{}\n", p.display())).collect();
    crate::secure_fs::write_private_file(&file, body.as_bytes()).map_err(|e| e.to_string())
}

/// Removes the alias file of a keeper that did not receive our terminals.
pub fn forget_keeper(runtime: &Path, keeper: &str) {
    if let Ok(f) = aliases_file(runtime, keeper) {
        let _ = std::fs::remove_file(f);
    }
}

/// Every socket path the keeper's previous UI handed to its shells: the alias file (read and
/// deleted) plus that UI's own `instances/<pid>.sock` (the pid is part of the `kept-<pid>` name;
/// this is what a pre-upgrade UI exported).
fn keeper_paths(runtime: &Path, live_rt: &Path, keeper: &str) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    if let Ok(file) = aliases_file(runtime, keeper) {
        if let Ok(text) = std::fs::read_to_string(&file) {
            found.extend(text.lines().map(PathBuf::from).filter(|p| valid_alias(live_rt, p)));
        }
        let _ = std::fs::remove_file(&file);
    }
    if let Some(pid) = keeper.strip_prefix(crate::daemon::auto_reattach::KEPT_PREFIX).and_then(|s| s.parse::<u32>().ok()) {
        found.push(super::instance_registry::instance_socket_path(live_rt, pid));
    }
    found
}

/// Reattach side: takes over the socket paths the keeper's previous UI handed to its shells.
/// Returns the paths now answered for. Never fails the adoption.
pub fn adopt_aliases(runtime: &Path, keeper: &str) -> Vec<PathBuf> {
    // Aliases live where our own live socket does; the alias *file* sits in `runtime`.
    let live_rt = state().runtime.clone().unwrap_or_else(|| runtime.to_path_buf());
    let found = keeper_paths(runtime, &live_rt, keeper);
    let target = {
        let mut st = state();
        if !st.inherited && let Some(first) = found.first().filter(|p| p.starts_with(stable_dir(&live_rt))) {
            // Keep the oldest lineage's primary so one path serves every generation of shells.
            if let Some(old) = st.primary.replace(first.clone()) {
                // Nothing but the pristine startup shell (replaced by the adoption) ever got it.
                if old != *first && std::fs::symlink_metadata(&old).is_ok_and(|m| m.file_type().is_symlink()) {
                    let _ = std::fs::remove_file(&old);
                }
            }
            st.inherited = true;
            crate::pty::set_live_socket(st.primary.clone());
        }
        for p in &found {
            if st.primary.as_ref() != Some(p) && !st.aliases.contains(p) && st.aliases.len() < MAX_ALIASES {
                st.aliases.push(p.clone());
            }
        }
        st.target.clone()
    };
    if let Some(t) = target {
        publish(&t);
    }
    found
}

/// Maximum Unix domain socket `sun_path` length (bytes, strict `<`).
const MAX_SOCKET_PATH_BYTES: usize = 103;

/// The constant path a hosted workspace hands its shells: `<runtime>/stable/host-<name>.sock`
/// (`runtime`: the daemon runtime dir, so a test host never touches the user's real link).
pub fn hosted_primary(runtime: &Path, name: &str) -> Result<PathBuf, String> {
    crate::secure_fs::validate_safe_name(name)?;
    let path = stable_dir(runtime).join(format!("host-{name}.sock"));
    if path.as_os_str().len() >= MAX_SOCKET_PATH_BYTES {
        return Err(format!("stable socket path '{}' exceeds {MAX_SOCKET_PATH_BYTES}-byte limit", path.display()));
    }
    Ok(path)
}

/// Stable per-session symlink path: `<runtime>/stable/session-<key>.sock`, where `<key>` is derived
/// safely from `session` (matching `valid_alias` even for arbitrary UTF-8 or long session names).
pub fn session_primary(runtime: &Path, session: &str) -> Result<PathBuf, String> {
    crate::daemon::session_registry::validate_session_name(session)?;
    let key = crate::daemon::session_registry::session_host_name(session, 1)?;
    let slug = key.strip_prefix("s-").and_then(|s| s.strip_suffix("-1")).unwrap_or(&key);
    let path = stable_dir(runtime).join(format!("session-{slug}.sock"));
    if path.as_os_str().len() >= MAX_SOCKET_PATH_BYTES {
        return Err(format!("stable socket path '{}' exceeds {MAX_SOCKET_PATH_BYTES}-byte limit", path.display()));
    }
    Ok(path)
}

/// Atomically points `<runtime>/stable/session-<key>.sock` at `host_socket` (per-session host
/// migration / replacement). Never replaces a real non-symlink file.
pub fn publish_session_socket(runtime: &Path, session: &str, host_socket: &Path) -> Result<PathBuf, String> {
    let link = session_primary(runtime, session)?;
    crate::secure_fs::ensure_private_dir(runtime).map_err(|e| e.to_string())?;
    crate::secure_fs::ensure_private_dir(&stable_dir(runtime)).map_err(|e| e.to_string())?;
    if !link_to(&link, host_socket) {
        return Err(format!("could not point {} at {}", link.display(), host_socket.display()));
    }
    Ok(link)
}

/// Atomically points `<runtime>/stable/host-<host_name>.sock` at `target_socket` without altering
/// this process's own lineage state (used when migrating a shared host to per-session hosts).
pub fn publish_host_alias(runtime: &Path, host_name: &str, target_socket: &Path) -> Result<PathBuf, String> {
    let link = hosted_primary(runtime, host_name)?;
    crate::secure_fs::ensure_private_dir(runtime).map_err(|e| e.to_string())?;
    crate::secure_fs::ensure_private_dir(&stable_dir(runtime)).map_err(|e| e.to_string())?;
    if !link_to(&link, target_socket) {
        return Err(format!("could not point {} at {}", link.display(), target_socket.display()));
    }
    Ok(link)
}

/// Hosted mode (a supervised session host such as `main`): the lineage degenerates to one constant
/// path, a symlink to the host's control socket. It is the primary new shells receive, never
/// replaced by an adopted keeper's, and valid across host restarts because the target is a fixed
/// path. Returns the announced path (`None`: the directory cannot be prepared, no alias then).
pub fn announce_hosted(runtime: &Path, name: &str, host_socket: &Path) -> Option<PathBuf> {
    let primary = hosted_primary(runtime, name).ok()?;
    crate::secure_fs::ensure_private_dir(runtime).ok()?;
    crate::secure_fs::ensure_private_dir(&stable_dir(runtime)).ok()?;
    {
        let mut st = state();
        // Old UIs' paths live in their private runtime dir; validate aliases against it.
        st.runtime = Some(crate::secure_fs::private_runtime_dir().unwrap_or_else(|_| runtime.to_path_buf()));
        st.primary = Some(primary.clone());
        st.inherited = true;
    }
    publish(host_socket);
    crate::pty::set_live_socket(Some(primary.clone()));
    Some(primary)
}

/// Points every path the keeper's previous UI handed out at `target` (a running host's control
/// socket) and consumes the keeper's alias file. Stateless: used by a client that asked a running
/// host to adopt `keeper`. Returns the linked paths.
pub fn link_keeper_aliases(runtime: &Path, keeper: &str, target: &Path) -> Vec<PathBuf> {
    let live_rt = crate::secure_fs::private_runtime_dir().unwrap_or_else(|_| runtime.to_path_buf());
    keeper_paths(runtime, &live_rt, keeper).into_iter().filter(|p| link_to(p, target)).collect()
}

/// Forgets the lineage (a process models a fresh start; tests only).
#[doc(hidden)]
pub fn reset_for_tests() {
    *state() = State::default();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alias_validation_rejects_escapes_and_foreign_dirs() {
        let rt = Path::new("/run/u/bilterm");
        assert!(valid_alias(rt, &rt.join("stable/sab12.sock")));
        assert!(valid_alias(rt, &rt.join("instances/42.sock")));
        assert!(!valid_alias(rt, &rt.join("stable/../x.sock")));
        assert!(!valid_alias(rt, Path::new("/etc/passwd.sock")));
        assert!(!valid_alias(rt, &rt.join("stable/sub/a.sock")));
        assert!(!valid_alias(rt, &rt.join("stable/.hidden.sock")));
        assert!(!valid_alias(rt, &rt.join("stable/a b.sock")));
        assert!(!valid_alias(rt, &rt.join("bilterm.sock")));
    }

    #[test]
    fn hosted_primary_is_a_constant_per_host_name() {
        let rt = Path::new("/run/u/bilterm");
        assert_eq!(hosted_primary(rt, "main").unwrap(), rt.join("stable/host-main.sock"));
        assert!(valid_alias(rt, &hosted_primary(rt, "main").unwrap()));
        assert!(hosted_primary(rt, "../x").is_err());
    }

    #[test]
    fn keeper_paths_take_the_alias_file_and_the_old_ui_socket_and_drop_escapes() {
        let t = crate::secure_fs::short_tempdir();
        let rt = t.path();
        std::fs::create_dir_all(stable_dir(rt)).unwrap();
        let good = stable_dir(rt).join("sabc.sock");
        let body = format!("{}\n/etc/passwd.sock\n{}\n", good.display(), stable_dir(rt).join("../x.sock").display());
        std::fs::write(aliases_file(rt, "kept-42").unwrap(), body).unwrap();
        let got = keeper_paths(rt, rt, "kept-42");
        assert_eq!(got, vec![good, super::super::instance_registry::instance_socket_path(rt, 42)]);
        assert!(!aliases_file(rt, "kept-42").unwrap().exists(), "the alias file is consumed");
    }
}
