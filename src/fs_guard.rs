//! Filesystem questions with a deadline, so a mount that stopped answering (a dead NFS server, a
//! stuck FUSE daemon) cannot freeze the thread that asks.
//!
//! A question runs on a short-lived helper thread and the caller waits [`DEADLINE`] without
//! progress for it. A path that did not answer is remembered by its mount point (from
//! `/proc/self/mountinfo`, which is read without touching the mount). Later questions about that
//! mount are answered at once, and at most one probe per mount is in flight, so stuck threads do
//! not pile up. The memory is cleared when the stuck thread returns, when the mount disappears
//! from the mount table, or when a recheck (with back-off) gets an answer.
//!
//! Where there is no mount table (not Linux), or for a path on the root mount, the asked path
//! itself is remembered instead.

use std::fs::Metadata;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How long a question may go without progress before its mount counts as not responding.
pub const DEADLINE: Duration = Duration::from_millis(250);
/// The longest a question that keeps making progress (a large listing) may take.
const HARD_CAP: Duration = Duration::from_secs(10);
/// Most helper threads that may be waiting on the filesystem at once.
const MAX_IN_FLIGHT: usize = 32;
const FIRST_BACKOFF: Duration = Duration::from_secs(1);
const MAX_BACKOFF: Duration = Duration::from_secs(30);
const MAX_SYMLINKS: usize = 40;

/// The outcome of a guarded filesystem question.
#[derive(Debug)]
pub enum Answer<T> {
    Ready(T),
    /// The filesystem answered with an error.
    Failed(io::Error),
    /// No answer in time.
    Unresponsive,
}

impl<T> Answer<T> {
    pub fn ready(self) -> Option<T> {
        match self {
            Self::Ready(v) => Some(v),
            _ => None,
        }
    }

    pub fn is_unresponsive(&self) -> bool {
        matches!(self, Self::Unresponsive)
    }

    /// As an `io::Result`, with "not responding" as a `TimedOut` error.
    pub fn into_io(self, path: &Path) -> io::Result<T> {
        match self {
            Self::Ready(v) => Ok(v),
            Self::Failed(e) => Err(e),
            Self::Unresponsive => Err(io::Error::new(
                io::ErrorKind::TimedOut,
                not_responding(path),
            )),
        }
    }
}

/// The message shown for a path that did not answer.
pub fn not_responding(path: &Path) -> String {
    format!("{} is not responding", path.display())
}

/// Called before each path the helper is about to touch: the seam tests block in.
type Touch = Arc<dyn Fn(&Path) + Send + Sync>;
/// The current mount points.
type Mounts = Arc<dyn Fn() -> Vec<PathBuf> + Send + Sync>;

struct Dead {
    key: PathBuf,
    /// Symlinks that led into `key`.
    aliases: Vec<PathBuf>,
    /// `key` is a mount point, so its leaving the mount table ends the entry.
    is_mount: bool,
    /// Helper threads still waiting inside `key`.
    in_flight: usize,
    next_recheck: Instant,
    backoff: Duration,
}

#[derive(Default)]
struct State {
    dead: Vec<Dead>,
    in_flight: usize,
}

struct Inner {
    state: Mutex<State>,
    touch: Touch,
    mounts: Mounts,
    deadline: Duration,
}

/// What a helper thread has got to, read by the caller when the deadline passes.
struct Progress {
    at: PathBuf,
    via: Option<PathBuf>,
    last: Instant,
    /// The helper has its answer; it will not look at `abandoned` again.
    done: bool,
    /// Set by the caller when it stops waiting.
    abandoned: Option<PathBuf>,
}

/// The helper thread's handle: paths touched through it are attributed to their mount.
pub struct Probe {
    inner: Arc<Inner>,
    progress: Arc<Mutex<Progress>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn refused() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "not responding")
}

impl Probe {
    /// Records progress: a long listing calls this per entry.
    pub fn tick(&self) {
        lock(&self.progress).last = Instant::now();
    }

    fn at(&self, path: &Path, via: Option<&Path>) -> io::Result<()> {
        {
            let mut p = lock(&self.progress);
            p.at = path.to_path_buf();
            if let Some(via) = via {
                p.via = Some(via.to_path_buf());
            }
            p.last = Instant::now();
        }
        if self.inner.is_dead(path) {
            return Err(refused());
        }
        (self.inner.touch)(path);
        Ok(())
    }

    /// Walks `path` one component at a time, following symlinks, so that the mount it gets stuck
    /// on is known and a mount already known to be dead is not touched. Errors other than
    /// "not responding" are left for the real call to report.
    pub fn enter(&self, path: &Path) -> io::Result<()> {
        let mut todo: Vec<PathBuf> = absolute(path)
            .components()
            .rev()
            .map(|c| PathBuf::from(c.as_os_str()))
            .collect();
        let mut done = PathBuf::new();
        let mut via: Option<PathBuf> = None;
        let mut links = 0;
        while let Some(part) = todo.pop() {
            match part.components().next() {
                Some(Component::CurDir) | None => continue,
                Some(Component::ParentDir) => {
                    done.pop();
                    continue;
                }
                Some(Component::RootDir | Component::Prefix(_)) => {
                    done.push(&part);
                    continue;
                }
                Some(Component::Normal(_)) => done.push(&part),
            }
            self.at(&done, via.as_deref())?;
            let Ok(meta) = std::fs::symlink_metadata(&done) else {
                return Ok(());
            };
            if meta.file_type().is_symlink() {
                links += 1;
                let Ok(target) = std::fs::read_link(&done) else {
                    return Ok(());
                };
                if links > MAX_SYMLINKS {
                    return Ok(());
                }
                via = Some(done.clone());
                done.pop();
                todo.extend(
                    target
                        .components()
                        .rev()
                        .map(|c| PathBuf::from(c.as_os_str())),
                );
            }
        }
        self.at(&done, via.as_deref())
    }
}

fn absolute(path: &Path) -> PathBuf {
    if path.is_absolute() {
        return path.to_path_buf();
    }
    std::env::current_dir().map_or_else(|_| path.to_path_buf(), |cwd| cwd.join(path))
}

/// The mount points in a `mountinfo` table (field 5, with its octal escapes).
pub fn parse_mountinfo(table: &str) -> Vec<PathBuf> {
    table
        .lines()
        .filter_map(|l| l.split(' ').nth(4))
        .map(unescape)
        .collect()
}

fn unescape(field: &str) -> PathBuf {
    let bytes = field.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let octal = (bytes[i] == b'\\')
            .then(|| {
                field
                    .get(i + 1..i + 4)
                    .and_then(|o| u8::from_str_radix(o, 8).ok())
            })
            .flatten();
        match octal {
            Some(b) => {
                out.push(b);
                i += 4;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        PathBuf::from(std::ffi::OsString::from_vec(out))
    }
    #[cfg(not(unix))]
    {
        PathBuf::from(String::from_utf8_lossy(&out).into_owned())
    }
}

fn system_mounts() -> Vec<PathBuf> {
    std::fs::read_to_string("/proc/self/mountinfo")
        .map(|t| parse_mountinfo(&t))
        .unwrap_or_default()
}

/// The deepest mount point holding `path`, other than the root.
fn mount_of(path: &Path, mounts: &[PathBuf]) -> Option<PathBuf> {
    mounts
        .iter()
        .filter(|m| m.parent().is_some() && path.starts_with(m))
        .max_by_key(|m| m.components().count())
        .cloned()
}

impl Inner {
    fn find(dead: &[Dead], path: &Path) -> Option<usize> {
        dead.iter()
            .position(|d| path.starts_with(&d.key) || d.aliases.iter().any(|a| path.starts_with(a)))
    }

    /// Whether `path` is inside something remembered as not responding.
    fn is_dead(self: &Arc<Self>, path: &Path) -> bool {
        let mut state = lock(&self.state);
        let Some(i) = Self::find(&state.dead, path) else {
            return false;
        };
        if state.dead[i].is_mount && !(self.mounts)().contains(&state.dead[i].key) {
            state.dead.remove(i);
            return false;
        }
        let now = Instant::now();
        let idle = state.dead[i].in_flight == 0 && state.in_flight < MAX_IN_FLIGHT;
        if idle && now >= state.dead[i].next_recheck {
            let entry = &mut state.dead[i];
            entry.in_flight = 1;
            entry.backoff = (entry.backoff * 2).min(MAX_BACKOFF);
            entry.next_recheck = now + entry.backoff;
            let key = entry.key.clone();
            state.in_flight += 1;
            drop(state);
            self.recheck(key);
        }
        true
    }

    /// One background probe of a remembered key; an answer forgets it.
    fn recheck(self: &Arc<Self>, key: PathBuf) {
        let (inner, probed) = (self.clone(), key.clone());
        let spawned = std::thread::Builder::new()
            .name("fs-recheck".into())
            .spawn(move || {
                (inner.touch)(&probed);
                let _ = std::fs::symlink_metadata(&probed);
                let mut state = lock(&inner.state);
                state.in_flight = state.in_flight.saturating_sub(1);
                state.dead.retain(|d| d.key != probed);
            });
        if spawned.is_err() {
            let mut state = lock(&self.state);
            state.in_flight = state.in_flight.saturating_sub(1);
            if let Some(d) = state.dead.iter_mut().find(|d| d.key == key) {
                d.in_flight = 0;
            }
        }
    }

    /// Remembers where the helper is stuck and returns the key.
    fn mark(&self, asked: &Path, at: &Path, via: Option<PathBuf>) -> PathBuf {
        let mount = mount_of(at, &(self.mounts)());
        let is_mount = mount.is_some();
        let key = mount.unwrap_or_else(|| {
            if at.as_os_str().is_empty() {
                asked.to_path_buf()
            } else {
                at.to_path_buf()
            }
        });
        let mut state = lock(&self.state);
        let i = match state.dead.iter().position(|d| d.key == key) {
            Some(i) => i,
            None => {
                state.dead.push(Dead {
                    key: key.clone(),
                    aliases: Vec::new(),
                    is_mount,
                    in_flight: 0,
                    next_recheck: Instant::now() + FIRST_BACKOFF,
                    backoff: FIRST_BACKOFF,
                });
                state.dead.len() - 1
            }
        };
        if let Some(via) = via.filter(|v| !state.dead[i].aliases.contains(v)) {
            state.dead[i].aliases.push(via);
        }
        key
    }
}

/// A memory of unresponsive mounts and the way to ask questions without hanging.
#[derive(Clone)]
pub struct Guard {
    inner: Arc<Inner>,
}

impl Guard {
    pub fn new(touch: Touch, mounts: Mounts, deadline: Duration) -> Self {
        Self {
            inner: Arc::new(Inner {
                state: Mutex::default(),
                touch,
                mounts,
                deadline,
            }),
        }
    }

    /// Runs `question` about `path` on a helper thread.
    pub fn run<T, F>(&self, path: &Path, question: F) -> Answer<T>
    where
        T: Send + 'static,
        F: FnOnce(&Probe) -> io::Result<T> + Send + 'static,
    {
        let asked = absolute(path);
        if self.inner.is_dead(&asked) {
            return Answer::Unresponsive;
        }
        {
            let mut state = lock(&self.inner.state);
            if state.in_flight >= MAX_IN_FLIGHT {
                return Answer::Unresponsive;
            }
            state.in_flight += 1;
        }
        let progress = Arc::new(Mutex::new(Progress {
            at: PathBuf::new(),
            via: None,
            last: Instant::now(),
            done: false,
            abandoned: None,
        }));
        let probe = Probe {
            inner: self.inner.clone(),
            progress: progress.clone(),
        };
        let (tx, rx) = sync_channel(1);
        let target = asked.clone();
        let spawned = std::thread::Builder::new()
            .name("fs-guard".into())
            .spawn(move || {
                let answer = probe.enter(&target).and_then(|()| question(&probe));
                let abandoned = {
                    let mut p = lock(&probe.progress);
                    p.done = true;
                    p.abandoned.take()
                };
                let mut state = lock(&probe.inner.state);
                state.in_flight = state.in_flight.saturating_sub(1);
                // It came back after all: the mount answers again.
                if let Some(key) = abandoned {
                    state.dead.retain(|d| d.key != key);
                }
                drop(state);
                let _ = tx.send(answer);
            });
        if let Err(e) = spawned {
            lock(&self.inner.state).in_flight -= 1;
            return Answer::Failed(e);
        }
        let started = Instant::now();
        let mut wait = self.inner.deadline;
        loop {
            match rx.recv_timeout(wait) {
                Ok(Ok(v)) => return Answer::Ready(v),
                // Refused by the dead memory, not an answer from the filesystem.
                Ok(Err(e)) if e.kind() == io::ErrorKind::TimedOut => return Answer::Unresponsive,
                Ok(Err(e)) => return Answer::Failed(e),
                Err(RecvTimeoutError::Disconnected) => {
                    return Answer::Failed(io::Error::other("probe failed"));
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            let mut p = lock(&progress);
            if p.done {
                // Finished just now: take the answer rather than remember a mount that answered.
                wait = self.inner.deadline;
                continue;
            }
            let idle = p.last.elapsed();
            if idle < self.inner.deadline && started.elapsed() < HARD_CAP {
                wait = self.inner.deadline - idle;
                continue;
            }
            // Held across `mark` so the helper cannot finish unnoticed in between.
            let key = self.inner.mark(&asked, &p.at, p.via.clone());
            if let Some(d) = lock(&self.inner.state)
                .dead
                .iter_mut()
                .find(|d| d.key == key)
            {
                d.in_flight += 1;
            }
            p.abandoned = Some(key);
            return Answer::Unresponsive;
        }
    }

    pub fn metadata(&self, path: &Path) -> Answer<Metadata> {
        let p = path.to_path_buf();
        self.run(path, move |_| std::fs::metadata(p))
    }

    /// Helper threads currently waiting on the filesystem.
    pub fn in_flight(&self) -> usize {
        lock(&self.inner.state).in_flight
    }
}

fn global() -> &'static Guard {
    static GLOBAL: LazyLock<Guard> = LazyLock::new(|| {
        #[cfg(test)]
        let touch: Touch = Arc::new(testing::touch);
        #[cfg(not(test))]
        let touch: Touch = Arc::new(|_| {});
        Guard::new(touch, Arc::new(system_mounts), DEADLINE)
    });
    &GLOBAL
}

/// [`Guard::run`] on the process-wide guard.
pub fn run<T, F>(path: &Path, question: F) -> Answer<T>
where
    T: Send + 'static,
    F: FnOnce(&Probe) -> io::Result<T> + Send + 'static,
{
    global().run(path, question)
}

pub fn metadata(path: &Path) -> Answer<Metadata> {
    global().metadata(path)
}

/// `Path::is_dir` that says `false` rather than wait.
pub fn is_dir(path: &Path) -> bool {
    metadata(path).ready().is_some_and(|m| m.is_dir())
}

/// `Path::is_file` that says `false` rather than wait.
pub fn is_file(path: &Path) -> bool {
    metadata(path).ready().is_some_and(|m| m.is_file())
}

/// Whether `path` is a directory, or cannot be told because it does not answer: for callers that
/// hand it on to [`crate::pty::PtySession::spawn`], which copes with that itself.
pub fn may_be_dir(path: &Path) -> bool {
    match metadata(path) {
        Answer::Ready(m) => m.is_dir(),
        Answer::Unresponsive => true,
        Answer::Failed(_) => false,
    }
}

/// Whether `path` exists, or cannot be told because it does not answer.
pub fn may_exist(path: &Path) -> bool {
    !matches!(metadata(path), Answer::Failed(_))
}

/// Whether `path` is on something that is not answering.
pub fn is_unresponsive(path: &Path) -> bool {
    metadata(path).is_unresponsive()
}

pub fn canonicalize(path: &Path) -> Answer<PathBuf> {
    let p = path.to_path_buf();
    run(path, move |_| std::fs::canonicalize(p))
}

/// `canonicalize`, keeping `path` as given when that fails or does not answer.
pub fn canonical_or_same(path: &Path) -> PathBuf {
    canonicalize(path)
        .ready()
        .unwrap_or_else(|| path.to_path_buf())
}

pub fn read(path: &Path) -> Answer<Vec<u8>> {
    let p = path.to_path_buf();
    run(path, move |_| std::fs::read(p))
}

pub fn read_to_string(path: &Path) -> Answer<String> {
    let p = path.to_path_buf();
    run(path, move |_| std::fs::read_to_string(p))
}

/// One entry of [`read_dir`].
#[derive(Debug, Clone)]
pub struct Entry {
    pub name: std::ffi::OsString,
    pub path: PathBuf,
    /// The entry itself is a directory (symlinks are not followed).
    pub is_dir: bool,
    /// The entry itself is a regular file.
    pub is_file: bool,
    pub is_symlink: bool,
}

impl Entry {
    /// Like `Path::is_dir` on the entry: follows a symlink, guarded.
    pub fn leads_to_dir(&self) -> bool {
        self.is_dir || (self.is_symlink && is_dir(&self.path))
    }

    /// Like `Path::is_file` on the entry.
    pub fn leads_to_file(&self) -> bool {
        self.is_file || (self.is_symlink && is_file(&self.path))
    }
}

/// The entries of a directory, without following any symlink among them.
pub fn read_dir(path: &Path) -> Answer<Vec<Entry>> {
    let p = path.to_path_buf();
    run(path, move |probe| {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(p)?.flatten() {
            probe.tick();
            let kind = entry.file_type().ok();
            out.push(Entry {
                name: entry.file_name(),
                path: entry.path(),
                is_dir: kind.is_some_and(|k| k.is_dir()),
                is_file: kind.is_some_and(|k| k.is_file()),
                is_symlink: kind.is_some_and(|k| k.is_symlink()),
            });
        }
        Ok(out)
    })
}

/// Makes the process-wide guard of this test binary hang under a chosen directory.
#[cfg(test)]
pub(crate) mod testing {
    use std::path::{Path, PathBuf};
    use std::sync::{Condvar, Mutex, PoisonError};

    static HUNG: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
    static RELEASED: Condvar = Condvar::new();

    pub(super) fn touch(path: &Path) {
        let mut hung = HUNG.lock().unwrap_or_else(PoisonError::into_inner);
        while hung.iter().any(|h| path.starts_with(h)) {
            hung = RELEASED.wait(hung).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Everything at and below `path` stops answering until the value is dropped.
    pub(crate) struct Hang(PathBuf);

    pub(crate) fn hang(path: &Path) -> Hang {
        HUNG.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(path.to_path_buf());
        Hang(path.to_path_buf())
    }

    impl Drop for Hang {
        fn drop(&mut self) {
            HUNG.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .retain(|h| h != &self.0);
            RELEASED.notify_all();
        }
    }
}

#[cfg(test)]
#[path = "fs_guard_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "fs_guard_sites_tests.rs"]
mod sites_tests;
