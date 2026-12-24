//! Live agents, panes and the active workspace session as registry rows (FND-R01, D-U3).
//!
//! Read-only `&self` views over in-memory state: no disk I/O, no local-cwd resolver (it would
//! show a local path for an SSH pane, research B pitfall 1). Every free-text field goes through
//! `sanitize_display` so remote-controlled titles never reach the UI or JSON (T-50.1-06).

use super::remote::transport_of;
use super::types::{
    AgentRow, CMD_CAP, DirRow, FindKind, FindRow, NAME_CAP, PANES_PER_SESSION_CAP, PaneRow, Registry,
    ResultSource, RowData, SAVED_SESSIONS_CAP, SessionRow, Transport, TransportInfo,
};
use crate::pane::CompositePane;
use crate::pane::PaneId;
use crate::pane::redact::classify;
use crate::vt::sanitize_display;
use crate::wm::WindowManager;
use crate::wm::agent_state::{AgentState, AgentStatus};
use crate::wm::director::BlockerSnapshot;

/// Characters of a cwd shown in a row.
const PATH_CAP: usize = 256;

/// Everything the live workspace knows, no disk I/O.
pub fn snapshot(wm: &WindowManager) -> Registry {
    Registry {
        agents: agent_rows(wm),
        panes: pane_rows(wm),
        sessions: vec![session_row(wm)],
        history: Vec::new(),
        masked: 0,
    }
}

/// Live candidates for `kind` (Agent: agents; Session: session and pane rows; Dir: session cwds; History: none).
pub fn candidates(wm: &WindowManager, kind: FindKind) -> Vec<FindRow> {
    candidates_with_options(wm, kind, true, true)
}

/// Live candidates with explicit toggles for parked sessions and federated daemon snapshots.
pub fn candidates_with_options(
    wm: &WindowManager,
    kind: FindKind,
    include_parked: bool,
    include_daemons: bool,
) -> Vec<FindRow> {
    match kind {
        FindKind::Agent => {
            let mut rows = agent_rows(wm);
            if include_parked {
                rows.extend(parked_agent_rows(wm));
            }
            if include_daemons {
                rows.extend(daemon_rows(wm, kind));
            }
            rows
        }
        FindKind::Session => {
            let mut rows = vec![session_row(wm)];
            rows.extend(pane_rows(wm));
            if include_parked {
                rows.extend(parked_session_rows(wm));
            }
            if include_daemons {
                rows.extend(daemon_rows(wm, kind));
            }
            rows
        }
        FindKind::History => Vec::new(),
        FindKind::Dir => dir_rows(wm),
    }
}

fn parse_agent_state(raw: &str) -> AgentState {
    match raw.trim().to_ascii_lowercase().as_str() {
        "working" => AgentState::Working,
        "blocked" => AgentState::Blocked,
        "done" => AgentState::Done,
        "errored" | "error" => AgentState::Errored,
        _ => AgentState::Idle,
    }
}

/// Enriches a row with `ToolRegistry` binding and `DirectorState` snapshot metadata.
/// Never copies `prompt_tail` or scrollback snippets into the row or haystack.
fn enrich_from_director(
    wm: &WindowManager,
    origin: &str,
    session: &str,
    pane: PaneId,
    row: &mut FindRow,
) {
    row.tool_id = wm
        .director()
        .tools()
        .binding_in(session, pane)
        .map(|b| clean(b.tool_id()));
    let key = (origin.to_string(), session.to_string(), pane);
    if let Some(snap) = wm.director().snapshots().get(&key) {
        row.tool_id = row
            .tool_id
            .take()
            .or_else(|| snap.tool_id.as_deref().map(clean));
        row.agent_state = Some(parse_agent_state(&snap.state));
        let blocker = clean(&snap.blocker_kind.as_key());
        row.blocker_kind = Some(blocker.clone());
        let state_word = clean(&snap.state);
        if !state_word.is_empty() {
            row.haystack.push(' ');
            row.haystack.push_str(&state_word);
        }
        if !blocker.is_empty() {
            row.haystack.push(' ');
            row.haystack.push_str(&blocker);
        }
    }
    if let Some(ref tool) = row.tool_id
        && !tool.is_empty()
    {
        row.haystack.push(' ');
        row.haystack.push_str(tool);
    }
}

/// Minimal transport info computed directly from a parked pane (avoids colliding with active pane IDs).
fn parked_transport_of(pane: &CompositePane) -> TransportInfo {
    let mut info = TransportInfo::local();
    if let Some(target) = pane.remote_target() {
        let osc7 = pane.vt().reported_cwd().is_some();
        match target.split_once('/') {
            Some((host, session)) => {
                info.transport = Transport::SshTmux;
                info.host = Some(clean(host));
                info.tmux_session = Some(clean(session));
                info.metadata_only = true;
            }
            None => {
                info.transport = Transport::Ssh;
                info.host = Some(clean(target));
            }
        }
        info.cwd_trusted = osc7;
    }
    info
}

fn dir_rows(wm: &WindowManager) -> Vec<FindRow> {
    wm.session_cwds(None)
        .into_iter()
        .enumerate()
        .map(|(idx, e)| {
            let mut row = FindRow::empty(FindKind::Dir);
            let session = clean(&e.session);
            row.source = ResultSource::live(&session);
            row.session = session.clone();
            row.pane = e.windows.first().copied();
            row.id = format!("dir:{session}:{idx}");
            row.label = sanitize_display(&e.display, PATH_CAP);
            let refs = e.window_refs.join(" ");
            let mut detail_parts = vec![e.source.tag().to_string()];
            if !refs.is_empty() {
                detail_parts.push(refs.clone());
            }
            if e.is_git_root {
                detail_parts.push("git".to_string());
            }
            if !e.local {
                detail_parts.push("remote".to_string());
                row.transport = Transport::Ssh;
                row.metadata_only = true;
                row.tags.push("remote".to_string());
            }
            row.tags.push(e.source.tag().to_string());
            if e.is_git_root {
                row.tags.push("git".to_string());
            }
            row.detail = clean(&detail_parts.join(" "));
            row.haystack = format!("{} {} {} {}", row.label, e.source.tag(), refs, session);
            row.order = u64::MAX - idx as u64;
            row.data = RowData::Dir(DirRow {
                path: e.path.to_string_lossy().into_owned(),
                source: e.source.tag().to_string(),
                window_refs: e.window_refs,
                local: e.local,
                is_git_root: e.is_git_root,
            });
            row
        })
        .collect()
}

/// Name of the active workspace session (`config.history_session`, sanitised).
fn session_name(wm: &WindowManager) -> String {
    sanitize_display(&wm.config.history_session, NAME_CAP)
}

fn clean(raw: &str) -> String {
    sanitize_display(raw, NAME_CAP)
}

/// `12s` / `3m` / `1h`.
fn age(since_ms: u64) -> String {
    let secs = since_ms / 1000;
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else {
        format!("{}h", secs / 3600)
    }
}

/// A live row with the transport facts of `pane` copied in.
fn base_row(kind: FindKind, session: &str, pane: PaneId, info: &TransportInfo) -> FindRow {
    let mut row = FindRow::empty(kind);
    row.source = ResultSource::live(session);
    row.session = session.to_string();
    row.pane = Some(pane);
    row.transport = info.transport;
    row.host = info.host.as_deref().map(clean);
    row.tmux_session = info.tmux_session.as_deref().map(clean);
    row.tmux_window = info.tmux_window.as_deref().map(clean);
    row.tmux_pane = info.tmux_pane;
    row.tags = info.tags.iter().map(|t| clean(t)).collect();
    row.metadata_only = info.metadata_only;
    row.order = u64::MAX - pane as u64;
    row
}

fn pane_title(pane: &CompositePane) -> String {
    clean(pane.title())
}

fn agent_rows(wm: &WindowManager) -> Vec<FindRow> {
    let session = session_name(wm);
    wm.agent_statuses().into_iter().filter_map(|st| agent_row(wm, &session, st)).collect()
}

fn agent_row(wm: &WindowManager, session: &str, st: AgentStatus) -> Option<FindRow> {
    let pane = wm.panes.get(&st.pane_id)?;
    let info = transport_of(wm, st.pane_id);
    let mut row = base_row(FindKind::Agent, session, st.pane_id, &info);
    let name = clean(&st.name);
    let title = pane_title(pane);
    let profile = st.profile.as_deref().map(clean);
    let host_word = row.host.clone().unwrap_or_else(|| "local".to_string());
    row.id = format!("agent:{session}/{}", st.pane_id);
    row.label = clean(&format!("{name} #{}", st.pane_id));
    row.detail = format!("{} {} {}", st.state.as_str(), host_word, age(st.since_ms));
    row.haystack = [
        row.label.as_str(),
        title.as_str(),
        row.host.as_deref().unwrap_or(""),
        st.state.as_str(),
        profile.as_deref().unwrap_or(""),
    ]
    .join(" ");
    row.agent_state = Some(st.state);
    row.data = RowData::Agent(AgentRow {
        pane: st.pane_id,
        name,
        state: st.state,
        since_ms: st.since_ms,
        profile,
        title,
    });
    enrich_from_director(wm, "local", session, st.pane_id, &mut row);
    Some(row)
}

/// The cwd to show for `pane`, only when it says something true about the pane's shell: an OSC 7
/// report always does; the locally tracked cwd only for a local pane.
fn trusted_cwd(pane: &CompositePane, info: &TransportInfo) -> Option<String> {
    let remote = pane.remote_target().is_some() || !info.cwd_trusted;
    let path = pane.vt().reported_cwd().or_else(|| if remote { None } else { pane.tracked_cwd() })?;
    let shown = sanitize_display(&path.to_string_lossy(), PATH_CAP);
    (!shown.is_empty()).then_some(shown)
}

/// `false` for a remote pane that has not reported its own cwd (OSC 7).
fn cwd_trusted(pane: &CompositePane, info: &TransportInfo) -> bool {
    pane.vt().reported_cwd().is_some() || (info.cwd_trusted && pane.remote_target().is_none())
}

/// Running command text; a secret-looking command is never shown (D-U2).
fn running_command(pane: &CompositePane) -> Option<String> {
    let cmd = pane.prompt().running_command.as_deref()?.trim();
    if classify(cmd).is_some() {
        return None;
    }
    let shown = sanitize_display(cmd, CMD_CAP);
    (!shown.is_empty()).then_some(shown)
}

fn pane_rows(wm: &WindowManager) -> Vec<FindRow> {
    let session = session_name(wm);
    wm.panes
        .iter()
        .take(PANES_PER_SESSION_CAP)
        .map(|(&id, pane)| pane_row(wm, &session, id, pane))
        .collect()
}

fn pane_row(wm: &WindowManager, session: &str, id: PaneId, pane: &CompositePane) -> FindRow {
    let info = transport_of(wm, id);
    let mut row = base_row(FindKind::Session, session, id, &info);
    let title = pane_title(pane);
    let cwd = trusted_cwd(pane, &info);
    let running = running_command(pane);
    let mut parts = vec![format!("#{id}")];
    if info.metadata_only {
        parts.push("label-only".to_string());
    } else if info.transport != Transport::Local {
        parts.push(info.transport.as_str().to_string());
    }
    parts.extend(row.host.clone());
    parts.extend(cwd.clone());
    parts.extend(running.clone());
    row.id = format!("pane:{session}/{id}");
    row.label = if title.is_empty() { format!("pane #{id}") } else { title.clone() };
    row.detail = parts.join(" ");
    row.haystack = [
        row.label.as_str(),
        row.host.as_deref().unwrap_or(""),
        &row.tags.join(" "),
        row.tmux_session.as_deref().unwrap_or(""),
        row.tmux_window.as_deref().unwrap_or(""),
        cwd.as_deref().unwrap_or(""),
        running.as_deref().unwrap_or(""),
    ]
    .join(" ");
    row.data = RowData::Pane(PaneRow {
        pane: id,
        title,
        cwd_trusted: cwd_trusted(pane, &info),
        cwd,
        running_command: running,
    });
    enrich_from_director(wm, "local", session, id, &mut row);
    row
}

fn parked_session_rows(wm: &WindowManager) -> Vec<FindRow> {
    let mut rows = Vec::new();
    for (bg_name, bg) in wm.window_manage.background_sessions.iter().take(SAVED_SESSIONS_CAP) {
        let name = clean(bg_name);
        let mut srow = FindRow::empty(FindKind::Session);
        srow.source = ResultSource::live_parked(&name);
        srow.session = name.clone();
        srow.order = bg.parked_seq;
        srow.id = format!("session:{name}");
        srow.label = name.clone();
        let pane_count = bg.panes.len();
        srow.detail = format!("{pane_count} panes, parked");
        let mut hay = vec![name.clone()];
        let mut pane_rows = Vec::new();
        for (&id, pane) in bg.panes.iter().take(PANES_PER_SESSION_CAP) {
            let info = parked_transport_of(pane);
            let prow = parked_pane_row(wm, bg_name, &name, id, pane, &info, bg.parked_seq);
            hay.push(prow.label.clone());
            hay.extend(info.host.clone());
            hay.extend(info.tmux_session.clone());
            pane_rows.push(prow);
        }
        srow.haystack = hay.join(" ");
        srow.data = RowData::Session(SessionRow {
            name,
            active: false,
            parent: None,
            pane_count,
        });
        rows.push(srow);
        rows.extend(pane_rows);
    }
    rows
}

fn parked_pane_row(
    wm: &WindowManager,
    raw_session: &str,
    session: &str,
    id: PaneId,
    pane: &CompositePane,
    info: &TransportInfo,
    order: u64,
) -> FindRow {
    let mut row = base_row(FindKind::Session, session, id, info);
    row.source = ResultSource::live_parked(session);
    row.order = order;
    let title = pane_title(pane);
    let cwd = trusted_cwd(pane, info);
    let running = running_command(pane);
    let mut parts = vec![format!("#{id}"), "parked".to_string()];
    if info.metadata_only {
        parts.push("label-only".to_string());
    } else if info.transport != Transport::Local {
        parts.push(info.transport.as_str().to_string());
    }
    parts.extend(row.host.clone());
    parts.extend(cwd.clone());
    parts.extend(running.clone());
    row.id = format!("pane:{session}/{id}");
    row.label = if title.is_empty() { format!("pane #{id}") } else { title.clone() };
    row.detail = parts.join(" ");
    row.haystack = [
        session,
        row.label.as_str(),
        row.host.as_deref().unwrap_or(""),
        row.tmux_session.as_deref().unwrap_or(""),
        cwd.as_deref().unwrap_or(""),
        running.as_deref().unwrap_or(""),
    ]
    .join(" ");
    row.data = RowData::Pane(PaneRow {
        pane: id,
        title,
        cwd_trusted: cwd_trusted(pane, info),
        cwd,
        running_command: running,
    });
    enrich_from_director(wm, "local", raw_session, id, &mut row);
    row
}

fn parked_agent_rows(wm: &WindowManager) -> Vec<FindRow> {
    let mut rows = Vec::new();
    for (bg_name, bg) in wm.window_manage.background_sessions.iter().take(SAVED_SESSIONS_CAP) {
        let session = clean(bg_name);
        for (&id, pane) in bg.panes.iter().take(PANES_PER_SESSION_CAP) {
            let binding = wm.director().tools().binding_in(bg_name, id);
            let key = ("local".to_string(), bg_name.clone(), id);
            let snap = wm.director().snapshots().get(&key);
            if binding.is_none() && snap.is_none() {
                continue;
            }
            let info = parked_transport_of(pane);
            let mut row = base_row(FindKind::Agent, &session, id, &info);
            row.source = ResultSource::live_parked(&session);
            row.order = bg.parked_seq;
            let state = snap.map(|s| parse_agent_state(&s.state)).unwrap_or(AgentState::Idle);
            let name = binding
                .map(|b| clean(b.tool_id()))
                .or_else(|| snap.and_then(|s| s.tool_id.as_deref().map(clean)))
                .unwrap_or_else(|| "agent".to_string());
            let title = pane_title(pane);
            row.id = format!("agent:{session}/{id}");
            row.label = clean(&format!("{name} #{id}"));
            row.detail = format!("{} parked {session}", state.as_str());
            row.haystack = [
                row.label.as_str(),
                title.as_str(),
                session.as_str(),
                state.as_str(),
                name.as_str(),
            ]
            .join(" ");
            row.agent_state = Some(state);
            row.data = RowData::Agent(AgentRow {
                pane: id,
                name,
                state,
                since_ms: 0,
                profile: None,
                title,
            });
            enrich_from_director(wm, "local", bg_name, id, &mut row);
            rows.push(row);
        }
    }
    rows
}

fn daemon_rows(wm: &WindowManager, kind: FindKind) -> Vec<FindRow> {
    if !matches!(kind, FindKind::Session | FindKind::Agent) {
        return Vec::new();
    }
    let mut rows = Vec::new();
    for (key, snap) in wm.director().snapshots() {
        let Some(raw_daemon) = key.0.strip_prefix("daemon:") else {
            continue;
        };
        rows.push(daemon_row(kind, raw_daemon, snap));
    }
    rows
}

fn daemon_row(kind: FindKind, raw_daemon: &str, snap: &BlockerSnapshot) -> FindRow {
    let daemon = clean(raw_daemon);
    let session = clean(&snap.session);
    let state = parse_agent_state(&snap.state);
    let blocker = clean(&snap.blocker_kind.as_key());
    let tool = snap.tool_id.as_deref().map(clean);
    let safe_title = clean(&snap.coords);
    let mut row = FindRow::empty(kind);
    row.source = ResultSource::daemon(&daemon);
    row.daemon_name = Some(daemon.clone());
    row.session = session.clone();
    row.pane = Some(snap.pane_id);
    row.tool_id = tool.clone();
    row.agent_state = Some(state);
    row.blocker_kind = Some(blocker.clone());
    row.order = snap.blocked_since_ms;
    let tool_word = tool.clone().unwrap_or_else(|| "agent".to_string());
    match kind {
        FindKind::Session => {
            row.id = format!("pane:daemon:{daemon}/{session}/{}", snap.pane_id);
            row.label = clean(&format!("{session} #{}", snap.pane_id));
            row.detail = format!("daemon:{daemon} {} {blocker}", state.as_str());
            row.haystack = [
                row.label.as_str(),
                daemon.as_str(),
                session.as_str(),
                tool.as_deref().unwrap_or(""),
                state.as_str(),
                blocker.as_str(),
            ]
            .join(" ");
            row.data = RowData::Pane(PaneRow {
                pane: snap.pane_id,
                title: safe_title,
                cwd: None,
                cwd_trusted: false,
                running_command: None,
            });
        }
        FindKind::Agent => {
            row.id = format!("agent:daemon:{daemon}/{session}/{}", snap.pane_id);
            row.label = clean(&format!("{tool_word} #{}", snap.pane_id));
            row.detail = format!("{} daemon:{daemon} {session}", state.as_str());
            row.haystack = [
                row.label.as_str(),
                daemon.as_str(),
                session.as_str(),
                tool_word.as_str(),
                state.as_str(),
                blocker.as_str(),
            ]
            .join(" ");
            row.data = RowData::Agent(AgentRow {
                pane: snap.pane_id,
                name: tool_word,
                state,
                since_ms: 0,
                profile: None,
                title: safe_title,
            });
        }
        FindKind::History | FindKind::Dir => {}
    }
    row
}

/// The active workspace session. Its haystack also holds every pane title, host, tag and tmux
/// name so `:find session box` finds it through an SSH pane host. Only the active session is a
/// live row, so its position in the ordered list is always first (`order = u64::MAX`); that
/// avoids `ordered_sessions_with_active`, which lists the session directory (disk I/O).
fn session_row(wm: &WindowManager) -> FindRow {
    let name = session_name(wm);
    let mut row = FindRow::empty(FindKind::Session);
    row.source = ResultSource::live(&name);
    row.session = name.clone();
    row.order = u64::MAX;
    row.id = format!("session:{name}");
    row.label = name.clone();
    let pane_count = wm.panes.len();
    row.detail = format!("{pane_count} panes, active");
    let mut hay = vec![name.clone()];
    for (&id, pane) in wm.panes.iter().take(PANES_PER_SESSION_CAP) {
        let info = transport_of(wm, id);
        hay.push(pane_title(pane));
        hay.extend(info.host.as_deref().map(clean));
        hay.extend(info.tags.iter().map(|t| clean(t)));
        hay.extend(info.tmux_session.as_deref().map(clean));
        hay.extend(info.tmux_window.as_deref().map(clean));
    }
    row.haystack = hay.join(" ");
    let parent = wm.session_tree().node(&name).and_then(|n| n.parent.as_deref().map(clean));
    row.data = RowData::Session(SessionRow { name, active: true, parent, pane_count });
    row
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::types::Origin;
    use crate::pane::CompositePane;
    use crate::wm::director::{BlockerKind, BlockerSnapshot};
    use crate::wm::window_manage::BackgroundSessionState;

    fn make_bg(pane_id: PaneId, title: &str) -> BackgroundSessionState {
        let mut pane = CompositePane::new_headless(pane_id, 24, 80);
        pane.set_title(title);
        let mut panes = std::collections::BTreeMap::new();
        panes.insert(pane_id, pane);
        BackgroundSessionState {
            panes,
            split_tree: crate::wm::split_tree::SplitTree::new(pane_id),
            z_stack: crate::wm::z_stack::ZStack::new(pane_id),
            zoomed_pane: None,
            selected_windows: std::collections::BTreeSet::new(),
            layout_mode: crate::wm::WorkspaceLayoutMode::Tiled,
            pane_chrome: std::collections::BTreeMap::new(),
            parked_seq: 1,
            window_order: vec![pane_id],
            quick_terminal: None,
            tray: Default::default(),
            float_layer: Default::default(),
            pane_state: Default::default(),
        }
    }

    fn make_snap(origin: &str, session: &str, pane_id: PaneId, password_locked: bool) -> BlockerSnapshot {
        BlockerSnapshot {
            origin: origin.to_string(),
            session: session.to_string(),
            pane_id,
            pane_key: format!("inst.{pane_id}.1"),
            coords: format!("D0:(W0,{session},Y{pane_id},P{pane_id})"),
            tool_id: Some("claude".to_string()),
            binding_kind: "auto".to_string(),
            state: "blocked".to_string(),
            blocker_kind: BlockerKind::ToolApproval,
            password_locked,
            read_only: false,
            prompt_tail: vec!["SECRET_TAIL_VALUE".to_string()],
            prompt_hash: 42,
            parsed_choices: Vec::new(),
            blocked_since_ms: 100,
            snoozed_until_ms: None,
            advice: Vec::new(),
        }
    }

    #[test]
    fn candidates_include_parked_sessions_with_live_parked_origin_and_toggle_off() {
        let mut wm = WindowManager::new_headless(24, 80);
        wm.window_manage.background_sessions.insert("auth-api".to_string(), make_bg(99, "auth-worker"));

        let all = candidates_with_options(&wm, FindKind::Session, true, true);
        assert!(all.iter().any(|r| r.source.origin == Origin::LiveParked && r.session == "auth-api" && r.pane == Some(99)));
        assert!(all.iter().any(|r| r.source.origin == Origin::LiveParked && matches!(r.data, RowData::Session(_)) && r.session == "auth-api"));

        let active_only = candidates_with_options(&wm, FindKind::Session, false, false);
        assert!(!active_only.iter().any(|r| r.source.origin == Origin::LiveParked));
    }

    #[test]
    fn parked_and_active_rows_enrich_from_director_and_tool_registry() {
        let mut wm = WindowManager::new_headless(24, 80);
        let active_session = wm.config.history_session.clone();
        let active_id = wm.active_pane_id();
        wm.director_mut()
            .tools_mut()
            .bind_pinned_in(&active_session, active_id, "codex", "test".into(), Default::default())
            .unwrap();
        let active_snap = make_snap("local", &active_session, active_id, false);
        wm.director_mut().snapshots.insert(active_snap.target_key(), active_snap);

        wm.window_manage.background_sessions.insert("auth-api".to_string(), make_bg(77, "worker"));
        wm.director_mut()
            .tools_mut()
            .bind_pinned_in("auth-api", 77, "claude", "test".into(), Default::default())
            .unwrap();
        let parked_snap = make_snap("local", "auth-api", 77, false);
        wm.director_mut().snapshots.insert(parked_snap.target_key(), parked_snap);

        let sessions = candidates_with_options(&wm, FindKind::Session, true, false);
        let active_pane = sessions.iter().find(|r| r.source.origin == Origin::Live && r.pane == Some(active_id)).unwrap();
        assert_eq!(active_pane.tool_id.as_deref(), Some("codex"));
        assert_eq!(active_pane.agent_state, Some(crate::wm::agent_state::AgentState::Blocked));
        assert_eq!(active_pane.blocker_kind.as_deref(), Some("tool_approval"));

        let parked_pane = sessions.iter().find(|r| r.source.origin == Origin::LiveParked && r.pane == Some(77)).unwrap();
        assert_eq!(parked_pane.tool_id.as_deref(), Some("claude"));
        assert_eq!(parked_pane.agent_state, Some(crate::wm::agent_state::AgentState::Blocked));
        assert_eq!(parked_pane.blocker_kind.as_deref(), Some("tool_approval"));

        let agents = candidates_with_options(&wm, FindKind::Agent, true, false);
        assert!(agents.iter().any(|r| r.source.origin == Origin::LiveParked && r.session == "auth-api" && r.pane == Some(77) && r.tool_id.as_deref() == Some("claude")));
    }

    #[test]
    fn daemon_snapshots_emit_session_and_agent_rows_without_secret_tail() {
        let mut wm = WindowManager::new_headless(24, 80);
        let snap = make_snap("daemon:node2", "build", 5, true);
        wm.director_mut().snapshots.insert(snap.target_key(), snap);

        let sess = candidates_with_options(&wm, FindKind::Session, true, true);
        let row = sess.iter().find(|r| r.source.origin == Origin::Daemon).expect("daemon pane row");
        assert_eq!(row.daemon_name.as_deref(), Some("node2"));
        assert_eq!(row.session, "build");
        assert_eq!(row.pane, Some(5));
        assert_eq!(row.tool_id.as_deref(), Some("claude"));
        assert_eq!(row.blocker_kind.as_deref(), Some("tool_approval"));
        assert!(matches!(row.data, RowData::Pane(_)));
        assert!(row.snippet.is_none());
        assert!(!row.haystack.contains("SECRET_TAIL_VALUE"));

        let agents = candidates_with_options(&wm, FindKind::Agent, true, true);
        let arow = agents.iter().find(|r| r.source.origin == Origin::Daemon).expect("daemon agent row");
        assert!(matches!(arow.data, RowData::Agent(_)));
        assert_eq!(arow.daemon_name.as_deref(), Some("node2"));
        assert!(!arow.haystack.contains("SECRET_TAIL_VALUE"));

        let no_daemon = candidates_with_options(&wm, FindKind::Session, true, false);
        assert!(!no_daemon.iter().any(|r| r.source.origin == Origin::Daemon));
        assert!(candidates_with_options(&wm, FindKind::History, true, true).is_empty());
    }

    #[test]
    fn agent_row_falls_back_to_agent_status_and_bound_tool_enters_haystack_without_snapshot() {
        let mut wm = WindowManager::new_headless(24, 80);
        let active_session = wm.config.history_session.clone();
        let active_id = wm.active_pane_id();
        wm.report_agent_state(active_id, Some(AgentState::Blocked));
        wm.update_agent_states(std::time::Instant::now());
        wm.director_mut()
            .tools_mut()
            .bind_pinned_in(&active_session, active_id, "opencode", "test".into(), Default::default())
            .unwrap();

        let agents = candidates_with_options(&wm, FindKind::Agent, false, false);
        let row = agents.iter().find(|r| r.pane == Some(active_id)).expect("agent row");
        assert_eq!(row.agent_state, Some(AgentState::Blocked));
        assert_eq!(row.tool_id.as_deref(), Some("opencode"));
        assert!(row.haystack.contains("opencode"));
    }
}
