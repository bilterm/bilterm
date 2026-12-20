# Scoped Remote Attach (`--session` / `--window` / `--pane`) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Enable remote and local `bilterm attach`, `bilterm thin`, and `bilterm remote attach` clients to attach strictly to one active or parked session (or one window/pane subset within it) without disturbing the host's active session, main `SizeOwner`, or unrelated panes.

**Architecture:** Extend `ClientMsg::Attach` backward-compatibly with optional `scope: Option<AttachScope>` and `window: Option<String>` (`skip_serializing_if = "Option::is_none"` so v1/v2 golden vectors stay byte-identical), backed by a pure `src/attach/scope.rs` module for parsing, `validate_safe_name` checks, `ScopeCatalog` resolution, and fail-closed `Action` allowlisting. Publish a live `ScopeCatalog` snapshot through `AttachHub`, give each scoped client an independent `watch` stream and viewport dimensions outside the main `SizeOwner`, render scoped v1 frames via `HostView::frames_scoped` and scoped v2 screens via `HostView::compose_scoped`, and isolate `PaneInput`/`Act`/v2 `Event` dispatch directly against the active or parked `BackgroundSessionState` without ever calling `switch_or_create_session`.

**Tech Stack:** Rust 2024 (`1.88+`), `serde` / `serde_json`, `tokio` (`sync::{mpsc, watch}`), `ratatui 0.30.2`, `tracing`, `scripts/verify.sh`.

## Global Constraints

- **Wire Compatibility:** `ClientMsg::Attach` already has `session: String` and `pane_filter: Option<Vec<PaneId>>` (`src/attach/msg.rs:72`, `ATTACH_PROTO_V1 = 1`, `ATTACH_PROTO_VERSION = 2`). New fields `scope` and `window` MUST use `#[serde(default, skip_serializing_if = "Option::is_none")]` so `src/attach/golden_tests.rs` and `src/attach/v2_golden_tests.rs` pass byte-for-byte unchanged.
- **No Silent Fallback:** Unknown session names, invalid session names, unknown `--window` coordinates, conflicting `--window` + `--pane`, empty `pane_filter`, or nonexistent `PaneId`s MUST fail the attach handshake immediately with `HostMsg::Error { code: ErrorCode::BadRequest, message }` and close with `ConnEnd::Refused`.
- **Host UI Isolation:** Scoped rendering and input routing for parked `background_sessions` MUST NOT call `switch_or_create_session`, mutate `wm.panes`, mutate `wm.config.history_session`, mutate `wm.active_pane_id()`, or steal the host's main `SizeOwner`.
- **Security (`SEC-R01..04`):** Validate every session name via `crate::secure_fs::validate_safe_name`; cap `panes.len() <= MAX_PANE_FILTER` and string lengths `<= MAX_HELLO_STRING_BYTES`; scope cannot be escalated after handshake; `--ro` continues blocking all input; `Act` for scoped clients uses a strict allowlist; host-wide OSC 52 / bell notices never forward to scoped clients.
- **In-Process CLI Preservation:** `bilterm -s <name>` and `bilterm --session <name>` without `--thin`, `--remote`, or `--socket` MUST continue selecting the in-process UI (`src/main.rs:810`, `src/thin/mod.rs:484`).
- **Size Ceiling (`ARCH-R04`):** Every Rust source file under `src/**/*.rs` stays `<= 1000` lines (hard backstop `1200`).
- **Verification Discipline:** Always run `scripts/verify.sh` with `--only` / `--quick` (no bare `cargo test` reading verbose output); pass `-q` to ad-hoc `cargo` checks.
- **Exact File Inventory Rule:** Existing `ClientMsg::Attach` struct literals appear in 15 files (updated in Task 1): `src/attach/conn.rs`, `src/attach/client/link.rs`, `src/attach/conn_tests.rs`, `src/attach/msg_tests.rs`, `src/attach/golden_tests.rs`, `src/attach/v2_golden_tests.rs`, `src/attach/v2_conn_tests.rs`, `src/attach/stream_tests.rs`, `src/attach/input_tests.rs`, `src/attach/input_route_tests.rs`, `src/attach/sideband_route_tests.rs`, `src/attach/surface_route_tests.rs`, `src/attach/gui_pixel_route_tests.rs`, `src/attach/url_route_tests.rs`, `tests/attach_proxy_e2e.rs`. Existing `ComposeOpts` literals appear in 4 files (updated in Task 5): `src/attach/client/link.rs`, `src/thin/mod.rs`, `src/thin/gui/mod.rs`, `src/thin/gui/session_tests.rs`.

## Parallel Execution Map

| Wave | Tasks | Disjoint Files Owned | Dependencies |
|------|-------|----------------------|--------------|
| **Wave 1** | Task 1 (`AttachScope`, `ScopeCatalog`, `ClientMsg::Attach`) | `src/attach/scope.rs`, `src/attach/mod.rs`, `src/attach/msg.rs`, mechanical `scope: None, window: None` in the 15 `ClientMsg::Attach` literal sites | None |
| **Wave 2** | Task 2 (HostView scoped export & parked input)<br>Task 3 (`AttachHub` scoped streams & `SizeOwner` isolation)<br>Task 4 (v2 `compose_scoped`)<br>Task 5 (CLI flags, `Link`, `thin::transport`, `thin::mod`, `remote_cli`) | **T2:** `src/wm/host_view.rs`, `src/wm/host_view_tests.rs`, `src/wm/pane_input.rs`<br>**T3:** `src/attach/hub.rs`<br>**T4:** `src/wm/host_compose_scoped.rs`, `src/wm/host_compose.rs`<br>**T5:** `src/attach/client/link.rs`, `src/attach/client/mod.rs`, `src/attach/client/tui.rs`, `src/thin/transport.rs`, `src/thin/mod.rs`, `src/thin/gui/mod.rs`, `src/thin/gui/session_tests.rs`, `src/remote_cli.rs` | Wave 1 complete |
| **Wave 3** | Task 6 (Handshake validation & scoped `conn`)<br>Task 7 (Control-plane publish & isolated input dispatch) | **T6:** `src/attach/conn.rs`, `src/attach/conn_compose.rs`<br>**T7:** `src/api/rpc_attach.rs`, `src/api/host_compose.rs` | Wave 2 complete |
| **Wave 4** | Task 8 (E2E `tests/scoped_attach.rs` & final gate) | `tests/scoped_attach.rs` | Wave 3 complete |

---

### Task 1: `AttachScope`, `ScopeCatalog`, and Backward-Compatible `ClientMsg::Attach`

**Files:**
- Create: `src/attach/scope.rs`
- Modify: `src/attach/mod.rs:1-32`
- Modify: `src/attach/msg.rs:70-74,210-217`
- Modify (mechanical `scope: None, window: None` only): `src/attach/conn.rs:517`, `src/attach/client/link.rs:131,145`, `src/attach/conn_tests.rs:38`, `src/attach/msg_tests.rs:29,96,125`, `src/attach/golden_tests.rs:23`, `src/attach/v2_golden_tests.rs:42`, `src/attach/v2_conn_tests.rs:114`, `src/attach/stream_tests.rs:106`, `src/attach/input_tests.rs:74`, `src/attach/input_route_tests.rs:149,463`, `src/attach/sideband_route_tests.rs:100`, `src/attach/surface_route_tests.rs:111`, `src/attach/gui_pixel_route_tests.rs:126`, `src/attach/url_route_tests.rs:150`, `tests/attach_proxy_e2e.rs:154`
- Test: inline unit tests in `src/attach/scope.rs` and `src/attach/msg_tests.rs`

**Interfaces:**
- Consumes: `crate::attach::compose::SCREEN_SESSION`, `crate::attach::limits::{MAX_HELLO_STRING_BYTES, MAX_PANE_FILTER}`, `crate::attach::msg::PaneId`, `crate::action::Action`, `crate::secure_fs::validate_safe_name`.
- Produces:
  - `pub const SCOPE_SESSION_PREFIX: &str = "@scope:";`
  - `#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)] #[serde(rename_all = "snake_case")] pub enum AttachScope { Full, Session(String), Panes { session: Option<String>, panes: Vec<PaneId> } }`
  - `#[derive(Clone, Debug, PartialEq, Eq)] pub struct ResolvedScope { pub session: String, pub pane_filter: Option<BTreeSet<PaneId>> }` with `is_pane_scoped(&self) -> bool`, `allows_pane(&self, pane: PaneId) -> bool`, `allows_action(&self, action: &Action) -> bool`, `pane_filter_vec(&self) -> Option<Vec<PaneId>>`, `default_pane(&self, session_panes: &[PaneId]) -> Option<PaneId>`
  - `#[derive(Clone, Debug, Default, PartialEq, Eq)] pub struct SessionCatalog { pub name: String, pub active: bool, pub panes: Vec<PaneId>, pub window_order: Vec<PaneId> }`
  - `#[derive(Clone, Debug, Default, PartialEq, Eq)] pub struct ScopeCatalog { pub active_session: String, pub sessions: BTreeMap<String, SessionCatalog> }`
  - `#[derive(Clone, Debug, PartialEq, Eq)] pub struct ParsedWindow { pub index: usize, pub session: Option<String> }`
  - `#[derive(Clone, Debug, PartialEq, Eq)] pub enum ScopeError { InvalidSessionName(String), InvalidWindowCoord(String), ConflictingSelectors, EmptyPaneFilter, UnknownSession(String), UnknownWindow { session: String, coord: String }, UnknownPane { session: String, pane: PaneId } }`
  - `pub fn parse_window_coord(raw: &str) -> Result<ParsedWindow, ScopeError>`
  - `pub fn parse_pane_list(raw: &str) -> Result<Vec<PaneId>, String>`
  - `pub fn validate_scope_field(scope: &AttachScope) -> Result<(), &'static str>`
  - `pub fn attach_requests_scope(session: &str, pane_filter: Option<&[PaneId]>, scope: Option<&AttachScope>, window: Option<&str>, host_name: &str) -> bool`
  - `pub fn resolve_attach_scope(session: &str, pane_filter: Option<&[PaneId]>, scope: Option<&AttachScope>, window: Option<&str>, host_name: &str, catalog: &ScopeCatalog) -> Result<Option<ResolvedScope>, ScopeError>`
  - `ClientMsg::Attach { session: String, role: Role, cols: u16, rows: u16, #[serde(default)] pane_filter: Option<Vec<PaneId>>, #[serde(default, skip_serializing_if = "Option::is_none")] scope: Option<AttachScope>, #[serde(default, skip_serializing_if = "Option::is_none")] window: Option<String> }`

- [ ] **Step 1: Write the failing unit tests in `src/attach/scope.rs` and `src/attach/msg_tests.rs`**

Create `src/attach/scope.rs` starting with the `#[cfg(test)] mod tests` suite and minimal stubs so compilation fails on missing logic (or write the tests first and run `verify.sh`):

```rust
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
        assert!(matches!(parse_window_coord("w0:active"), Err(ScopeError::InvalidWindowCoord(_))));
        assert!(parse_pane_list("1,2, 3").unwrap() == vec![1, 2, 3]);
        assert!(parse_pane_list("").is_err());
        assert!(parse_pane_list("1,nope").is_err());
    }

    #[test]
    fn action_policy_is_fail_closed_for_scoped_clients() {
        let pane_scope = ResolvedScope { session: "parked-s".into(), pane_filter: Some(BTreeSet::from([20])) };
        assert!(pane_scope.allows_action(&Action::CopyModeToggle));
        assert!(pane_scope.allows_action(&Action::ScrollPageAdvance));
        assert!(pane_scope.allows_action(&Action::FocusPane(20)));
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
        assert!(!sess_scope.allows_action(&Action::Quit));
        assert!(!sess_scope.allows_action(&Action::SessionEnd { name: None, delete: false }));
    }
}
```

Add to `src/attach/msg_tests.rs` inside `every_client_message_round_trips` (and add a dedicated `attach_scope_round_trips_and_omits_when_none` test):

```rust
#[test]
fn attach_scope_round_trips_and_omits_when_none() {
    use super::scope::AttachScope;
    let plain = ClientMsg::Attach {
        session: "main".into(),
        role: Role::Rw,
        cols: 80,
        rows: 24,
        pane_filter: None,
        scope: None,
        window: None,
    };
    let json = serde_json::to_string(&plain).unwrap();
    assert!(!json.contains("\"scope\"") && !json.contains("\"window\""), "{json}");
    rt_client(ClientMsg::Attach {
        session: "@screen".into(),
        role: Role::Rw,
        cols: 80,
        rows: 24,
        pane_filter: None,
        scope: Some(AttachScope::Panes { session: Some("parked-s".into()), panes: vec![2] }),
        window: None,
    });
    rt_client(ClientMsg::Attach {
        session: "h".into(),
        role: Role::Ro,
        cols: 80,
        rows: 24,
        pane_filter: None,
        scope: Some(AttachScope::Session("ops".into())),
        window: Some("w1:ops".into()),
    });
    let unsafe_scope = ClientMsg::Attach {
        session: "h".into(),
        role: Role::Rw,
        cols: 80,
        rows: 24,
        pane_filter: None,
        scope: Some(AttachScope::Session("../evil".into())),
        window: None,
    };
    assert!(unsafe_scope.validate().is_err());
    let empty_panes = ClientMsg::Attach {
        session: "h".into(),
        role: Role::Rw,
        cols: 80,
        rows: 24,
        pane_filter: None,
        scope: Some(AttachScope::Panes { session: None, panes: vec![] }),
        window: None,
    };
    assert!(empty_panes.validate().is_err());
}
```

- [ ] **Step 2: Run verify to confirm tests fail**

Run: `bash scripts/verify.sh --only unit`
Expected: FAIL (`unresolved module scope` / `no field scope on ClientMsg::Attach`).

- [ ] **Step 3: Implement `src/attach/scope.rs`, update `src/attach/mod.rs` and `src/attach/msg.rs`, and add `scope: None, window: None` to the 15 `ClientMsg::Attach` sites**

Full implementation of `src/attach/scope.rs` (before `#[cfg(test)]`):

```rust
//! Scoped remote attach model (`AttachScope`), host session catalog, window-coordinate parsing,
//! handshake resolution, and fail-closed action policy (Spec 5).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::compose::SCREEN_SESSION;
use super::limits::{MAX_HELLO_STRING_BYTES, MAX_PANE_FILTER};
use super::msg::PaneId;
use crate::action::Action;
use crate::secure_fs::validate_safe_name;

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
            return match action {
                Action::Scrollback { .. }
                | Action::ScrollModeSet(_)
                | Action::ScrollModeTogglePage
                | Action::ScrollPageAdvance
                | Action::ScrollPageBack
                | Action::CopyModeToggle
                | Action::DeckNext
                | Action::DeckPrev
                | Action::Clear
                | Action::Repaint => true,
                Action::FocusPane(id) => self.allows_pane(*id),
                _ => false,
            };
        }
        // Session-scoped clients may operate inside their session, never quit/switch/destroy host state.
        !matches!(
            action,
            Action::Quit
                | Action::QuitEnd
                | Action::ForceQuit
                | Action::SessionEnd { .. }
                | Action::SessionManage(_)
                | Action::SessionTreeCommand(_)
                | Action::SessionMap(_)
                | Action::SessionFind(_)
                | Action::SessionOnEmpty(_)
                | Action::Daemon(_)
                | Action::DaemonSupervisor(_)
                | Action::Hosts(_)
                | Action::RestoreAll
                | Action::RestoreNow(_)
                | Action::FocusPaneNamed(_)
        ) && match action {
            Action::FocusPane(id) => self.allows_pane(*id),
            _ => true,
        }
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
    let index = idx_part.parse::<usize>().ok().filter(|&n| n >= 1).ok_or_else(|| ScopeError::InvalidWindowCoord(raw.to_string()))?;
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

/// Wire bounds check called by `ClientMsg::validate`.
pub fn validate_scope_field(scope: &AttachScope) -> Result<(), &'static str> {
    match scope {
        AttachScope::Full => Ok(()),
        AttachScope::Session(s) => check_session_name(s).map_err(|_| "scope session"),
        AttachScope::Panes { session, panes } => {
            if let Some(s) = session {
                check_session_name(s).map_err(|_| "scope session")?;
            }
            if panes.is_empty() || panes.len() > MAX_PANE_FILTER {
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

    let effective = if let Some(s) = scope {
        s.clone()
    } else if session == SCREEN_SESSION {
        AttachScope::Full
    } else if let Some(s) = session.strip_prefix(SCOPE_SESSION_PREFIX) {
        check_session_name(s)?;
        match pane_filter {
            Some(panes) => AttachScope::Panes { session: Some(s.to_string()), panes: panes.to_vec() },
            None => AttachScope::Session(s.to_string()),
        }
    } else if let Some(panes) = pane_filter {
        let sess = (session != host_name && session != "main").then(|| session.to_string());
        AttachScope::Panes { session: sess, panes: panes.to_vec() }
    } else if session == host_name || session == "main" {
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
```

In `src/attach/mod.rs`, add `pub mod scope;`.

In `src/attach/msg.rs`:
- Update `ClientMsg::Attach` (line 72):
```rust
    Attach {
        session: String,
        role: Role,
        cols: u16,
        rows: u16,
        #[serde(default)]
        pane_filter: Option<Vec<PaneId>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<super::scope::AttachScope>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window: Option<String>,
    },
```
- Update `ClientMsg::validate` (lines 210-217):
```rust
            Self::Attach { session, cols, rows, pane_filter, scope, window, .. } => {
                s(session, "session")?;
                limits::validate_dims(*cols, *rows).map_err(|_| MsgError::Invalid("attach size"))?;
                if pane_filter.as_ref().is_some_and(|p| p.len() > MAX_PANE_FILTER) {
                    return Err(MsgError::Invalid("pane_filter"));
                }
                if let Some(sc) = scope {
                    super::scope::validate_scope_field(sc).map_err(MsgError::Invalid)?;
                }
                if let Some(w) = window {
                    super::scope::parse_window_coord(w).map_err(|_| MsgError::Invalid("window"))?;
                }
                Ok(())
            }
```
- Add `scope: None, window: None` (or `..` in match arms) in all 15 listed existing `ClientMsg::Attach` files (`src/attach/conn.rs:517`, `src/attach/client/link.rs:131,145`, `src/attach/conn_tests.rs:38`, `src/attach/msg_tests.rs:29,96,125`, `src/attach/golden_tests.rs:23`, `src/attach/v2_golden_tests.rs:42`, `src/attach/v2_conn_tests.rs:114`, `src/attach/stream_tests.rs:106`, `src/attach/input_tests.rs:74`, `src/attach/input_route_tests.rs:149,463`, `src/attach/sideband_route_tests.rs:100`, `src/attach/surface_route_tests.rs:111`, `src/attach/gui_pixel_route_tests.rs:126`, `src/attach/url_route_tests.rs:150`, `tests/attach_proxy_e2e.rs:154`).

- [ ] **Step 4: Run verify to confirm tests and goldens pass**

Run: `bash scripts/verify.sh --only clippy unit t:attach_proxy_e2e`
Expected: `PASS ...` (including unchanged `golden_tests` and `v2_golden_tests`).

- [ ] **Step 5: Commit**

```bash
git add src/attach/scope.rs src/attach/mod.rs src/attach/msg.rs src/attach/conn.rs src/attach/client/link.rs src/attach/conn_tests.rs src/attach/msg_tests.rs src/attach/golden_tests.rs src/attach/v2_golden_tests.rs src/attach/v2_conn_tests.rs src/attach/stream_tests.rs src/attach/input_tests.rs src/attach/input_route_tests.rs src/attach/sideband_route_tests.rs src/attach/surface_route_tests.rs src/attach/gui_pixel_route_tests.rs src/attach/url_route_tests.rs tests/attach_proxy_e2e.rs
git commit -m "feat(attach): add AttachScope, ScopeCatalog, and wire-compatible Attach fields"
```

---

### Task 2: Host-Side Scoped View Export & Parked Input Routing (Wave 2 — Parallel)

**Files:**
- Modify: `src/wm/host_view.rs:1-63`
- Modify: `src/wm/pane_input.rs:1-56`
- Test: `src/wm/host_view_tests.rs` and inline tests in `src/wm/pane_input.rs`

**Interfaces:**
- Consumes: `crate::attach::scope::{ResolvedScope, ScopeCatalog, SessionCatalog}` (Task 1), `WindowManager::ordered_pane_ids`, `BackgroundSessionState::ordered_window_ids`, `CompositePane::{vt, title, is_read_only, write_input, refresh_line_discipline}`.
- Produces:
  - `HostView::scope_catalog(&self) -> ScopeCatalog`
  - `HostView::layout_scoped(&self, scope: &ResolvedScope) -> WireLayout`
  - `HostView::frames_scoped(&self, scope: &ResolvedScope) -> HostFrames`
  - `WindowManager::pane_input_allowed_in_session(&self, session: &str, pane: PaneId) -> Result<(), String>`
  - `WindowManager::pane_input_bytes_in_session(&mut self, session: &str, pane: PaneId, bytes: &[u8]) -> Result<(), String>`

- [ ] **Step 1: Write failing tests in `src/wm/host_view_tests.rs` and `src/wm/pane_input.rs`**

Append to `src/wm/host_view_tests.rs`:

```rust
#[test]
fn scoped_frames_and_catalog_serve_parked_session_without_switching_active() {
    use crate::attach::scope::ResolvedScope;
    use std::collections::BTreeSet;

    let mut wm = WindowManager::new_headless(24, 80);
    let active_orig = wm.config().history_session.clone();
    wm.pane_mut(1).unwrap().process_pty_output(b"ACTIVE-ONLY");
    let second = wm.split_focused(SplitDirection::Vertical).unwrap();
    wm.pane_mut(second).unwrap().process_pty_output(b"PARKED-PANE-2");
    wm.pane_mut(1).unwrap().process_pty_output(b"PARKED-PANE-1");
    let parked_name = wm.config().history_session.clone();
    wm.switch_or_create_session("other").unwrap();
    wm.pane_mut(1).unwrap().process_pty_output(b"OTHER-ACTIVE");
    assert_eq!(wm.config().history_session, "other");
    assert_ne!(active_orig, "other");

    let cat = wm.host_view().scope_catalog();
    assert_eq!(cat.active_session, "other");
    assert!(cat.sessions["other"].active);
    assert!(!cat.sessions[&parked_name].active);
    assert!(cat.sessions[&parked_name].panes.contains(&second));

    let scope = ResolvedScope { session: parked_name.clone(), pane_filter: Some(BTreeSet::from([second])) };
    let frames = wm.host_view().frames_scoped(&scope);
    assert_eq!(frames.layout.panes.len(), 1);
    assert_eq!(frames.layout.panes[0].id, second);
    assert_eq!(frames.layout.active, second);
    assert!(frames.panes.contains_key(&second));
    assert!(!frames.panes.contains_key(&1));
    assert!(frames.panes[&second].snapshot().contents().contains("PARKED-PANE-2"));
    assert_eq!(wm.config().history_session, "other", "host active session must never switch");
}
```

Append to `src/wm/pane_input.rs::tests`:

```rust
    #[test]
    fn parked_session_input_is_scoped_and_honors_read_only() {
        let mut wm = WindowManager::new_headless(24, 80);
        let parked = wm.config().history_session.clone();
        let p2 = wm.split_focused(crate::wm::SplitDirection::Vertical).unwrap();
        wm.pane_mut(p2).unwrap().set_read_only(true);
        wm.switch_or_create_session("front").unwrap();
        assert!(wm.pane_input_allowed_in_session(&parked, 1).is_ok());
        assert!(wm.pane_input_allowed_in_session(&parked, p2).unwrap_err().contains("read-only"));
        assert!(wm.pane_input_allowed_in_session(&parked, 999).is_err());
        assert!(wm.pane_input_allowed_in_session("missing", 1).is_err());
        assert!(wm.pane_input_bytes_in_session(&parked, p2, b"x").is_err());
        assert_eq!(wm.config().history_session, "front");
    }
```

- [ ] **Step 2: Run verify to confirm tests fail**

Run: `bash scripts/verify.sh --only unit`
Expected: FAIL (`no method named scope_catalog / frames_scoped / pane_input_allowed_in_session`).

- [ ] **Step 3: Implement `HostView` scoped methods in `src/wm/host_view.rs` and parked input helpers in `src/wm/pane_input.rs`**

In `src/wm/host_view.rs`, add:

```rust
    /// Live snapshot of active and parked sessions for handshake scope resolution.
    pub fn scope_catalog(&self) -> crate::attach::scope::ScopeCatalog {
        use crate::attach::scope::{ScopeCatalog, SessionCatalog};
        let active_session = self.wm.config.history_session.clone();
        let mut sessions = std::collections::BTreeMap::new();
        sessions.insert(
            active_session.clone(),
            SessionCatalog {
                name: active_session.clone(),
                active: true,
                panes: self.wm.panes.keys().copied().collect(),
                window_order: self.wm.ordered_pane_ids(),
            },
        );
        for (name, bg) in &self.wm.window_manage.background_sessions {
            sessions.insert(
                name.clone(),
                SessionCatalog {
                    name: name.clone(),
                    active: false,
                    panes: bg.panes.keys().copied().collect(),
                    window_order: bg.ordered_window_ids(),
                },
            );
        }
        ScopeCatalog { active_session, sessions }
    }

    fn session_parts(
        &self,
        session: &str,
    ) -> Option<(&std::collections::BTreeMap<PaneId, crate::pane::CompositePane>, &[PaneId], PaneId)> {
        if session == self.wm.config.history_session {
            return Some((&self.wm.panes, self.wm.z_stack.order(), self.wm.active_pane_id()));
        }
        let bg = self.wm.window_manage.background_sessions.get(session)?;
        let active = bg.z_stack.top().or_else(|| bg.panes.keys().next().copied()).unwrap_or(0);
        Some((&bg.panes, bg.z_stack.order(), active))
    }

    /// Scoped layout for `scope` (reads active or parked session without switching host UI).
    pub fn layout_scoped(&self, scope: &crate::attach::scope::ResolvedScope) -> WireLayout {
        let Some((panes_map, z_order_raw, active_raw)) = self.session_parts(&scope.session) else {
            return WireLayout::default();
        };
        let panes: Vec<WirePaneInfo> = panes_map
            .iter()
            .filter(|(id, _)| scope.allows_pane(**id))
            .take(MAX_PANE_FILTER)
            .map(|(&id, p)| {
                let (rows, cols) = p.vt().size();
                WirePaneInfo { id, title: clamp_title(p.title()), rows, cols, read_only: p.is_read_only() }
            })
            .collect();
        let z_order: Vec<PaneId> = z_order_raw.iter().copied().filter(|id| panes.iter().any(|p| p.id == *id)).collect();
        let active = if panes.iter().any(|p| p.id == active_raw) {
            active_raw
        } else {
            panes.first().map_or(0, |p| p.id)
        };
        WireLayout { panes, z_order, active }
    }

    /// One tick's scoped export containing only panes allowed by `scope`.
    pub fn frames_scoped(&self, scope: &crate::attach::scope::ResolvedScope) -> HostFrames {
        let layout = self.layout_scoped(scope);
        let Some((panes_map, _, _)) = self.session_parts(&scope.session) else {
            return HostFrames::default();
        };
        let panes = layout
            .panes
            .iter()
            .filter_map(|p| panes_map.get(&p.id).map(|pane| (p.id, PaneFrame::new(pane.vt().snapshot()))))
            .collect();
        HostFrames { layout, panes }
    }
```

In `src/wm/pane_input.rs`, add:

```rust
    /// Checks whether raw bytes may be written to `pane` inside `session` (active or parked).
    pub fn pane_input_allowed_in_session(&self, session: &str, pane: PaneId) -> Result<(), String> {
        let target = if session == self.config.history_session {
            self.panes.get(&pane)
        } else {
            let Some(bg) = self.window_manage.background_sessions.get(session) else {
                return Err(format!("session '{session}' not found"));
            };
            bg.panes.get(&pane)
        };
        match target {
            None => Err(format!("pane #{pane} not found in session '{session}'")),
            Some(p) if p.is_read_only() => Err(format!("pane #{pane} is locked read-only (PROT)")),
            Some(_) => Ok(()),
        }
    }

    /// Routes raw bytes directly to `pane` in active or parked `session` without switching host focus.
    /// Honors `is_read_only()` and refreshes the line discipline (`!ECHO` guard).
    pub fn pane_input_bytes_in_session(&mut self, session: &str, pane: PaneId, bytes: &[u8]) -> Result<(), String> {
        self.pane_input_allowed_in_session(session, pane)?;
        if session == self.config.history_session {
            let p = self.panes.get_mut(&pane).ok_or_else(|| format!("pane #{pane} not found in session '{session}'"))?;
            p.refresh_line_discipline();
            p.write_input(bytes).map_err(|e| format!("Attach input error: {e}"))?;
            self.note_pane_message(pane, "attach", std::time::Instant::now());
            return Ok(());
        }
        let bg = self
            .window_manage
            .background_sessions
            .get_mut(session)
            .ok_or_else(|| format!("session '{session}' not found"))?;
        let p = bg.panes.get_mut(&pane).ok_or_else(|| format!("pane #{pane} not found in session '{session}'"))?;
        p.refresh_line_discipline();
        p.write_input(bytes).map_err(|e| format!("Attach input error: {e}"))
    }
```

- [ ] **Step 4: Run verify to confirm tests pass**

Run: `bash scripts/verify.sh --only clippy unit`
Expected: `PASS ...`.

- [ ] **Step 5: Commit**

```bash
git add src/wm/host_view.rs src/wm/host_view_tests.rs src/wm/pane_input.rs
git commit -m "feat(wm): add scoped HostView export and parked session input routing"
```

---

### Task 3: `AttachHub` Independent Scoped Streams & `SizeOwner` Isolation (Wave 2 — Parallel)

**Files:**
- Modify: `src/attach/hub.rs:1-281`
- Test: inline `#[cfg(test)] mod tests` in `src/attach/hub.rs`

**Interfaces:**
- Consumes: `crate::attach::scope::{ResolvedScope, ScopeCatalog}` (Task 1), `crate::attach::diff::PaneFrame`, `crate::attach::session::HostFrames`.
- Produces:
  - `#[derive(Clone, Debug)] pub struct ScopedClientInfo { pub id: ClientId, pub scope: ResolvedScope, pub cols: u16, pub rows: u16, pub screen: bool }`
  - `AttachHub::set_catalog(&self, catalog: ScopeCatalog)`
  - `AttachHub::catalog(&self) -> ScopeCatalog`
  - `AttachHub::join_scoped(self: &Arc<Self>, id: ClientId, scope: ResolvedScope, screen: bool, cols: u16, rows: u16) -> Result<Joined, SizeError>`
  - `AttachHub::scope_of(&self, id: ClientId) -> Option<ResolvedScope>`
  - `AttachHub::scoped_clients(&self, screen: bool) -> Vec<ScopedClientInfo>`
  - `AttachHub::publish_scoped_frames(&self, id: ClientId, frames: HostFrames)`
  - `AttachHub::publish_scoped_screen(&self, id: ClientId, screen: PaneFrame, gui: bool)`
  - Existing `resize`, `resize_event`, `activity`, `leave`, `has_clients`, `client_count` isolate scoped clients from `SizeOwner`.

- [ ] **Step 1: Write failing unit tests in `src/attach/hub.rs`**

Append to `src/attach/hub.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::attach::msg::Role;
    use crate::attach::scope::SessionCatalog;
    use std::collections::BTreeSet;

    #[test]
    fn scoped_client_does_not_steal_or_shrink_main_size_owner() {
        let hub = Arc::new(AttachHub::new());
        let _full = hub.join(1, Role::Rw, 180, 50).unwrap();
        assert_eq!(hub.applied_size(), Some((180, 50)));
        assert_eq!(hub.lock().owner.owner(), Some(1));

        let scope = ResolvedScope { session: "parked-s".into(), pane_filter: Some(BTreeSet::from([2])) };
        let scoped = hub.join_scoped(2, scope.clone(), false, 80, 24).unwrap();
        assert_eq!(hub.applied_size(), Some((180, 50)), "scoped attach must not shrink host");
        assert_eq!(hub.lock().owner.owner(), Some(1), "scoped attach must not steal owner");
        assert_eq!(hub.scope_of(2), Some(scope));
        assert_eq!(hub.scope_of(1), None);
        assert!(hub.resize(2, 60, 20).is_ok());
        assert_eq!(hub.applied_size(), Some((180, 50)));
        assert_eq!(hub.scoped_clients(false)[0].cols, 60);
        hub.activity(2);
        assert_eq!(hub.lock().owner.owner(), Some(1));
        assert_eq!(hub.client_count(), 2);
        drop(scoped);
        assert_eq!(hub.scope_of(2), None);
        assert!(hub.scoped_clients(false).is_empty());
    }

    #[test]
    fn catalog_round_trips_through_hub() {
        let hub = AttachHub::new();
        let mut sessions = BTreeMap::new();
        sessions.insert("ops".into(), SessionCatalog { name: "ops".into(), active: true, panes: vec![1], window_order: vec![1] });
        let cat = ScopeCatalog { active_session: "ops".into(), sessions };
        hub.set_catalog(cat.clone());
        assert_eq!(hub.catalog(), cat);
    }
}
```

- [ ] **Step 2: Run verify to confirm tests fail**

Run: `bash scripts/verify.sh --only unit`
Expected: FAIL (`no method named join_scoped / set_catalog`).

- [ ] **Step 3: Implement scoped hub state and methods in `src/attach/hub.rs`**

Add imports `use super::limits::validate_dims;` and `use super::scope::{ResolvedScope, ScopeCatalog};`. Add:

```rust
/// Read-only view of one connected scoped client for host publishing.
#[derive(Clone, Debug)]
pub struct ScopedClientInfo {
    pub id: ClientId,
    pub scope: ResolvedScope,
    pub cols: u16,
    pub rows: u16,
    pub screen: bool,
}

struct ScopedEntry {
    scope: ResolvedScope,
    cols: u16,
    rows: u16,
    screen: bool,
    tx: watch::Sender<Arc<Published>>,
}
```

Extend `State`:
```rust
struct State {
    owner: SizeOwner,
    pending_apply: Option<(u16, u16)>,
    replies: BTreeMap<ClientId, mpsc::Sender<HostMsg>>,
    scoped: BTreeMap<ClientId, ScopedEntry>,
    catalog: ScopeCatalog,
}
```

Initialize `scoped: BTreeMap::new(), catalog: ScopeCatalog::default()` in `AttachHub::new()`. Update `leave`, `resize`, `resize_event`, `activity`, and add the new methods:

```rust
    pub fn set_catalog(&self, catalog: ScopeCatalog) {
        self.lock().catalog = catalog;
    }

    pub fn catalog(&self) -> ScopeCatalog {
        self.lock().catalog.clone()
    }

    /// Joins a scoped client with its own watch channel and independent viewport size.
    /// Deliberately bypasses `SizeOwner` so spot-checking cannot shrink the main workspace.
    pub fn join_scoped(
        self: &Arc<Self>,
        id: ClientId,
        scope: ResolvedScope,
        screen: bool,
        cols: u16,
        rows: u16,
    ) -> Result<Joined, SizeError> {
        validate_dims(cols, rows)?;
        let (rtx, rrx) = mpsc::channel(REPLY_QUEUE);
        let (ftx, frx) = watch::channel(Arc::new(Published { owner: Some(id), size: Some((cols, rows)), ..Published::default() }));
        let mut st = self.lock();
        if st.replies.contains_key(&id) {
            return Err(SizeError::DuplicateClient);
        }
        if st.replies.len() >= MAX_ATTACH_CLIENTS {
            return Err(SizeError::TooManyClients);
        }
        st.replies.insert(id, rtx);
        st.scoped.insert(id, ScopedEntry { scope, cols, rows, screen, tx: ftx });
        drop(st);
        Ok(Joined { guard: LeaveGuard { hub: self.clone(), id }, replies: rrx, frames: frx })
    }

    pub fn scope_of(&self, id: ClientId) -> Option<ResolvedScope> {
        self.lock().scoped.get(&id).map(|e| e.scope.clone())
    }

    pub fn scoped_clients(&self, screen: bool) -> Vec<ScopedClientInfo> {
        self.lock()
            .scoped
            .iter()
            .filter(|(_, e)| e.screen == screen)
            .map(|(&id, e)| ScopedClientInfo { id, scope: e.scope.clone(), cols: e.cols, rows: e.rows, screen: e.screen })
            .collect()
    }

    pub fn publish_scoped_frames(&self, id: ClientId, frames: HostFrames) {
        let Some((tx, cols, rows)) = self.lock().scoped.get(&id).map(|e| (e.tx.clone(), e.cols, e.rows)) else { return };
        tx.send_replace(Arc::new(Published {
            frames: Arc::new(frames),
            owner: Some(id),
            size: Some((cols, rows)),
            ..Published::default()
        }));
    }

    pub fn publish_scoped_screen(&self, id: ClientId, screen: PaneFrame, gui: bool) {
        let Some((tx, cols, rows)) = self.lock().scoped.get(&id).map(|e| (e.tx.clone(), e.cols, e.rows)) else { return };
        let frame = Some(Arc::new(screen));
        let mut gui_clients = BTreeSet::new();
        if gui {
            gui_clients.insert(id);
        }
        tx.send_replace(Arc::new(Published {
            screen: if gui { None } else { frame.clone() },
            gui_screen: if gui { frame } else { None },
            gui_clients: Arc::new(gui_clients),
            owner: Some(id),
            size: Some((cols, rows)),
            ..Published::default()
        }));
    }
```

In `leave`: add `st.scoped.remove(&id);`.
In `resize` and `resize_event`: before touching `st.owner`, check:
```rust
        if let Some(entry) = st.scoped.get_mut(&id) {
            validate_dims(cols, rows)?;
            entry.cols = cols;
            entry.rows = rows;
            return Ok(());
        }
```
In `activity`: return immediately when `st.scoped.contains_key(&id)`.
In `join`: also check `if st.replies.len() >= MAX_ATTACH_CLIENTS { return Err(SizeError::TooManyClients); }` so total full+scoped clients never exceeds `MAX_ATTACH_CLIENTS`.

- [ ] **Step 4: Run verify to confirm tests pass**

Run: `bash scripts/verify.sh --only clippy unit`
Expected: `PASS ...`.

- [ ] **Step 5: Commit**

```bash
git add src/attach/hub.rs
git commit -m "feat(attach): isolate scoped client streams and viewport sizing in AttachHub"
```

---

### Task 4: v2 Scoped Host Compositor (`compose_scoped`) (Wave 2 — Parallel)

**Files:**
- Create: `src/wm/host_compose_scoped.rs`
- Modify: `src/wm/host_compose.rs:90-93`
- Test: inline `#[cfg(test)] mod tests` in `src/wm/host_compose_scoped.rs`

**Interfaces:**
- Consumes: `crate::attach::scope::ResolvedScope` (Task 1), `ComposeSurface`, `ComposedFrame`, `MAX_COMPOSE_COLS`, `MAX_COMPOSE_ROWS`, `CompositePaneWidget::with_config`, `SplitTree::compute_rects`, `crate::ui::gui_font::geometric::sanitize_tui_pua_buffer`.
- Produces:
  - `HostView::compose_scoped(&self, scope: &ResolvedScope, cols: u16, rows: u16, surface: ComposeSurface) -> ComposedFrame`

- [ ] **Step 1: Write failing unit tests in `src/wm/host_compose_scoped.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::wm::{SplitDirection, WindowManager};
    use std::collections::BTreeSet;

    fn frame_text(f: &ComposedFrame) -> String {
        f.cells.iter().map(|c| c.symbol()).collect()
    }

    #[test]
    fn compose_scoped_renders_parked_session_without_switching_host() {
        let mut wm = WindowManager::new_headless(24, 80);
        let parked = wm.config().history_session.clone();
        wm.pane_mut(1).unwrap().process_pty_output(b"PARKED_ONE_TAG");
        let p2 = wm.split_focused(SplitDirection::Vertical).unwrap();
        wm.pane_mut(p2).unwrap().process_pty_output(b"PARKED_TWO_TAG");
        wm.switch_or_create_session("front").unwrap();
        wm.pane_mut(1).unwrap().process_pty_output(b"FRONT_ONLY_TAG");

        let scope = ResolvedScope { session: parked.clone(), pane_filter: Some(BTreeSet::from([p2])) };
        let f = wm.host_view().compose_scoped(&scope, 80, 24, ComposeSurface::Tui);
        let txt = frame_text(&f);
        assert!(txt.contains("PARKED_TWO_TAG"), "missing scoped pane content");
        assert!(!txt.contains("PARKED_ONE_TAG"), "excluded pane leaked into scoped compose");
        assert!(!txt.contains("FRONT_ONLY_TAG"), "active host session leaked into scoped compose");
        assert_eq!(f.cols, 80);
        assert_eq!(f.rows, 24);
        assert_eq!(wm.config().history_session, "front", "host active session must never switch");
    }
}
```

- [ ] **Step 2: Run verify to confirm test fails**

Run: `bash scripts/verify.sh --only unit`
Expected: FAIL (`compose_scoped` missing).

- [ ] **Step 3: Implement `src/wm/host_compose_scoped.rs` and hook into `src/wm/host_compose.rs`**

Create `src/wm/host_compose_scoped.rs`:

```rust
//! Scoped host-side compositor (Spec 5): renders one active or parked session (optionally filtered
//! to explicit `PaneId`s) at the scoped client's own viewport size without mutating `WindowManager`
//! or switching the host's active session.

use std::collections::BTreeMap;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::widgets::Widget;

use super::host_compose::{ComposeSurface, ComposedFrame, MAX_COMPOSE_COLS, MAX_COMPOSE_ROWS};
use super::host_view::HostView;
use crate::attach::scope::ResolvedScope;
use crate::pane::{CompositePane, PaneId};
use crate::ui::CompositePaneWidget;
use crate::wm::chrome_style::PaneChromeStyle;
use crate::wm::split_tree::SplitTree;
use crate::wm::WorkspaceLayoutMode;

struct ScopedSource<'a> {
    panes: &'a BTreeMap<PaneId, CompositePane>,
    split_tree: &'a SplitTree,
    layout_mode: WorkspaceLayoutMode,
    pane_chrome: &'a BTreeMap<PaneId, PaneChromeStyle>,
    top: Option<PaneId>,
}

impl HostView<'_> {
    fn scoped_source(&self, session: &str) -> Option<ScopedSource<'_>> {
        if session == self.wm.config.history_session {
            return Some(ScopedSource {
                panes: &self.wm.panes,
                split_tree: &self.wm.split_tree,
                layout_mode: self.wm.layout_mode,
                pane_chrome: &self.wm.pane_chrome,
                top: self.wm.z_stack.top(),
            });
        }
        let bg = self.wm.window_manage.background_sessions.get(session)?;
        Some(ScopedSource {
            panes: &bg.panes,
            split_tree: &bg.split_tree,
            layout_mode: bg.layout_mode,
            pane_chrome: &bg.pane_chrome,
            top: bg.z_stack.top(),
        })
    }

    /// Composes strictly `scope` at `(cols, rows)` clamped to `1..=500 x 1..=200`. Never calls
    /// `switch_or_create_session` and never mutates the host workspace.
    pub fn compose_scoped(&self, scope: &ResolvedScope, cols: u16, rows: u16, surface: ComposeSurface) -> ComposedFrame {
        let cols = cols.clamp(1, MAX_COMPOSE_COLS);
        let rows = rows.clamp(1, MAX_COMPOSE_ROWS);
        let area = Rect::new(0, 0, cols, rows);
        let mut buf = Buffer::empty(area);
        let gui = surface == ComposeSurface::Gui;
        let cfg = self.wm.config();

        let Some(src) = self.scoped_source(&scope.session) else {
            return ComposedFrame { cols, rows, cells: buf.content, cursor: None, title: format!("[{}] bilterm", scope.session) };
        };

        let mut visible: Vec<(PaneId, Rect)> = match src.layout_mode {
            WorkspaceLayoutMode::Tiled => src.split_tree.compute_rects(area),
            WorkspaceLayoutMode::Stacked | WorkspaceLayoutMode::Tabbed => {
                let ids: Vec<PaneId> = src.panes.keys().copied().filter(|id| scope.allows_pane(*id)).collect();
                ids.into_iter().map(|id| (id, area)).collect()
            }
        }
        .into_iter()
        .filter(|(id, _)| scope.allows_pane(*id) && src.panes.contains_key(id))
        .collect();

        // Single-pane scoped attach fills the entire client viewport cleanly.
        if visible.len() == 1 {
            visible[0].1 = area;
        } else if visible.is_empty() {
            let ids: Vec<PaneId> = src.panes.keys().copied().filter(|id| scope.allows_pane(*id)).collect();
            if let Some(&first) = ids.first() {
                visible.push((first, area));
            }
        }

        let active_id = src.top.filter(|id| visible.iter().any(|(v, _)| v == id)).or_else(|| visible.first().map(|(id, _)| *id));
        let mut title = format!("[{}] bilterm", scope.session);
        for (id, rect) in visible {
            let Some(pane) = src.panes.get(&id) else { continue };
            let is_active = Some(id) == active_id;
            let palette = src.pane_chrome.get(&id).map(|s| s.resolve_palette(cfg));
            CompositePaneWidget::with_config(pane, is_active, cfg)
                .with_palette(palette)
                .with_surface_badge(gui)
                .render(rect, &mut buf);
            if is_active {
                let t = pane.title().trim();
                if !t.is_empty() {
                    title = format!("{t} [{}] - bilterm", scope.session);
                }
            }
        }
        if !gui {
            crate::ui::gui_font::geometric::sanitize_tui_pua_buffer(&mut buf, cfg.glyphs);
        }
        ComposedFrame { cols, rows, cells: buf.content, cursor: None, title }
    }
}
```

In `src/wm/host_compose.rs`, append:

```rust
#[path = "host_compose_scoped.rs"]
mod scoped;
```

- [ ] **Step 4: Run verify to confirm tests pass**

Run: `bash scripts/verify.sh --only clippy unit`
Expected: `PASS ...`.

- [ ] **Step 5: Commit**

```bash
git add src/wm/host_compose_scoped.rs src/wm/host_compose.rs
git commit -m "feat(wm): add non-mutating compose_scoped renderer for active and parked sessions"
```

---

### Task 5: CLI Flags, `Link`, `thin::transport`, `thin::mod`, and `remote_cli` (Wave 2 — Parallel)

**Files:**
- Modify: `src/attach/client/link.rs:67-147,194-203,308-324`
- Modify: `src/attach/client/mod.rs:38-96,128-155,171-203`
- Modify: `src/attach/client/tui.rs:91-140,257-294`
- Modify: `src/thin/transport.rs:27-72,185-202`
- Modify: `src/thin/mod.rs:190-202,253-256`
- Modify: `src/thin/gui/mod.rs:110`
- Modify: `src/thin/gui/session_tests.rs:88`
- Modify: `src/remote_cli.rs:21,305-329`

**Interfaces:**
- Consumes: `crate::attach::scope::{AttachScope, parse_pane_list, parse_window_coord, SCOPE_SESSION_PREFIX}` (Task 1).
- Produces:
  - `ComposeOpts { pub client_name, pub info, pub env, pub extra_caps, pub scope: Option<AttachScope>, pub window: Option<String> }`
  - `Link::connect_scoped(stream, role, cols, rows, scope: Option<&AttachScope>, window: Option<&str>) -> Result<Self, LinkError>`
  - `connect_unix_scoped(path, role, cols, rows, scope: Option<&AttachScope>, window: Option<&str>) -> Result<Link<UnixStream>, LinkError>`
  - `ClientOpts { pub target: String, pub role: Role, pub scope: Option<AttachScope>, pub window: Option<String> }`
  - `thin::transport::ScopeArgs { pub scope: Option<AttachScope>, pub window: Option<String> }`
  - `thin::transport::parse_scope_args(args: &[String]) -> Result<ScopeArgs, String>`
  - `bilterm remote attach NAME|DEST [--session S] [--window W] [--pane P[,P2]] [--ro]`

- [ ] **Step 1: Write failing tests in `src/attach/client/mod.rs`, `src/attach/client/link.rs`, `src/thin/transport.rs`, and `src/remote_cli.rs`**

In `src/attach/client/mod.rs::tests`:
```rust
    #[test]
    fn parses_scoped_attach_flags_and_rejects_conflicts() {
        use crate::attach::scope::AttachScope;
        let o = parse_args(&v(&["h", "--session", "ops", "--pane", "2,5"])).unwrap();
        assert_eq!(o.scope, Some(AttachScope::Panes { session: Some("ops".into()), panes: vec![2, 5] }));
        assert_eq!(o.window, None);
        let w = parse_args(&v(&["h", "--window", "w2:ops", "--ro"])).unwrap();
        assert_eq!((w.role, w.window.as_deref(), w.scope), (Role::Ro, Some("w2:ops"), None));
        assert!(parse_args(&v(&["h", "--pane", "1", "--window", "w1:ops"])).is_err());
        assert!(parse_args(&v(&["h", "--session", "../evil"])).is_err());
        assert!(parse_args(&v(&["h", "--pane", "abc"])).is_err());
        assert!(is_host_attach(&v(&["attach", "--session", "ops", "h"])));
        assert!(is_host_attach(&v(&["attach", "--window", "w1:ops", "h"])));
        assert!(is_host_attach(&v(&["attach", "--pane", "2", "h"])));
    }
```

In `src/thin/transport.rs::tests`:
```rust
    #[test]
    fn scope_args_parse_and_reject_conflicts() {
        use crate::attach::scope::AttachScope;
        assert_eq!(parse_scope_args(&v(&["--thin"])).unwrap(), ScopeArgs::default());
        assert_eq!(
            parse_scope_args(&v(&["--remote", "box", "--session", "ops"])).unwrap().scope,
            Some(AttachScope::Session("ops".into()))
        );
        assert_eq!(
            parse_scope_args(&v(&["--remote=box", "--session=ops", "--pane=2,4"])).unwrap().scope,
            Some(AttachScope::Panes { session: Some("ops".into()), panes: vec![2, 4] })
        );
        assert_eq!(
            parse_scope_args(&v(&["--thin", "--window", "w1:ops"])).unwrap().window.as_deref(),
            Some("w1:ops")
        );
        assert!(parse_scope_args(&v(&["--thin", "--pane", "2", "--window", "w1:ops"])).is_err());
        assert!(parse_scope_args(&v(&["--thin", "--session", "../bad"])).is_err());
    }
```

In `src/attach/client/link.rs::tests`:
```rust
    #[tokio::test]
    async fn v1_and_v2_handshake_forward_scope_and_window() {
        use crate::attach::scope::AttachScope;
        let (a, mut b) = tokio::io::duplex(8192);
        let host = tokio::spawn(async move {
            let mut r = FrameReader::new(Direction::ClientToHost);
            let mut buf = [0u8; 4096];
            let mut got = Vec::new();
            loop {
                let n = b.read(&mut buf).await.unwrap();
                got.extend(r.push_all(&buf[..n]).unwrap());
                if got.len() == 1 {
                    b.write_all(&v2_hello_ok(2, &["compose"]).encode().unwrap()).await.unwrap();
                }
                if got.len() == 4 {
                    return got;
                }
            }
        });
        let mut opts = compose_opts();
        opts.scope = Some(AttachScope::Panes { session: Some("parked-s".into()), panes: vec![2] });
        let _ = Link::connect_with(a, Role::Rw, 100, 30, Some(&opts)).await.unwrap();
        let frames = host.await.unwrap();
        match ClientMsg::decode(&frames[3]).unwrap() {
            ClientMsg::Attach { session, scope, window, .. } => {
                assert_eq!(session, "@screen");
                assert_eq!(scope, Some(AttachScope::Panes { session: Some("parked-s".into()), panes: vec![2] }));
                assert_eq!(window, None);
            }
            m => panic!("{m:?}"),
        }
    }
```

- [ ] **Step 2: Run verify to confirm tests fail**

Run: `bash scripts/verify.sh --only unit`
Expected: FAIL (`no field scope on ComposeOpts / ClientOpts`, `parse_scope_args` missing).

- [ ] **Step 3: Implement changes across the 8 files**

1. `src/attach/client/link.rs`:
   - Add `pub scope: Option<crate::attach::scope::AttachScope>, pub window: Option<String>` to `ComposeOpts` (and set `scope: None, window: None` in `compose_opts()` test helper, `src/thin/gui/mod.rs:110`, and `src/thin/gui/session_tests.rs:88`).
   - Add `Link::connect_scoped` and `connect_unix_scoped`, threading `(scope, window)` into `handshake`. For v1 scoped attach, set wire `session` to `format!("{SCOPE_SESSION_PREFIX}{s}")` when `scope` is `Session(s)` or `Panes { session: Some(s), .. }` and `pane_filter` to `Some(panes)` when `Panes`, plus `scope: scope.cloned()` and `window: window.map(str::to_string)`. For v2 attach, keep `session: SCREEN_SESSION.to_string()` and forward `scope: c.scope.clone(), window: c.window.clone()`.
2. `src/attach/client/mod.rs`:
   - Add `pub scope: Option<AttachScope>, pub window: Option<String>` to `ClientOpts`.
   - Update `is_host_attach` line 51 to match `"--host" | "--ro" | "--rw" | "--session" | "--window" | "--pane"`.
   - Parse `--session`, `--window`, `--pane` (and `=` forms) in `parse_args`, validating session names via `validate_safe_name`, panes via `parse_pane_list`, windows via `parse_window_coord`, and rejecting `--window` + `--pane` or mismatched `--session` + `--window`.
   - Pass `opts.scope.as_ref(), opts.window.as_deref()` to `tui::run`.
3. `src/attach/client/tui.rs`:
   - Update `run(path: &Path, role: Role, scope: Option<&AttachScope>, window: Option<&str>) -> i32`, `event_loop`, and `reconnect` to call `connect_unix_scoped`.
4. `src/thin/transport.rs`:
   - Add `#[derive(Clone, Debug, Default, PartialEq, Eq)] pub struct ScopeArgs { pub scope: Option<AttachScope>, pub window: Option<String> }` and `pub fn parse_scope_args(args: &[String]) -> Result<ScopeArgs, String>` reusing `flag_value`, `validate_safe_name`, `parse_pane_list`, and `parse_window_coord`.
5. `src/thin/mod.rs`:
   - Call `transport::parse_scope_args(args)` in `usage_error` (only when `selected` / `--thin` / `--remote` / `--socket` is present so legacy `-s`/`--session` stays untouched!).
   - In `run`, parse `scope_args = transport::parse_scope_args(args)` and pass `scope: scope_args.scope, window: scope_args.window` into `ComposeOpts`.
6. `src/remote_cli.rs`:
   - Update `USAGE` to include `| attach NAME|DEST [--session S] [--window W] [--pane P[,P2]] [--ro]`.
   - Handle `Some("attach")` in `run_cli`: build `["--remote", target, ...forwarded scope flags...]` and call `crate::thin::run(&thin_args)` via a temporary current-thread tokio runtime (`tokio::runtime::Runtime::new()`).

- [ ] **Step 4: Run verify to confirm tests pass**

Run: `bash scripts/verify.sh --only clippy unit`
Expected: `PASS ...`.

- [ ] **Step 5: Commit**

```bash
git add src/attach/client/link.rs src/attach/client/mod.rs src/attach/client/tui.rs src/thin/transport.rs src/thin/mod.rs src/thin/gui/mod.rs src/thin/gui/session_tests.rs src/remote_cli.rs
git commit -m "feat(cli): add --session, --window, and --pane flags to attach, thin, and remote"
```

---

### Task 6: Connection Handshake Validation & Scoped Routing (`conn.rs`, `conn_compose.rs`) (Wave 3 — Parallel)

**Files:**
- Modify: `src/attach/conn.rs:517-553`
- Modify: `src/attach/conn_compose.rs:79-95`
- Test: append scoped handshake tests to `src/attach/conn_tests.rs`

**Interfaces:**
- Consumes: `crate::attach::scope::{attach_requests_scope, resolve_attach_scope}` (Task 1), `AttachHub::{catalog, join_scoped, scope_of}` (Task 3).
- Produces: Scoped connections fail closed with `HostMsg::Error { code: ErrorCode::BadRequest, .. }` + `ConnEnd::Refused` on invalid/missing targets; valid scoped connections join `hub.join_scoped` with `ClientSession` restricted to `resolved.pane_filter`.

- [ ] **Step 1: Write failing tests in `src/attach/conn_tests.rs`**

```rust
#[tokio::test]
async fn scoped_attach_rejects_unknown_session_and_pane_with_refused() {
    use super::hub::AttachHub;
    use super::scope::{AttachScope, ScopeCatalog, SessionCatalog};
    use std::collections::BTreeMap;

    let hub = Arc::new(AttachHub::new());
    let mut sessions = BTreeMap::new();
    sessions.insert("active".into(), SessionCatalog { name: "active".into(), active: true, panes: vec![1], window_order: vec![1] });
    hub.set_catalog(ScopeCatalog { active_session: "active".into(), sessions });
    let hinfo = Arc::new(HostInfo { name: "h".into(), pid: 7, version: "t".into(), caps: vec![], requests: None, hub: Some(hub.clone()), compose: None });
    let reg = SharedRegistry::new(4);
    let (a, b) = duplex(1 << 16);
    let (_tx, rx) = watch::channel(false);
    let slot = reg.reserve().unwrap();
    let task = tokio::spawn(serve_connection(b, slot, hinfo, rx, fast()));
    let mut peer = Peer { stream: a, fr: FrameReader::new(Direction::HostToClient), q: VecDeque::new() };
    peer.send(&hello(1, 1)).await;
    assert!(matches!(peer.recv().await.unwrap(), HostMsg::HelloOk { .. }));
    peer.send(
        &ClientMsg::Attach {
            session: "h".into(),
            role: Role::Rw,
            cols: 80,
            rows: 24,
            pane_filter: None,
            scope: Some(AttachScope::Session("does-not-exist".into())),
            window: None,
        }
        .encode()
        .unwrap(),
    )
    .await;
    assert!(matches!(peer.recv().await.unwrap(), HostMsg::Error { code: ErrorCode::BadRequest, message } if message.contains("does-not-exist")));
    assert_eq!(task.await.unwrap(), ConnEnd::Refused);
    assert_eq!(reg.lock().len(), 0);
}
```

- [ ] **Step 2: Run verify to confirm test fails**

Run: `bash scripts/verify.sh --only unit`
Expected: FAIL (currently accepts unknown session without checking catalog).

- [ ] **Step 3: Update `src/attach/conn.rs` and `src/attach/conn_compose.rs`**

In `src/attach/conn.rs`, replace the `ClientMsg::Attach` arm:

```rust
        ClientMsg::Attach { session, role, cols, rows, pane_filter, scope, window } => {
            if slot.registry().lock().is_attached(slot.id()) {
                return soft_step(ErrorCode::BadRequest, "already attached");
            }
            if validate_dims(cols, rows).is_err() {
                return soft_step(ErrorCode::LimitExceeded, "terminal size out of bounds");
            }
            let screen = session == SCREEN_SESSION;
            if screen && !limits.compose {
                return soft_step(ErrorCode::BadRequest, "compose capability not negotiated");
            }
            let wants_scope = super::scope::attach_requests_scope(
                &session,
                pane_filter.as_deref(),
                scope.as_ref(),
                window.as_deref(),
                &host.name,
            );
            let resolved = if let Some(h) = &host.hub {
                let cat = h.catalog();
                match super::scope::resolve_attach_scope(
                    &session,
                    pane_filter.as_deref(),
                    scope.as_ref(),
                    window.as_deref(),
                    &host.name,
                    &cat,
                ) {
                    Ok(r) => r,
                    Err(e) => {
                        out.push(&HostMsg::Error { code: ErrorCode::BadRequest, message: e.to_string() });
                        return Step::End(ConnEnd::Refused);
                    }
                }
            } else if wants_scope {
                out.push(&HostMsg::Error {
                    code: ErrorCode::BadRequest,
                    message: "scoped attach requires live session catalog".into(),
                });
                return Step::End(ConnEnd::Refused);
            } else {
                None
            };
            let joined = match &host.hub {
                Some(h) => {
                    let res = match &resolved {
                        Some(sc) => h.join_scoped(slot.id(), sc.clone(), screen, cols, rows),
                        None => h.join(slot.id(), role, cols, rows),
                    };
                    match res {
                        Ok(j) => Some(j),
                        Err(_) => return soft_step(ErrorCode::BadRequest, "cannot register terminal size"),
                    }
                }
                None => None,
            };
            let reg_session = match (&resolved, screen) {
                (Some(sc), false) => format!("{}{}", super::scope::SCOPE_SESSION_PREFIX, sc.session),
                _ => session,
            };
            slot.registry().lock().set_attached(slot.id(), reg_session, role, cols, rows);
            match joined {
                Some(j) => Step::Attached(Box::new(Streaming {
                    conn: {
                        let filter_vec = resolved.as_ref().and_then(|s| s.pane_filter_vec());
                        let cs = if screen {
                            ClientSession::new_screen(role).with_client(slot.id())
                        } else {
                            ClientSession::new(role, filter_vec.as_deref().or(pane_filter.as_deref()))
                        };
                        let c = ConnStream::new(cs, j.guard);
                        // Scoped v2 clients receive their dedicated composed screen only (no host-wide pixel sidebands).
                        let c = if screen && resolved.is_none() && limits.surfaces { c.with_surfaces() } else { c };
                        if screen && resolved.is_none() && limits.gui_pixels { c.with_gui_pixels(slot.id()) } else { c }
                    },
                    frames: j.frames,
                    replies: j.replies,
                })),
                None => Step::Continue,
            }
        }
```

In `src/attach/conn_compose.rs`, inside `ClientMsg::ImageChunk`:
```rust
            if host.hub.as_ref().is_some_and(|h| h.scope_of(client).is_some()) {
                return soft_step(ErrorCode::BadRequest, "image paste is disabled in scoped attach");
            }
```

- [ ] **Step 4: Run verify to confirm tests pass**

Run: `bash scripts/verify.sh --only clippy unit`
Expected: `PASS ...`.

- [ ] **Step 5: Commit**

```bash
git add src/attach/conn.rs src/attach/conn_compose.rs src/attach/conn_tests.rs
git commit -m "feat(attach): validate AttachScope at handshake and reject invalid targets"
```

---

### Task 7: Control-Plane Scoped Publishing & Isolated Input Dispatch (`rpc_attach.rs`, `host_compose.rs`) (Wave 3 — Parallel)

**Files:**
- Modify: `src/api/rpc_attach.rs:43-120`
- Modify: `src/api/host_compose.rs:151-175,235-252,284-383`

**Interfaces:**
- Consumes: `HostView::{scope_catalog, frames_scoped, compose_scoped}` (Tasks 2 & 4), `WindowManager::pane_input_bytes_in_session` (Task 2), `AttachHub::{set_catalog, scope_of, scoped_clients, publish_scoped_frames, publish_scoped_screen}` (Task 3), `crate::input::client_event::key_from_wire`, `crate::input::encode::encode_key_to_pty_bytes`.
- Produces: Complete host-side scoped v1 frame streaming, scoped v2 screen composition, scoped input/action isolation, and OSC 52/bell notice isolation.

- [ ] **Step 1: Add scoped control-plane unit tests in `src/api/rpc_attach.rs`**

Add a `#[cfg(test)] mod tests` block at the bottom of `src/api/rpc_attach.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::attach::hub::AttachHub;
    use crate::attach::input::HostRequest;
    use crate::attach::msg::ErrorCode;
    use crate::attach::scope::ResolvedScope;
    use crate::wm::SplitDirection;
    use std::collections::BTreeSet;
    use std::sync::Arc;

    #[test]
    fn scoped_requests_block_out_of_scope_panes_and_global_actions() {
        let mut plane = AutomationControlPlane::new_headless(24, 80);
        let parked = plane.wm.config().history_session.clone();
        let p2 = plane.wm.split_focused(SplitDirection::Vertical).unwrap();
        plane.wm.switch_or_create_session("front").unwrap();
        let hub = Arc::new(AttachHub::new());
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        plane.set_attach_hub(hub.clone());
        plane.set_attach_requests(rx);
        let scope = ResolvedScope { session: parked, pane_filter: Some(BTreeSet::from([p2])) };
        let mut joined = hub.join_scoped(42, scope, false, 80, 24).unwrap();
        tx.try_send(HostRequest::PaneInput { client: 42, pane: 1, bytes: b"nope".to_vec() }).unwrap();
        tx.try_send(HostRequest::Act { client: 42, action: Action::Quit }).unwrap();
        plane.drain_attach_requests();
        assert!(matches!(joined.replies.try_recv(), Ok(crate::attach::msg::HostMsg::Error { code: ErrorCode::BadRequest, .. })));
        assert!(matches!(joined.replies.try_recv(), Ok(crate::attach::msg::HostMsg::Error { code: ErrorCode::BadRequest, .. })));
        assert_eq!(plane.wm.config().history_session, "front");
    }
}
```

- [ ] **Step 2: Run verify to confirm test fails**

Run: `bash scripts/verify.sh --only unit`
Expected: FAIL (scoped requests not yet intercepted in `drain_attach_requests`).

- [ ] **Step 3: Implement scoped publish and dispatch in `src/api/rpc_attach.rs` and `src/api/host_compose.rs`**

In `src/api/rpc_attach.rs`:
- In `set_attach_hub`: immediately call `hub.set_catalog(self.wm.host_view().scope_catalog());`.
- In `drain_attach_requests`: before applying any request, check `let scope = self.attach_hub.as_ref().and_then(|h| h.scope_of(client));`:
  - For `HostRequest::PaneInput { client, pane, bytes }` when `Some(sc)`:
    - If `!sc.allows_pane(pane)`:
      `tracing::debug!(client, pane, session = %sc.session, "scoped attach input rejected");`
      `self.attach_reply(client, ErrorCode::BadRequest, format!("pane #{pane} is outside attach scope"));`
      `continue;`
    - Otherwise call `self.wm.pane_input_bytes_in_session(&sc.session, pane, &bytes)`:
      on `Err(why)`, reply `ErrorCode::ReadOnly` if `why.contains("read-only")` else `ErrorCode::BadRequest`, and `continue;`.
  - For `HostRequest::Act { client, action }` when `Some(sc)`:
    - If `!sc.allows_action(&action)`:
      `tracing::debug!(client, session = %sc.session, "scoped attach action rejected");`
      `self.attach_reply(client, ErrorCode::BadRequest, "action is not permitted in scoped attach".into());`
      `continue;`
- In `attach_publish`:
```rust
    pub(super) fn attach_publish(&mut self) {
        let Some(hub) = self.attach_hub.clone() else { return };
        let catalog = self.wm.host_view().scope_catalog();
        hub.set_catalog(catalog);
        if !hub.has_clients() {
            return;
        }
        hub.publish(self.wm.host_view().frames());
        for entry in hub.scoped_clients(false) {
            let frames = self.wm.host_view().frames_scoped(&entry.scope);
            hub.publish_scoped_frames(entry.id, frames);
        }
    }
```

In `src/api/host_compose.rs`:
- In `forward_notices` (line 239): filter `ids` to unscoped clients only:
```rust
        let Some(hub) = self.attach_hub.clone() else { return };
        let ids: Vec<u64> = self
            .wm
            .attach_registry()
            .map(|r| r.lock().screen_client_ids())
            .unwrap_or_default()
            .into_iter()
            .filter(|id| hub.scope_of(*id).is_none())
            .collect();
```
- In `apply_compose_request` inside `ComposeRequest::Event { client, ev }`:
```rust
                if let Some(scope) = self.attach_hub.as_ref().and_then(|h| h.scope_of(client)) {
                    let Some(c) = st.ctx(client) else { return false };
                    return self.apply_scoped_client_event(client, c, &scope, ev, now);
                }
```
  Add helper `apply_scoped_client_event`:
```rust
    fn apply_scoped_client_event(
        &mut self,
        client: u64,
        c: &mut ClientCtx,
        scope: &crate::attach::scope::ResolvedScope,
        ev: ClientEvent,
        now: Instant,
    ) -> bool {
        let bytes = match ev {
            ClientEvent::Paste { text, more } => match reassemble(&mut c.paste, &text, more, now) {
                Some(done) => done.into_bytes(),
                None => return false,
            },
            ClientEvent::Key { code, mods, kind, text } => {
                let Some(k) = crate::input::client_event::key_from_wire(&code, mods, kind, text.as_deref()) else {
                    return false;
                };
                crate::input::encode::encode_key_to_pty_bytes(k)
            }
            ClientEvent::Focus { .. } | ClientEvent::Resize { .. } | ClientEvent::Mouse { .. } => return false,
        };
        if bytes.is_empty() {
            return false;
        }
        let session_panes = self
            .wm
            .host_view()
            .scope_catalog()
            .sessions
            .get(&scope.session)
            .map(|s| s.panes.clone())
            .unwrap_or_default();
        let Some(pane) = scope.default_pane(&session_panes) else {
            self.attach_reply_pub(client, ErrorCode::BadRequest, "no pane available in attach scope".into());
            return false;
        };
        if let Err(why) = self.wm.pane_input_bytes_in_session(&scope.session, pane, &bytes) {
            let code = if why.contains("read-only") { ErrorCode::ReadOnly } else { ErrorCode::BadRequest };
            self.attach_reply_pub(client, code, why);
            return false;
        }
        true
    }
```
- In `compose_publish_inner`:
  - Restrict `ids` (line 286) to unscoped clients (`hub.scope_of(*id).is_none()`).
  - Run the scoped publish helper **before** returning early on `if ids.is_empty()` so scoped-only hosts still publish!
```rust
        let scoped_changed = self.compose_publish_scoped(hub, st);
        let ids: Vec<u64> = self
            .wm
            .attach_registry()
            .map(|r| r.lock().screen_client_ids())
            .unwrap_or_default()
            .into_iter()
            .filter(|id| hub.scope_of(*id).is_none())
            .collect();
        if ids.is_empty() {
            ...
            return scoped_changed;
        }
```
  (and return `published | scoped_changed` at the bottom of `compose_publish_inner`).
  Add `compose_publish_scoped`:
```rust
    fn compose_publish_scoped(&mut self, hub: &crate::attach::hub::AttachHub, st: &mut ComposeState) -> bool {
        let mut any = false;
        for entry in hub.scoped_clients(true) {
            let gui = st.clients.get(&entry.id).is_some_and(|c| c.gui);
            let kind = if gui { ComposeSurface::Gui } else { ComposeSurface::Tui };
            let f = self.wm.host_view().compose_scoped(&entry.scope, entry.cols, entry.rows, kind);
            st.composes += 1;
            st.generation = st.generation.wrapping_add(1);
            let snap = cells_to_snapshot(f.cols, f.rows, &f.cells, st.generation);
            hub.publish_scoped_screen(entry.id, PaneFrame::with_title(snap, &f.title), gui);
            any = true;
        }
        any
    }
```

- [ ] **Step 4: Run verify to confirm tests pass**

Run: `bash scripts/verify.sh --only clippy unit`
Expected: `PASS ...`.

- [ ] **Step 5: Commit**

```bash
git add src/api/rpc_attach.rs src/api/host_compose.rs
git commit -m "feat(api): publish scoped frames/screens and isolate scoped client input"
```

---

### Task 8: End-to-End Integration Suite (`tests/scoped_attach.rs`) & Full Gate (Wave 4)

**Files:**
- Create: `tests/scoped_attach.rs`

**Interfaces:**
- Consumes: all public APIs from Tasks 1–7 (`AutomationControlPlane`, `AttachHub`, `serve_connection`, `HostInfo`, `ClientMsg`, `HostMsg`, `AttachScope`, `WireLayout`, `WireGrid`, `WindowManager`).
- Produces: Executable integration verification of Spec 5 requirements #1–#3 plus `ARCH-R04` line-count verification.

- [ ] **Step 1: Write `tests/scoped_attach.rs`**

```rust
//! Spec 5 end-to-end tests: scoped remote attach (`--session` / `--window` / `--pane`).

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::sync::{mpsc, watch};

use bilterm::api::AutomationControlPlane;
use bilterm::attach::compose::{CAP_COMPOSE, SCREEN_PANE, SCREEN_SESSION};
use bilterm::attach::conn::{serve_connection, ConnConfig, ConnEnd, HostInfo};
use bilterm::attach::frame::{Frame, FrameReader};
use bilterm::attach::hub::AttachHub;
use bilterm::attach::layout::WireLayout;
use bilterm::attach::limits::{COMPOSE_QUEUE_FRAMES, IN_QUEUE_FRAMES, MAX_ATTACH_CLIENTS, MAX_ATTACH_FRAME_BYTES};
use bilterm::attach::msg::{ClientKind, ClientMsg, ErrorCode, HostMsg, Role};
use bilterm::attach::registry::SharedRegistry;
use bilterm::attach::scope::AttachScope;
use bilterm::attach::wire_grid::WireGrid;
use bilterm::wm::{SplitDirection, WindowManager};

struct Peer {
    s: DuplexStream,
    fr: FrameReader,
    q: VecDeque<Frame>,
}

impl Peer {
    async fn send(&mut self, m: &ClientMsg) {
        self.s.write_all(&m.encode().unwrap()).await.unwrap();
    }

    async fn recv(&mut self) -> Option<HostMsg> {
        let mut buf = [0u8; 8192];
        loop {
            if let Some(f) = self.q.pop_front() {
                return Some(HostMsg::decode(&f).unwrap());
            }
            let n = tokio::time::timeout(Duration::from_secs(2), self.s.read(&mut buf)).await.ok()?.ok()?;
            if n == 0 {
                return None;
            }
            self.q.extend(self.fr.push_all(&buf[..n]).unwrap());
        }
    }

    async fn until(&mut self, f: impl Fn(&HostMsg) -> bool) -> HostMsg {
        for _ in 0..200 {
            let m = self.recv().await.expect("stream ended before expected message");
            if f(&m) {
                return m;
            }
        }
        panic!("expected message not seen");
    }
}

struct Rig {
    plane: AutomationControlPlane,
    hub: Arc<AttachHub>,
    host: Arc<HostInfo>,
    reg: SharedRegistry,
    sd: watch::Sender<bool>,
    parked_session: String,
    parked_pane_2: usize,
}

fn rig() -> Rig {
    let mut wm = WindowManager::new_headless(24, 80);
    let parked_session = wm.config().history_session.clone();
    wm.pane_mut(1).unwrap().process_pty_output(b"PARKED_P1_SECRET");
    let parked_pane_2 = wm.split_focused(SplitDirection::Vertical).unwrap();
    wm.pane_mut(parked_pane_2).unwrap().process_pty_output(b"PARKED_P2_MARKER");
    wm.switch_or_create_session("front").unwrap();
    wm.pane_mut(1).unwrap().process_pty_output(b"FRONT_HOST_MARKER");

    let mut plane = AutomationControlPlane::new(wm, ratatui::layout::Rect::new(0, 0, 120, 40));
    let hub = Arc::new(AttachHub::new());
    let (req_tx, req_rx) = mpsc::channel(IN_QUEUE_FRAMES);
    let (cmp_tx, cmp_rx) = mpsc::channel(COMPOSE_QUEUE_FRAMES);
    plane.set_attach_hub(hub.clone());
    plane.set_attach_requests(req_rx);
    plane.set_compose_requests(cmp_rx);
    let host = Arc::new(HostInfo {
        name: "main".into(),
        pid: 1,
        version: "test".into(),
        caps: vec![],
        requests: Some(req_tx),
        hub: Some(hub.clone()),
        compose: Some(cmp_tx),
    });
    let reg = SharedRegistry::new(MAX_ATTACH_CLIENTS);
    let (sd, _) = watch::channel(false);
    Rig { plane, hub, host, reg, sd, parked_session, parked_pane_2 }
}

impl Rig {
    fn connect(&self) -> (Peer, tokio::task::JoinHandle<ConnEnd>) {
        let (a, b) = duplex(1 << 16);
        let slot = self.reg.reserve().unwrap();
        let (host, rx) = (self.host.clone(), self.sd.subscribe());
        let task = tokio::spawn(async move { serve_connection(b, slot, host, rx, ConnConfig::default()).await });
        (Peer { s: a, fr: FrameReader::with_max_payload(MAX_ATTACH_FRAME_BYTES), q: VecDeque::new() }, task)
    }

    async fn tick(&mut self) {
        self.plane.host_tick();
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(start_paused = true)]
async fn handshake_rejects_unknown_session_and_invalid_pane_without_fallback() {
    let r = rig();
    for bad in [
        AttachScope::Session("no-such-session".into()),
        AttachScope::Panes { session: Some(r.parked_session.clone()), panes: vec![999] },
        AttachScope::Panes { session: Some(r.parked_session.clone()), panes: vec![] },
    ] {
        let (mut p, task) = r.connect();
        p.send(&ClientMsg::Hello { proto_min: 1, proto_max: 1, client_kind: ClientKind::Tui, client_name: "t".into(), caps: vec![] }).await;
        assert!(matches!(p.recv().await, Some(HostMsg::HelloOk { .. })));
        p.send(&ClientMsg::Attach { session: "main".into(), role: Role::Rw, cols: 80, rows: 24, pane_filter: None, scope: Some(bad), window: None }).await;
        assert!(matches!(p.recv().await, Some(HostMsg::Error { code: ErrorCode::BadRequest, .. })));
        assert_eq!(task.await.unwrap(), ConnEnd::Refused);
    }
}

#[tokio::test(start_paused = true)]
async fn v1_scoped_attach_renders_only_target_pane_isolates_input_and_preserves_size_owner() {
    let mut r = rig();
    let (mut full, _ft) = r.connect();
    full.send(&ClientMsg::Hello { proto_min: 1, proto_max: 1, client_kind: ClientKind::Tui, client_name: "full".into(), caps: vec![] }).await;
    assert!(matches!(full.recv().await, Some(HostMsg::HelloOk { .. })));
    full.send(&ClientMsg::Attach { session: "main".into(), role: Role::Rw, cols: 160, rows: 50, pane_filter: None, scope: None, window: None }).await;
    tokio::time::sleep(Duration::from_millis(20)).await;

    let (mut scoped, _st) = r.connect();
    scoped.send(&ClientMsg::Hello { proto_min: 1, proto_max: 1, client_kind: ClientKind::Tui, client_name: "spot".into(), caps: vec![] }).await;
    assert!(matches!(scoped.recv().await, Some(HostMsg::HelloOk { .. })));
    scoped
        .send(&ClientMsg::Attach {
            session: "main".into(),
            role: Role::Rw,
            cols: 80,
            rows: 24,
            pane_filter: None,
            scope: Some(AttachScope::Panes { session: Some(r.parked_session.clone()), panes: vec![r.parked_pane_2] }),
            window: None,
        })
        .await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(r.hub.applied_size(), Some((160, 50)), "scoped attach must not shrink main SizeOwner");

    r.tick().await;
    let HostMsg::Layout { body } = scoped.until(|m| matches!(m, HostMsg::Layout { .. })).await else { unreachable!() };
    let layout = WireLayout::from_body(&body).unwrap();
    assert_eq!(layout.panes.len(), 1);
    assert_eq!(layout.panes[0].id, r.parked_pane_2);

    let HostMsg::Snapshot { pane, body, generation, .. } = scoped.until(|m| matches!(m, HostMsg::Snapshot { .. })).await else { unreachable!() };
    assert_eq!(pane, r.parked_pane_2);
    let txt = WireGrid::from_body(&body).unwrap().to_snapshot(generation).unwrap().contents();
    assert!(txt.contains("PARKED_P2_MARKER") && !txt.contains("PARKED_P1_SECRET") && !txt.contains("FRONT_HOST_MARKER"), "{txt}");

    // Out-of-scope pane input and destructive global action are rejected.
    scoped.send(&ClientMsg::Input { pane: 1, data_b64: "aGk=".into() }).await;
    scoped.send(&ClientMsg::Act { cmd: ":quit".into() }).await;
    r.tick().await;
    assert!(matches!(scoped.until(|m| matches!(m, HostMsg::Error { .. })).await, HostMsg::Error { code: ErrorCode::BadRequest, .. }));
    assert!(matches!(scoped.until(|m| matches!(m, HostMsg::Error { .. })).await, HostMsg::Error { code: ErrorCode::BadRequest, .. }));
    assert_eq!(r.plane.wm.config().history_session, "front");
}

#[tokio::test(start_paused = true)]
async fn v2_thin_scoped_attach_composes_parked_session_independently() {
    let mut r = rig();
    let (mut thin, _tt) = r.connect();
    thin.send(&ClientMsg::Hello {
        proto_min: 1,
        proto_max: 2,
        client_kind: ClientKind::Tui,
        client_name: "bilterm-thin".into(),
        caps: vec![CAP_COMPOSE.into()],
    })
    .await;
    assert!(matches!(thin.recv().await, Some(HostMsg::HelloOk { proto: 2, .. })));
    thin.send(&ClientMsg::Attach {
        session: SCREEN_SESSION.into(),
        role: Role::Rw,
        cols: 80,
        rows: 24,
        pane_filter: None,
        scope: Some(AttachScope::Session(r.parked_session.clone())),
        window: None,
    })
    .await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    r.tick().await;
    let HostMsg::Snapshot { pane, body, generation, .. } = thin.until(|m| matches!(m, HostMsg::Snapshot { .. })).await else { unreachable!() };
    assert_eq!(pane, SCREEN_PANE);
    let txt = WireGrid::from_body(&body).unwrap().to_snapshot(generation).unwrap().contents();
    assert!(txt.contains("PARKED_P2_MARKER"), "{txt}");
    assert!(!txt.contains("FRONT_HOST_MARKER"), "{txt}");
    assert_eq!(r.plane.wm.config().history_session, "front");
}
```

- [ ] **Step 2: Run verify on `t:scoped_attach`, `clippy`, and `unit`**

Run: `bash scripts/verify.sh --only clippy unit t:scoped_attach`
Expected: `PASS ...`.

- [ ] **Step 3: Check `ARCH-R04` line ceilings on all touched `src/` files**

Run: `wc -l src/attach/scope.rs src/attach/msg.rs src/attach/conn.rs src/attach/conn_compose.rs src/attach/hub.rs src/attach/client/mod.rs src/attach/client/link.rs src/attach/client/tui.rs src/wm/host_view.rs src/wm/host_compose.rs src/wm/host_compose_scoped.rs src/wm/pane_input.rs src/api/rpc_attach.rs src/api/host_compose.rs src/thin/transport.rs src/thin/mod.rs src/remote_cli.rs`
Expected: every file `<= 1000` lines.

- [ ] **Step 4: Run full attach integration tests**

Run: `bash scripts/verify.sh --only t:attach_proxy_e2e t:scoped_attach`
Expected: `PASS ...`.

- [ ] **Step 5: Commit**

```bash
git add tests/scoped_attach.rs
git commit -m "test(attach): add end-to-end scoped remote attach verification suite"
```
