//! Host-side rendezvous between the single-owner control plane and the per-client connection
//! tasks (plan T-A6). The plane publishes one [`Published`] per tick on a `watch` channel (so a
//! slow client only ever sees the latest: that is the coalescing), owns size-owner election and
//! hands resizes back to the plane, and forwards pane-level refusals to the originating client.
//! Locks are short `std::sync::Mutex` sections that never await.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::sync::{mpsc, watch};

use super::diff::PaneFrame;
use super::limits::{MAX_ATTACH_CLIENTS, validate_dims};
use super::msg::{ErrorCode, HostMsg};
use super::scope::{ResolvedScope, ScopeCatalog};
use super::session::HostFrames;
use super::gui_layer::GuiPixelSet;
use super::sideband::SurfaceSet;
use super::size_owner::{ClientId, Role as SizeRole, SizeError, SizeOwner};

/// Replies queued per client before extra refusals are dropped (they are advisory).
const REPLY_QUEUE: usize = 8;

/// One tick of host state shared by every client.
#[derive(Debug, Default)]
pub struct Published {
    pub frames: Arc<HostFrames>,
    /// The composed screen for TUI `@screen` clients (`None` until the host publishes one).
    pub screen: Option<Arc<PaneFrame>>,
    /// The composed screen for GUI `@screen` clients (`[GUI]` badge, no PUA sanitize; 11c).
    /// `None` while no GUI client is attached.
    pub gui_screen: Option<Arc<PaneFrame>>,
    /// Clients served `gui_screen` (their `ClientInfo.surface` is `gui`).
    pub gui_clients: Arc<BTreeSet<ClientId>>,
    /// Pixel placements over the composed screen for `surfaces` clients (`None` = none).
    pub surfaces: Option<Arc<SurfaceSet>>,
    /// GUI pixel layer for `gui_pixels` clients (11d): per-cell-px surfaces, overlays, scroll.
    pub gui_pixels: Option<Arc<GuiPixelSet>>,
    pub owner: Option<ClientId>,
    /// Size the host currently runs at (the size owner's), if any client has set one.
    pub size: Option<(u16, u16)>,
}

impl Published {
    /// The composed screen variant for `client`: the GUI one for a GUI client, otherwise the TUI
    /// one. Falls back to the other variant for the one tick before the host composes the right one.
    pub fn screen_for(&self, client: Option<ClientId>) -> Option<&Arc<PaneFrame>> {
        let gui = client.is_some_and(|id| self.gui_clients.contains(&id));
        let (own, other) = if gui { (&self.gui_screen, &self.screen) } else { (&self.screen, &self.gui_screen) };
        own.as_ref().or(other.as_ref())
    }
}

/// Both composed screen variants of one tick, and which clients get the GUI one (11c).
#[derive(Debug, Default, Clone)]
pub struct ScreenSet {
    pub tui: Option<Arc<PaneFrame>>,
    pub gui: Option<Arc<PaneFrame>>,
    pub gui_clients: Arc<BTreeSet<ClientId>>,
}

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

struct State {
    owner: SizeOwner,
    pending_apply: Option<(u16, u16)>,
    replies: BTreeMap<ClientId, mpsc::Sender<HostMsg>>,
    scoped: BTreeMap<ClientId, ScopedEntry>,
    catalog: ScopeCatalog,
}

pub struct AttachHub {
    epoch: tokio::time::Instant,
    tx: watch::Sender<Arc<Published>>,
    state: Mutex<State>,
}

impl std::fmt::Debug for AttachHub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AttachHub").finish_non_exhaustive()
    }
}

/// Dropping it detaches the client from the size-owner election and the reply routing.
pub struct LeaveGuard {
    hub: Arc<AttachHub>,
    id: ClientId,
}

impl Drop for LeaveGuard {
    fn drop(&mut self) {
        self.hub.leave(self.id);
    }
}

/// A client's membership: the guard plus its two inbound streams.
pub struct Joined {
    pub guard: LeaveGuard,
    pub replies: mpsc::Receiver<HostMsg>,
    pub frames: watch::Receiver<Arc<Published>>,
}

impl Default for AttachHub {
    fn default() -> Self {
        Self::new()
    }
}

fn to_size_role(r: super::msg::Role) -> SizeRole {
    match r {
        super::msg::Role::Rw => SizeRole::Rw,
        super::msg::Role::Ro => SizeRole::Ro,
    }
}

impl AttachHub {
    pub fn new() -> Self {
        let (tx, _) = watch::channel(Arc::new(Published::default()));
        Self {
            epoch: tokio::time::Instant::now(),
            tx,
            state: Mutex::new(State {
                owner: SizeOwner::default(),
                pending_apply: None,
                replies: BTreeMap::new(),
                scoped: BTreeMap::new(),
                catalog: ScopeCatalog::default(),
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Monotonic time since the hub was created (drives sessions and the resize debounce).
    pub fn now(&self) -> Duration {
        self.epoch.elapsed()
    }

    fn note(st: &mut State, apply: Option<(u16, u16)>) {
        if apply.is_some() {
            st.pending_apply = apply;
        }
    }

    /// Registers an attached client (validates its size). The receiver is marked unseen-free so
    /// the client waits for the first publish *after* joining.
    pub fn join(self: &Arc<Self>, id: ClientId, role: super::msg::Role, cols: u16, rows: u16) -> Result<Joined, SizeError> {
        let now = self.now();
        let (rtx, rrx) = mpsc::channel(REPLY_QUEUE);
        let mut st = self.lock();
        if st.replies.contains_key(&id) {
            return Err(SizeError::DuplicateClient);
        }
        if st.replies.len() >= MAX_ATTACH_CLIENTS {
            return Err(SizeError::TooManyClients);
        }
        let out = st.owner.register(id, to_size_role(role), cols, rows, now)?;
        Self::note(&mut st, out.apply);
        st.replies.insert(id, rtx);
        drop(st);
        Ok(Joined { guard: LeaveGuard { hub: self.clone(), id }, replies: rrx, frames: self.tx.subscribe() })
    }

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
        let (ftx, frx) = watch::channel(Arc::new(Published {
            owner: Some(id),
            size: Some((cols, rows)),
            ..Published::default()
        }));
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
        let Some((tx, cols, rows)) = self.lock().scoped.get(&id).map(|e| (e.tx.clone(), e.cols, e.rows)) else {
            return;
        };
        tx.send_replace(Arc::new(Published {
            frames: Arc::new(frames),
            owner: Some(id),
            size: Some((cols, rows)),
            ..Published::default()
        }));
    }

    pub fn publish_scoped_screen(&self, id: ClientId, screen: PaneFrame, gui: bool) {
        let Some((tx, cols, rows)) = self.lock().scoped.get(&id).map(|e| (e.tx.clone(), e.cols, e.rows)) else {
            return;
        };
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

    fn leave(&self, id: ClientId) {
        let now = self.now();
        let mut st = self.lock();
        st.replies.remove(&id);
        if st.scoped.remove(&id).is_some() {
            return;
        }
        let out = st.owner.detach(id, now);
        Self::note(&mut st, out.apply);
    }

    /// `Resize` from `id`: `ro` and bad dimensions are rejected, the rest is debounced.
    pub fn resize(&self, id: ClientId, cols: u16, rows: u16) -> Result<(), SizeError> {
        let now = self.now();
        let mut st = self.lock();
        if let Some(entry) = st.scoped.get_mut(&id) {
            validate_dims(cols, rows)?;
            entry.cols = cols;
            entry.rows = rows;
            return Ok(());
        }
        let out = st.owner.resize(id, cols, rows, now)?;
        Self::note(&mut st, out.apply);
        Ok(())
    }

    /// v2 `Resize` event (see [`SizeOwner::resize_event`]): only the size owner's resize applies.
    pub fn resize_event(&self, id: ClientId, cols: u16, rows: u16) -> Result<(), SizeError> {
        let now = self.now();
        let mut st = self.lock();
        if let Some(entry) = st.scoped.get_mut(&id) {
            validate_dims(cols, rows)?;
            entry.cols = cols;
            entry.rows = rows;
            return Ok(());
        }
        let out = st.owner.resize_event(id, cols, rows, now)?;
        Self::note(&mut st, out.apply);
        Ok(())
    }

    /// Size the host currently runs at (the size owner's last applied one).
    pub fn applied_size(&self) -> Option<(u16, u16)> {
        self.lock().owner.applied_size()
    }

    /// True while `id` is attached to the hub.
    pub fn is_member(&self, id: ClientId) -> bool {
        self.lock().replies.contains_key(&id)
    }

    /// An `rw` client typed: it becomes the size owner.
    pub fn activity(&self, id: ClientId) {
        let now = self.now();
        let mut st = self.lock();
        if st.scoped.contains_key(&id) {
            return;
        }
        if let Ok(out) = st.owner.activity(id, now) {
            Self::note(&mut st, out.apply);
        }
    }

    /// Advisory reply to one client (pane-level refusals). Dropped when its queue is full.
    pub fn reply(&self, id: ClientId, code: ErrorCode, message: impl Into<String>) {
        let tx = self.lock().replies.get(&id).cloned();
        if let Some(tx) = tx {
            let _ = tx.try_send(HostMsg::Error { code, message: message.into() });
        }
    }

    /// Sends `msg` to one client (host-originated notices: clipboard, bell, `Bye{client_quit}`).
    /// Dropped when its queue is full or it left. Returns whether it was queued.
    pub fn send_to(&self, id: ClientId, msg: HostMsg) -> bool {
        let tx = self.lock().replies.get(&id).cloned();
        tx.is_some_and(|tx| tx.try_send(msg).is_ok())
    }

    pub fn has_clients(&self) -> bool {
        !self.lock().replies.is_empty()
    }

    pub fn client_count(&self) -> usize {
        self.lock().replies.len().min(MAX_ATTACH_CLIENTS)
    }

    /// Plane side: runs the debounce trailing edge and returns a resize to apply, if any.
    pub fn take_resize(&self) -> Option<(u16, u16)> {
        let now = self.now();
        let mut st = self.lock();
        let out = st.owner.poll(now);
        Self::note(&mut st, out.apply);
        st.pending_apply.take()
    }

    /// Publishes the current state with `change` applied (owner and size are always refreshed).
    fn emit(&self, change: impl FnOnce(&mut Published)) {
        let (owner, size) = {
            let st = self.lock();
            (st.owner.owner(), st.owner.applied_size())
        };
        let mut next = {
            let cur = self.tx.borrow();
            Published {
                frames: cur.frames.clone(),
                screen: cur.screen.clone(),
                gui_screen: cur.gui_screen.clone(),
                gui_clients: cur.gui_clients.clone(),
                surfaces: cur.surfaces.clone(),
                gui_pixels: cur.gui_pixels.clone(),
                owner,
                size,
            }
        };
        change(&mut next);
        self.tx.send_replace(Arc::new(next));
    }

    /// Plane side: publishes this tick's frames together with the current owner and size. The
    /// last composed screens (if any) are kept.
    pub fn publish(&self, frames: HostFrames) {
        self.emit(|p| p.frames = Arc::new(frames));
    }

    /// Plane side: publishes (or clears) the composed TUI screen served to `@screen` clients and
    /// clears the GUI variant; the per-pane frames of the last `publish` are kept.
    pub fn publish_screen(&self, screen: Option<PaneFrame>) {
        self.publish_screens(ScreenSet { tui: screen.map(Arc::new), ..ScreenSet::default() });
    }

    /// Plane side: publishes both composed screen variants (11c); frames and surfaces are kept.
    pub fn publish_screens(&self, screens: ScreenSet) {
        let ScreenSet { tui, gui, gui_clients } = screens;
        self.emit(|p| {
            p.screen = tui;
            p.gui_screen = gui;
            p.gui_clients = gui_clients;
        });
    }

    /// Plane side: publishes (or clears) the pixel placements served to `surfaces` clients.
    pub fn publish_surfaces(&self, surfaces: Option<SurfaceSet>) {
        self.emit(|p| p.surfaces = surfaces.map(Arc::new));
    }

    /// Plane side: publishes (or clears) the GUI pixel layer served to `gui_pixels` clients (11d).
    pub fn publish_gui_pixels(&self, gui: Option<GuiPixelSet>) {
        self.emit(|p| p.gui_pixels = gui.map(Arc::new));
    }
}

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

    #[test]
    fn scoped_streams_are_isolated_and_cap_shared_with_full_clients() {
        let hub = Arc::new(AttachHub::new());
        let full = hub.join(1, Role::Rw, 120, 40).unwrap();
        let scope = ResolvedScope { session: "ops".into(), pane_filter: Some(BTreeSet::from([7])) };
        let scoped_scr = hub.join_scoped(2, scope.clone(), true, 90, 30).unwrap();
        let scoped_raw = hub.join_scoped(3, scope.clone(), false, 70, 20).unwrap();

        // Duplicate client id across full and scoped is rejected cleanly.
        assert_eq!(hub.join_scoped(1, scope.clone(), false, 80, 24).err(), Some(SizeError::DuplicateClient));
        assert_eq!(hub.join(2, Role::Rw, 80, 24).err(), Some(SizeError::DuplicateClient));

        // resize_event updates scoped viewport without affecting SizeOwner.
        assert!(hub.resize_event(2, 100, 32).is_ok());
        assert_eq!(hub.applied_size(), Some((120, 40)));
        assert_eq!(hub.scoped_clients(true).len(), 1);
        assert_eq!(hub.scoped_clients(true)[0].cols, 100);
        assert_eq!(hub.scoped_clients(false).len(), 1);
        assert_eq!(hub.scoped_clients(false)[0].id, 3);
        assert!(hub.resize(2, 0, 10).is_err());

        // Scoped publish updates only the target client's watch channel.
        hub.publish_scoped_screen(2, PaneFrame::new(crate::vt::snapshot::GridSnapshot::empty(32, 100)), true);
        let pub_scr = scoped_scr.frames.borrow().clone();
        assert_eq!(pub_scr.size, Some((100, 32)));
        assert_eq!(pub_scr.owner, Some(2));
        assert!(pub_scr.gui_screen.is_some());
        assert!(pub_scr.screen.is_none());
        assert!(pub_scr.gui_clients.contains(&2));
        assert!(full.frames.borrow().gui_screen.is_none());
        assert!(scoped_raw.frames.borrow().gui_screen.is_none());

        hub.publish_scoped_screen(2, PaneFrame::new(crate::vt::snapshot::GridSnapshot::empty(32, 100)), false);
        let pub_tui = scoped_scr.frames.borrow().clone();
        assert!(pub_tui.screen.is_some());
        assert!(pub_tui.gui_screen.is_none());
        assert!(pub_tui.gui_clients.is_empty());

        hub.publish_scoped_frames(3, HostFrames::default());
        let pub_raw = scoped_raw.frames.borrow().clone();
        assert_eq!(pub_raw.size, Some((70, 20)));
        assert_eq!(pub_raw.owner, Some(3));

        // Shared MAX_ATTACH_CLIENTS cap applies across full + scoped.
        let mut guards = Vec::new();
        for id in 4..=(MAX_ATTACH_CLIENTS as u64) {
            guards.push(hub.join_scoped(id, scope.clone(), false, 80, 24).unwrap());
        }
        assert_eq!(hub.client_count(), MAX_ATTACH_CLIENTS);
        assert_eq!(hub.join_scoped(99, scope.clone(), false, 80, 24).err(), Some(SizeError::TooManyClients));
        assert_eq!(hub.join(100, Role::Rw, 80, 24).err(), Some(SizeError::TooManyClients));
        drop(guards);
        drop(scoped_raw);
        drop(scoped_scr);
        drop(full);
        assert!(!hub.has_clients());
    }
}
