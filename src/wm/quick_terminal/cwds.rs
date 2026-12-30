//! Session CWD collection, dedup, git-root expansion, and ranking (`QT2`).
//!
//! Runs off the render path when opening the directory picker, running `:quake cwds`, or handling
//! `quick.cwds` RPC. Paths are sanitized with `sanitize_display` before leaving this module.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::pane::{CompositePane, CwdSource, PaneId};
use crate::vt::sanitize_display;
use crate::wm::WindowManager;
use crate::wm::quick_terminal::QuickTerminal;
use crate::wm::registry::remote::transport_of;
use crate::wm::registry::types::Transport;

/// Depth cap when walking ancestor directories for `.git`.
const GIT_ROOT_MAX_DEPTH: usize = 32;
/// Minimum interval between `lsof` probes per pane on macOS.
const LSOF_COOLDOWN: Duration = Duration::from_secs(5);
const DISPLAY_CAP: usize = 256;

/// One ranked working-directory candidate collected from a session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CwdEntry {
    pub path: PathBuf,
    pub display: String,
    pub source: CwdSource,
    pub windows: Vec<PaneId>,
    pub window_refs: Vec<String>,
    pub session: String,
    pub local: bool,
    pub is_git_root: bool,
    pub last_focus_seq: u64,
    pub focused: bool,
}

#[derive(Clone)]
struct RawSample {
    path: PathBuf,
    display: String,
    canonical: PathBuf,
    source: CwdSource,
    pane_id: Option<PaneId>,
    window_ref: String,
    session: String,
    local: bool,
    last_focus_seq: u64,
    focused: bool,
}

type LsofCache = Mutex<HashMap<PaneId, (Instant, Option<PathBuf>)>>;

#[allow(dead_code)]
fn lsof_cached_cwd(pane_id: PaneId, pid: u32) -> Option<PathBuf> {
    static CACHE: OnceLock<LsofCache> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let now = Instant::now();
    if let Ok(guard) = cache.lock()
        && let Some((ts, cached)) = guard.get(&pane_id)
        && now.duration_since(*ts) < LSOF_COOLDOWN
    {
        return cached.clone();
    }
    let probed = crate::wm::session_find::probe::probe_cwd(pid);
    if let Ok(mut guard) = cache.lock() {
        guard.insert(pane_id, (now, probed.clone()));
    }
    probed
}

/// Walks up at most [`GIT_ROOT_MAX_DEPTH`] ancestor directories looking for `.git` without spawning git.
pub fn git_repo_root(start: &Path) -> Option<PathBuf> {
    let asked = start.to_path_buf();
    crate::fs_guard::run(start, move |_| Ok(walk_to_git_root(&asked))).ready().flatten()
}

fn walk_to_git_root(start: &Path) -> Option<PathBuf> {
    let mut cur = if start.is_file() { start.parent()? } else { start };
    for _ in 0..=GIT_ROOT_MAX_DEPTH {
        if cur.join(".git").exists() {
            return Some(cur.to_path_buf());
        }
        cur = cur.parent()?;
    }
    None
}

fn clean_display(raw: &str) -> String {
    sanitize_display(raw, DISPLAY_CAP)
}

fn canonical_key(path: &Path) -> PathBuf {
    crate::fs_guard::canonical_or_same(path)
}

struct PaneSampleCtx<'a> {
    session: &'a str,
    slot: usize,
    active_session: bool,
    focus_seq: u64,
    focused: bool,
}

fn sample_pane(wm: &WindowManager, id: PaneId, pane: &CompositePane, ctx: PaneSampleCtx<'_>) -> RawSample {
    let PaneSampleCtx { session, slot, active_session, focus_seq, focused } = ctx;
    let window_ref = format!("w{slot}:p{id}");
    let remote_info = if active_session { Some(transport_of(wm, id)) } else { None };
    let is_remote = pane.remote_target().is_some()
        || remote_info.as_ref().is_some_and(|i| i.transport != Transport::Local);

    if is_remote {
        let host = pane
            .remote_target()
            .and_then(|t| t.split('/').next())
            .map(str::to_string)
            .or_else(|| remote_info.as_ref().and_then(|i| i.host.clone()))
            .unwrap_or_else(|| "remote".to_string());
        let (path, source) = if let Some(osc7) = pane.vt().reported_cwd() {
            (osc7.to_path_buf(), CwdSource::Osc7)
        } else if let Some(tracked) = pane.tracked_cwd() {
            (tracked.to_path_buf(), CwdSource::Tracked)
        } else {
            (PathBuf::from("~"), CwdSource::Spawn)
        };
        let display = clean_display(&format!("{host}:{}", path.to_string_lossy()));
        let canonical = PathBuf::from(&display);
        return RawSample {
            path,
            display,
            canonical,
            source,
            pane_id: Some(id),
            window_ref,
            session: session.to_string(),
            local: false,
            last_focus_seq: focus_seq,
            focused,
        };
    }

    let (path, source) = if let Some(ed) = pane.editor()
        && !ed.cwd.as_os_str().is_empty()
    {
        (ed.cwd.clone(), CwdSource::Tracked)
    } else {
        let (mut p, mut src) = pane.resolve_cwd_with_source();
        if src != CwdSource::Osc7
            && cfg!(target_os = "macos")
            && let Some(pid) = pane.child_pid()
            && let Some(lsof_path) = lsof_cached_cwd(id, pid)
        {
            p = lsof_path;
            src = CwdSource::Lsof;
        }
        (p, src)
    };
    let display = clean_display(&path.to_string_lossy());
    let canonical = canonical_key(&path);
    RawSample {
        path,
        display,
        canonical,
        source,
        pane_id: Some(id),
        window_ref,
        session: session.to_string(),
        local: true,
        last_focus_seq: focus_seq,
        focused,
    }
}

fn sample_quick_terminal(qt: &QuickTerminal, session: &str, focus_seq: u64, out: &mut Vec<RawSample>) {
    let (path, source) = if qt.spawned {
        qt.pane.resolve_cwd_with_source()
    } else if let Some(cwd) = &qt.spawn_cwd {
        (cwd.clone(), CwdSource::Spawn)
    } else if let Some(tracked) = qt.pane.tracked_cwd() {
        (tracked.to_path_buf(), CwdSource::Tracked)
    } else {
        return;
    };
    let display = clean_display(&path.to_string_lossy());
    let canonical = canonical_key(&path);
    out.push(RawSample {
        path,
        display,
        canonical,
        source,
        pane_id: None,
        window_ref: "qt".to_string(),
        session: session.to_string(),
        local: true,
        last_focus_seq: focus_seq,
        focused: false,
    });
}

fn collect_samples(wm: &WindowManager, session: Option<&str>) -> Vec<RawSample> {
    let mut samples = Vec::new();
    let active_name = wm.config.history_session.clone();
    let want_active = session.is_none_or(|s| s == active_name);

    if want_active {
        let mut z_rank: HashMap<PaneId, u64> = HashMap::new();
        for (idx, id) in wm.z_stack.order().iter().enumerate() {
            z_rank.insert(*id, 1_000_000_000u64 + idx as u64 + 1);
        }
        let ordered = wm.ordered_pane_ids();
        let focused_id = wm.active_pane_id();
        for (idx, id) in ordered.into_iter().enumerate() {
            let Some(pane) = wm.panes.get(&id) else { continue };
            let is_focused = id == focused_id;
            let seq = if is_focused {
                u64::MAX
            } else {
                z_rank.get(&id).copied().unwrap_or(1_000_000_000)
            };
            samples.push(sample_pane(
                wm,
                id,
                pane,
                PaneSampleCtx { session: &active_name, slot: idx + 1, active_session: true, focus_seq: seq, focused: is_focused },
            ));
        }
        sample_quick_terminal(&wm.quick_terminal, &active_name, 999_999_999, &mut samples);
    }

    for (bg_name, bg) in &wm.window_manage.background_sessions {
        if session.is_some_and(|want| want != bg_name) {
            continue;
        }
        let mut order: Vec<PaneId> = bg
            .window_order
            .iter()
            .copied()
            .filter(|id| bg.panes.contains_key(id))
            .collect();
        for id in bg.panes.keys() {
            if !order.contains(id) {
                order.push(*id);
            }
        }
        for (idx, id) in order.into_iter().enumerate() {
            let Some(pane) = bg.panes.get(&id) else { continue };
            samples.push(sample_pane(
                wm,
                id,
                pane,
                PaneSampleCtx { session: bg_name, slot: idx + 1, active_session: false, focus_seq: bg.parked_seq, focused: false },
            ));
        }
        if let Some(qt) = &bg.quick_terminal {
            sample_quick_terminal(qt, bg_name, bg.parked_seq, &mut samples);
        }
    }
    samples
}

fn push_ref(entry: &mut CwdEntry, pane_id: Option<PaneId>, wref: &str) {
    if let Some(id) = pane_id
        && !entry.windows.contains(&id)
    {
        entry.windows.push(id);
    }
    if !entry.window_refs.iter().any(|r| r == wref) {
        entry.window_refs.push(wref.to_string());
    }
}

impl WindowManager {
    /// Collects, deduplicates, expands git repository roots, and ranks candidate CWDs (`QT2`).
    pub fn session_cwds(&self, session: Option<&str>) -> Vec<CwdEntry> {
        let samples = collect_samples(self, session);
        let mut map: BTreeMap<(bool, PathBuf), CwdEntry> = BTreeMap::new();

        for s in samples {
            let key = (s.local, s.canonical.clone());
            match map.get_mut(&key) {
                Some(existing) => {
                    push_ref(existing, s.pane_id, &s.window_ref);
                    if s.source < existing.source {
                        existing.source = s.source;
                    }
                    existing.focused |= s.focused;
                    if s.last_focus_seq > existing.last_focus_seq {
                        existing.last_focus_seq = s.last_focus_seq;
                        existing.session = s.session;
                    }
                    existing.is_git_root = false;
                }
                None => {
                    let mut windows = Vec::new();
                    if let Some(id) = s.pane_id {
                        windows.push(id);
                    }
                    map.insert(
                        key,
                        CwdEntry {
                            path: s.path,
                            display: s.display,
                            source: s.source,
                            windows,
                            window_refs: vec![s.window_ref],
                            session: s.session,
                            local: s.local,
                            is_git_root: false,
                            last_focus_seq: s.last_focus_seq,
                            focused: s.focused,
                        },
                    );
                }
            }
        }

        // DECISION 3 (default on): add each local entry's git repo root as a secondary entry when it differs.
        let direct_entries: Vec<CwdEntry> = map.values().cloned().collect();
        for entry in direct_entries {
            if !entry.local {
                continue;
            }
            let Some(root) = git_repo_root(&entry.path) else { continue };
            let root_canon = canonical_key(&root);
            if root_canon == canonical_key(&entry.path) {
                continue;
            }
            let key = (true, root_canon);
            match map.get_mut(&key) {
                Some(existing) => {
                    for id in &entry.windows {
                        if !existing.windows.contains(id) {
                            existing.windows.push(*id);
                        }
                    }
                    for wref in &entry.window_refs {
                        if !existing.window_refs.iter().any(|r| r == wref) {
                            existing.window_refs.push(wref.clone());
                        }
                    }
                }
                None => {
                    let display = clean_display(&root.to_string_lossy());
                    map.insert(
                        key,
                        CwdEntry {
                            path: root,
                            display,
                            source: entry.source,
                            windows: entry.windows.clone(),
                            window_refs: entry.window_refs.clone(),
                            session: entry.session.clone(),
                            local: true,
                            is_git_root: true,
                            last_focus_seq: entry.last_focus_seq,
                            focused: false,
                        },
                    );
                }
            }
        }

        let mut out: Vec<CwdEntry> = map.into_values().collect();
        out.sort_by(|a, b| {
            b.focused
                .cmp(&a.focused)
                .then_with(|| a.is_git_root.cmp(&b.is_git_root))
                .then_with(|| b.last_focus_seq.cmp(&a.last_focus_seq))
                .then_with(|| b.windows.len().cmp(&a.windows.len()))
                .then_with(|| a.display.cmp(&b.display))
        });
        out
    }
}
