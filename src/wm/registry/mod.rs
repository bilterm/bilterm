//! Unified registry of agents, sessions, panes and command history (Phase 50.1).
//!
//! Plan 50.1-01 froze the types (`types`) and provider signatures; the providers are filled by
//! plans 03 (`live`), 04 (`rank`), 06 (`remote`), 10 (`capture`) and 11 (`saved`). This module
//! owns the glue: [`WindowManager::run_find`] gathers candidates per kind, dedupes sessions by
//! name (highest origin wins, D-U3), ranks, and reports the masked count (D-U2).
//!
//! `registry` is a child of `wm`, so its files read `WindowManager` private fields directly
//! without making any field public (ARCH-R02).

pub mod capture;
pub mod filter;
pub mod history_index;
pub mod live;
pub mod rank;
pub mod remote;
pub mod saved;
pub mod types;

use std::collections::{HashMap, VecDeque};
use std::time::Instant;

pub use rank::Ranked;
pub use types::*;

use crate::wm::WindowManager;

/// Registry state owned by the window manager: the command ring, the per-open candidate cache
/// and the last ranked results.
#[derive(Debug)]
pub struct RegistryState {
    /// Newest-last ring of captured commands, bounded by `CMD_RING_CAP` (50.1-10).
    #[allow(dead_code)] // filled by registry::capture (50.1-10)
    cmds: VecDeque<CapturedEntry>,
    /// Next sequence number for a captured command (50.1-10).
    #[allow(dead_code)] // filled by registry::capture (50.1-10)
    next_seq: u64,
    /// Secret-looking commands withheld since startup (count only, D-U2).
    masked_live: u64,
    disk: DiskCache,
    /// Persistent mtime-cached cross-session `history.log` index (survives `invalidate_find_cache`).
    history_index: history_index::CrossSessionHistoryIndex,
    results: FindResults,
    /// Per-open candidate cache, one slot per kind (`FindKind::index`).
    cached: [Option<Vec<FindRow>>; 4],
    /// Masked count stored with each cached slot.
    cached_masked: [usize; 4],
    /// Options used to gather each cached slot.
    cached_opts: [FindOptions; 4],
}

impl Default for RegistryState {
    fn default() -> Self {
        Self::new()
    }
}

impl RegistryState {
    /// An empty registry.
    pub fn new() -> Self {
        Self {
            cmds: VecDeque::new(),
            next_seq: 0,
            masked_live: 0,
            disk: DiskCache::default(),
            history_index: history_index::CrossSessionHistoryIndex::new(),
            results: FindResults::empty(FindKind::Agent, ""),
            cached: [None, None, None, None],
            cached_masked: [0; 4],
            cached_opts: [FindOptions::default(); 4],
        }
    }

    /// Commands currently in the ring.
    pub fn history_len(&self) -> usize {
        self.cmds.len()
    }

    /// Secret-looking commands withheld since startup.
    pub fn masked_live(&self) -> u64 {
        self.masked_live
    }
}

/// Collapses Session rows that share a session name: the lowest-priority origin number wins and
/// the others move into its `also_in`. Pane rows and other kinds pass through in order.
fn dedupe_sessions(rows: Vec<FindRow>) -> Vec<FindRow> {
    let mut out: Vec<FindRow> = Vec::with_capacity(rows.len());
    let mut by_name: HashMap<String, usize> = HashMap::new();
    for mut row in rows {
        let RowData::Session(s) = &row.data else {
            out.push(row);
            continue;
        };
        let Some(&at) = by_name.get(&s.name) else {
            by_name.insert(s.name.clone(), out.len());
            out.push(row);
            continue;
        };
        let keep = &mut out[at];
        if row.source.origin.priority() < keep.source.origin.priority() {
            std::mem::swap(keep, &mut row);
        }
        // `row` is now the loser; fold it and whatever it already merged into the winner.
        let mut losers = std::mem::take(&mut row.also_in);
        losers.push(row.source);
        for src in losers {
            if src != keep.source && !keep.also_in.contains(&src) {
                keep.also_in.push(src);
            }
        }
    }
    out
}

impl WindowManager {
    /// The registry state (command ring, cached candidates, last results).
    pub fn registry(&self) -> &RegistryState {
        &self.registry
    }

    /// Everything the live workspace knows, no disk I/O.
    pub fn registry_snapshot(&self) -> Registry {
        live::snapshot(self)
    }

    /// The last stored result list (what the Find window shows).
    pub fn find_results(&self) -> &FindResults {
        &self.registry.results
    }

    /// Stores `results` as what the Find window shows.
    pub fn set_find_results(&mut self, results: FindResults) {
        self.registry.results = results;
    }

    /// `(cached_sessions, last_disk_reads)` for the cross-session history index.
    pub fn registry_history_index_stats(&self) -> (usize, usize) {
        (
            self.registry.history_index.cached_session_count(),
            self.registry.history_index.last_disk_reads(),
        )
    }

    /// Drops cached candidates and the disk cache (a new open, or the window closing).
    /// Keeps `history_index` intact so its mtime cache persists across re-opens.
    pub fn invalidate_find_cache(&mut self) {
        self.registry.cached = [None, None, None, None];
        self.registry.cached_masked = [0; 4];
        self.registry.cached_opts = [FindOptions::default(); 4];
        self.registry.disk.invalidate();
    }

    /// Fresh search: clears the per-open cache, gathers candidates of `kind` and ranks them.
    pub fn run_find(&mut self, kind: FindKind, query: &str, limit: usize) -> FindResults {
        self.run_find_with_options(kind, query, limit, FindOptions::default())
    }

    /// Fresh search with explicit source-scope options.
    pub fn run_find_with_options(
        &mut self,
        kind: FindKind,
        query: &str,
        limit: usize,
        opts: FindOptions,
    ) -> FindResults {
        self.invalidate_find_cache();
        self.gather_find(kind, opts);
        self.rank_cached(kind, query, limit)
    }

    /// Fresh search merging structured RPC filters directly into [`filter::ParsedQuery`] without
    /// concatenating them into a single capped query string.
    pub fn run_find_with_filter(
        &mut self,
        kind: FindKind,
        query: &str,
        extra: &filter::ParsedQuery,
        limit: usize,
        opts: FindOptions,
    ) -> FindResults {
        self.invalidate_find_cache();
        self.gather_find(kind, opts);
        self.rank_cached_with_filter(kind, query, Some(extra), limit)
    }

    /// Queries the persistent mtime-cached cross-session history index (active session only when
    /// `include_all_history` is `false`).
    pub(in crate::wm) fn history_matching_sessions(
        &mut self,
        needle_lc: &str,
        include_all_history: bool,
        masked: &mut usize,
    ) -> HashMap<String, String> {
        let base =
            crate::pane::history_store::default_history_dir(self.config.history_dir.as_deref());
        let active =
            crate::pane::history_store::sanitize_session_name(&self.config.history_session);
        let only = (!include_all_history).then_some(active.as_str());
        self.registry
            .history_index
            .matching_sessions_scoped(&base, needle_lc, only, masked)
    }

    /// Ranks the cached candidates of `kind`, gathering once (lazily) when it has none. Used for
    /// every keystroke and kind switch.
    pub fn rerank_find(&mut self, kind: FindKind, query: &str, limit: usize) -> FindResults {
        self.rerank_find_with_options(kind, query, limit, FindOptions::default())
    }

    /// Ranks cached candidates of `kind`, re-gathering when missing or when `opts` changed.
    pub fn rerank_find_with_options(
        &mut self,
        kind: FindKind,
        query: &str,
        limit: usize,
        opts: FindOptions,
    ) -> FindResults {
        if self.registry.cached[kind.index()].is_none()
            || self.registry.cached_opts[kind.index()] != opts
        {
            self.gather_find(kind, opts);
        }
        self.rank_cached(kind, query, limit)
    }

    fn gather_find(&mut self, kind: FindKind, opts: FindOptions) {
        if !self.agents.has_updated() {
            self.update_agent_states(Instant::now());
        }
        self.registry.cached_opts[kind.index()] = opts;
        let mut cache = std::mem::take(&mut self.registry.disk);
        let mut rows =
            live::candidates_with_options(self, kind, opts.include_parked, opts.include_daemons);
        if kind == FindKind::History {
            rows.extend(capture::candidates(self));
        }
        if matches!(kind, FindKind::Session | FindKind::History) {
            rows.extend(
                saved::candidates(self, kind, &mut cache)
                    .into_iter()
                    .filter(|r| opts.include_daemons || r.source.origin != Origin::Daemon),
            );
        }
        let mut hist_masked = 0usize;
        if kind == FindKind::History && opts.include_all_history {
            let base = crate::pane::history_store::default_history_dir(
                self.config.history_dir.as_deref(),
            );
            let active =
                crate::pane::history_store::sanitize_session_name(&self.config.history_session);
            rows.extend(
                self.registry
                    .history_index
                    .candidates(&base, Some(&active), &mut hist_masked),
            );
        }
        if kind == FindKind::Session {
            rows = dedupe_sessions(rows);
        }
        let masked = usize::try_from(self.registry.masked_live)
            .unwrap_or(usize::MAX)
            .saturating_add(cache.masked())
            .saturating_add(hist_masked);
        self.registry.disk = cache;
        self.registry.cached[kind.index()] = Some(rows);
        self.registry.cached_masked[kind.index()] = masked;
    }

    fn rank_cached(&mut self, kind: FindKind, query: &str, limit: usize) -> FindResults {
        self.rank_cached_with_filter(kind, query, None, limit)
    }

    fn rank_cached_with_filter(
        &mut self,
        kind: FindKind,
        query: &str,
        extra: Option<&filter::ParsedQuery>,
        limit: usize,
    ) -> FindResults {
        let query: String = query.chars().take(FIND_QUERY_CAP).collect();
        let mut pq = filter::parse_query(&query);
        if let Some(extra) = extra {
            pq.merge_structured(extra);
        }
        let opts = self.registry.cached_opts[kind.index()];
        let mut rows = self.registry.cached[kind.index()].clone().unwrap_or_default();
        let mut hist_masked = 0usize;
        if let Some(ref hist) = pq.hist
            && matches!(kind, FindKind::Session | FindKind::Agent)
        {
            let needle_lc = hist.to_lowercase();
            let hits = self.history_matching_sessions(
                &needle_lc,
                opts.include_all_history,
                &mut hist_masked,
            );
            for row in &mut rows {
                if row.source.origin != Origin::Daemon
                    && let Some(cmd) = hits.get(&row.session)
                {
                    row.match_why = Some(format!("hist match in {}", row.session));
                    row.snippet = Some(cmd.clone());
                }
            }
        }
        let ranked = rank::search_with_parsed(rows, &pq, limit.clamp(1, FIND_RESULTS_CAP), true);
        FindResults {
            kind,
            query,
            rows: ranked.rows,
            total: ranked.total,
            truncated: ranked.truncated,
            masked: self.registry.cached_masked[kind.index()].saturating_add(hist_masked),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session_row(name: &str, origin: Origin) -> FindRow {
        let mut r = FindRow::empty(FindKind::Session);
        r.data = RowData::Session(SessionRow { name: name.to_string(), active: false, parent: None, pane_count: 1 });
        r.source = ResultSource { origin, name: name.to_string(), path: None };
        r.session = name.to_string();
        r
    }

    #[test]
    fn dedupe_keeps_highest_origin_and_folds_the_rest_into_also_in() {
        let rows = vec![
            session_row("a", Origin::HistoryLog),
            session_row("b", Origin::Live),
            session_row("a", Origin::SavedSession),
            session_row("a", Origin::Live),
        ];
        let out = dedupe_sessions(rows);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].source.origin, Origin::Live);
        assert_eq!(out[0].session, "a");
        let mut also: Vec<Origin> = out[0].also_in.iter().map(|s| s.origin).collect();
        also.sort_by_key(|o| o.priority());
        assert_eq!(also, vec![Origin::SavedSession, Origin::HistoryLog]);
        assert!(out[1].also_in.is_empty());
    }

    #[test]
    fn pane_rows_pass_through_dedupe_untouched() {
        let mut pane = FindRow::empty(FindKind::Session);
        pane.data = RowData::Pane(PaneRow { pane: 1, title: "t".into(), cwd: None, cwd_trusted: true, running_command: None });
        let out = dedupe_sessions(vec![pane.clone(), pane]);
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn run_find_with_empty_providers_is_empty_and_clamps_query() {
        let mut wm = WindowManager::new_headless(24, 80);
        let r = wm.run_find(FindKind::History, &"q".repeat(1000), 0);
        assert_eq!((r.rows.len(), r.total, r.truncated, r.masked), (0, 0, false, 0));
        assert_eq!(r.query.chars().count(), FIND_QUERY_CAP);
        wm.set_find_results(r);
        assert_eq!(wm.find_results().kind, FindKind::History);
        assert_eq!(wm.registry().history_len(), 0);
        assert_eq!(wm.registry_snapshot().masked, 0);
        let again = wm.rerank_find(FindKind::Session, "x", 10);
        assert_eq!(again.kind, FindKind::Session);
        wm.invalidate_find_cache();
    }

    #[test]
    fn find_options_toggle_cross_session_history_and_preserve_mtime_cache() {
        let tmp = tempfile::TempDir::new().unwrap();
        let other = tmp.path().join("sessions").join("other");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(
            other.join("history.log"),
            "[2026-12-19T10:00:00Z | session=other | run=r1 | pane=1] echo cross_hit\n\
             [2026-12-19T10:00:01Z | session=other | run=r1 | pane=1] export API_TOKEN=topsecret123\n",
        )
        .unwrap();

        let mut wm = WindowManager::new_headless(24, 80);
        wm.config.history_dir = Some(tmp.path().to_string_lossy().into_owned());
        wm.config.history_session = "active".to_string();

        let without = wm.run_find_with_options(
            FindKind::History,
            "cross_hit",
            20,
            FindOptions { include_all_history: false, ..FindOptions::default() },
        );
        assert_eq!(without.total, 0);
        assert_eq!(without.masked, 0);
        assert_eq!(wm.registry_history_index_stats(), (0, 0));

        // Changing opts forces rerank_find_with_options to re-gather.
        let with = wm.rerank_find_with_options(
            FindKind::History,
            "cross_hit",
            20,
            FindOptions { include_all_history: true, ..FindOptions::default() },
        );
        assert_eq!(with.total, 1);
        assert_eq!(with.masked, 1);
        assert_eq!(with.rows[0].session, "other");
        assert_eq!(wm.registry_history_index_stats(), (1, 1));

        // Re-opening (invalidate_find_cache) preserves the mtime cache.
        let reopened = wm.run_find_with_options(
            FindKind::History,
            "cross_hit",
            20,
            FindOptions { include_all_history: true, ..FindOptions::default() },
        );
        assert_eq!(reopened.total, 1);
        assert_eq!(reopened.masked, 1);
        assert_eq!(wm.registry_history_index_stats(), (1, 0));
    }

    #[test]
    fn hist_prefix_filters_sessions_via_cross_session_history_index() {
        let tmp = tempfile::TempDir::new().unwrap();
        let auth_dir = tmp.path().join("sessions").join("auth-api");
        std::fs::create_dir_all(&auth_dir).unwrap();
        std::fs::write(
            auth_dir.join("history.log"),
            "[2026-12-19T10:00:00Z | session=auth-api | run=r1 | pane=1] curl https://auth.internal/health\n\
             [2026-12-19T10:00:01Z | session=auth-api | run=r1 | pane=1] export API_TOKEN=secret999\n",
        )
        .unwrap();
        let other_dir = tmp.path().join("sessions").join("other-sess");
        std::fs::create_dir_all(&other_dir).unwrap();
        std::fs::write(
            other_dir.join("history.log"),
            "[2026-12-19T10:00:02Z | session=other-sess | run=r2 | pane=2] deploy canary-other\n",
        )
        .unwrap();

        let mut wm = WindowManager::new_headless(24, 80);
        wm.config.history_dir = Some(tmp.path().to_string_lossy().into_owned());
        wm.config.history_session = "auth-api".to_string();

        // Active session history still matches when include_all_history is false.
        let active_scoped = wm.run_find_with_options(
            FindKind::Session,
            r#"hist:"auth.internal/health""#,
            20,
            FindOptions { include_all_history: false, ..FindOptions::default() },
        );
        assert!(active_scoped.total >= 1);
        assert!(active_scoped.masked >= 1);
        assert!(active_scoped.rows.iter().all(|r| r.session == "auth-api"));
        assert!(
            active_scoped
                .rows
                .iter()
                .all(|r| r.match_why.as_deref() == Some("hist match in auth-api"))
        );
        assert!(
            active_scoped
                .rows
                .iter()
                .all(|r| r.snippet.as_deref() == Some("curl https://auth.internal/health"))
        );

        // Non-active session history is excluded when include_all_history is false, included when true.
        let other_off = wm.run_find_with_options(
            FindKind::Session,
            "hist:canary-other",
            20,
            FindOptions { include_all_history: false, ..FindOptions::default() },
        );
        assert_eq!(other_off.total, 0);

        let secret = wm.run_find_with_options(
            FindKind::Session,
            "hist:secret999",
            20,
            FindOptions::default(),
        );
        assert_eq!(secret.total, 0);

        // Local hist: must never attribute onto daemon rows sharing the same session name.
        let snap = crate::wm::director::BlockerSnapshot {
            origin: "daemon:lab".to_string(),
            session: "auth-api".to_string(),
            pane_id: 99,
            pane_key: "daemon:lab:auth-api:99".to_string(),
            coords: "D1:(W0,auth-api,Y99,P99)".to_string(),
            tool_id: Some("grok".to_string()),
            binding_kind: "auto".to_string(),
            state: "blocked".to_string(),
            blocker_kind: crate::wm::director::BlockerKind::ToolApproval,
            password_locked: false,
            read_only: false,
            prompt_tail: Vec::new(),
            prompt_hash: 1,
            parsed_choices: Vec::new(),
            blocked_since_ms: 10,
            snoozed_until_ms: None,
            advice: Vec::new(),
        };
        wm.director_mut().snapshots.insert(snap.target_key(), snap);
        let with_daemon = wm.run_find_with_options(
            FindKind::Session,
            r#"hist:"auth.internal/health""#,
            20,
            FindOptions::default(),
        );
        assert!(with_daemon.rows.iter().all(|r| r.source.origin != Origin::Daemon));

        // include_daemons: false strips all Origin::Daemon rows even from saved::candidates.
        let no_daemons = wm.run_find_with_options(
            FindKind::Session,
            "",
            50,
            FindOptions { include_daemons: false, ..FindOptions::default() },
        );
        assert!(no_daemons.rows.iter().all(|r| r.source.origin != Origin::Daemon));
    }
}
