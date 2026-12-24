//! Executor for `Action::Semantic`: resolve a phrase over live, parked, and daemon facts,
//! apply structured haystack filters, then report or focus.
//! Output for API callers goes through `set_command_data` (same envelope as session find).

use std::collections::{BTreeMap, HashSet};

use super::collect::SemTargetMeta;
use super::normalize::query_tokens;
use super::op::{SemFilter, SemOp, SemOptions};
use super::{CONCEPTS_VERSION, Facts, Hit, MAX_RESULTS, Outcome, Tier, resolve};
use crate::api::JsonValue;
use crate::vt::sanitize_display;
use crate::wm::WindowManager;
use crate::wm::coordinates::CoordDisplayStyle;

fn tier_name(t: Tier) -> &'static str {
    match t {
        Tier::Subsequence => "subsequence",
        Tier::Edit => "edit",
        Tier::Phonetic => "phonetic",
        Tier::StemSynonym => "stem_synonym",
        Tier::Exact => "exact",
        Tier::Alias => "alias",
    }
}

fn s(v: &str) -> JsonValue {
    JsonValue::String(sanitize_display(v, 160))
}

fn opt_s(v: Option<&str>) -> JsonValue {
    match v.filter(|x| !x.is_empty()) {
        Some(x) => s(x),
        None => JsonValue::Null,
    }
}

fn strs(v: &[String]) -> JsonValue {
    JsonValue::Array(v.iter().map(|x| s(x)).collect())
}

/// Stable label of an outcome: `unique`, `ambiguous` or `none`.
pub fn outcome_name(o: &Outcome) -> &'static str {
    match o {
        Outcome::Unique(_) => "unique",
        Outcome::Ambiguous(_) => "ambiguous",
        Outcome::None => "none",
    }
}

/// Hits best first (one for `Unique`).
pub fn outcome_hits(o: &Outcome) -> Vec<&Hit> {
    match o {
        Outcome::Unique(h) => vec![h],
        Outcome::Ambiguous(v) => v.iter().collect(),
        Outcome::None => Vec::new(),
    }
}

/// Returns true iff `f` satisfies every non-empty structured predicate in `filter`.
pub fn matches_sem_filter(
    f: &Facts,
    filter: &SemFilter,
    hist_sessions: &HashSet<String>,
) -> bool {
    if let Some(tool) = filter.tool.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        let needle = tool.to_lowercase();
        if !f.tool_id.to_lowercase().contains(&needle)
            && !f.agent.to_lowercase().contains(&needle)
        {
            return false;
        }
    }
    if let Some(state) = filter.state.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        let needle = state.to_lowercase();
        if needle != "all" && f.state.to_lowercase() != needle {
            return false;
        }
    }
    if let Some(sess) = filter.session.as_deref().map(str::trim).filter(|v| !v.is_empty())
        && !f.session.to_lowercase().contains(&sess.to_lowercase())
    {
        return false;
    }
    if let Some(cwd) = filter.cwd.as_deref().map(str::trim).filter(|v| !v.is_empty())
        && !f.cwd.join("/").to_lowercase().contains(&cwd.to_lowercase())
    {
        return false;
    }
    if let Some(cmd) = filter.cmd.as_deref().map(str::trim).filter(|v| !v.is_empty())
        && !f.argv.join(" ").to_lowercase().contains(&cmd.to_lowercase())
    {
        return false;
    }
    if let Some(daemon) = filter.daemon.as_deref().map(str::trim).filter(|v| !v.is_empty())
        && (f.daemon.is_empty() || !f.daemon.to_lowercase().contains(&daemon.to_lowercase()))
    {
        return false;
    }
    if let Some(hist) = filter.hist.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        let _ = hist;
        if f.origin.starts_with("daemon:") || !hist_sessions.contains(&f.session) {
            return false;
        }
    }
    true
}

/// Top 3 candidates as `#id title` for the status line.
fn candidates_label(
    o: &Outcome,
    facts: &[Facts],
    meta: &BTreeMap<u64, SemTargetMeta>,
) -> String {
    outcome_hits(o)
        .iter()
        .take(3)
        .map(|h| {
            let t = facts
                .iter()
                .find(|f| f.id == h.id)
                .map_or("", |f| f.title.as_str());
            let shown_id = meta
                .get(&h.id)
                .and_then(|m| m.pane)
                .map_or(h.id, |p| p as u64);
            format!("#{shown_id} {}", sanitize_display(t, 24))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn filter_only_outcome(facts: &[Facts]) -> Outcome {
    if facts.is_empty() {
        return Outcome::None;
    }
    let mut hits: Vec<Hit> = facts
        .iter()
        .take(MAX_RESULTS)
        .map(|f| Hit {
            id: f.id,
            score: Tier::Exact as u32 * 100 + 100,
            tier: Tier::Exact,
            coverage_pct: 100,
            why: vec!["filter".to_string()],
        })
        .collect();
    if hits.len() == 1 {
        Outcome::Unique(hits.remove(0))
    } else {
        Outcome::Ambiguous(hits)
    }
}

impl WindowManager {
    fn matching_hist_sessions(&mut self, phrase: &str, include_all_history: bool) -> HashSet<String> {
        let needle_lc = phrase.trim().to_lowercase();
        if needle_lc.is_empty() {
            return HashSet::new();
        }
        let mut masked = 0usize;
        self.history_matching_sessions(&needle_lc, include_all_history, &mut masked)
            .into_keys()
            .collect()
    }

    fn sem_row(
        &self,
        rank: usize,
        h: &Hit,
        facts: &[Facts],
        meta: &BTreeMap<u64, SemTargetMeta>,
        explain: bool,
    ) -> JsonValue {
        let f = facts.iter().find(|f| f.id == h.id);
        let m = meta.get(&h.id);
        let pane_num = m
            .and_then(|m| m.pane)
            .map_or(h.id as i64, |p| p as i64);
        let coord = m
            .and_then(|m| m.coords.clone())
            .or_else(|| {
                usize::try_from(h.id)
                    .ok()
                    .and_then(|id| self.coord_of(id))
                    .and_then(|c| c.format(CoordDisplayStyle::Compact))
            });
        let session = m.map_or_else(
            || f.map_or("", |f| f.session.as_str()),
            |m| m.session.as_str(),
        );
        let origin = m.map_or_else(
            || f.map_or("", |f| f.origin.as_str()),
            |m| m.origin.as_str(),
        );
        let daemon = m
            .and_then(|m| m.daemon.as_deref())
            .or_else(|| f.map(|f| f.daemon.as_str()).filter(|v| !v.is_empty()));
        let mut row = vec![
            ("rank", JsonValue::Number(rank as i64)),
            ("pane", JsonValue::Number(pane_num)),
            ("title", s(f.map_or("", |f| f.title.as_str()))),
            ("session", s(session)),
            ("coord", coord.map_or(JsonValue::Null, |c| s(&c))),
            ("origin", s(origin)),
            (
                "tool_id",
                opt_s(f.map(|f| f.tool_id.as_str())),
            ),
            ("state", opt_s(f.map(|f| f.state.as_str()))),
            (
                "blocker_kind",
                opt_s(f.map(|f| f.blocker_kind.as_str())),
            ),
            ("daemon", opt_s(daemon)),
            ("score", JsonValue::Number(i64::from(h.score))),
            ("tier", JsonValue::String(tier_name(h.tier).to_string())),
            ("coverage_pct", JsonValue::Number(i64::from(h.coverage_pct))),
            ("why", strs(&h.why)),
        ];
        if let (true, Some(f)) = (explain, f) {
            row.push((
                "facts",
                JsonValue::obj([
                    ("agent", s(&f.agent)),
                    ("cwd", strs(&f.cwd[f.cwd.len().saturating_sub(2)..])),
                    ("argv0", s(f.argv.first().map_or("", String::as_str))),
                    ("alias", s(&f.alias)),
                ]),
            ));
        }
        JsonValue::obj(row)
    }

    /// Envelope shared by every surface: `{"phrase","outcome","total","rows",...}`.
    fn sem_json(
        &self,
        mode: &str,
        phrase: &str,
        facts: &[Facts],
        meta: &BTreeMap<u64, SemTargetMeta>,
        o: &Outcome,
    ) -> JsonValue {
        let explain = mode == "explain";
        let rows: Vec<JsonValue> = outcome_hits(o)
            .iter()
            .enumerate()
            .map(|(i, h)| self.sem_row(i + 1, h, facts, meta, explain))
            .collect();
        let mut e = vec![
            ("mode", JsonValue::String(mode.to_string())),
            ("phrase", s(phrase)),
            ("outcome", JsonValue::String(outcome_name(o).to_string())),
            ("total", JsonValue::Number(rows.len() as i64)),
            ("rows", JsonValue::Array(rows)),
        ];
        if explain {
            e.push(("tokens", strs(&query_tokens(phrase))));
            e.push((
                "concepts_version",
                JsonValue::Number(i64::from(CONCEPTS_VERSION)),
            ));
        }
        JsonValue::obj(e)
    }

    fn focus_semantic_target(&mut self, id: u64, meta: &BTreeMap<u64, SemTargetMeta>) -> Option<usize> {
        let Some(m) = meta.get(&id) else {
            let pid = usize::try_from(id).ok()?;
            return self.focus_and_raise(pid).then_some(pid);
        };
        let pid = m.pane?;
        match m.origin.as_str() {
            "live" => self.focus_and_raise(pid).then_some(pid),
            "live-parked" => {
                if self.switch_or_create_session(&m.session).is_ok() && self.focus_and_raise(pid) {
                    Some(pid)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// Executes one semantic-addressing op; never quits.
    pub fn semantic_apply(&mut self, op: SemOp) -> bool {
        let (mode, phrase, opts) = match op {
            SemOp::Alias { name, pane } => return self.alias_apply(name, pane),
            SemOp::Resolve(p) => ("resolve".to_string(), p, SemOptions::default()),
            SemOp::Explain(p) => ("explain".to_string(), p, SemOptions::default()),
            SemOp::Go(p) => ("go".to_string(), p, SemOptions::default()),
            SemOp::ResolveExt { mode, phrase, opts } => (mode, phrase, *opts),
        };
        let (mut facts, meta) = self.semantic_facts_meta(&opts);
        if !opts.filter.is_empty() {
            let hist_sessions = opts
                .filter
                .hist
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(|p| self.matching_hist_sessions(p, opts.include_all_history))
                .unwrap_or_default();
            facts.retain(|f| {
                if f.session.is_empty()
                    && let Some(m) = meta.get(&f.id)
                {
                    let mut tmp = f.clone();
                    tmp.session = m.session.clone();
                    matches_sem_filter(&tmp, &opts.filter, &hist_sessions)
                } else {
                    matches_sem_filter(f, &opts.filter, &hist_sessions)
                }
            });
        }
        let concepts = super::concepts_file::current();
        let outcome = if phrase.trim().is_empty() && !opts.filter.is_empty() {
            filter_only_outcome(&facts)
        } else {
            resolve(&facts, &phrase, &concepts)
        };
        let mut json = self.sem_json(&mode, &phrase, &facts, &meta, &outcome);
        let top_id = outcome_hits(&outcome).first().map(|h| h.id);
        let n = outcome_hits(&outcome).len();
        let cands = candidates_label(&outcome, &facts, &meta);
        let is_go = mode == "go";
        let msg = match (is_go, &outcome, top_id) {
            (true, Outcome::None, _) | (true, _, None) => {
                json = JsonValue::obj([("error", s(&format!("no match for @{phrase}")))]);
                format!("Go: no match for @{}", sanitize_display(&phrase, 60))
            }
            (true, o, Some(id)) => {
                if let Some(pid) = self.focus_semantic_target(id, &meta) {
                    if let JsonValue::Object(m) = &mut json {
                        m.insert("focused".to_string(), JsonValue::Number(pid as i64));
                    }
                    match o {
                        Outcome::Ambiguous(_) => {
                            format!("Go: ambiguous ({n}), chose #{pid}; {cands}")
                        }
                        _ => format!("Go: focused #{pid}"),
                    }
                } else {
                    let shown = meta
                        .get(&id)
                        .and_then(|m| m.pane)
                        .map_or(id, |p| p as u64);
                    json = JsonValue::obj([(
                        "error",
                        s(&format!("pane #{shown} could not be focused")),
                    )]);
                    format!("Go: pane #{shown} could not be focused")
                }
            }
            (false, Outcome::None, _) => {
                format!("Sem: no match for @{}", sanitize_display(&phrase, 60))
            }
            (false, o, _) => format!("Sem: {} ({n} hit(s)): {cands}", outcome_name(o)),
        };
        self.set_command_data(json.to_json_string());
        self.active_pane_mut().set_status_message(Some(msg));
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pane::CompositePane;
    use crate::wm::director::{BlockerKind, BlockerSnapshot};
    use crate::wm::window_manage::BackgroundSessionState;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn matches_sem_filter_checks_all_structured_fields() {
        let f = Facts {
            id: 1,
            title: "auth worker".into(),
            session: "auth-api".into(),
            cwd: vec!["srv".into(), "auth-api".into()],
            argv: vec!["cargo".into(), "test".into()],
            agent: "claude".into(),
            origin: "daemon:lab".into(),
            tool_id: "grok-build".into(),
            state: "blocked".into(),
            blocker_kind: "mcp_permission".into(),
            daemon: "lab".into(),
            ..Facts::default()
        };
        let mut hist = HashSet::new();
        hist.insert("auth-api".to_string());

        let full_no_hist = SemFilter {
            tool: Some("grok".into()),
            state: Some("blocked".into()),
            session: Some("auth".into()),
            cwd: Some("srv/auth".into()),
            cmd: Some("cargo test".into()),
            hist: None,
            daemon: Some("lab".into()),
        };
        assert!(matches_sem_filter(&f, &full_no_hist, &hist));
        let full = SemFilter { hist: Some("migrate".into()), ..full_no_hist };
        assert!(!matches_sem_filter(&f, &full, &hist), "daemon origin must not match local hist");
        let mut local_full_f = f.clone();
        local_full_f.origin = "live".into();
        assert!(matches_sem_filter(&local_full_f, &full, &hist));
        assert!(!matches_sem_filter(
            &f,
            &SemFilter { tool: Some("pi".into()), ..Default::default() },
            &hist
        ));
        assert!(!matches_sem_filter(
            &f,
            &SemFilter { state: Some("idle".into()), ..Default::default() },
            &hist
        ));
        assert!(!matches_sem_filter(
            &local_full_f,
            &SemFilter { hist: Some("migrate".into()), ..Default::default() },
            &HashSet::new()
        ));
        // Local history must not match daemon origins even if session name matches.
        assert!(!matches_sem_filter(
            &f,
            &SemFilter { hist: Some("migrate".into()), ..Default::default() },
            &hist
        ));
        let mut local_f = f.clone();
        local_f.origin = "live".into();
        assert!(matches_sem_filter(
            &local_f,
            &SemFilter { hist: Some("migrate".into()), ..Default::default() },
            &hist
        ));
    }

    #[test]
    fn resolve_ext_filters_by_tool_state_and_safe_history_and_enriches_rows() {
        let tmp = TempDir::new().unwrap();
        let sess_dir = tmp.path().join("sessions").join("auth-api");
        fs::create_dir_all(&sess_dir).unwrap();
        fs::write(
            sess_dir.join("history.log"),
            concat!(
                "[2026-12-19T10:00:00Z | session=auth-api | run=r1 | pane=1] export API_TOKEN=hunter2-secret\n",
                "[2026-12-19T10:00:01Z | session=auth-api | run=r1 | pane=1] kubectl rollout restart auth\n",
            ),
        )
        .unwrap();
        // Invalid session name must be skipped.
        let bad_dir = tmp.path().join("sessions").join("bad.dot");
        fs::create_dir_all(&bad_dir).unwrap();
        fs::write(
            bad_dir.join("history.log"),
            "[2026-12-19T10:00:00Z | session=bad.dot | run=r1 | pane=1] kubectl rollout restart auth\n",
        )
        .unwrap();

        let mut wm = WindowManager::new_headless(24, 80);
        wm.config.history_dir = Some(tmp.path().to_string_lossy().into_owned());
        let mut p_pane = CompositePane::new_headless(55, 24, 80);
        p_pane.set_title("auth worker");
        let mut panes = BTreeMap::new();
        panes.insert(55, p_pane);
        let bg = BackgroundSessionState {
            panes,
            split_tree: crate::wm::split_tree::SplitTree::new(55),
            z_stack: crate::wm::z_stack::ZStack::new(55),
            zoomed_pane: None,
            selected_windows: Default::default(),
            layout_mode: crate::wm::WorkspaceLayoutMode::Tiled,
            pane_chrome: Default::default(),
            parked_seq: 1,
            window_order: vec![55],
            quick_terminal: None,
            tray: Default::default(),
            float_layer: Default::default(),
            pane_state: Default::default(),
        };
        wm.window_manage.background_sessions.insert("auth-api".to_string(), bg);
        let snap = BlockerSnapshot {
            origin: "local".to_string(),
            session: "auth-api".to_string(),
            pane_id: 55,
            pane_key: "local.55.1".to_string(),
            coords: "D0:(W0,auth-api,Y55,P55)".to_string(),
            tool_id: Some("grok-build".to_string()),
            binding_kind: "pinned".to_string(),
            state: "blocked".to_string(),
            blocker_kind: BlockerKind::McpPermission,
            password_locked: false,
            read_only: false,
            prompt_tail: Vec::new(),
            prompt_hash: 1,
            parsed_choices: Vec::new(),
            blocked_since_ms: 100,
            snoozed_until_ms: None,
            advice: Vec::new(),
        };
        wm.director_mut().snapshots.insert(snap.target_key(), snap);

        wm.semantic_apply(SemOp::ResolveExt {
            mode: "resolve".to_string(),
            phrase: "auth".to_string(),
            opts: Box::new(SemOptions {
                filter: SemFilter {
                    tool: Some("grok".into()),
                    state: Some("blocked".into()),
                    hist: Some("kubectl rollout".into()),
                    ..Default::default()
                },
                ..Default::default()
            }),
        });
        let v = JsonValue::parse(&wm.take_command_data().unwrap()).unwrap();
        assert_eq!(v.get("outcome").and_then(JsonValue::as_str), Some("unique"));
        let row = &v.get("rows").and_then(JsonValue::as_array).unwrap()[0];
        assert_eq!(row.get("pane").and_then(JsonValue::as_i64), Some(55));
        assert_eq!(row.get("session").and_then(JsonValue::as_str), Some("auth-api"));
        assert_eq!(row.get("origin").and_then(JsonValue::as_str), Some("live-parked"));
        assert_eq!(row.get("tool_id").and_then(JsonValue::as_str), Some("grok-build"));
        assert_eq!(row.get("state").and_then(JsonValue::as_str), Some("blocked"));
        assert_eq!(row.get("blocker_kind").and_then(JsonValue::as_str), Some("mcp_permission"));

        // Secret lines in history.log must never match as a filter oracle.
        wm.semantic_apply(SemOp::ResolveExt {
            mode: "resolve".to_string(),
            phrase: "auth".to_string(),
            opts: Box::new(SemOptions {
                filter: SemFilter {
                    hist: Some("hunter2-secret".into()),
                    ..Default::default()
                },
                ..Default::default()
            }),
        });
        let secret_v = JsonValue::parse(&wm.take_command_data().unwrap()).unwrap();
        assert_eq!(secret_v.get("outcome").and_then(JsonValue::as_str), Some("none"));

        // Second lookup reuses CrossSessionHistoryIndex mtime cache (0 disk reads).
        let (_, reads_after_second) = wm.registry_history_index_stats();
        assert_eq!(reads_after_second, 0);

        #[cfg(unix)]
        {
            let outside_dir = tmp.path().join("outside-active");
            fs::create_dir_all(&outside_dir).unwrap();
            fs::write(
                outside_dir.join("history.log"),
                "[2026-12-19T10:00:02Z | session=sym-active | run=r1 | pane=1] echo escaped_needle\n",
            )
            .unwrap();
            std::os::unix::fs::symlink(&outside_dir, tmp.path().join("sessions").join("sym-active")).unwrap();
            wm.config.history_session = "sym-active".to_string();
            let hits = wm.matching_hist_sessions("escaped_needle", false);
            assert!(hits.is_empty(), "symlinked active session dir must be rejected");
        }
    }
}
