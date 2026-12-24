//! Gathers OS facts per pane and matches them against a [`FindQuery`].
//!
//! Everything shown is sanitised in `probe`/here; secret-looking command lines are neither shown
//! nor matched (no oracle), password-locked panes are never text-searched, and screen text is
//! only ever counted, never returned.

use super::probe::{self, ProcInfo};
use super::query::FindQuery;
use crate::pane::history_store::{default_history_dir, parse_history_record, session_history_path};
use crate::pane::redact::classify;
use crate::pane::{CompositePane, PaneId};
use crate::secure_fs::validate_safe_name;
use crate::vt::sanitize_display;
use crate::wm::WindowManager;
use crate::wm::coordinates::{CoordDisplayStyle, TargetCoord};
use crate::wm::director::DirectorState;
use crate::wm::registry::history_index::open_regular_nofollow;
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Panes examined per search.
pub const PANE_CAP: usize = 1024;
/// Rows of screen plus scrollback scanned per pane for `--text`.
pub const TEXT_ROW_CAP: usize = 20_000;
/// Maximum tail bytes read per `history.log` file during `--hist` matching.
const HIST_TAIL_BYTES: usize = 2 * 1024 * 1024;

/// OS facts about one pane.
#[derive(Clone, Debug, Default)]
pub struct PaneFacts {
    pub pane: PaneId,
    pub origin: String,
    pub title: String,
    pub shell: Option<ProcInfo>,
    pub fg: Option<ProcInfo>,
    pub fg_pgid: Option<u32>,
    /// PTY slave path (`/dev/pts/N`).
    pub tty: Option<String>,
    /// Pane-tracked or OSC 7 reported cwd.
    pub pane_cwd: Option<String>,
    pub running_command: Option<String>,
    pub tool_id: Option<String>,
    pub state: Option<String>,
    pub blocker_kind: Option<String>,
    pub daemon: Option<String>,
    pub snippet: Option<String>,
}

/// One matching pane.
#[derive(Clone, Debug)]
pub struct Match {
    pub facts: PaneFacts,
    pub session: String,
    pub coord: Option<String>,
    /// Names of the filters that matched.
    pub matched: Vec<&'static str>,
    pub text_hits: usize,
    pub why: Option<String>,
}

/// Search outcome.
#[derive(Clone, Debug, Default)]
pub struct Outcome {
    pub matches: Vec<Match>,
    pub total: usize,
    pub truncated: bool,
    /// Capability notes (no process API, remote panes without facts, ...).
    pub degraded: Vec<String>,
}

fn gather(id: PaneId, pane: &CompositePane, origin: &str) -> PaneFacts {
    let shell = pane.child_pid().and_then(probe::probe);
    #[cfg(unix)]
    let fd = pane.pty_master_fd();
    #[cfg(unix)]
    let fg_pgid = fd.and_then(probe::foreground_pgid);
    #[cfg(not(unix))]
    let fg_pgid = None;
    let fg = fg_pgid.and_then(probe::probe);
    #[cfg(unix)]
    let pty = fd.and_then(probe::pty_path);
    #[cfg(not(unix))]
    let pty = None;
    let tty = pty.or_else(|| shell.as_ref().and_then(|s| s.tty.clone()));
    let pane_cwd = pane
        .vt()
        .reported_cwd()
        .or_else(|| pane.tracked_cwd())
        .map(|p| sanitize_display(&p.to_string_lossy(), probe::FIELD_CAP));
    let running = pane.prompt().running_command.as_deref().map(str::trim).filter(|c| !c.is_empty() && classify(c).is_none());
    PaneFacts {
        pane: id,
        origin: origin.to_string(),
        title: sanitize_display(pane.title(), probe::FIELD_CAP),
        shell,
        fg,
        fg_pgid,
        tty,
        pane_cwd,
        running_command: running.map(|c| sanitize_display(c, probe::CMDLINE_CAP)),
        ..Default::default()
    }
}

fn enrich_director_facts(
    director: &DirectorState,
    origin: &str,
    session: &str,
    id: PaneId,
    facts: &mut PaneFacts,
) {
    let snap = director
        .snapshots()
        .get(&(origin.to_string(), session.to_string(), id));
    facts.tool_id = director
        .tools()
        .binding_in(session, id)
        .map(|b| sanitize_display(b.tool_id(), probe::FIELD_CAP))
        .or_else(|| {
            snap.and_then(|s| s.tool_id.as_deref())
                .map(|t| sanitize_display(t, probe::FIELD_CAP))
        });
    if let Some(s) = snap {
        facts.state = Some(sanitize_display(&s.state, probe::FIELD_CAP));
        facts.blocker_kind = Some(sanitize_display(&s.blocker_kind.as_key(), probe::FIELD_CAP));
    }
}

fn procs(f: &PaneFacts) -> impl Iterator<Item = &ProcInfo> {
    f.shell.iter().chain(f.fg.iter())
}

fn ci_contains(hay: &str, needle_lc: &str) -> bool {
    hay.to_lowercase().contains(needle_lc)
}

/// `/dev/pts/3` matches `/dev/pts/3`, `pts/3` and `3`.
pub fn pty_matches(tty: &str, want: &str) -> bool {
    let want = want.trim();
    tty == want || tty.ends_with(&format!("/{want}"))
}

/// Filters other than `text` and `hist`. `None` when a filter fails.
fn match_attrs(f: &PaneFacts, session: &str, q: &FindQuery) -> Option<Vec<&'static str>> {
    let mut hit = Vec::new();
    if let Some(p) = q.pane {
        (f.pane == p).then_some(())?;
        hit.push("pane");
    }
    if let Some(p) = q.pid {
        procs(f).any(|i| i.pid == p).then_some(())?;
        hit.push("pid");
    }
    if let Some(g) = q.pgid {
        (procs(f).any(|i| i.pgid == Some(g)) || f.fg_pgid == Some(g)).then_some(())?;
        hit.push("pgid");
    }
    if let Some(s) = q.sid {
        procs(f).any(|i| i.sid == Some(s)).then_some(())?;
        hit.push("sid");
    }
    if let Some(want) = &q.pty {
        f.tty.as_deref().is_some_and(|t| pty_matches(t, want)).then_some(())?;
        hit.push("pty");
    }
    if let Some(want) = &q.cwd {
        let ok = procs(f).filter_map(|i| i.cwd.as_deref()).chain(f.pane_cwd.as_deref()).any(|c| c.contains(want.as_str()));
        ok.then_some(())?;
        hit.push("cwd");
    }
    if let Some(want) = &q.name {
        let w = want.to_lowercase();
        procs(f).any(|i| ci_contains(&i.name, &w)).then_some(())?;
        hit.push("name");
    }
    if let Some(want) = &q.cmd {
        let w = want.to_lowercase();
        let ok = procs(f).any(|i| {
            ci_contains(&i.name, &w) || (classify(&i.cmdline).is_none() && ci_contains(&i.cmdline, &w))
        }) || f.running_command.as_deref().is_some_and(|c| ci_contains(c, &w));
        ok.then_some(())?;
        hit.push("cmd");
    }
    if let Some(want) = &q.user {
        let ok = procs(f).any(|i| i.user.as_deref() == Some(want.as_str()) || i.uid.is_some_and(|u| u.to_string() == *want));
        ok.then_some(())?;
        hit.push("user");
    }
    if let Some(spec) = &q.env {
        procs(f).any(|i| probe::has_env(i.pid, spec)).then_some(())?;
        hit.push("env");
    }
    if let Some(want) = &q.title {
        ci_contains(&f.title, &want.to_lowercase()).then_some(())?;
        hit.push("title");
    }
    if let Some(want) = &q.session {
        ci_contains(session, &want.to_lowercase()).then_some(())?;
        hit.push("session");
    }
    if let Some(want) = &q.tool {
        let w = want.to_lowercase();
        f.tool_id.as_deref().is_some_and(|t| ci_contains(t, &w)).then_some(())?;
        hit.push("tool");
    }
    if let Some(want) = &q.state {
        f.state.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(want)).then_some(())?;
        hit.push("state");
    }
    if let Some(want) = &q.daemon {
        let w = want.to_lowercase();
        f.daemon.as_deref().is_some_and(|d| ci_contains(d, &w)).then_some(())?;
        hit.push("daemon");
    }
    Some(hit)
}

/// Case-insensitive occurrences of `needle_lc` in non-secret rows of the pane's screen and scrollback (bounded).
pub fn count_text(pane: &mut CompositePane, needle_lc: &str) -> usize {
    if needle_lc.is_empty() || pane.is_injection_password_locked() {
        return 0;
    }
    let total = pane.vt_mut().total_available_rows().min(TEXT_ROW_CAP);
    let mut hits = 0;
    for row in 0..total {
        if let Some(text) = pane.vt_mut().abs_row_text(row)
            && classify(&text).is_none()
        {
            hits += text.to_lowercase().matches(needle_lc).count();
        }
    }
    hits
}

/// First non-secret row matching `needle_lc`, sanitized for display; `None` if password-locked.
pub fn first_text_snippet(pane: &mut CompositePane, needle_lc: &str) -> Option<String> {
    if needle_lc.is_empty() || pane.is_injection_password_locked() {
        return None;
    }
    let total = pane.vt_mut().total_available_rows().min(TEXT_ROW_CAP);
    for row in 0..total {
        if let Some(text) = pane.vt_mut().abs_row_text(row)
            && text.to_lowercase().contains(needle_lc)
            && classify(&text).is_none()
        {
            return Some(sanitize_display(text.trim_end(), probe::FIELD_CAP));
        }
    }
    None
}

/// Scans `<base>/sessions/<session>/history.log` (up to a 2 MiB tail, skipping symlinks and
/// secret-classified commands) and returns the newest command matching `needle_lc`.
pub fn scan_session_history_match(base: &Path, session: &str, needle_lc: &str) -> Option<String> {
    if needle_lc.is_empty() || base.as_os_str().is_empty() || validate_safe_name(session).is_err() {
        return None;
    }
    let path = session_history_path(base, session);
    let parent_meta = fs::symlink_metadata(path.parent()?).ok()?;
    if parent_meta.file_type().is_symlink() || !parent_meta.file_type().is_dir() {
        return None;
    }
    let meta = fs::symlink_metadata(&path).ok()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return None;
    }
    let mut file = open_regular_nofollow(&path)?;
    let len = file.metadata().ok()?.len();
    let mut buf = Vec::new();
    let trimmed_head = len > HIST_TAIL_BYTES as u64;
    if trimmed_head {
        file.seek(SeekFrom::Start(len - HIST_TAIL_BYTES as u64)).ok()?;
    }
    file.take(HIST_TAIL_BYTES as u64).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    let slice = if trimmed_head {
        text.split_once('\n').map_or("", |(_, rest)| rest)
    } else {
        text.as_ref()
    };
    for line in slice.lines().rev() {
        let Some(rec) = parse_history_record(line) else { continue };
        let cmd = rec.entry.command.trim();
        if !cmd.is_empty() && classify(cmd).is_none() && ci_contains(cmd, needle_lc) {
            return Some(sanitize_display(cmd, probe::FIELD_CAP));
        }
    }
    None
}

struct HistFilter<'a> {
    needle_lc: Option<&'a str>,
    include_all: bool,
    active_session: &'a str,
    base: &'a Path,
    cache: HashMap<String, Option<String>>,
}

impl<'a> HistFilter<'a> {
    fn match_session(&mut self, session: &str) -> Option<String> {
        let needle = self.needle_lc?;
        if !self.include_all && session != self.active_session {
            return None;
        }
        if let Some(cached) = self.cache.get(session) {
            return cached.clone();
        }
        let found = scan_session_history_match(self.base, session, needle);
        self.cache.insert(session.to_string(), found.clone());
        found
    }
}

struct Candidate {
    facts: PaneFacts,
    session: String,
    coord: Option<String>,
    matched: Vec<&'static str>,
    text_hits: usize,
}

fn push_candidate(out: &mut Outcome, limit: usize, mut cand: Candidate, hist: &mut HistFilter<'_>) {
    let mut why = None;
    if hist.needle_lc.is_some() {
        if cand.facts.origin.starts_with("daemon:") {
            return;
        }
        let Some(cmd) = hist.match_session(&cand.session) else { return };
        cand.matched.push("hist");
        why = Some(format!("hist match in {}", cand.session));
        cand.facts.snippet = Some(cmd);
    }
    out.total += 1;
    if out.matches.len() >= limit {
        out.truncated = true;
        return;
    }
    out.matches.push(Match {
        facts: cand.facts,
        session: cand.session,
        coord: cand.coord,
        matched: cand.matched,
        text_hits: cand.text_hits,
        why,
    });
}

struct LocalScan<'a> {
    director: &'a DirectorState,
    query: &'a FindQuery,
    needle_lc: Option<&'a str>,
}

fn eval_local_pane(
    pane: &mut CompositePane,
    id: PaneId,
    origin: &str,
    session: &str,
    scan: &LocalScan<'_>,
) -> Option<(PaneFacts, Vec<&'static str>, usize)> {
    let mut facts = gather(id, pane, origin);
    enrich_director_facts(scan.director, "local", session, id, &mut facts);
    let mut matched = match_attrs(&facts, session, scan.query)?;
    let mut text_hits = 0;
    if let Some(n) = scan.needle_lc {
        text_hits = count_text(pane, n);
        if text_hits == 0 {
            return None;
        }
        // Preserve live `--text` count-only contract; parked panes surface a redacted snippet.
        if origin == "live-parked" {
            facts.snippet = first_text_snippet(pane, n);
        }
        matched.push("text");
    }
    Some((facts, matched, text_hits))
}

impl WindowManager {
    /// Runs `q` over active panes, optionally parked background sessions, and daemon snapshots.
    pub fn session_find_run(&mut self, q: &FindQuery) -> Outcome {
        let active_session = sanitize_display(&self.config.history_session, 64);
        let hist_base = default_history_dir(self.config.history_dir.as_deref());
        let mut out = Outcome::default();
        if probe::platform() == "none" {
            out.degraded.push("no process API on this platform: pid/pgid/sid/pty/user/env filters never match; title, cwd (tracked) and text still work".to_string());
        }
        let needle_owned = q.text.as_ref().map(|t| t.to_lowercase());
        let needle = needle_owned.as_deref();
        let hist_needle_owned = q.hist.as_ref().map(|h| h.to_lowercase());
        let mut hist = HistFilter {
            needle_lc: hist_needle_owned.as_deref(),
            include_all: q.include_all_history,
            active_session: &active_session,
            base: &hist_base,
            cache: HashMap::new(),
        };
        let scan = LocalScan {
            director: &self.director,
            query: q,
            needle_lc: needle,
        };
        let limit = q.limit();
        let mut examined = 0usize;
        let mut remote = 0usize;

        let active_ids: Vec<PaneId> = self.panes.keys().copied().take(PANE_CAP).collect();
        for id in active_ids {
            if examined >= PANE_CAP {
                break;
            }
            examined += 1;
            let coord = self.coord_of(id).and_then(|c| c.format(CoordDisplayStyle::Compact));
            let Some(pane) = self.panes.get_mut(&id) else { continue };
            if pane.child_pid().is_none() {
                remote += 1;
            }
            if let Some((facts, matched, text_hits)) =
                eval_local_pane(pane, id, "live", &active_session, &scan)
            {
                let cand = Candidate {
                    facts,
                    session: active_session.clone(),
                    coord,
                    matched,
                    text_hits,
                };
                push_candidate(&mut out, limit, cand, &mut hist);
            }
        }

        if q.include_parked && examined < PANE_CAP {
            for (bg_sess, bg) in &mut self.window_manage.background_sessions {
                let sess_clean = sanitize_display(bg_sess, 64);
                let pane_ids: Vec<PaneId> = bg.panes.keys().copied().collect();
                for id in pane_ids {
                    if examined >= PANE_CAP {
                        break;
                    }
                    examined += 1;
                    let Some(pane) = bg.panes.get_mut(&id) else { continue };
                    if pane.child_pid().is_none() {
                        remote += 1;
                    }
                    let coord = TargetCoord {
                        daemon: Some("d0".to_string()),
                        workspace: Some("w1".to_string()),
                        session: Some(sess_clean.clone()),
                        window: Some(format!("y{id}")),
                        pane: None,
                    }
                    .format(CoordDisplayStyle::Compact);
                    if let Some((facts, matched, text_hits)) =
                        eval_local_pane(pane, id, "live-parked", &sess_clean, &scan)
                    {
                        let cand = Candidate {
                            facts,
                            session: sess_clean.clone(),
                            coord,
                            matched,
                            text_hits,
                        };
                        push_candidate(&mut out, limit, cand, &mut hist);
                    }
                }
                if examined >= PANE_CAP {
                    break;
                }
            }
        }

        if q.include_daemons && examined < PANE_CAP {
            for snap in self.director.snapshots().values().filter(|s| s.origin.starts_with("daemon:")) {
                if examined >= PANE_CAP {
                    break;
                }
                examined += 1;
                let daemon_name = snap.origin.strip_prefix("daemon:").map(|d| sanitize_display(d, probe::FIELD_CAP));
                let mut facts = PaneFacts {
                    pane: snap.pane_id,
                    origin: sanitize_display(&snap.origin, probe::FIELD_CAP),
                    tool_id: snap.tool_id.as_deref().map(|t| sanitize_display(t, probe::FIELD_CAP)),
                    state: Some(sanitize_display(&snap.state, probe::FIELD_CAP)),
                    blocker_kind: Some(sanitize_display(&snap.blocker_kind.as_key(), probe::FIELD_CAP)),
                    daemon: daemon_name,
                    ..Default::default()
                };
                let snap_sess = sanitize_display(&snap.session, 64);
                let Some(mut matched) = match_attrs(&facts, &snap_sess, q) else { continue };
                let mut text_hits = 0;
                if let Some(n) = needle {
                    if snap.password_locked {
                        continue;
                    }
                    for line in &snap.prompt_tail {
                        if classify(line).is_some() {
                            continue;
                        }
                        let c = line.to_lowercase().matches(n).count();
                        if c > 0 {
                            text_hits += c;
                            if facts.snippet.is_none() {
                                facts.snippet = Some(sanitize_display(line, probe::FIELD_CAP));
                            }
                        }
                    }
                    if text_hits == 0 {
                        continue;
                    }
                    matched.push("text");
                }
                let coord = (!snap.coords.is_empty()).then(|| sanitize_display(&snap.coords, probe::FIELD_CAP));
                let cand = Candidate {
                    facts,
                    session: snap_sess,
                    coord,
                    matched,
                    text_hits,
                };
                push_candidate(&mut out, limit, cand, &mut hist);
            }
        }

        if remote > 0 {
            out.degraded.push(format!("{remote} pane(s) have no local PTY child (remote/none transport): OS process filters cannot match them"));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> PaneFacts {
        PaneFacts {
            pane: 3,
            title: "Build Box".into(),
            shell: Some(ProcInfo { pid: 100, pgid: Some(100), sid: Some(100), name: "bash".into(), cwd: Some("/srv/app".into()), user: Some("bill".into()), uid: Some(1000), ..Default::default() }),
            fg: Some(ProcInfo { pid: 200, pgid: Some(200), name: "vim".into(), cmdline: "vim notes.txt".into(), ..Default::default() }),
            fg_pgid: Some(200),
            tty: Some("/dev/pts/7".into()),
            ..Default::default()
        }
    }

    fn q(f: impl FnOnce(&mut FindQuery)) -> FindQuery {
        let mut q = FindQuery::default();
        f(&mut q);
        q
    }

    #[test]
    fn attribute_filters_and_together() {
        let f = facts();
        let m = |q: &FindQuery| match_attrs(&f, "default", q);
        assert!(m(&FindQuery::default()).unwrap().is_empty());
        assert_eq!(m(&q(|q| q.pid = Some(200))).unwrap(), vec!["pid"]);
        assert!(m(&q(|q| q.pid = Some(1))).is_none());
        assert!(m(&q(|q| q.pgid = Some(200))).is_some());
        assert!(m(&q(|q| q.sid = Some(100))).is_some());
        assert!(m(&q(|q| q.pty = Some("pts/7".into()))).is_some());
        assert!(m(&q(|q| q.pty = Some("7".into()))).is_some());
        assert!(m(&q(|q| q.pty = Some("17".into()))).is_none());
        assert!(m(&q(|q| q.cwd = Some("/srv".into()))).is_some());
        assert!(m(&q(|q| q.cmd = Some("NOTES".into()))).is_some());
        assert!(m(&q(|q| q.name = Some("VIM".into()))).is_some());
        assert!(m(&q(|q| q.user = Some("1000".into()))).is_some());
        assert!(m(&q(|q| q.title = Some("build".into()))).is_some());
        assert!(m(&q(|q| q.session = Some("DEFAULT".into()))).is_some());
        assert!(m(&q(|q| { q.pid = Some(200); q.cwd = Some("/nope".into()); })).is_none());
    }

    #[test]
    fn secret_looking_command_lines_are_not_an_oracle() {
        let mut f = facts();
        f.fg.as_mut().unwrap().name = "tool".into();
        f.fg.as_mut().unwrap().cmdline = "tool --password=hunter2".into();
        let hit = match_attrs(&f, "d", &q(|q| q.cmd = Some("hunter2".into())));
        assert!(hit.is_none(), "classified command line must not match: {hit:?}");
    }

    #[test]
    fn pty_suffix_matching() {
        assert!(pty_matches("/dev/pts/3", "/dev/pts/3"));
        assert!(pty_matches("/dev/pts/3", "pts/3"));
        assert!(!pty_matches("/dev/pts/13", "3"));
    }

    #[test]
    fn tool_state_daemon_filters_and_cap_constants() {
        assert_eq!(PANE_CAP, 1024);
        let mut f = facts();
        f.origin = "daemon:lab".into();
        f.tool_id = Some("grok-build".into());
        f.state = Some("blocked".into());
        f.daemon = Some("lab".into());
        let hit = match_attrs(
            &f,
            "auth-api",
            &q(|q| {
                q.tool = Some("grok".into());
                q.state = Some("blocked".into());
                q.daemon = Some("lab".into());
            }),
        )
        .unwrap();
        assert!(hit.contains(&"tool") && hit.contains(&"state") && hit.contains(&"daemon"));
        assert!(match_attrs(&f, "auth-api", &q(|q| q.tool = Some("pi".into()))).is_none());
        // Session substring matching (case-insensitive)
        assert!(match_attrs(&f, "auth-api-v2", &q(|q| q.session = Some("AUTH-API".into()))).is_some());
    }

    #[test]
    fn first_text_snippet_and_count_text_skip_secrets() {
        let mut pane = CompositePane::new_headless(1, 24, 80);
        pane.vt_mut().process(b"export API_TOKEN=secret-needle\r\nordinary needle row\r\n");
        let s = first_text_snippet(&mut pane, "needle").unwrap();
        assert_eq!(s, "ordinary needle row");
        assert_eq!(count_text(&mut pane, "needle"), 1);

        let mut secret_only = CompositePane::new_headless(2, 24, 80);
        secret_only.vt_mut().process(b"export API_TOKEN=secret-needle\r\n");
        assert!(first_text_snippet(&mut secret_only, "needle").is_none());
        assert_eq!(count_text(&mut secret_only, "secret-needle"), 0);
    }

    #[test]
    fn scan_session_history_match_validates_names_skips_secrets_and_symlinks() {
        let tmp = tempfile::TempDir::new().unwrap();
        let sess_dir = tmp.path().join("sessions").join("auth-api");
        fs::create_dir_all(&sess_dir).unwrap();
        fs::write(
            sess_dir.join("history.log"),
            "[2026-12-20T00:00:01Z | session=auth-api | run=r1 | pane=1] cargo build auth-api\n\
             [2026-12-20T00:00:02Z | session=auth-api | run=r1 | pane=1] export API_TOKEN=auth-api-secret\n\
             [2026-12-20T00:00:03Z | session=auth-api | run=r1 | pane=1] cargo test -p auth-api\n",
        )
        .unwrap();
        // Returns newest non-secret match.
        let hit = scan_session_history_match(tmp.path(), "auth-api", "auth-api").unwrap();
        assert_eq!(hit, "cargo test -p auth-api");
        // Secret line is never matched.
        assert!(scan_session_history_match(tmp.path(), "auth-api", "auth-api-secret").is_none());
        // Path traversal rejected.
        assert!(scan_session_history_match(tmp.path(), "../auth-api", "cargo").is_none());

        #[cfg(unix)]
        {
            let link_dir = tmp.path().join("sessions").join("sym-sess");
            fs::create_dir_all(&link_dir).unwrap();
            std::os::unix::fs::symlink(sess_dir.join("history.log"), link_dir.join("history.log")).unwrap();
            assert!(scan_session_history_match(tmp.path(), "sym-sess", "cargo").is_none());

            let outside_dir = tmp.path().join("outside-sess");
            fs::create_dir_all(&outside_dir).unwrap();
            fs::write(
                outside_dir.join("history.log"),
                "[2026-12-20T00:00:04Z | session=sym-dir | run=r1 | pane=1] cargo outside-escape\n",
            )
            .unwrap();
            std::os::unix::fs::symlink(&outside_dir, tmp.path().join("sessions").join("sym-dir")).unwrap();
            assert!(scan_session_history_match(tmp.path(), "sym-dir", "outside-escape").is_none());
        }
    }

    #[test]
    fn session_find_run_scans_parked_daemons_and_history_without_switching() {
        use crate::wm::director::{BlockerSnapshot, DaemonHealth};
        use crate::wm::tool_registry::BlockerKind;
        use crate::wm::window_manage::BackgroundSessionState;
        use std::collections::{BTreeMap, BTreeSet};

        let tmp = tempfile::TempDir::new().unwrap();
        let hist_dir = tmp.path().join("sessions").join("parked-api");
        fs::create_dir_all(&hist_dir).unwrap();
        fs::write(
            hist_dir.join("history.log"),
            "[2026-12-20T01:00:00Z | session=parked-api | run=r1 | pane=77] deploy auth-canary\n",
        )
        .unwrap();

        let mut wm = WindowManager::new_headless(24, 80);
        wm.config.history_dir = Some(tmp.path().to_string_lossy().into_owned());
        wm.config.history_session = "main".to_string();
        let active_before = wm.active_pane_id();

        let mut parked_pane = CompositePane::new_headless(77, 24, 80);
        parked_pane.set_title("auth-worker");
        parked_pane.vt_mut().process(b"listening on port 8443\r\n");
        let mut panes = BTreeMap::new();
        panes.insert(77, parked_pane);
        let bg = BackgroundSessionState {
            panes,
            split_tree: crate::wm::split_tree::SplitTree::new(77),
            z_stack: crate::wm::z_stack::ZStack::new(77),
            zoomed_pane: None,
            selected_windows: BTreeSet::new(),
            layout_mode: crate::wm::WorkspaceLayoutMode::Tiled,
            pane_chrome: BTreeMap::new(),
            parked_seq: 1,
            window_order: vec![77],
            quick_terminal: None,
            tray: Default::default(),
            float_layer: Default::default(),
            pane_state: Default::default(),
        };
        wm.window_manage.background_sessions.insert("parked-api".to_string(), bg);
        wm.director_mut()
            .tools_mut()
            .bind_pinned_in("parked-api", 77, "grok", "test".into(), BTreeMap::new())
            .unwrap();

        let snap = BlockerSnapshot {
            origin: "daemon:lab".to_string(),
            session: "remote-build".to_string(),
            pane_id: 91,
            pane_key: "daemon:lab:remote-build:91".to_string(),
            coords: "D1:(W1,remote-build,Y91,P91)".to_string(),
            tool_id: Some("grok-build".to_string()),
            binding_kind: "auto".to_string(),
            state: "blocked".to_string(),
            blocker_kind: BlockerKind::ToolApproval,
            password_locked: false,
            read_only: false,
            prompt_tail: vec!["Approve deploy to lab? [y/N]".to_string()],
            prompt_hash: 42,
            parsed_choices: Vec::new(),
            blocked_since_ms: 100,
            snoozed_until_ms: None,
            advice: Vec::new(),
        };
        wm.director_mut().merge_daemon_snapshots("lab", vec![snap], DaemonHealth::Healthy);

        // Parked pane found with snippet from VT text without hist.
        let parked_text = wm.session_find_run(&q(|q| {
            q.tool = Some("grok".into());
            q.text = Some("8443".into());
        }));
        assert_eq!(parked_text.total, 1);
        assert_eq!(parked_text.matches[0].facts.origin, "live-parked");
        assert_eq!(parked_text.matches[0].facts.snippet.as_deref(), Some("listening on port 8443"));

        // Parked pane found with snippet, tool_id, and hist enrichment without switching sessions.
        let out = wm.session_find_run(&q(|q| {
            q.tool = Some("grok".into());
            q.text = Some("8443".into());
            q.hist = Some("auth-canary".into());
        }));
        assert_eq!(out.total, 1);
        assert_eq!(out.matches[0].session, "parked-api");
        assert_eq!(out.matches[0].facts.origin, "live-parked");
        assert_eq!(out.matches[0].facts.tool_id.as_deref(), Some("grok"));
        assert_eq!(out.matches[0].why.as_deref(), Some("hist match in parked-api"));
        assert_eq!(out.matches[0].facts.snippet.as_deref(), Some("deploy auth-canary"));
        assert_eq!(wm.config.history_session, "main");
        assert_eq!(wm.active_pane_id(), active_before);

        // --no-all-history excludes non-active session history matches.
        let no_all_hist = wm.session_find_run(&q(|q| {
            q.hist = Some("auth-canary".into());
            q.include_all_history = false;
        }));
        assert_eq!(no_all_hist.total, 0);

        // --no-parked excludes parked panes.
        let no_parked = wm.session_find_run(&q(|q| {
            q.title = Some("auth-worker".into());
            q.include_parked = false;
        }));
        assert_eq!(no_parked.total, 0);

        // Daemon snapshot matched by daemon, state, tool, and text.
        let daemon_hit = wm.session_find_run(&q(|q| {
            q.daemon = Some("lab".into());
            q.state = Some("blocked".into());
            q.text = Some("approve deploy".into());
        }));
        assert_eq!(daemon_hit.total, 1);
        assert_eq!(daemon_hit.matches[0].facts.origin, "daemon:lab");
        assert_eq!(daemon_hit.matches[0].facts.daemon.as_deref(), Some("lab"));
        assert_eq!(daemon_hit.matches[0].facts.blocker_kind.as_deref(), Some("tool_approval"));

        // --no-daemons excludes daemon snapshots.
        let no_daemons = wm.session_find_run(&q(|q| {
            q.daemon = Some("lab".into());
            q.include_daemons = false;
        }));
        assert_eq!(no_daemons.total, 0);

        // Local --hist must never attribute onto daemon rows sharing a session name.
        let remote_hist_dir = tmp.path().join("sessions").join("remote-build");
        fs::create_dir_all(&remote_hist_dir).unwrap();
        fs::write(
            remote_hist_dir.join("history.log"),
            "[2026-12-20T01:05:00Z | session=remote-build | run=r1 | pane=1] echo local-only-hist\n",
        )
        .unwrap();
        let daemon_hist = wm.session_find_run(&q(|q| {
            q.daemon = Some("lab".into());
            q.hist = Some("local-only-hist".into());
        }));
        assert_eq!(daemon_hist.total, 0);
    }
}
