//! Integration tests for Spec 2 (Cross-Session Fuzzy & Semantic "Haystack" Search).

use std::fs;
use std::path::Path;
use std::time::Instant;

use bilterm::action::Action;
use bilterm::api::json::JsonValue;
use bilterm::pane::CompositePane;
use bilterm::wm::WindowManager;
use bilterm::wm::find_cmd::{FindKind, FindOp};
use bilterm::wm::registry::{FIND_RESULTS_CAP, FindOptions, Origin, SAVED_SESSIONS_CAP};
use bilterm::wm::session_find::FindQuery;
use bilterm::wm::window_manage::BackgroundSessionState;
use tempfile::TempDir;

fn seed_history(base: &Path, session: &str, lines: &[String]) {
    let dir = base.join("sessions").join(session);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("history.log"), format!("{}\n", lines.join("\n"))).unwrap();
}

fn build_80_session_wm(hist_dir: &Path) -> WindowManager {
    let mut wm = WindowManager::new_headless(24, 80);
    wm.config_mut().history_dir = Some(hist_dir.to_string_lossy().into_owned());
    wm.config_mut().history_session = "sess-00".to_string();
    seed_history(
        hist_dir,
        "sess-00",
        &["[2026-12-19T09:00:00Z | session=sess-00 | run=r0 | pane=1] echo active-root".to_string()],
    );
    for i in 1..80usize {
        let name = format!("sess-{i:02}");
        let mut panes = std::collections::BTreeMap::new();
        let first_id = i * 10;
        let mut order = Vec::with_capacity(4);
        for p in 0..4usize {
            let pane_id = i * 10 + p;
            let mut pane = CompositePane::new_headless(pane_id, 24, 80);
            pane.set_title(if i == 57 && p == 2 {
                "auth-api needle"
            } else {
                "worker"
            });
            panes.insert(pane_id, pane);
            order.push(pane_id);
        }
        let bg = BackgroundSessionState {
            panes,
            split_tree: bilterm::wm::split_tree::SplitTree::new(first_id),
            z_stack: bilterm::wm::z_stack::ZStack::new(first_id),
            zoomed_pane: None,
            selected_windows: std::collections::BTreeSet::new(),
            layout_mode: bilterm::wm::WorkspaceLayoutMode::Tiled,
            pane_chrome: std::collections::BTreeMap::new(),
            parked_seq: i as u64,
            window_order: order,
            quick_terminal: None,
            tray: Default::default(),
            float_layer: Default::default(),
        };
        wm.window_manage_mut().background_sessions.insert(name.clone(), bg);
        let mut lines = Vec::with_capacity(50);
        for j in 0..50usize {
            let cmd = if i == 42 && j == 49 {
                "deploy billing-service --canary".to_string()
            } else if i == 19 && j == 10 {
                "export API_TOKEN=topsecret-do-not-leak".to_string()
            } else {
                format!("cargo check -p pkg-{i}-{j}")
            };
            lines.push(format!("[2026-12-19T09:{:02}:{:02}Z | session={name} | run=r{i} | pane=1] {cmd}", j / 60, j % 60));
        }
        seed_history(hist_dir, &name, &lines);
    }
    wm
}

#[test]
fn finds_needle_across_80_sessions_under_50ms_and_redacts_secrets() {
    let tmp = TempDir::new().unwrap();
    let mut wm = build_80_session_wm(tmp.path());
    assert_eq!(SAVED_SESSIONS_CAP, 512);
    assert_eq!(FIND_RESULTS_CAP, 500);

    // Cold scan populates mtime cache.
    let res_cold = wm.run_find_with_options(FindKind::Session, "auth-api needle", 500, FindOptions::default());
    assert!(
        res_cold.rows.iter().any(|r| r.session == "sess-57" && r.source.origin == Origin::LiveParked),
        "must locate pane inside parked sess-57"
    );

    let hist_cold = wm.run_find_with_options(FindKind::History, "billing-service", 500, FindOptions::default());
    assert!(
        hist_cold.rows.iter().any(|r| r.session == "sess-42" && r.label.contains("billing-service")),
        "must locate history line in non-active sess-42"
    );
    assert!(hist_cold.masked >= 1, "secret line in sess-19 must increment masked counter");
    assert!(!format!("{hist_cold:?}").contains("topsecret-do-not-leak"));

    // Warm mtime-cache hit across 80 logs + 320 parked panes must stay under 50ms.
    let started = Instant::now();
    let warm = wm.run_find_with_options(FindKind::History, "billing-service", 500, FindOptions::default());
    let elapsed = started.elapsed();
    let (cached_sessions, disk_reads) = wm.registry_history_index_stats();
    assert_eq!(cached_sessions, 79);
    assert_eq!(disk_reads, 0, "warm search must not re-read unchanged logs");
    assert!(!warm.rows.is_empty());
    assert!(elapsed.as_millis() < 50, "warm 80-session search took {}ms (>= 50ms)", elapsed.as_millis());
}

#[test]
fn session_find_scans_all_320_panes_without_dropping() {
    let tmp = TempDir::new().unwrap();
    let mut wm = build_80_session_wm(tmp.path());
    let mut q = FindQuery {
        title: Some("auth-api needle".into()),
        include_parked: true,
        ..Default::default()
    };
    let out = wm.session_find_run(&q);
    assert_eq!(out.total, 1);
    assert_eq!(out.matches[0].session, "sess-57");
    assert_eq!(out.matches[0].facts.origin, "live-parked");

    q.include_parked = false;
    assert_eq!(wm.session_find_run(&q).total, 0);
}

#[test]
fn structured_filters_and_secret_non_oracle_hold() {
    let tmp = TempDir::new().unwrap();
    let mut wm = build_80_session_wm(tmp.path());
    let hit = wm.run_find_with_options(
        FindKind::Session,
        "session:sess-57 needle",
        50,
        FindOptions::default(),
    );
    assert!(!hit.rows.is_empty(), "must locate sess-57 needle");
    assert!(hit.rows.iter().all(|r| r.session == "sess-57"), "all rows must be in sess-57: {:?}", hit.rows);
    assert!(hit.rows.iter().any(|r| r.pane == Some(572) && r.label == "auth-api needle"));

    let secret = wm.run_find_with_options(
        FindKind::History,
        "topsecret-do-not-leak",
        50,
        FindOptions::default(),
    );
    assert!(secret.rows.is_empty(), "secret text must never match as an oracle");
}

#[test]
fn uni_r01_surfaces_expose_haystack_controls() {
    let mut wm = WindowManager::new_headless(24, 80);
    wm.apply(Action::Find(FindOp::Open { kind: FindKind::Session, query: String::new() })).unwrap();
    wm.apply(Action::Find(FindOp::JumpDirector)).unwrap();
    let p = JsonValue::parse(r#"{"query":"x","tool":"grok-build","include_parked":false}"#).unwrap();
    assert!(!bilterm::api::rpc_find::find_options_from_params(&p).unwrap().include_parked);
    assert!(bilterm::api::rpc_find::query_from_params(&p).unwrap().tool.as_deref() == Some("grok-build"));
}
