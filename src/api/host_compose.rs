//! Control-plane side of the v2 composed screen (thin-client plan PR 3): applies accepted client
//! `Event`/`ClientInfo`/`Env` through the real input paths of the host `WindowManager`, and
//! publishes the host compositor's frame as the `@screen` virtual pane. Runs inside `host_tick`
//! only; in-process UI mode never builds this state.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ratatui::buffer::Cell;
use ratatui::layout::Rect;

use super::host_gui_pixels::{font_notice_clients, GuiPixelState, GuiPlan};
use super::rpc::AutomationControlPlane;
use crate::attach::compose::{validate_env, ClientEvent, ClientInfo, ComposeRequest, InfoSurface};
use crate::attach::diff::PaneFrame;
use crate::attach::hub::ScreenSet;
use crate::attach::limits::{MAX_ATTACH_CLIENTS, MAX_PASTE_TOTAL_BYTES};
use crate::attach::msg::{ErrorCode, Role};
use crate::attach::screen_grid::cells_to_snapshot;
use crate::attach::sideband::{SurfaceSet, SurfaceTracker, CAP_SURFACES};
use crate::input::keyenv::KeyEnv;
use crate::wm::host_compose::ComposeSurface;

/// Requests applied per tick (the sink holds `COMPOSE_QUEUE_FRAMES`; this bounds one tick of work).
const MAX_PER_TICK: usize = 512;
/// A partially received paste is dropped when its next chunk does not arrive within this time.
const PASTE_STALE: Duration = Duration::from_secs(10);

#[derive(Default)]
struct PasteBuf {
    text: String,
    last: Option<Instant>,
    /// Discarding the rest of an over-limit paste up to its final chunk.
    dropping: bool,
}

#[derive(Default)]
struct ClientCtx {
    key_env: Option<KeyEnv>,
    env: Vec<(String, String)>,
    paste: PasteBuf,
    /// Browser ids the client reported (`ClientInfo.browsers`, `URL-01`).
    browsers: Vec<String>,
    /// `ClientInfo.surface` is `gui`: served the GUI screen variant (11c).
    gui: bool,
    /// `ClientInfo` cell size in px (GUI pixel scenes are rendered at it, 11d).
    cell_px: (u16, u16),
}

/// Last published screen, to bump the grid generation only when a cell changes.
struct Shown {
    cols: u16,
    rows: u16,
    cells: Vec<Cell>,
    title: String,
    frame: Arc<PaneFrame>,
}

/// Last published screen per scoped v2 client (`compose_publish_scoped`).
struct ScopedShown {
    cols: u16,
    rows: u16,
    cells: Vec<Cell>,
    title: String,
    gui: bool,
}

/// Index of a surface kind in `ComposeState::shown`.
fn kind_slot(kind: ComposeSurface) -> usize {
    match kind {
        ComposeSurface::Tui => 0,
        ComposeSurface::Gui => 1,
    }
}

pub(super) struct ComposeState {
    rx: tokio::sync::mpsc::Receiver<ComposeRequest>,
    clients: BTreeMap<u64, ClientCtx>,
    /// Last published screen per surface kind (`kind_slot`): at most one compose per kind per tick.
    shown: [Option<Shown>; 2],
    /// Last published frame per scoped v2 client id (prevents generation churn when unchanged).
    scoped_shown: BTreeMap<u64, ScopedShown>,
    /// GUI `@screen` clients in the last publish.
    gui_clients: Arc<BTreeSet<u64>>,
    /// Composes run so far (tests bound it: one per distinct attached surface kind per tick).
    composes: u64,
    /// Shared by both variants so a client switching variant never sees its generation go back.
    generation: u64,
    /// Pixel surfaces: the tracker (rate limit, change detection) and the set last published.
    surfaces: SurfaceTracker,
    published_surfaces: Option<SurfaceSet>,
    /// GUI pixel sidebands (11d): per-cell-px trackers, the published set, the font notice.
    gui_px: GuiPixelState,
    /// `:quit --end` ran: the daemon loop ends the host (and every terminal) after this tick.
    end_requested: bool,
}

impl ComposeState {
    fn ctx(&mut self, client: u64) -> Option<&mut ClientCtx> {
        if !self.clients.contains_key(&client) && self.clients.len() >= MAX_ATTACH_CLIENTS * 2 {
            return None;
        }
        Some(self.clients.entry(client).or_default())
    }
}

impl AutomationControlPlane {
    /// Installs the receiving end of the compose request queue (`attach::host::start_attach`).
    pub fn set_compose_requests(&mut self, rx: tokio::sync::mpsc::Receiver<ComposeRequest>) {
        self.compose = Some(ComposeState { rx, clients: BTreeMap::new(), shown: [None, None], scoped_shown: BTreeMap::new(), gui_clients: Arc::default(), composes: 0, generation: 0, surfaces: SurfaceTracker::default(), published_surfaces: None, gui_px: GuiPixelState::default(), end_requested: false });
    }

    fn client_is_rw(&self, client: u64) -> bool {
        self.wm.attach_registry().is_some_and(|r| r.lock().role_of(client) == Some(Role::Rw))
    }

    /// Applies queued composed-mode requests. Returns true if any input reached the workspace.
    pub fn drain_compose_requests(&mut self) -> bool {
        let Some(mut st) = self.compose.take() else { return false };
        if let Some(reg) = self.wm.attach_registry() {
            let reg = reg.lock();
            st.clients.retain(|id, _| reg.contains(*id));
        }
        let now = Instant::now();
        for c in st.clients.values_mut() {
            if c.paste.last.is_some_and(|t| now.duration_since(t) > PASTE_STALE) {
                c.paste = PasteBuf::default();
            }
        }
        let mut any = false;
        for _ in 0..MAX_PER_TICK {
            let Ok(req) = st.rx.try_recv() else { break };
            any |= self.apply_compose_request(&mut st, req, now);
        }
        self.compose = Some(st);
        any
    }

    fn apply_compose_request(&mut self, st: &mut ComposeState, req: ComposeRequest, now: Instant) -> bool {
        match req {
            ComposeRequest::Info { client, info } => {
                if let (Some(c), true) = (st.ctx(client), info.validate().is_ok()) {
                    apply_info(c, &info);
                }
                false
            }
            ComposeRequest::Env { client, vars } => {
                if validate_env(&vars).is_ok()
                    && let Some(c) = st.ctx(client)
                {
                    c.env = vars;
                }
                false
            }
            ComposeRequest::PasteAbort { client, more } => {
                if let Some(c) = st.ctx(client) {
                    c.paste = PasteBuf { dropping: more, ..PasteBuf::default() };
                }
                false
            }
            ComposeRequest::Image { client, image } => {
                if !self.client_is_rw(client) && self.wm.attach_registry().is_some() {
                    self.attach_reply_pub(client, ErrorCode::ReadOnly, "read-only client".into());
                    return false;
                }
                if self.attach_hub.as_ref().is_some_and(|h| h.scope_of(client).is_some()) {
                    self.attach_reply_pub(client, ErrorCode::BadRequest, "image paste is not permitted in scoped attach".into());
                    return false;
                }
                // Same effect as `:paste image` in the in-process UI: store privately, paste the path.
                self.wm.paste_uploaded_image(&image.bytes);
                true
            }
            ComposeRequest::Event { client, ev } => {
                if !self.client_is_rw(client) && self.wm.attach_registry().is_some() {
                    self.attach_reply_pub(client, ErrorCode::ReadOnly, "read-only client".into());
                    return false;
                }
                if let Some(scope) = self.attach_hub.as_ref().and_then(|h| h.scope_of(client)) {
                    let Some(c) = st.ctx(client) else { return false };
                    return self.apply_scoped_client_event(client, c, &scope, ev, now);
                }
                let Some(c) = st.ctx(client) else { return false };
                let (changed, quit) = self.apply_client_event(client, c, ev, now);
                if quit {
                    self.client_quit(st, client);
                }
                changed
            }
        }
    }

    /// A client's input asked to quit: after `:quit --end` the host ends (clients get
    /// `Bye{host_shutdown}`); otherwise only that client is detached with `Bye{client_quit}`. The
    /// host, its panes and every other client are untouched and nothing is signalled.
    fn client_quit(&mut self, st: &mut ComposeState, client: u64) {
        if self.wm.take_end_requested() {
            st.end_requested = true;
        } else if let Some(h) = &self.attach_hub {
            h.send_to(client, crate::attach::msg::HostMsg::Bye { reason: crate::attach::msg::ByeReason::ClientQuit });
        }
    }

    /// True once `:quit --end` ran from a composed client: the daemon loop must end the host.
    pub fn end_due(&self) -> bool {
        self.compose.as_ref().is_some_and(|c| c.end_requested)
    }

    /// Returns `(workspace changed, the event asked to quit)`.
    fn apply_client_event(&mut self, client: u64, c: &mut ClientCtx, ev: ClientEvent, now: Instant) -> (bool, bool) {
        let screen = self.hub_size().map_or(self.viewport, |(w, h)| Rect::new(0, 0, w, h));
        let paste = match &ev {
            ClientEvent::Paste { text, more } => match reassemble(&mut c.paste, text, *more, now) {
                Some(done) => Some(done),
                None => return (false, false),
            },
            ClientEvent::Resize { .. } | ClientEvent::Focus { .. } => return (false, false),
            _ => None,
        };
        let _env = crate::pty::client_env::ClientEnvScope::enter(&c.env);
        if let Some(k) = c.key_env {
            self.wm.set_key_env(k);
        }
        // Like `Act`: a client-originated key stream can never `attach.kick` another client.
        self.wm.set_attach_origin(true);
        // URL-01: a URL this input opens must open on the client's machine, not on this host.
        let has = |cap| self.wm.attach_registry().is_some_and(|r| r.lock().client_has_cap(client, cap));
        let can_open = has(crate::attach::sideband::CAP_OPEN_URL);
        let local_files = has(crate::attach::sideband::CAP_OPEN_PATH_LOCAL);
        self.wm.set_url_open_target(crate::wm::url_open::UrlOpenTarget::Client { browsers: c.browsers.clone(), can_open, local_files });
        let previous_gesture = self.wm.set_user_gesture(true);
        let quit = match paste {
            Some(text) => crate::input::client_event::dispatch_client_paste(&mut self.wm, &text),
            None => crate::input::client_event::dispatch_client_event(&mut self.wm, &ev, screen),
        };
        self.wm.set_user_gesture(previous_gesture);
        self.wm.set_url_open_target(crate::wm::url_open::UrlOpenTarget::Local);
        self.wm.set_attach_origin(false);
        self.send_url_opens(client);
        (true, quit)
    }

    fn encode_scoped_paste(&self, session: &str, pane: crate::pane::PaneId, text: &str) -> Vec<u8> {
        let sanitized = crate::vt::sanitize_paste_bytes(text);
        if self.wm.host_view().pane_is_bracketed_paste_in_session(session, pane) {
            let clean = sanitized.replace("\x1b[200~", "").replace("\x1b[201~", "");
            let mut framed = Vec::with_capacity(clean.len() + 12);
            framed.extend_from_slice(b"\x1b[200~");
            framed.extend_from_slice(clean.as_bytes());
            framed.extend_from_slice(b"\x1b[201~");
            framed
        } else {
            sanitized.into_bytes()
        }
    }

    fn apply_scoped_client_event(
        &mut self,
        client: u64,
        c: &mut ClientCtx,
        scope: &crate::attach::scope::ResolvedScope,
        ev: ClientEvent,
        now: Instant,
    ) -> bool {
        enum ScopedInput {
            Paste(String),
            Bytes(Vec<u8>),
        }
        let input = match ev {
            ClientEvent::Paste { text, more } => match reassemble(&mut c.paste, &text, more, now) {
                Some(done) if !done.is_empty() => ScopedInput::Paste(done),
                _ => return false,
            },
            ClientEvent::Key { kind: crate::attach::compose::KeyKind::Release, .. } => return false,
            ClientEvent::Key { code, mods, kind, text } => match text {
                Some(t) if t.chars().nth(1).is_some() => ScopedInput::Paste(t),
                other => {
                    let Some(k) = crate::input::client_event::key_from_wire(&code, mods, kind, other.as_deref()) else {
                        return false;
                    };
                    let bytes = crate::input::encode::encode_key_to_pty_bytes(k);
                    if bytes.is_empty() {
                        return false;
                    }
                    ScopedInput::Bytes(bytes)
                }
            },
            ClientEvent::Focus { .. } | ClientEvent::Resize { .. } | ClientEvent::Mouse { .. } => return false,
        };
        let Some(pane) = self.wm.host_view().scoped_default_pane(scope) else {
            self.attach_reply_pub(client, ErrorCode::BadRequest, "no pane available in attach scope".into());
            return false;
        };
        let payload = match input {
            ScopedInput::Paste(text) => self.encode_scoped_paste(&scope.session, pane, &text),
            ScopedInput::Bytes(bytes) => bytes,
        };
        if let Err(why) = self.wm.pane_input_bytes_in_session(&scope.session, pane, &payload) {
            let code = if why.contains("read-only") { ErrorCode::ReadOnly } else { ErrorCode::BadRequest };
            self.attach_reply_pub(client, code, why);
            return false;
        }
        true
    }

    /// Sends the URL opens queued by the input just applied to the client that sent it.
    fn send_url_opens(&mut self, client: u64) {
        let opens = self.wm.take_client_url_opens();
        let Some(hub) = self.attach_hub.as_ref() else { return };
        for r in opens {
            hub.send_to(client, crate::attach::msg::HostMsg::OpenUrl { url: r.url, browser: r.browser });
        }
    }

    /// Forwards terminal-level notices the in-process UI would write to its own terminal (OSC 52
    /// clipboard writes, the bell) to every `@screen` client; the client does the actual terminal
    /// or OS clipboard write. With no `@screen` client they are discarded (nobody to show them to).
    fn forward_notices(&mut self) {
        use crate::attach::msg::HostMsg;
        let osc = self.wm.drain_outbound_osc52();
        let bell = self.wm.take_host_bell();
        let Some(hub) = self.attach_hub.clone() else { return };
        let ids: Vec<u64> = self
            .wm
            .attach_registry()
            .map(|r| r.lock().screen_client_ids())
            .unwrap_or_default()
            .into_iter()
            .filter(|id| hub.scope_of(*id).is_none())
            .collect();
        for seq in osc {
            let Some((kind, data_b64)) = parse_osc52(&seq) else { continue };
            for id in &ids {
                hub.send_to(*id, HostMsg::ClipboardSet { pane: crate::attach::compose::SCREEN_PANE, data_b64: data_b64.clone(), kind: kind.clone() });
            }
        }
        if bell {
            for id in &ids {
                hub.send_to(*id, HostMsg::Bell { pane: crate::attach::compose::SCREEN_PANE });
            }
        }
    }

    /// Sends `FontNotice` to the GUI `font_notice` clients when `:font` / `:fontsize` changed the
    /// host font (decision 4: the client applies it to its own window).
    fn forward_font_notice(&mut self, hub: &crate::attach::hub::AttachHub, st: &mut ComposeState) {
        let Some(f) = st.gui_px.font_change(&self.wm) else { return };
        for id in font_notice_clients(&self.wm, st.gui_clients.iter().copied()) {
            hub.send_to(id, crate::attach::msg::HostMsg::FontNotice { family: f.family.clone(), size_pt: f.size_pt, scale_pct: f.scale_pct });
        }
    }

    /// Composes run since the compose queue was installed (one per surface kind per publish tick).
    pub fn compose_count(&self) -> u64 {
        self.compose.as_ref().map_or(0, |c| c.composes)
    }

    fn hub_size(&self) -> Option<(u16, u16)> {
        self.attach_hub.as_ref().and_then(|h| h.applied_size())
    }

    /// Composes and publishes the `@screen` frame when `@screen` clients are attached; free
    /// otherwise. The grid generation is bumped exactly when a cell, size or title changed.
    /// Returns true when a new frame was published.
    pub(super) fn compose_publish(&mut self) -> bool {
        let (Some(hub), Some(mut st)) = (self.attach_hub.clone(), self.compose.take()) else { return false };
        let published = self.compose_publish_inner(&hub, &mut st);
        self.forward_font_notice(&hub, &mut st);
        self.compose = Some(st);
        self.forward_notices();
        published
    }

    fn compose_publish_scoped(&mut self, hub: &crate::attach::hub::AttachHub, st: &mut ComposeState) -> bool {
        let entries = hub.scoped_clients(true);
        let active_ids: BTreeSet<u64> = entries.iter().map(|e| e.id).collect();
        st.scoped_shown.retain(|id, _| active_ids.contains(id));
        let mut any = false;
        for entry in entries {
            let gui = st.clients.get(&entry.id).is_some_and(|c| c.gui);
            let kind = if gui { ComposeSurface::Gui } else { ComposeSurface::Tui };
            let f = self.wm.host_view().compose_scoped(&entry.scope, entry.cols, entry.rows, kind);
            st.composes += 1;
            let same = st.scoped_shown.get(&entry.id).is_some_and(|s| {
                s.gui == gui && s.cols == f.cols && s.rows == f.rows && s.title == f.title && s.cells == f.cells
            });
            if same {
                continue;
            }
            st.generation = st.generation.wrapping_add(1);
            let snap = cells_to_snapshot(f.cols, f.rows, &f.cells, st.generation);
            hub.publish_scoped_screen(entry.id, PaneFrame::with_title(snap, &f.title), gui);
            st.scoped_shown.insert(
                entry.id,
                ScopedShown { cols: f.cols, rows: f.rows, cells: f.cells, title: f.title, gui },
            );
            any = true;
        }
        any
    }

    fn compose_publish_inner(&mut self, hub: &crate::attach::hub::AttachHub, st: &mut ComposeState) -> bool {
        crate::attach::sideband::set_upload_limits(self.wm.config().clipboard.images.settings().limits);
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
            if st.published_surfaces.take().is_some() {
                hub.publish_surfaces(None);
            }
            st.surfaces.clear();
            st.gui_px.publish(hub, None);
            let had = st.shown.iter_mut().fold(false, |any, s| s.take().is_some() | any);
            if had {
                st.gui_clients = Arc::default();
                hub.publish_screen(None);
            }
            return scoped_changed;
        }
        let want_surfaces = self.wm.attach_registry().is_some_and(|r| r.lock().screen_clients_with_cap(CAP_SURFACES) > 0);
        // Decision 3 of the GUI spike: compose once per distinct client surface kind.
        let gui_ids: BTreeSet<u64> = ids.iter().copied().filter(|id| st.clients.get(id).is_some_and(|c| c.gui)).collect();
        let mut kinds = Vec::with_capacity(2);
        if ids.len() > gui_ids.len() {
            kinds.push(ComposeSurface::Tui);
        }
        if !gui_ids.is_empty() {
            kinds.push(ComposeSurface::Gui);
        }
        // No rw client owns a size yet (only `ro` attached): show the host's own viewport.
        let (cols, rows) = match hub.applied_size() {
            Some(sz) => sz,
            None => {
                let (c, r) = (self.viewport.width.max(1), self.viewport.height.max(1));
                if st.shown.iter().flatten().next().is_none_or(|s| (s.cols, s.rows) != (c, r)) {
                    let _ = self.wm.resize_all(Rect::new(0, 0, c, r));
                }
                (c, r)
            }
        };
        self.wm.set_tui_cell_grid_mode(true);
        // 11d: GUI clients that paint host-rendered pixels at their own cell px.
        let gui_px: BTreeMap<u64, (u16, u16)> = gui_ids.iter().map(|id| (*id, st.clients.get(id).map_or((0, 0), |c| c.cell_px))).collect();
        let plan = if want_surfaces { GuiPlan::for_clients(&self.wm, &gui_px) } else { GuiPlan::default() };
        let unblocked = !plan.clients.is_empty();
        let now = Instant::now();
        let mut next_surfaces = None;
        let mut all_surfaces = None;
        let mut gui_own = None;
        let mut screens_changed = false;
        for (i, kind) in kinds.iter().copied().enumerate() {
            // Pixel placements do not depend on the variant: collect them on the first compose only.
            let with_surfaces = want_surfaces && i == 0;
            let view = self.wm.host_view();
            let (mut f, cands, blocked) = if with_surfaces { view.compose_collect(cols, rows, kind, unblocked) } else { (view.compose_for(cols, rows, kind), Vec::new(), false) };
            st.composes += 1;
            if with_surfaces {
                let all = st.surfaces.build(f.cols, f.rows, cands, now);
                // Clients without per-cell occlusion keep the PR 9 rule: an overlay hides every surface.
                next_surfaces = Some(if blocked { SurfaceSet { cols: all.cols, rows: all.rows, items: Vec::new() } } else { all.clone() });
                all_surfaces = Some(all);
            }
            if kind == ComposeSurface::Gui && unblocked {
                gui_own = Some((st.gui_px.build(&view, &plan, &mut f.cells, f.cols, f.rows, now), f.cols, f.rows));
            }
            let slot = &mut st.shown[kind_slot(kind)];
            let same = slot.as_ref().is_some_and(|s| s.cols == f.cols && s.rows == f.rows && s.title == f.title && s.cells == f.cells);
            if same {
                continue;
            }
            st.generation = st.generation.wrapping_add(1);
            let snap = cells_to_snapshot(f.cols, f.rows, &f.cells, st.generation);
            let frame = Arc::new(PaneFrame::with_title(snap, &f.title));
            *slot = Some(Shown { cols: f.cols, rows: f.rows, cells: f.cells, title: f.title, frame });
            screens_changed = true;
        }
        for kind in [ComposeSurface::Tui, ComposeSurface::Gui] {
            if !kinds.contains(&kind) && st.shown[kind_slot(kind)].take().is_some() {
                screens_changed = true;
            }
        }
        if *st.gui_clients != gui_ids {
            st.gui_clients = Arc::new(gui_ids);
            screens_changed = true;
        }
        let gui_set = gui_own.and_then(|(own, c, r)| GuiPixelState::assemble(&plan, &self.wm.host_view(), all_surfaces.as_ref(), own, c, r));
        let mut published = st.gui_px.publish(hub, gui_set);
        if !SurfaceSet::same_placements(next_surfaces.as_ref(), st.published_surfaces.as_ref()) {
            hub.publish_surfaces(next_surfaces.clone());
            published = true;
        }
        if !want_surfaces {
            st.surfaces.clear();
        }
        st.published_surfaces = next_surfaces;
        if screens_changed {
            let frame = |k: ComposeSurface| st.shown[kind_slot(k)].as_ref().map(|s| s.frame.clone());
            hub.publish_screens(ScreenSet { tui: frame(ComposeSurface::Tui), gui: frame(ComposeSurface::Gui), gui_clients: st.gui_clients.clone() });
            published = true;
        }
        published | scoped_changed
    }
}

/// Splits `ESC ] 52 ; <selection> ; <base64> (BEL | ESC \\)` into `(selection, base64)`. Anything
/// else (a read query `?`, bad characters, an oversized payload) is refused.
fn parse_osc52(seq: &str) -> Option<(String, String)> {
    let body = seq.strip_prefix("\x1b]52;")?;
    let body = body.strip_suffix('\x07').or_else(|| body.strip_suffix("\x1b\\"))?;
    let (kind, data) = body.split_once(';')?;
    let kind = if kind.is_empty() { "c" } else { kind };
    let kind_ok = kind.len() <= 8 && kind.bytes().all(|b| matches!(b, b'c' | b'p' | b'q' | b's' | b'0'..=b'7'));
    let data_ok = !data.is_empty()
        && data != "?"
        && data.len() <= crate::attach::limits::MAX_CLIPBOARD_BYTES / 2
        && data.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='));
    (kind_ok && data_ok).then(|| (kind.to_string(), data.to_string()))
}

fn apply_info(c: &mut ClientCtx, info: &ClientInfo) {
    if let Some(k) = info.key_env() {
        c.key_env = Some(k);
    }
    c.browsers = info.browsers.clone();
    c.gui = info.surface == InfoSurface::Gui;
    c.cell_px = (info.cell_px_w, info.cell_px_h);
}

/// Adds one chunk; returns the whole paste when its last chunk arrived (`None` while pending,
/// dropped or over the total limit).
fn reassemble(p: &mut PasteBuf, text: &str, more: bool, now: Instant) -> Option<String> {
    if p.dropping {
        p.dropping = more;
        return None;
    }
    if p.last.is_some_and(|t| now.duration_since(t) > PASTE_STALE) {
        *p = PasteBuf::default();
    }
    if p.text.len().saturating_add(text.len()) > MAX_PASTE_TOTAL_BYTES {
        *p = PasteBuf { dropping: more, ..PasteBuf::default() };
        return None;
    }
    p.text.push_str(text);
    p.last = Some(now);
    if more {
        return None;
    }
    p.last = None;
    Some(std::mem::take(&mut p.text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_chunks_reassemble_in_order_and_over_limit_is_dropped_whole() {
        let t = Instant::now();
        let mut p = PasteBuf::default();
        assert_eq!(reassemble(&mut p, "ab", true, t), None);
        assert_eq!(reassemble(&mut p, "cd", true, t), None);
        assert_eq!(reassemble(&mut p, "ef", false, t).as_deref(), Some("abcdef"));
        assert_eq!(reassemble(&mut p, "x", false, t).as_deref(), Some("x"));
        // Over the total: nothing is delivered, the remainder up to the final chunk is dropped.
        let big = "y".repeat(MAX_PASTE_TOTAL_BYTES / 2 + 1);
        assert_eq!(reassemble(&mut p, &big, true, t), None);
        assert_eq!(reassemble(&mut p, &big, true, t), None);
        assert_eq!(reassemble(&mut p, "tail", true, t), None);
        assert_eq!(reassemble(&mut p, "end", false, t), None);
        assert_eq!(reassemble(&mut p, "next", false, t).as_deref(), Some("next"), "next paste is clean");
    }

    #[test]
    fn osc52_is_split_and_hostile_forms_are_refused() {
        assert_eq!(parse_osc52("\x1b]52;c;aGk=\x07"), Some(("c".into(), "aGk=".into())));
        assert_eq!(parse_osc52("\x1b]52;;aGk=\x1b\\"), Some(("c".into(), "aGk=".into())));
        assert_eq!(parse_osc52("\x1b]52;c;?\x07"), None, "read queries are never forwarded");
        assert_eq!(parse_osc52("\x1b]52;c;a\x1b[2Jb\x07"), None);
        assert_eq!(parse_osc52("\x1b]52;zz;aGk=\x07"), None);
        assert_eq!(parse_osc52("\x1b]0;title\x07"), None);
    }

    #[test]
    fn stale_partial_paste_is_discarded() {
        let t = Instant::now();
        let mut p = PasteBuf::default();
        assert_eq!(reassemble(&mut p, "old", true, t), None);
        let later = t + PASTE_STALE + Duration::from_secs(1);
        assert_eq!(reassemble(&mut p, "new", false, later).as_deref(), Some("new"));
    }

    #[test]
    fn scoped_screen_publish_runs_without_unscoped_clients_and_isolates_host() {
        let mut plane = AutomationControlPlane::new_headless(24, 80);
        let parked = plane.wm.config().history_session.clone();
        let p2 = plane.wm.split_focused(crate::wm::SplitDirection::Vertical).unwrap();
        plane.wm.switch_or_create_session("front").unwrap();
        let front_active = plane.wm.active_pane_id();
        let hub = Arc::new(crate::attach::hub::AttachHub::new());
        let (_tx, rx) = tokio::sync::mpsc::channel(8);
        plane.set_attach_hub(hub.clone());
        plane.set_compose_requests(rx);
        let scope = crate::attach::scope::ResolvedScope { session: parked, pane_filter: Some(BTreeSet::from([p2])) };
        let joined = hub.join_scoped(42, scope, true, 60, 20).unwrap();
        assert!(plane.compose_publish());
        assert!(joined.frames.borrow().screen.is_some());
        assert_eq!(joined.frames.borrow().size, Some((60, 20)));
        assert_eq!(plane.wm.config().history_session, "front");
        assert_eq!(plane.wm.active_pane_id(), front_active);
        assert_eq!(hub.applied_size(), None);
    }

    #[test]
    fn scoped_clients_do_not_receive_host_bell_notice() {
        use crate::attach::compose::SCREEN_SESSION;
        use crate::attach::msg::{ClientKind, HostMsg};
        use crate::attach::registry::SharedRegistry;

        let mut plane = AutomationControlPlane::new_headless(24, 80);
        let parked = plane.wm.config().history_session.clone();
        plane.wm.switch_or_create_session("front").unwrap();
        let reg = SharedRegistry::new(8);
        let now = Instant::now();
        let full_id = reg.lock().reserve(now).unwrap();
        let scoped_id = reg.lock().reserve(now).unwrap();
        {
            let mut r = reg.lock();
            r.set_hello(full_id, ClientKind::Tui, "full".into(), vec![]);
            r.set_attached(full_id, SCREEN_SESSION.into(), Role::Rw, 80, 24);
            r.set_hello(scoped_id, ClientKind::Tui, "scoped".into(), vec![]);
            r.set_attached(scoped_id, SCREEN_SESSION.into(), Role::Rw, 60, 20);
        }
        plane.wm.set_attach_registry(reg);
        let hub = Arc::new(crate::attach::hub::AttachHub::new());
        plane.set_attach_hub(hub.clone());
        let mut full_j = hub.join(full_id, Role::Rw, 80, 24).unwrap();
        let scope = crate::attach::scope::ResolvedScope { session: parked, pane_filter: None };
        let mut scoped_j = hub.join_scoped(scoped_id, scope, true, 60, 20).unwrap();
        plane.wm.ring_host_bell();
        plane.forward_notices();
        assert!(matches!(full_j.replies.try_recv(), Ok(HostMsg::Bell { .. })));
        assert!(scoped_j.replies.try_recv().is_err());
    }

    #[test]
    fn scoped_compose_event_ignores_release_and_blocks_image_paste() {
        use crate::attach::compose::KeyKind;
        use crate::attach::sideband::{UploadState, UploadStep};
        let mut plane = AutomationControlPlane::new_headless(24, 80);
        let parked = plane.wm.config().history_session.clone();
        let p2 = plane.wm.split_focused(crate::wm::SplitDirection::Vertical).unwrap();
        plane.wm.switch_or_create_session("front").unwrap();
        let hub = Arc::new(crate::attach::hub::AttachHub::new());
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        plane.set_attach_hub(hub.clone());
        plane.set_compose_requests(rx);
        let scope = crate::attach::scope::ResolvedScope { session: parked, pane_filter: Some(BTreeSet::from([p2])) };
        let mut joined = hub.join_scoped(45, scope, true, 60, 20).unwrap();
        let mut up = UploadState::default();
        let limits = crate::clipboard_image::ImageLimits::default();
        let UploadStep::Done(image) = up.chunk(1, 0, Some(3), true, "AQID", &limits, Instant::now()) else {
            panic!("expected completed test upload");
        };
        tx.try_send(ComposeRequest::Event {
            client: 45,
            ev: ClientEvent::Key { code: "a".into(), mods: 0, kind: KeyKind::Release, text: None },
        })
        .unwrap();
        tx.try_send(ComposeRequest::Image { client: 45, image }).unwrap();
        assert!(!plane.drain_compose_requests());
        assert!(matches!(
            joined.replies.try_recv(),
            Ok(crate::attach::msg::HostMsg::Error { code: ErrorCode::BadRequest, .. })
        ));
        assert_eq!(plane.wm.config().history_session, "front");
    }

    #[test]
    fn scoped_session_key_routes_to_rendered_active_pane() {
        use crate::attach::compose::KeyKind;
        let mut plane = AutomationControlPlane::new_headless(24, 80);
        let parked = plane.wm.config().history_session.clone();
        let p2 = plane.wm.split_focused(crate::wm::SplitDirection::Vertical).unwrap();
        plane.wm.focus_and_raise(p2);
        plane.wm.switch_or_create_session("front").unwrap();
        let hub = Arc::new(crate::attach::hub::AttachHub::new());
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        plane.set_attach_hub(hub.clone());
        plane.set_compose_requests(rx);
        let scope = crate::attach::scope::ResolvedScope { session: parked.clone(), pane_filter: None };
        let _joined = hub.join_scoped(50, scope, true, 60, 20).unwrap();
        tx.try_send(ComposeRequest::Event {
            client: 50,
            ev: ClientEvent::Key { code: "x".into(), mods: 0, kind: KeyKind::Press, text: None },
        })
        .unwrap();
        assert!(plane.drain_compose_requests());
        assert_eq!(plane.wm.config().history_session, "front");
        plane.wm.switch_or_create_session(&parked).unwrap();
        assert_eq!(plane.wm.pane(p2).unwrap().last_pty_write(), b"x");
        assert!(plane.wm.pane(1).unwrap().last_pty_write().is_empty());
    }

    #[test]
    fn scoped_paste_and_ime_text_respect_bracketed_paste() {
        use crate::attach::compose::KeyKind;
        let mut plane = AutomationControlPlane::new_headless(24, 80);
        let parked = plane.wm.config().history_session.clone();
        let p2 = plane.wm.split_focused(crate::wm::SplitDirection::Vertical).unwrap();
        plane.wm.pane_mut(p2).unwrap().process_pty_output(b"\x1b[?2004h");
        plane.wm.focus_and_raise(p2);
        plane.wm.switch_or_create_session("front").unwrap();
        let hub = Arc::new(crate::attach::hub::AttachHub::new());
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        plane.set_attach_hub(hub.clone());
        plane.set_compose_requests(rx);
        let scope = crate::attach::scope::ResolvedScope { session: parked.clone(), pane_filter: Some(BTreeSet::from([p2])) };
        let _joined = hub.join_scoped(51, scope, true, 60, 20).unwrap();

        // Embedded ESC[201~ is neutralized and whole paste is bracket-wrapped.
        tx.try_send(ComposeRequest::Event {
            client: 51,
            ev: ClientEvent::Paste { text: "hi\x1b[201~bye".into(), more: false },
        })
        .unwrap();
        assert!(plane.drain_compose_requests());
        assert_eq!(plane.wm.config().history_session, "front");
        plane.wm.switch_or_create_session(&parked).unwrap();
        let written = plane.wm.pane(p2).unwrap().last_pty_write().to_vec();
        assert!(written.starts_with(b"\x1b[200~") && written.ends_with(b"\x1b[201~"), "{written:?}");
        let inner = &written[6..written.len() - 6];
        assert!(!inner.windows(6).any(|w| w == b"\x1b[201~"), "inner end marker leaked: {inner:?}");
        plane.wm.switch_or_create_session("front").unwrap();

        // Multi-char IME text routes through paste framing when DECSET 2004 is enabled.
        tx.try_send(ComposeRequest::Event {
            client: 51,
            ev: ClientEvent::Key { code: "a".into(), mods: 0, kind: KeyKind::Press, text: Some("你好".into()) },
        })
        .unwrap();
        assert!(plane.drain_compose_requests());
        plane.wm.switch_or_create_session(&parked).unwrap();
        assert_eq!(plane.wm.pane(p2).unwrap().last_pty_write(), "\x1b[200~你好\x1b[201~".as_bytes());

        // With DECSET 2004 disabled, multi-char IME text arrives raw without brackets.
        plane.wm.pane_mut(p2).unwrap().process_pty_output(b"\x1b[?2004l");
        plane.wm.switch_or_create_session("front").unwrap();
        tx.try_send(ComposeRequest::Event {
            client: 51,
            ev: ClientEvent::Key { code: "a".into(), mods: 0, kind: KeyKind::Press, text: Some("世界".into()) },
        })
        .unwrap();
        assert!(plane.drain_compose_requests());
        plane.wm.switch_or_create_session(&parked).unwrap();
        assert_eq!(plane.wm.pane(p2).unwrap().last_pty_write(), "世界".as_bytes());
    }

    #[test]
    fn scoped_screen_publish_skips_unchanged_frames() {
        let mut plane = AutomationControlPlane::new_headless(24, 80);
        let parked = plane.wm.config().history_session.clone();
        plane.wm.switch_or_create_session("front").unwrap();
        let hub = Arc::new(crate::attach::hub::AttachHub::new());
        let (_tx, rx) = tokio::sync::mpsc::channel(8);
        plane.set_attach_hub(hub.clone());
        plane.set_compose_requests(rx);
        let scope = crate::attach::scope::ResolvedScope { session: parked.clone(), pane_filter: None };
        let joined = hub.join_scoped(52, scope, true, 60, 20).unwrap();

        assert!(plane.compose_publish());
        let gen1 = joined.frames.borrow().screen.as_ref().unwrap().snapshot().generation;
        assert!(!plane.compose_publish(), "unchanged scoped frame must not republish");
        assert_eq!(joined.frames.borrow().screen.as_ref().unwrap().snapshot().generation, gen1);

        plane.wm.switch_or_create_session(&parked).unwrap();
        plane.wm.pane_mut(1).unwrap().process_pty_output(b"\x1b[6;1HCHANGED_CELL");
        plane.wm.switch_or_create_session("front").unwrap();
        assert!(plane.compose_publish(), "changed scoped frame must republish");
        assert!(joined.frames.borrow().screen.as_ref().unwrap().snapshot().generation > gen1);

        drop(joined);
        assert!(!plane.compose_publish());
        assert!(plane.compose.as_ref().unwrap().scoped_shown.is_empty());
    }
}
