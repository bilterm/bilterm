//! Scoped remote attach model (`AttachScope`), host session catalog, window-coordinate parsing,
//! handshake resolution, and fail-closed action policy (Spec 5).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::compose::SCREEN_SESSION;
use super::limits::{MAX_HELLO_STRING_BYTES, MAX_PANE_FILTER};
use super::msg::PaneId;
use crate::action::Action;
use crate::secure_fs::validate_safe_name;
use crate::wm::window_manage::WindowManageOp;

/// Legacy v1 `Attach.session` prefix encoding a scoped session without the `scope` field.
pub const SCOPE_SESSION_PREFIX: &str = "@scope:";

/// Requested scope carried on `ClientMsg::Attach`.
///
/// Externally tagged serde keeps tuple variant `Session(String)` compact and unambiguous:
/// `"full"`, `{"session":"ops"}`, `{"panes":{"session":"ops","panes":[2]}}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachScope {
    Full,
    Session(String),
    Panes {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<String>,
        panes: Vec<PaneId>,
    },
}

/// Validated, server-resolved scope attached to one client connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedScope {
    pub session: String,
    /// `None` = entire `session`; `Some(set)` = strict pane subset within `session`.
    pub pane_filter: Option<BTreeSet<PaneId>>,
}

impl ResolvedScope {
    pub fn is_pane_scoped(&self) -> bool {
        self.pane_filter.is_some()
    }

    pub fn allows_pane(&self, pane: PaneId) -> bool {
        self.pane_filter.as_ref().is_none_or(|f| f.contains(&pane))
    }

    pub fn pane_filter_vec(&self) -> Option<Vec<PaneId>> {
        self.pane_filter.as_ref().map(|f| f.iter().copied().collect())
    }

    /// First pane belonging to this scope (used for v2 scoped key routing when no focus overrides).
    pub fn default_pane(&self, session_panes: &[PaneId]) -> Option<PaneId> {
        match &self.pane_filter {
            Some(f) => f.iter().copied().next(),
            None => session_panes.first().copied(),
        }
    }

    /// Fail-closed policy for `HostRequest::Act` from a scoped client.
    pub fn allows_action(&self, action: &Action) -> bool {
        if self.is_pane_scoped() {
            return false;
        }
        // Session-scoped clients use a strict allowlist of in-session pane/layout/search actions
        // (excluding host OS clipboard actions: Yank, PasteClipboard, LinksYank).
        matches!(
            action,
            Action::Scrollback { .. }
                | Action::ScrollModeSet(_)
                | Action::ScrollModeTogglePage
                | Action::ScrollPageAdvance
                | Action::ScrollPageBack
                | Action::CopyModeToggle
                | Action::DeckNext
                | Action::DeckPrev
                | Action::Clear
                | Action::Repaint
                | Action::PromptTop
                | Action::PromptBottom
                | Action::PromptSplitTop
                | Action::PromptSplitBottom
                | Action::PromptSplitToggle
                | Action::PromptModeSet(_)
                | Action::PromptFloat(_)
                | Action::PromptHeight(_)
                | Action::PromptWidth(_)
                | Action::PromptMoveVertical(_)
                | Action::PromptResizeHeight(_)
                | Action::PromptResizeWidth(_)
                | Action::BlockPrev
                | Action::BlockNext
                | Action::RawToggle
                | Action::SplitHorizontal
                | Action::SplitVertical
                | Action::PaneFocusDirection { .. }
                | Action::ZoomToggle
                | Action::WindowManage(WindowManageOp::PopOut { window_id: None, .. })
                | Action::ClosePane
                | Action::LayoutMode(_)
                | Action::LayoutCycle
                | Action::SearchQuery(_)
                | Action::SearchPromptPrefill
                | Action::SearchNext
                | Action::SearchPrev
                | Action::SearchOff
                | Action::SelectCommand(_)
                | Action::PaneResize { .. }
                | Action::PaneMove { .. }
                | Action::WindowResetGeometry
                | Action::ArrangeGrid
        ) || matches!(action, Action::FocusPane(id) if self.allows_pane(*id))
    }
}

/// Snapshot of one live workspace session (active or parked).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionCatalog {
    pub name: String,
    pub active: bool,
    pub panes: Vec<PaneId>,
    /// 1-based `--window` indices resolve into this ordered list.
    pub window_order: Vec<PaneId>,
}

/// Snapshot of all live sessions on the host, used by `conn.rs` at attach handshake time.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScopeCatalog {
    pub active_session: String,
    pub sessions: BTreeMap<String, SessionCatalog>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedWindow {
    /// 1-based window index (`>= 1`).
    pub index: usize,
    pub session: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScopeError {
    InvalidSessionName(String),
    InvalidWindowCoord(String),
    ConflictingSelectors,
    EmptyPaneFilter,
    UnknownSession(String),
    UnknownWindow { session: String, coord: String },
    UnknownPane { session: String, pane: PaneId },
}

impl std::fmt::Display for ScopeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidSessionName(s) => write!(f, "invalid session name '{s}'"),
            Self::InvalidWindowCoord(c) => write!(f, "invalid window coordinate '{c}' (expected wN:session, wN, or N)"),
            Self::ConflictingSelectors => write!(f, "--window cannot be combined with --pane or a different --session"),
            Self::EmptyPaneFilter => write!(f, "pane filter cannot be empty"),
            Self::UnknownSession(s) => write!(f, "unknown session '{s}'"),
            Self::UnknownWindow { session, coord } => write!(f, "window '{coord}' not found in session '{session}'"),
            Self::UnknownPane { session, pane } => write!(f, "pane #{pane} not found in session '{session}'"),
        }
    }
}

impl std::error::Error for ScopeError {}

fn check_session_name(name: &str) -> Result<(), ScopeError> {
    if name.len() > MAX_HELLO_STRING_BYTES {
        return Err(ScopeError::InvalidSessionName(name.to_string()));
    }
    validate_safe_name(name).map_err(|_| ScopeError::InvalidSessionName(name.to_string()))
}

/// Parses canonical `wN:session`, `wN`, or bare 1-based `N`.
pub fn parse_window_coord(raw: &str) -> Result<ParsedWindow, ScopeError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_HELLO_STRING_BYTES {
        return Err(ScopeError::InvalidWindowCoord(raw.to_string()));
    }
    let (idx_part, session) = match trimmed.split_once(':') {
        Some((lhs, rhs)) => {
            check_session_name(rhs)?;
            let idx = lhs.strip_prefix('w').ok_or_else(|| ScopeError::InvalidWindowCoord(raw.to_string()))?;
            (idx, Some(rhs.to_string()))
        }
        None => (trimmed.strip_prefix('w').unwrap_or(trimmed), None),
    };
    if idx_part.is_empty() || !idx_part.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ScopeError::InvalidWindowCoord(raw.to_string()));
    }
    let index = idx_part
        .parse::<usize>()
        .ok()
        .filter(|&n| n >= 1)
        .ok_or_else(|| ScopeError::InvalidWindowCoord(raw.to_string()))?;
    Ok(ParsedWindow { index, session })
}

/// Parses comma-separated `PaneId`s (`"2"` or `"2,5"`). Rejects empty lists and non-digits.
pub fn parse_pane_list(raw: &str) -> Result<Vec<PaneId>, String> {
    let mut out = Vec::new();
    for part in raw.split(',') {
        let s = part.trim();
        if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("invalid pane id '{s}' (expected comma-separated pane numbers)"));
        }
        let id = s.parse::<PaneId>().map_err(|_| format!("pane id '{s}' out of range"))?;
        if !out.contains(&id) {
            out.push(id);
        }
    }
    if out.is_empty() {
        return Err("pane list cannot be empty".into());
    }
    if out.len() > MAX_PANE_FILTER {
        return Err(format!("too many panes (max {MAX_PANE_FILTER})"));
    }
    Ok(out)
}

/// Wire bounds check called by `ClientMsg::validate` (length and count limits only).
pub fn validate_scope_field(scope: &AttachScope) -> Result<(), &'static str> {
    match scope {
        AttachScope::Full => Ok(()),
        AttachScope::Session(s) => {
            if s.len() > MAX_HELLO_STRING_BYTES {
                return Err("scope session");
            }
            Ok(())
        }
        AttachScope::Panes { session, panes } => {
            if session.as_ref().is_some_and(|s| s.len() > MAX_HELLO_STRING_BYTES) {
                return Err("scope session");
            }
            if panes.len() > MAX_PANE_FILTER {
                return Err("scope panes");
            }
            Ok(())
        }
    }
}

/// True when an `Attach` message requests any restriction narrower than full workspace.
pub fn attach_requests_scope(
    session: &str,
    pane_filter: Option<&[PaneId]>,
    scope: Option<&AttachScope>,
    window: Option<&str>,
    host_name: &str,
) -> bool {
    if window.is_some() || pane_filter.is_some() {
        return true;
    }
    if let Some(s) = scope {
        return !matches!(s, AttachScope::Full);
    }
    if session.starts_with(SCOPE_SESSION_PREFIX) {
        return true;
    }
    session != host_name && session != "main" && session != SCREEN_SESSION
}

/// Resolves an `Attach` message strictly against `catalog`. Returns `Ok(None)` for full workspace,
/// `Ok(Some(resolved))` for scoped attaches, or `Err` without ever falling back to full workspace.
pub fn resolve_attach_scope(
    session: &str,
    pane_filter: Option<&[PaneId]>,
    scope: Option<&AttachScope>,
    window: Option<&str>,
    host_name: &str,
    catalog: &ScopeCatalog,
) -> Result<Option<ResolvedScope>, ScopeError> {
    if let Some(coord) = window {
        let parsed = parse_window_coord(coord)?;
        let scope_sess = match scope {
            Some(AttachScope::Panes { .. }) => return Err(ScopeError::ConflictingSelectors),
            Some(AttachScope::Session(s)) => {
                check_session_name(s)?;
                Some(s.as_str())
            }
            Some(AttachScope::Full) | None => None,
        };
        if pane_filter.is_some() {
            return Err(ScopeError::ConflictingSelectors);
        }
        let target = match (parsed.session.as_deref(), scope_sess) {
            (Some(a), Some(b)) if a != b => return Err(ScopeError::ConflictingSelectors),
            (Some(a), _) => a.to_string(),
            (None, Some(b)) => b.to_string(),
            (None, None) => {
                if let Some(s) = session.strip_prefix(SCOPE_SESSION_PREFIX) {
                    check_session_name(s)?;
                    s.to_string()
                } else if session != host_name && session != "main" && session != SCREEN_SESSION {
                    check_session_name(session)?;
                    session.to_string()
                } else {
                    catalog.active_session.clone()
                }
            }
        };
        let sess = catalog.sessions.get(&target).ok_or_else(|| ScopeError::UnknownSession(target.clone()))?;
        let pane_id = sess
            .window_order
            .get(parsed.index - 1)
            .copied()
            .ok_or_else(|| ScopeError::UnknownWindow { session: target.clone(), coord: coord.to_string() })?;
        return Ok(Some(ResolvedScope { session: target, pane_filter: Some(BTreeSet::from([pane_id])) }));
    }

    if scope.is_some() && pane_filter.is_some() {
        return Err(ScopeError::ConflictingSelectors);
    }

    let effective = if let Some(s) = scope {
        s.clone()
    } else if let Some(s) = session.strip_prefix(SCOPE_SESSION_PREFIX) {
        check_session_name(s)?;
        match pane_filter {
            Some(panes) => AttachScope::Panes { session: Some(s.to_string()), panes: panes.to_vec() },
            None => AttachScope::Session(s.to_string()),
        }
    } else if let Some(panes) = pane_filter {
        let sess = (session != host_name && session != "main" && session != SCREEN_SESSION).then(|| session.to_string());
        AttachScope::Panes { session: sess, panes: panes.to_vec() }
    } else if session == SCREEN_SESSION || session == host_name || session == "main" {
        AttachScope::Full
    } else {
        AttachScope::Session(session.to_string())
    };

    match effective {
        AttachScope::Full => Ok(None),
        AttachScope::Session(name) => {
            check_session_name(&name)?;
            if !catalog.sessions.contains_key(&name) {
                return Err(ScopeError::UnknownSession(name));
            }
            Ok(Some(ResolvedScope { session: name, pane_filter: None }))
        }
        AttachScope::Panes { session, panes } => {
            if panes.is_empty() {
                return Err(ScopeError::EmptyPaneFilter);
            }
            let target = match session {
                Some(s) => {
                    check_session_name(&s)?;
                    s
                }
                None => catalog.active_session.clone(),
            };
            let sess = catalog.sessions.get(&target).ok_or_else(|| ScopeError::UnknownSession(target.clone()))?;
            let mut keep = BTreeSet::new();
            for id in panes {
                if !sess.panes.contains(&id) {
                    return Err(ScopeError::UnknownPane { session: target.clone(), pane: id });
                }
                keep.insert(id);
            }
            Ok(Some(ResolvedScope { session: target, pane_filter: Some(keep) }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> ScopeCatalog {
        let mut sessions = BTreeMap::new();
        sessions.insert(
            "active".into(),
            SessionCatalog { name: "active".into(), active: true, panes: vec![1, 2], window_order: vec![1, 2] },
        );
        sessions.insert(
            "parked-s".into(),
            SessionCatalog { name: "parked-s".into(), active: false, panes: vec![10, 20], window_order: vec![20, 10] },
        );
        ScopeCatalog { active_session: "active".into(), sessions }
    }

    #[test]
    fn resolves_full_for_legacy_host_main_and_screen() {
        let cat = catalog();
        assert_eq!(resolve_attach_scope("h", None, None, None, "h", &cat).unwrap(), None);
        assert_eq!(resolve_attach_scope("main", None, None, None, "h", &cat).unwrap(), None);
        assert_eq!(resolve_attach_scope("@screen", None, None, None, "h", &cat).unwrap(), None);
        assert_eq!(resolve_attach_scope("h", None, Some(&AttachScope::Full), None, "h", &cat).unwrap(), None);
    }

    #[test]
    fn resolves_explicit_session_pane_and_window_coords() {
        let cat = catalog();
        let s = resolve_attach_scope("@screen", None, Some(&AttachScope::Session("parked-s".into())), None, "h", &cat)
            .unwrap()
            .unwrap();
        assert_eq!(s.session, "parked-s");
        assert!(s.pane_filter.is_none());
        assert!(s.allows_pane(10) && s.allows_pane(20));

        let p = resolve_attach_scope(
            "h",
            None,
            Some(&AttachScope::Panes { session: Some("parked-s".into()), panes: vec![20, 20] }),
            None,
            "h",
            &cat,
        )
        .unwrap()
        .unwrap();
        assert_eq!(p.pane_filter_vec(), Some(vec![20]));
        assert!(p.allows_pane(20) && !p.allows_pane(10));

        // window_order for parked-s is [20, 10]: w1:parked-s -> pane 20, w2 -> pane 10.
        let w = resolve_attach_scope("h", None, None, Some("w1:parked-s"), "h", &cat).unwrap().unwrap();
        assert_eq!((w.session.as_str(), w.pane_filter_vec()), ("parked-s", Some(vec![20])));
        let w2 = resolve_attach_scope("parked-s", None, Some(&AttachScope::Session("parked-s".into())), Some("2"), "h", &cat)
            .unwrap()
            .unwrap();
        assert_eq!((w2.session.as_str(), w2.pane_filter_vec()), ("parked-s", Some(vec![10])));

        // Legacy v1 @scope:<session> + pane_filter encoding.
        let leg = resolve_attach_scope("@scope:parked-s", Some(&[10]), None, None, "h", &cat).unwrap().unwrap();
        assert_eq!((leg.session.as_str(), leg.pane_filter_vec()), ("parked-s", Some(vec![10])));

        // @screen with pane_filter and no explicit scope resolves to active session's pane subset.
        assert!(attach_requests_scope("@screen", Some(&[2]), None, None, "h"));
        let scr_pf = resolve_attach_scope("@screen", Some(&[2]), None, None, "h", &cat).unwrap().unwrap();
        assert_eq!((scr_pf.session.as_str(), scr_pf.pane_filter_vec()), ("active", Some(vec![2])));
        assert!(!attach_requests_scope("@screen", None, Some(&AttachScope::Full), None, "h"));
        assert_eq!(resolve_attach_scope("@screen", None, Some(&AttachScope::Full), None, "h", &cat).unwrap(), None);
    }

    #[test]
    fn rejects_unknown_empty_conflicting_and_unsafe_scopes() {
        let cat = catalog();
        assert!(matches!(
            resolve_attach_scope("h", None, Some(&AttachScope::Session("nope".into())), None, "h", &cat),
            Err(ScopeError::UnknownSession(_))
        ));
        assert!(matches!(
            resolve_attach_scope("h", None, Some(&AttachScope::Session("../evil".into())), None, "h", &cat),
            Err(ScopeError::InvalidSessionName(_))
        ));
        assert!(matches!(
            resolve_attach_scope("h", None, Some(&AttachScope::Panes { session: Some("parked-s".into()), panes: vec![] }), None, "h", &cat),
            Err(ScopeError::EmptyPaneFilter)
        ));
        assert!(matches!(
            resolve_attach_scope("h", None, Some(&AttachScope::Panes { session: Some("parked-s".into()), panes: vec![99] }), None, "h", &cat),
            Err(ScopeError::UnknownPane { pane: 99, .. })
        ));
        assert!(matches!(
            resolve_attach_scope("h", None, None, Some("w9:parked-s"), "h", &cat),
            Err(ScopeError::UnknownWindow { .. })
        ));
        assert!(matches!(
            resolve_attach_scope(
                "h",
                None,
                Some(&AttachScope::Panes { session: Some("parked-s".into()), panes: vec![10] }),
                Some("w1:parked-s"),
                "h",
                &cat
            ),
            Err(ScopeError::ConflictingSelectors)
        ));
        assert!(matches!(
            resolve_attach_scope("h", None, Some(&AttachScope::Session("active".into())), Some("w1:parked-s"), "h", &cat),
            Err(ScopeError::ConflictingSelectors)
        ));
        // scope + pane_filter together when window is None must also reject as conflicting.
        assert!(matches!(
            resolve_attach_scope(
                "h",
                Some(&[10]),
                Some(&AttachScope::Session("parked-s".into())),
                None,
                "h",
                &cat
            ),
            Err(ScopeError::ConflictingSelectors)
        ));
        assert!(matches!(
            resolve_attach_scope("h", Some(&[1]), Some(&AttachScope::Full), None, "h", &cat),
            Err(ScopeError::ConflictingSelectors)
        ));
        assert!(matches!(parse_window_coord("w0:active"), Err(ScopeError::InvalidWindowCoord(_))));
        assert!(parse_pane_list("1,2, 3").unwrap() == vec![1, 2, 3]);
        assert!(parse_pane_list("").is_err());
        assert!(parse_pane_list("1,nope").is_err());
    }

    #[test]
    fn action_policy_is_fail_closed_for_scoped_clients() {
        let pane_scope = ResolvedScope { session: "parked-s".into(), pane_filter: Some(BTreeSet::from([20])) };
        assert!(!pane_scope.allows_action(&Action::CopyModeToggle));
        assert!(!pane_scope.allows_action(&Action::ScrollPageAdvance));
        assert!(!pane_scope.allows_action(&Action::FocusPane(20)));
        assert!(!pane_scope.allows_action(&Action::FocusPane(10)));
        assert!(!pane_scope.allows_action(&Action::Quit));
        assert!(!pane_scope.allows_action(&Action::QuitEnd));
        assert!(!pane_scope.allows_action(&Action::ForceQuit));
        assert!(!pane_scope.allows_action(&Action::ClosePane));
        assert!(!pane_scope.allows_action(&Action::SplitHorizontal));
        assert!(!pane_scope.allows_action(&Action::SessionEnd { name: None, delete: false }));

        let sess_scope = ResolvedScope { session: "parked-s".into(), pane_filter: None };
        assert!(sess_scope.allows_action(&Action::CopyModeToggle));
        assert!(sess_scope.allows_action(&Action::SplitHorizontal));
        assert!(sess_scope.allows_action(&Action::FocusPane(10)));
        assert!(!sess_scope.allows_action(&Action::PasteClipboard));
        assert!(!sess_scope.allows_action(&Action::Yank));
        assert!(!sess_scope.allows_action(&Action::LinksYank));
        assert!(!sess_scope.allows_action(&Action::ConfigSet("theme".into(), "green".into())));
        assert!(!sess_scope.allows_action(&Action::SessionRestore("other".into())));
        assert!(!sess_scope.allows_action(&Action::RemoteExec { selector: "all".into(), command: "id".into() }));
        assert!(!sess_scope.allows_action(&Action::TabSelect(1)));
        assert!(!sess_scope.allows_action(&Action::Quit));
        assert!(!sess_scope.allows_action(&Action::SessionEnd { name: None, delete: false }));
    }
}
