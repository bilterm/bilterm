//! Workspace side of live session transfer between session hosts (unix; `docs/plans/session-handover-spike.md`).
//!
//! Sender: [`WindowManager::stage_transfer`] releases every PTY of the named sessions (shells keep
//! running, nothing is closed), after which [`commit_transfer`](WindowManager::commit_transfer)
//! drops the sessions or [`rollback_transfer`](WindowManager::rollback_transfer) reclaims every PTY.
//! Receiver: [`WindowManager::install_transfer`] adopts the fds into panes under the same session
//! names and pane ids.

use std::collections::BTreeMap;
use std::os::fd::OwnedFd;
use std::time::Duration;

use super::window_manage::BackgroundSessionState;
use super::{PaneId, WindowManager};
use crate::daemon::transfer::wire::{Offer, SessionBundle, MAX_PANES, MAX_SESSIONS, XFER_VERSION};
use crate::pane::handover::NonTransferableReason;
use crate::pane::CompositePane;
use crate::pty::handover::{AdoptMeta, ReleasedPty};
use crate::pty::PtySession;

/// How long the sender waits for a reader to stop or input to drain before giving up.
const RELEASE_PATIENCE: Duration = Duration::from_secs(3);

/// One pane that prevents its session from being transferred between hosts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NonTransferablePane {
    pub session: String,
    pub pane_id: PaneId,
    pub reason: NonTransferableReason,
}

/// Human-readable summary enumerating every non-transferable pane and why it cannot move.
pub fn format_non_transferable(items: &[NonTransferablePane]) -> String {
    let list = items
        .iter()
        .map(|i| format!("session '{}' window {} ({})", i.session, i.pane_id, i.reason))
        .collect::<Vec<_>>()
        .join(", ");
    if items.len() == 1 {
        format!("{list} has no live local PTY (cannot transfer)")
    } else {
        format!("cannot transfer: {list} have no live local PTY")
    }
}

/// PTYs detached from the sender, waiting for the receiver's verdict.
pub struct StagedTransfer {
    pub sessions: Vec<SessionBundle>,
    entries: Vec<(String, PaneId, ReleasedPty)>,
    /// Set exclusively when the transfer protocol receives `Msg::Adopted` from the receiver.
    adopted: bool,
}

impl StagedTransfer {
    /// Master fds in offer order (sessions, then panes).
    pub fn raw_fds(&self) -> Vec<std::os::fd::RawFd> {
        self.entries.iter().map(|(_, _, r)| r.raw_fd()).collect()
    }

    /// True only after the receiver confirmed adoption with `Msg::Adopted`.
    pub fn is_adopted(&self) -> bool {
        self.adopted
    }

    /// Marks this staged transfer as confirmed by `Msg::Adopted`. Only the transfer protocol
    /// (`crate::daemon::transfer`) may call this after reading `Msg::Adopted`.
    pub(crate) fn mark_adopted(&mut self) {
        self.adopted = true;
    }
}

impl WindowManager {
    fn panes_of(&self, name: &str) -> Option<&BTreeMap<PaneId, CompositePane>> {
        if self.config.history_session == name {
            return Some(&self.panes);
        }
        self.window_manage.background_sessions.get(name).map(|b| &b.panes)
    }

    fn panes_of_mut(&mut self, name: &str) -> Option<&mut BTreeMap<PaneId, CompositePane>> {
        if self.config.history_session == name {
            return Some(&mut self.panes);
        }
        self.window_manage.background_sessions.get_mut(name).map(|b| &mut b.panes)
    }

    /// Inspects every pane in `names` without releasing any PTY, returning every non-transferable
    /// pane (`exited`, `remote tmux-link`, or `model-only`) in session/pane order.
    pub fn transferable_check(&self, names: &[String]) -> Result<(), Vec<NonTransferablePane>> {
        let mut bad = Vec::new();
        for n in names {
            let Some(panes) = self.panes_of(n) else { continue };
            for (&pane_id, pane) in panes {
                if let Some(reason) = pane.non_transferable_reason() {
                    bad.push(NonTransferablePane { session: n.clone(), pane_id, reason });
                }
            }
        }
        if bad.is_empty() { Ok(()) } else { Err(bad) }
    }

    /// Validates that `names` is non-empty, duplicate-free, live, non-empty per session, and every
    /// pane owns a live local PTY. Does not mutate any pane.
    pub fn check_transferable_sessions(&self, names: &[String]) -> Result<(), String> {
        if names.is_empty() {
            return Err("no session to transfer".into());
        }
        let mut seen = std::collections::BTreeSet::new();
        for n in names {
            if !seen.insert(n.as_str()) {
                return Err(format!("duplicate session '{n}' in transfer request"));
            }
            let Some(panes) = self.panes_of(n) else {
                return Err(format!("session '{n}' is not live in this host"));
            };
            if panes.is_empty() {
                return Err(format!("session '{n}' has no windows"));
            }
        }
        self.transferable_check(names).map_err(|bad| format_non_transferable(&bad))
    }

    /// Guardrail (#350): a `takeover` transfer replaces this workspace's startup session.
    /// Refuses unless the workspace is still pristine (default startup session, no background
    /// sessions, non-empty single startup pane `#1`, and no user-added panes).
    pub fn check_pristine_for_takeover(&self) -> Result<(), String> {
        if !self.window_manage.background_sessions.is_empty() {
            let names: Vec<&str> = self.window_manage.background_sessions.keys().map(String::as_str).collect();
            return Err(format!(
                "refusing takeover: receiver is not pristine (has background session(s): {})",
                names.join(", ")
            ));
        }
        if self.config.history_session != "default" {
            return Err(format!(
                "refusing takeover: receiver startup session is '{}' (expected pristine 'default')",
                self.config.history_session
            ));
        }
        if self.is_session_empty() || self.panes.len() != 1 {
            return Err(format!(
                "refusing takeover: receiver startup session '{}' has {} live pane(s) (expected pristine 1-pane startup)",
                self.config.history_session,
                self.window_count()
            ));
        }
        if self.next_pane_id > 2 || self.panes.keys().any(|&id| id != 1) {
            let ids: Vec<String> = self.panes.keys().map(ToString::to_string).collect();
            return Err(format!(
                "refusing takeover: receiver startup session '{}' has user-added pane(s) (panes=[{}], next_pane_id={})",
                self.config.history_session,
                ids.join(","),
                self.next_pane_id
            ));
        }
        Ok(())
    }

    /// `(window id, child pid, terminal replay bytes)` of every window of live session `name`
    /// (diagnostics and tests: the replay is the full history + screen state).
    pub fn session_window_dump(&mut self, name: &str) -> Vec<(PaneId, Option<u32>, Vec<u8>)> {
        self.panes_of_mut(name)
            .map(|m| m.values_mut().map(|p| (p.id(), p.child_pid(), p.vt_mut().export_replay())).collect())
            .unwrap_or_default()
    }

    /// Asks the daemon loop to exit shortly (after the reply to the current request went out).
    pub fn request_retire(&mut self) {
        self.retire_at = Some(std::time::Instant::now() + Duration::from_millis(400));
    }

    pub fn retire_due(&self) -> bool {
        self.retire_at.is_some_and(|t| std::time::Instant::now() >= t)
    }

    #[allow(clippy::type_complexity)]
    fn session_parts(&self, name: &str) -> Option<(crate::wm::split_tree::SplitTree, crate::wm::z_stack::ZStack, Option<PaneId>, super::WorkspaceLayoutMode, Vec<PaneId>)> {
        if self.config.history_session == name {
            return Some((self.split_tree.clone(), self.z_stack.clone(), self.zoomed_pane, self.layout_mode, self.ordered_pane_ids()));
        }
        let bg = self.window_manage.background_sessions.get(name)?;
        Some((bg.split_tree.clone(), bg.z_stack.clone(), bg.zoomed_pane, bg.layout_mode, bg.window_order.clone()))
    }

    /// Releases every PTY of `names`. All-or-nothing: on any failure everything already released is
    /// reclaimed and the sessions are exactly as before.
    pub fn stage_transfer(&mut self, names: &[String]) -> Result<StagedTransfer, String> {
        self.check_transferable_sessions(names)?;
        let active = self.config.history_session.clone();
        let mut entries: Vec<(String, PaneId, ReleasedPty)> = Vec::new();
        let mut metas: Vec<(String, PaneId, AdoptMeta)> = Vec::new();
        let mut failure = None;
        'outer: for n in names {
            let ids: Vec<PaneId> = self.panes_of_mut(n).map(|p| p.keys().copied().collect()).unwrap_or_default();
            for id in ids {
                let Some(pane) = self.panes_of_mut(n).and_then(|p| p.get_mut(&id)) else { continue };
                match pane.release_for_transfer(RELEASE_PATIENCE) {
                    Ok(r) => {
                        metas.push((n.clone(), id, r.meta()));
                        entries.push((n.clone(), id, r));
                    }
                    Err(e) => {
                        failure = Some(format!("session '{n}' window {id}: {e}"));
                        break 'outer;
                    }
                }
            }
        }
        let mut staged = StagedTransfer { sessions: Vec::new(), entries, adopted: false };
        if let Some(why) = failure {
            self.rollback_transfer(staged);
            return Err(why);
        }
        for n in names {
            let Some((split_tree, z_stack, zoomed_pane, layout_mode, window_order)) = self.session_parts(n) else {
                self.rollback_transfer(staged);
                return Err(format!("session '{n}' vanished"));
            };
            let mut panes = Vec::new();
            for (sn, id, meta) in metas.iter().filter(|(sn, ..)| sn == n) {
                let _ = sn;
                if let Some(p) = self.panes_of_mut(n).and_then(|m| m.get_mut(id)) {
                    panes.push(p.export_bundle(*meta));
                }
            }
            staged.sessions.push(SessionBundle {
                name: n.clone(),
                active: *n == active,
                panes,
                split_tree,
                z_stack,
                zoomed_pane,
                layout_mode,
                window_order,
                tray: if self.config.history_session == *n {
                    self.window_manage.tray.clone()
                } else {
                    self.window_manage.background_sessions.get(n).map(|b| b.tray.clone()).unwrap_or_default()
                },
                float_layer: if self.config.history_session == *n {
                    self.window_manage.float_layer.clone()
                } else {
                    self.window_manage.background_sessions.get(n).map(|b| b.float_layer.clone()).unwrap_or_default()
                },
            });
        }
        Ok(staged)
    }

    /// The receiver owns the PTYs now: close our copies and drop the transferred sessions.
    /// Guardrail (#350): never commits unless `staged.is_adopted()` (`Msg::Adopted` received);
    /// otherwise rolls back so no session or PTY is dropped prematurely.
    pub fn commit_transfer(&mut self, staged: StagedTransfer) {
        if !staged.is_adopted() {
            tracing::error!("refusing to commit_transfer before Msg::Adopted; rolling back");
            self.rollback_transfer(staged);
            return;
        }
        let active = self.config.history_session.clone();
        let names: Vec<String> = staged.sessions.iter().map(|s| s.name.clone()).collect();
        for n in names.iter().filter(|n| **n != active) {
            self.window_manage.background_sessions.remove(n);
            self.daemon_state.session_panes.remove(n);
        }
        if names.contains(&active) {
            if self.end_active_session_and_move_on_pub().is_none() {
                // Nothing else to show: keep the workspace non-empty with a fresh session.
                let _ = self.create_new_session(None, false);
                self.window_manage.background_sessions.remove(&active);
            }
            self.daemon_state.session_panes.remove(&active);
        }
        self.drawer.invalidate_saved_sessions();
        for (_, _, r) in staged.entries {
            r.ack();
        }
    }

    /// The receiver owns the PTYs and this host is retiring right after replying: drop transferred
    /// sessions and install an inert empty placeholder (never spawning a throwaway fallback shell or
    /// restoring a saved session from disk), then acknowledge the fds.
    /// Guardrail (#350): never commits before `Msg::Adopted`; rolls back instead.
    pub fn commit_transfer_retiring(&mut self, staged: StagedTransfer) {
        if !staged.is_adopted() {
            tracing::error!("refusing to commit_transfer_retiring before Msg::Adopted; rolling back");
            self.rollback_transfer(staged);
            return;
        }
        let active = self.config.history_session.clone();
        let names: Vec<String> = staged.sessions.iter().map(|s| s.name.clone()).collect();
        for n in names.iter().filter(|n| **n != active) {
            self.window_manage.background_sessions.remove(n);
            self.daemon_state.session_panes.remove(n);
        }
        if names.contains(&active) {
            self.enter_empty_session();
            self.daemon_state.session_panes.remove(&active);
        }
        self.drawer.invalidate_saved_sessions();
        for (_, _, r) in staged.entries {
            r.ack();
        }
    }

    /// The receiver owns the PTYs and this process is about to exit: close our copies and acknowledge.
    /// Unlike [`commit_transfer`](Self::commit_transfer) nothing is respawned and no session is
    /// switched; the released panes are inert and are dropped with the workspace.
    /// Guardrail (#350): never acknowledges before `Msg::Adopted`; rolls back instead.
    pub fn commit_transfer_on_exit(&mut self, staged: StagedTransfer) {
        if !staged.is_adopted() {
            tracing::error!("refusing to commit_transfer_on_exit before Msg::Adopted; rolling back");
            self.rollback_transfer(staged);
            return;
        }
        for (_, _, r) in staged.entries {
            r.ack();
        }
    }

    /// The receiver did not take over: reclaim every PTY; sessions keep working untouched.
    pub fn rollback_transfer(&mut self, staged: StagedTransfer) {
        for (n, id, r) in staged.entries {
            let res = match self.panes_of_mut(&n).and_then(|p| p.get_mut(&id)) {
                Some(pane) => pane.reclaim_after_transfer(r),
                None => Err(crate::error::BiltermError::Pty("pane vanished during transfer".into())),
            };
            if let Err(e) = res {
                tracing::error!(session = %n, pane = id, error = %e, "transfer rollback failed to reclaim a PTY");
            }
        }
    }

    fn session_name_taken(&self, name: &str) -> bool {
        self.config.history_session == name || self.window_manage.background_sessions.contains_key(name)
    }

    /// `name` when free, else the first free `name-2`, `name-3`, ... (deterministic).
    fn free_session_name(&self, name: &str) -> Result<String, String> {
        if !self.session_name_taken(name) {
            return Ok(name.to_string());
        }
        (2..10_000)
            .map(|i| format!("{name}-{i}"))
            .find(|c| !self.session_name_taken(c) && super::window_manage::validate_session_path(c).is_ok())
            .ok_or_else(|| format!("no free name for session '{name}'"))
    }

    /// Cheap checks the receiver runs before it replies `Ready` (nothing is adopted yet).
    pub fn validate_offer(&self, offer: &Offer, nfds: usize, takeover: bool) -> Result<(), String> {
        if !self.host_ptys && !self.transfer_receiver {
            return Err("receiver is not a session host (--host-ptys)".into());
        }
        if takeover {
            self.check_pristine_for_takeover()?;
        }
        if offer.version != XFER_VERSION {
            return Err(format!("offer version {} unsupported", offer.version));
        }
        if offer.sessions.is_empty() || offer.sessions.len() > MAX_SESSIONS || offer.pane_count() == 0 || offer.pane_count() > MAX_PANES {
            return Err("offer session/pane count out of range".into());
        }
        if offer.pane_count() != nfds {
            return Err("offer pane count does not match received fds".into());
        }
        let mut seen = std::collections::BTreeSet::new();
        for s in &offer.sessions {
            super::window_manage::validate_session_path(&s.name)?;
            if !seen.insert(s.name.clone()) {
                return Err(format!("duplicate session '{}' in offer", s.name));
            }
            // A UI adopting several keepers renames colliding sessions instead (`install_transfer`),
            // and so does a host taking a retiring sender's sessions (a `kept-*` keeper pushing into
            // `main`, `daemon::host_adopt`): they have nowhere else to go.
            if !takeover && !self.transfer_receiver && !offer.retire && self.session_name_taken(&s.name) {
                return Err(format!("session '{}' already exists on the receiver", s.name));
            }
            let mut ids = std::collections::BTreeSet::new();
            for p in &s.panes {
                let ok = p.pid > 1
                    && (1..=1000).contains(&p.pty_rows) && (1..=1000).contains(&p.pty_cols)
                    && (1..=1000).contains(&p.vt_rows) && (1..=1000).contains(&p.vt_cols)
                    && ids.insert(p.id);
                if !ok {
                    return Err(format!("session '{}': invalid window record #{}", s.name, p.id));
                }
            }
            if s.panes.is_empty() {
                return Err(format!("session '{}' has no windows", s.name));
            }
        }
        Ok(())
    }

    /// Adopts every PTY and installs the sessions (`takeover`: this host's own pristine session is
    /// replaced and the sender's active session becomes active). Returns the installed names.
    pub fn install_transfer(&mut self, offer: &Offer, fds: Vec<OwnedFd>, takeover: bool) -> Result<Vec<String>, String> {
        self.validate_offer(offer, fds.len(), takeover)?;
        let mut fds = fds.into_iter();
        let mut built: Vec<(&SessionBundle, BTreeMap<PaneId, CompositePane>)> = Vec::new();
        for s in &offer.sessions {
            let mut panes = BTreeMap::new();
            for pb in &s.panes {
                let fd = fds.next().ok_or("fewer fds than panes")?;
                let meta = AdoptMeta { pid: pb.pid, rows: pb.pty_rows, cols: pb.pty_cols };
                let pty = PtySession::adopt(fd, meta).map_err(|e| format!("adopt window {}: {e}", pb.id))?;
                let mut pane = CompositePane::from_bundle(pb, pty);
                self.init_pane_prompt_mode(&mut pane);
                panes.insert(pb.id, pane);
            }
            built.push((s, panes));
        }
        if takeover {
            let cur = self.config.history_session.clone();
            self.park_active_session();
            self.window_manage.background_sessions.remove(&cur);
        }
        let mut names = Vec::new();
        for (s, panes) in built {
            let state = BackgroundSessionState {
                panes,
                split_tree: s.split_tree.clone(),
                z_stack: s.z_stack.clone(),
                zoomed_pane: s.zoomed_pane,
                selected_windows: Default::default(),
                layout_mode: s.layout_mode,
                pane_chrome: Default::default(),
                parked_seq: super::window_manage::next_park_seq(),
                window_order: s.window_order.clone(),
                quick_terminal: None,
                tray: s.tray.clone(),
                float_layer: s.float_layer.clone(),
                pane_state: Default::default(),
            };
            let name = match if takeover { Ok(s.name.clone()) } else { self.free_session_name(&s.name) } {
                Ok(n) => n,
                Err(e) => {
                    self.uninstall_transfer(&names);
                    return Err(e);
                }
            };
            self.window_manage.background_sessions.insert(name.clone(), state);
            names.push(name);
        }
        if takeover {
            let pick = offer.sessions.iter().find(|s| s.active).unwrap_or(&offer.sessions[0]).name.clone();
            if self.activate_parked_session(&pick) {
                self.reflow_default_viewport();
            }
        }
        // Only a person resumes auto-unblocking: moving sessions must not do it for them.
        if offer.director_paused && !self.director.is_auto_paused() {
            self.director.set_auto_paused(true);
            let why = "Auto-unblocking is paused: the sessions came from a paused host (:director auto resume)";
            self.active_pane_mut().set_status_message(Some(why.to_string()));
        }
        for bg in self.window_manage.background_sessions.values_mut().filter(|b| !b.panes.is_empty()) {
            for p in bg.panes.values_mut() {
                p.nudge_repaint_after_transfer();
            }
        }
        for p in self.panes.values_mut() {
            p.nudge_repaint_after_transfer();
        }
        self.drawer.invalidate_saved_sessions();
        Ok(names)
    }

    /// Best-effort undo of [`install_transfer`] (the sender went away before it learned of it).
    /// When `takeover` had already activated one of `names` into `self.panes`, replaces the active
    /// session with an inert empty placeholder so every adopted PTY master fd is closed immediately
    /// (preventing split-brain polling against the sender's reclaimed PTYs) and marks this workspace
    /// non-pristine (`next_pane_id` incremented + `is_session_empty() == true`).
    pub fn uninstall_transfer(&mut self, names: &[String]) {
        for n in names {
            self.window_manage.background_sessions.remove(n);
        }
        if names.iter().any(|n| n == &self.config.history_session) {
            self.enter_empty_session();
        }
    }
}
