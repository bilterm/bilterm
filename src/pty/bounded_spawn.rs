//! Starting a child without ever waiting on a dead filesystem.
//!
//! The parent of a spawn waits for the child to reach `exec`, and the child changes into its
//! working directory first; `portable-pty` also stats the directory and searches `PATH` before
//! that. So the whole of it runs on a helper thread, unchanged: program, arguments, `argv[0]`,
//! session and controlling terminal and the reported directory are what they were. (Changing
//! directory after `exec` instead would need a wrapper program between bilterm and the shell.)
//!
//! The directory is asked about first ([`crate::fs_guard`]). If it answers then but the mount
//! dies before the child's `chdir`, the caller stops waiting, starts another child in the home
//! directory, and the late child is killed when it finally arrives.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant};

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde::{Deserialize, Serialize};

use super::PtyConfig;
use crate::error::{BiltermError, Result};
use crate::fs_guard;

/// The longest a spawn is waited for when nothing it names looks unresponsive.
const SPAWN_CAP: Duration = Duration::from_secs(10);

/// A working directory that did not answer, and what was used instead.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CwdFallback {
    pub wanted: PathBuf,
    pub used: PathBuf,
    /// `used` is the home directory.
    pub is_home: bool,
}

type Spawned = (Box<dyn MasterPty + Send>, Box<dyn Child + Send + Sync>);

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

/// Home, or the root (the temporary directory on Windows) when home does not answer either.
fn fallback_for(wanted: &Path) -> CwdFallback {
    let home = home().filter(|h| fs_guard::is_dir(h));
    let is_home = home.is_some();
    let used = home.unwrap_or_else(|| {
        if cfg!(windows) {
            std::env::temp_dir()
        } else {
            PathBuf::from("/")
        }
    });
    CwdFallback {
        wanted: wanted.to_path_buf(),
        used: fs_guard::canonical_or_same(&used),
        is_home,
    }
}

/// The directory the child should start in, and the fallback if that is not the wanted one.
fn choose_cwd(config: &PtyConfig) -> (Option<PathBuf>, Option<CwdFallback>) {
    // Without one, `portable-pty` uses the home directory.
    let Some(wanted) = config.cwd.clone().or_else(home) else {
        return (None, None);
    };
    if fs_guard::is_unresponsive(&wanted) {
        let fallback = fallback_for(&wanted);
        return (Some(fallback.used.clone()), Some(fallback));
    }
    (config.cwd.clone(), None)
}

fn command(config: &PtyConfig, cwd: Option<&Path>) -> CommandBuilder {
    let mut cmd = CommandBuilder::new(&config.program);
    for arg in &config.args {
        cmd.arg(arg);
    }
    for (k, v) in &config.env {
        cmd.env(k, v);
    }
    if let Some(cwd) = cwd {
        cmd.cwd(cwd);
    }
    cmd
}

/// Runs `work` on a thread and waits while `still_well` holds, at most `cap`. When the wait is
/// given up, `late` disposes of whatever `work` produces afterwards.
fn abandonable<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    mut still_well: impl FnMut() -> bool,
    late: impl FnOnce(T) + Send + 'static,
    slice: Duration,
    cap: Duration,
) -> std::io::Result<Option<T>> {
    // A rendezvous channel: a send succeeds only if the value was actually taken.
    let (tx, rx) = sync_channel(0);
    std::thread::Builder::new()
        .name("pty-spawn".into())
        .spawn(move || {
            if let Err(unwanted) = tx.send(work()) {
                late(unwanted.0);
            }
        })?;
    let started = Instant::now();
    loop {
        match rx.recv_timeout(slice) {
            Ok(value) => return Ok(Some(value)),
            Err(RecvTimeoutError::Disconnected) => {
                return Err(std::io::Error::other("spawn thread failed"));
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        if started.elapsed() >= cap || !still_well() {
            return Ok(None);
        }
    }
}

/// `None` when the child did not start in time.
fn attempt(config: &PtyConfig, size: PtySize, cwd: Option<PathBuf>) -> Result<Option<Spawned>> {
    let pair = native_pty_system()
        .openpty(size)
        .map_err(|e| BiltermError::Pty(format!("openpty failed: {e}")))?;
    let cmd = command(config, cwd.as_deref());
    let slave = pair.slave;
    let program = PathBuf::from(&config.program);
    let suspects: Vec<PathBuf> = cwd
        .into_iter()
        .chain(program.is_absolute().then_some(program))
        .collect();
    let spawned = abandonable(
        move || {
            let child = slave.spawn_command(cmd);
            drop(slave);
            child
        },
        move || !suspects.iter().any(|p| fs_guard::is_unresponsive(p)),
        |child| {
            if let Ok(mut child) = child {
                let _ = child.kill();
                let _ = child.wait();
            }
        },
        fs_guard::DEADLINE,
        SPAWN_CAP,
    )
    .map_err(BiltermError::Io)?;
    match spawned {
        Some(Ok(child)) => Ok(Some((pair.master, child))),
        Some(Err(e)) => Err(BiltermError::Pty(format!("spawn_command failed: {e}"))),
        None => Ok(None),
    }
}

/// The PTY master, the child, and the fallback taken if the wanted directory did not answer.
type Started = (Box<dyn MasterPty + Send>, Box<dyn Child + Send + Sync>, Option<CwdFallback>);

/// Opens a PTY of `size` and starts the program of `config` on it.
pub(super) fn spawn(
    config: &PtyConfig,
    size: PtySize,
) -> Result<Started> {
    let (cwd, mut fallback) = choose_cwd(config);
    let mut spawned = attempt(config, size, cwd.clone())?;
    if spawned.is_none()
        && fallback.is_none()
        && let Some(wanted) = cwd.filter(|d| fs_guard::is_unresponsive(d))
    {
        let next = fallback_for(&wanted);
        spawned = attempt(config, size, Some(next.used.clone()))?;
        fallback = Some(next);
    }
    let Some((master, child)) = spawned else {
        return Err(BiltermError::Pty(format!(
            "{} did not start: the filesystem is not responding",
            config.program
        )));
    };
    Ok((master, child, fallback))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    const SLICE: Duration = Duration::from_millis(20);

    #[test]
    fn a_spawn_that_stops_responding_is_abandoned_and_its_late_result_disposed_of() {
        let (release, blocked) = channel::<()>();
        let (disposed_tx, disposed) = channel();
        let got = abandonable(
            move || {
                let _ = blocked.recv();
                7
            },
            || false,
            move |v| disposed_tx.send(v).unwrap(),
            SLICE,
            Duration::from_secs(5),
        );
        assert_eq!(got.unwrap(), None);
        drop(release);
        assert_eq!(disposed.recv_timeout(Duration::from_secs(5)), Ok(7));
    }

    #[test]
    fn a_slow_but_healthy_spawn_is_waited_for() {
        let got = abandonable(
            || {
                std::thread::sleep(SLICE * 4);
                1
            },
            || true,
            |_| panic!("not late"),
            SLICE,
            Duration::from_secs(5),
        );
        assert_eq!(got.unwrap(), Some(1));
    }
}
