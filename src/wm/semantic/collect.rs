//! Facts collector: builds [`Facts`] from live, parked, and daemon panes. Reads only titles,
//! the session name, the working directory, the foreground program names, Director/ToolRegistry
//! metadata and the typed command; never screen text. A secret-looking command line
//! (`pane::redact::classify`) is dropped entirely, so it can neither match nor be echoed.
//! Every string is `sanitize_display`-ed and capped.

use super::op::SemOptions;
use super::{Facts, MAX_TARGETS};
use crate::pane::redact::classify;
use crate::pane::{CompositePane, PaneId};
use crate::vt::sanitize_display;
use crate::wm::WindowManager;
use crate::wm::coordinates::CoordDisplayStyle;
use crate::wm::pane_names::{KindSignals, detect_agent, head_word};
use std::collections::BTreeMap;
use std::path::Path;

/// Cap on any one fact string.
const FIELD_CAP: usize = 64;
/// Path segments and command words kept per target.
const LIST_CAP: usize = 12;

/// Raw inputs for one target (pure, so tests need no PTY).
#[derive(Default)]
pub struct RawFacts<'a> {
    pub id: PaneId,
    pub title: &'a str,
    pub session: &'a str,
    pub origin: &'a str,
    pub cwd: Option<&'a Path>,
    /// The command the user typed, if any.
    pub running: Option<&'a str>,
    /// Foreground program names (already program names, not command lines).
    pub foreground: &'a [String],
    pub profiles: &'a [String],
    /// User alias (`:alias`), already validated; empty or absent when unset.
    pub alias: Option<&'a str>,
    pub tool_id: Option<&'a str>,
    pub state: Option<&'a str>,
    pub blocker_kind: Option<&'a str>,
    pub daemon: Option<&'a str>,
}

/// Metadata preserved alongside [`Facts`] for result enrichment and focus/navigation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemTargetMeta {
    pub origin: String,
    pub session: String,
    pub pane: Option<PaneId>,
    pub daemon: Option<String>,
    pub coords: Option<String>,
}

fn clean(s: &str) -> String {
    sanitize_display(s, FIELD_CAP)
}

/// Deterministic target id for active (`namespace = 0`), parked (`namespace = 1`), and daemon
/// (`namespace = 2`) targets using FNV-1a over `session`.
pub fn synthetic_target_id(namespace: u64, session: &str, pane: PaneId) -> u64 {
    if namespace == 0 {
        return pane as u64;
    }
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in session.as_bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    (namespace << 40) | ((hash & 0xFFFFF) << 20) | (pane as u64 & 0xFFFFF)
}

fn unique_target_id(mut id: u64, namespace: u64, meta: &BTreeMap<u64, SemTargetMeta>) -> u64 {
    while meta.contains_key(&id) {
        let low = id & 0xFFFFF;
        let mid = ((id >> 20) + 1) & 0xFFFFF;
        id = (namespace << 40) | (mid << 20) | low;
    }
    id
}

/// One target's facts. Tags stay empty (reserved).
pub fn facts_from(raw: &RawFacts<'_>) -> Facts {
    let running = raw
        .running
        .map(str::trim)
        .filter(|c| !c.is_empty() && classify(c).is_none());
    // a program-set title can carry a secret (`mysql -pSECRET`): keep only its head word
    let title: &str = if classify(raw.title).is_some() {
        head_word(raw.title)
    } else {
        raw.title
    };
    let mut argv: Vec<String> = raw.foreground.iter().map(|n| clean(head_word(n))).collect();
    if let Some(cmd) = running {
        argv.extend(
            cmd.split_whitespace()
                .enumerate()
                .map(|(i, w)| clean(if i == 0 { head_word(w) } else { w })),
        );
    }
    argv.retain(|w| !w.is_empty());
    argv.truncate(LIST_CAP);
    let cwd = raw
        .cwd
        .map(|p| {
            p.components()
                .filter_map(|c| match c {
                    std::path::Component::Normal(s) => Some(clean(&s.to_string_lossy())),
                    _ => None,
                })
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    // keep the deepest segments: they name the project
    let skip = cwd.len().saturating_sub(LIST_CAP);
    let agent = detect_agent(
        &KindSignals {
            foreground: raw.foreground,
            running_command: running,
            title,
            ..Default::default()
        },
        raw.profiles,
    )
    .or_else(|| raw.tool_id.map(str::to_string))
    .unwrap_or_default();
    Facts {
        id: raw.id as u64,
        alias: raw.alias.map(clean).unwrap_or_default(),
        tags: Vec::new(),
        title: clean(title),
        session: clean(raw.session),
        cwd: cwd.into_iter().skip(skip).collect(),
        argv,
        agent: clean(&agent),
        origin: clean(raw.origin),
        tool_id: raw.tool_id.map(clean).unwrap_or_default(),
        state: raw.state.map(clean).unwrap_or_default(),
        blocker_kind: raw.blocker_kind.map(clean).unwrap_or_default(),
        daemon: raw.daemon.map(clean).unwrap_or_default(),
    }
}

/// Clears the session fact when every target carries the same one: it cannot tell panes apart
/// and would only tie them all.
pub fn drop_uniform_session(facts: &mut [Facts]) {
    if facts.windows(2).all(|w| w[0].session == w[1].session) {
        for f in facts {
            f.session.clear();
        }
    }
}

fn collect_local_pane(
    wm: &WindowManager,
    pane: &CompositePane,
    id: PaneId,
    session: &str,
    origin: &str,
    namespace: u64,
    profiles: &[String],
) -> (Facts, SemTargetMeta) {
    let fg = crate::wm::fg_probe::probe_foreground(pane);
    let cwd = pane
        .vt()
        .reported_cwd()
        .or_else(|| {
            if pane.remote_target().is_some() {
                None
            } else {
                pane.tracked_cwd()
            }
        })
        .map(|p| p.to_string_lossy().into_owned());
    let running = pane.resolve_running_command();
    let snap = wm
        .director()
        .snapshots()
        .get(&("local".to_string(), session.to_string(), id));
    let bound_tool = wm
        .director()
        .tools()
        .binding_in(session, id)
        .or_else(|| (namespace == 0).then(|| wm.director().tools().binding(id)).flatten())
        .map(|b| b.tool_id().to_string());
    let tool_id = bound_tool
        .as_deref()
        .or_else(|| snap.and_then(|s| s.tool_id.as_deref()));
    let state = snap.map(|s| s.state.as_str());
    let blocker_key = snap.map(|s| s.blocker_kind.as_key());
    let mut facts = facts_from(&RawFacts {
        id,
        title: pane.title(),
        session,
        origin,
        cwd: cwd.as_deref().map(Path::new),
        running: running.as_deref(),
        foreground: &fg.names,
        profiles,
        alias: pane.alias(),
        tool_id,
        state,
        blocker_kind: blocker_key.as_deref(),
        daemon: None,
    });
    facts.id = synthetic_target_id(namespace, session, id);
    let coords = snap.map(|s| clean(&s.coords)).filter(|c| !c.is_empty());
    let meta = SemTargetMeta {
        origin: clean(origin),
        session: clean(session),
        pane: Some(id),
        daemon: None,
        coords,
    };
    (facts, meta)
}

impl WindowManager {
    /// Collects [`Facts`] and [`SemTargetMeta`] across active, parked, and daemon targets
    /// according to `opts`, capped at [`MAX_TARGETS`].
    pub fn semantic_facts_meta(&self, opts: &SemOptions) -> (Vec<Facts>, BTreeMap<u64, SemTargetMeta>) {
        let profiles = self.agent_profile_kinds();
        let active_session = &self.config.history_session;
        let mut ids: Vec<PaneId> = self.window_panes().map(|(id, _)| *id).collect();
        ids.sort_unstable();
        ids.truncate(MAX_TARGETS);

        let mut facts = Vec::new();
        let mut meta = BTreeMap::new();

        for id in ids {
            if facts.len() >= MAX_TARGETS {
                break;
            }
            let Some(pane) = self.pane(id) else {
                continue;
            };
            let (f, mut m) = collect_local_pane(
                self,
                pane,
                id,
                active_session,
                "live",
                0,
                &profiles,
            );
            if m.coords.is_none() {
                m.coords = self
                    .coord_of(id)
                    .and_then(|c| c.format(CoordDisplayStyle::Compact));
            }
            meta.insert(f.id, m);
            facts.push(f);
        }

        if opts.include_parked && facts.len() < MAX_TARGETS {
            for (sess_name, bg) in &self.window_manage.background_sessions {
                if facts.len() >= MAX_TARGETS {
                    break;
                }
                for (&id, pane) in &bg.panes {
                    if pane.empty_placeholder {
                        continue;
                    }
                    if facts.len() >= MAX_TARGETS {
                        break;
                    }
                    let (mut f, m) = collect_local_pane(
                        self,
                        pane,
                        id,
                        sess_name,
                        "live-parked",
                        1,
                        &profiles,
                    );
                    f.id = unique_target_id(f.id, 1, &meta);
                    meta.insert(f.id, m);
                    facts.push(f);
                }
            }
        }

        if opts.include_daemons && facts.len() < MAX_TARGETS {
            for snap in self.director().snapshots().values() {
                if !snap.origin.starts_with("daemon:") {
                    continue;
                }
                if facts.len() >= MAX_TARGETS {
                    break;
                }
                let daemon_name = snap.origin.strip_prefix("daemon:").unwrap_or("");
                let blocker_key = snap.blocker_kind.as_key();
                let title_fallback = format!("{daemon_name} #{}", snap.pane_id);
                let mut f = facts_from(&RawFacts {
                    id: snap.pane_id,
                    title: snap.tool_id.as_deref().unwrap_or(&title_fallback),
                    session: &snap.session,
                    origin: &snap.origin,
                    cwd: None,
                    running: None,
                    foreground: &[],
                    profiles: &profiles,
                    alias: None,
                    tool_id: snap.tool_id.as_deref(),
                    state: Some(&snap.state),
                    blocker_kind: Some(&blocker_key),
                    daemon: Some(daemon_name),
                });
                let raw_id = synthetic_target_id(2, &snap.session, snap.pane_id);
                f.id = unique_target_id(raw_id, 2, &meta);
                let coords = (!snap.coords.is_empty()).then(|| clean(&snap.coords));
                meta.insert(
                    f.id,
                    SemTargetMeta {
                        origin: clean(&snap.origin),
                        session: clean(&snap.session),
                        pane: Some(snap.pane_id),
                        daemon: Some(clean(daemon_name)),
                        coords,
                    },
                );
                facts.push(f);
            }
        }

        drop_uniform_session(&mut facts);
        (facts, meta)
    }

    /// Facts of every addressable pane (active, parked, and daemon), at most [`MAX_TARGETS`].
    pub fn semantic_facts(&self) -> Vec<Facts> {
        self.semantic_facts_meta(&SemOptions::default()).0
    }
}

#[cfg(test)]
mod haystack_tests {
    use super::*;
    use crate::wm::semantic::op::{SemFilter, SemOptions};

    #[test]
    fn max_targets_is_1024_and_facts_carry_tool_state_origin() {
        assert_eq!(MAX_TARGETS, 1024);
        let f = facts_from(&RawFacts {
            id: 7,
            title: "auth work",
            session: "auth-api",
            origin: "live-parked",
            tool_id: Some("grok-build"),
            state: Some("blocked"),
            blocker_kind: Some("mcp_permission"),
            daemon: None,
            ..Default::default()
        });
        assert_eq!(f.origin, "live-parked");
        assert_eq!(f.tool_id, "grok-build");
        assert_eq!(f.state, "blocked");
        assert_eq!(f.blocker_kind, "mcp_permission");
        assert!(SemOptions::default().include_parked);
        assert!(SemFilter::default().is_empty());
    }

    #[test]
    fn synthetic_target_id_partitions_namespaces_and_agent_falls_back_to_tool_id() {
        assert_eq!(synthetic_target_id(0, "main", 42), 42);
        let p = synthetic_target_id(1, "auth-api", 42);
        let d = synthetic_target_id(2, "auth-api", 42);
        assert_eq!(p >> 40, 1);
        assert_eq!(d >> 40, 2);
        assert_ne!(p, d);
        assert_eq!(p, synthetic_target_id(1, "auth-api", 42));

        let f = facts_from(&RawFacts {
            id: 9,
            title: "unnamed",
            session: "s1",
            origin: "live",
            tool_id: Some("custom-runner"),
            ..Default::default()
        });
        assert_eq!(f.agent, "custom-runner");
    }

    #[test]
    fn semantic_facts_meta_collects_active_parked_and_daemon_with_toggles() {
        use crate::wm::director::{BlockerKind, BlockerSnapshot};
        use crate::wm::window_manage::BackgroundSessionState;

        let mut wm = WindowManager::new_headless(24, 80);
        let active_sess = wm.config.history_session.clone();
        let active_id = wm.active_pane_id();
        wm.director_mut()
            .tools_mut()
            .bind_pinned_in(&active_sess, active_id, "codex", "test".into(), Default::default())
            .unwrap();

        let mut parked_pane = CompositePane::new_headless(77, 24, 80);
        parked_pane.set_title("auth-worker");
        let mut panes = BTreeMap::new();
        panes.insert(77, parked_pane);
        let bg = BackgroundSessionState {
            panes,
            split_tree: crate::wm::split_tree::SplitTree::new(77),
            z_stack: crate::wm::z_stack::ZStack::new(77),
            zoomed_pane: None,
            selected_windows: Default::default(),
            layout_mode: crate::wm::WorkspaceLayoutMode::Tiled,
            pane_chrome: Default::default(),
            parked_seq: 1,
            window_order: vec![77],
            quick_terminal: None,
            tray: Default::default(),
            float_layer: Default::default(),
            pane_state: Default::default(),
        };
        wm.window_manage.background_sessions.insert("auth-api".to_string(), bg);
        wm.director_mut()
            .tools_mut()
            .bind_pinned_in("auth-api", 77, "grok-build", "test".into(), Default::default())
            .unwrap();

        let daemon_snap = BlockerSnapshot {
            origin: "daemon:lab".to_string(),
            session: "build-farm".to_string(),
            pane_id: 5,
            pane_key: "lab.5.1".to_string(),
            coords: "D1:(W0,build-farm,Y5,P5)".to_string(),
            tool_id: Some("claude".to_string()),
            binding_kind: "auto".to_string(),
            state: "blocked".to_string(),
            blocker_kind: BlockerKind::McpPermission,
            password_locked: false,
            read_only: false,
            prompt_tail: vec!["SECRET_TAIL".to_string()],
            prompt_hash: 9,
            parsed_choices: Vec::new(),
            blocked_since_ms: 100,
            snoozed_until_ms: None,
            advice: Vec::new(),
        };
        wm.director_mut()
            .snapshots
            .insert(daemon_snap.target_key(), daemon_snap);

        let (all_facts, meta) = wm.semantic_facts_meta(&SemOptions::default());
        assert!(all_facts.iter().any(|f| f.origin == "live" && f.tool_id == "codex"));
        let parked_f = all_facts
            .iter()
            .find(|f| f.origin == "live-parked" && f.tool_id == "grok-build")
            .expect("parked fact");
        assert_eq!(meta[&parked_f.id].session, "auth-api");
        assert_eq!(meta[&parked_f.id].pane, Some(77));

        let daemon_f = all_facts
            .iter()
            .find(|f| f.origin == "daemon:lab")
            .expect("daemon fact");
        assert_eq!(daemon_f.state, "blocked");
        assert_eq!(daemon_f.blocker_kind, "mcp_permission");
        assert_eq!(daemon_f.daemon, "lab");
        assert_eq!(meta[&daemon_f.id].daemon.as_deref(), Some("lab"));
        assert_eq!(meta[&daemon_f.id].pane, Some(5));
        assert!(!format!("{all_facts:?}").contains("SECRET_TAIL"));

        let no_parked_no_daemon = SemOptions {
            include_parked: false,
            include_daemons: false,
            ..Default::default()
        };
        let (active_only, _) = wm.semantic_facts_meta(&no_parked_no_daemon);
        assert!(active_only.iter().all(|f| f.origin == "live"));
    }
}
