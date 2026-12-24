//! The thin client's terminal front end: terminal events out as v2 `Event`s, composed frames in,
//! with reconnect when the host goes away. Link handling shared with the GUI client lives in
//! [`super::core`]; this file owns the terminal (draw, kitty pixels, OSC 52/title/bell escapes)
//! and the live-upgrade prompt. The host owns everything; this process can die at any time.

use std::io::{self, Write};
use std::time::Instant;

use crossterm::event::{Event, EventStream, KeyCode, KeyModifiers};
use futures::StreamExt;
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;
use tokio::signal::unix::{signal, Signal, SignalKind};

use super::blit::{blit, osc52_sequence, title_sequence};
use super::connect::{Connector, ThinLink};
use super::session_core::{join_notices, out, reconnect, restart_notice, skew_notice, Drive, HostSink, LinkState, ReconnectUi, Step, UiInput, RECONNECT_WINDOW, SHUTDOWN_GRACE, TICK, UPGRADE_WINDOW};
pub use super::session_core::{Outcome, HOST_RESTARTED_NOTICE};
use super::screen::Screen;
use super::surfaces::SurfaceView;
use super::translate::translate;
use crate::attach::client::link::{ComposeOpts, LinkError};
use crate::attach::client::{EXIT_DETACHED, EXIT_IO, EXIT_PROTOCOL};
use crate::attach::compose::SCREEN_PANE;
use crate::attach::limits::{MAX_ATTACH_COLS, MAX_ATTACH_ROWS};
use crate::attach::msg::ClientMsg;
use crate::attach::sideband::{SurfaceItem, CAP_IMAGE_UPLOAD};
use crate::clipboard_image::ImageLimits;

type Term = Terminal<CrosstermBackend<io::Stdout>>;

/// Where to reconnect to and how to introduce ourselves.
pub struct Target {
    /// Local host, named socket or remote relay; reconnects go through it too.
    pub connector: Connector,
    pub opts: ComposeOpts,
    /// Size caps for a clipboard image this client uploads (`[clipboard.images]`, default 10 MiB).
    pub image_limits: ImageLimits,
    /// `--upgrade-host`: upgrade an older local host live without asking.
    pub auto_upgrade: bool,
}

/// Sideband state that outlives one link: painted pixel surfaces and the image-upload counter.
struct Side {
    view: SurfaceView,
    limits: ImageLimits,
    next_upload: u64,
    up: Up,
    /// This client offered `open_path_local`.
    local_files: bool,
}

/// Live host upgrade state (`super::upgrade`), across reconnects.
#[derive(Default)]
struct Up {
    /// Runtime dir and name of the local host; `None` for `--socket` / `--remote` (never offered).
    host: Option<(std::path::PathBuf, String)>,
    /// Accept without asking (`--upgrade-host`).
    auto: bool,
    /// The prompt is on screen (and where it is).
    asking: Option<super::upgrade::Prompt>,
    /// The `y` held back while waiting for `Enter`; forwarded when the prompt is declined.
    held: Option<Event>,
    /// The user said no (or let the prompt time out): not asked again by this client.
    declined: bool,
    /// The hand-over in flight.
    task: Option<super::upgrade::Pending>,
}

impl Up {
    /// The notice for a freshly attached host of `host_version`: the prompt (or the start of an
    /// unattended upgrade), the plain skew notice, or the result of an upgrade we asked for.
    fn on_attach(&mut self, host_version: &str) -> Option<String> {
        let me = crate::version_info::VERSION;
        let Some((dir, name)) = self.host.clone() else { return skew_notice(host_version) };
        if self.task.is_some() && !super::upgrade::upgradeable(me, host_version) {
            return Some(super::upgrade::reattached_notice(&name));
        }
        if self.task.is_some() || self.declined || !super::upgrade::upgradeable(me, host_version) {
            return skew_notice(host_version);
        }
        if self.auto {
            self.auto = false;
            self.task = Some(super::upgrade::start(dir, name.clone()));
            return Some(super::upgrade::started_notice(&name));
        }
        self.asking = Some(super::upgrade::Prompt::Asking);
        Some(super::upgrade::prompt_notice(me, host_version, &name))
    }
}


struct Signals {
    hup: Signal,
    term: Signal,
}

impl Signals {
    fn new() -> io::Result<Self> {
        Ok(Self { hup: signal(SignalKind::hangup())?, term: signal(SignalKind::terminate())? })
    }
}

fn terminal_size() -> (u16, u16) {
    let (c, r) = crossterm::terminal::size().unwrap_or((80, 24));
    (c.clamp(1, MAX_ATTACH_COLS), r.clamp(1, MAX_ATTACH_ROWS))
}

fn pixel_size() -> (Option<u32>, Option<u32>) {
    match crossterm::terminal::window_size() {
        Ok(w) if w.width > 0 && w.height > 0 => (Some(u32::from(w.width)), Some(u32::from(w.height))),
        _ => (None, None),
    }
}

fn write_terminal(bytes: &[u8]) {
    let mut o = io::stdout();
    let _ = o.write_all(bytes).and_then(|()| o.flush());
}

/// Host side effects on the real terminal: escapes on stdout, pixels through kitty graphics.
struct TermSink<'a> {
    view: &'a mut SurfaceView,
}

impl HostSink for TermSink<'_> {
    fn bell(&mut self) {
        write_terminal(b"\x07");
    }
    fn title(&mut self, title: &str) {
        write_terminal(title_sequence(title).as_bytes());
    }
    fn clipboard(&mut self, kind: &str, data_b64: &str) {
        let tmux = crate::tmux::TmuxEnv::detect().is_some();
        if let Some(seq) = osc52_sequence(kind, data_b64, tmux) {
            write_terminal(seq.as_bytes());
        }
    }
    fn surfaces(&mut self, screen_cols: u16, screen_rows: u16, items: &[SurfaceItem]) -> Result<(), String> {
        self.view.apply(screen_cols, screen_rows, items)
    }
}

/// Runs the session until it ends; the terminal must already be in raw/alt-screen mode.
pub async fn run(target: &Target, link: ThinLink) -> Outcome {
    let up = Up { host: target.connector.local_host().map(|(d, n)| (d.to_path_buf(), n.to_string())), auto: target.auto_upgrade, ..Up::default() };
    let mut side = Side { view: SurfaceView::new(super::term::pixel_surfaces_enabled(), crate::tmux::TmuxEnv::detect().is_some()), limits: target.image_limits, next_upload: 0, up, local_files: target.opts.extra_caps.iter().any(|c| c == crate::attach::sideband::CAP_OPEN_PATH_LOCAL) };
    let outcome = run_with(target, link, &mut side).await;
    let _ = side.view.clear_all(&mut io::stdout());
    outcome
}

/// The terminal's part of [`reconnect`]: the last frame with the reason line; Ctrl-C gives up.
struct TermReconnect<'a> {
    term: &'a mut Term,
    events: &'a mut EventStream,
    signals: &'a mut Signals,
    screen: &'a mut Screen,
}

impl ReconnectUi for TermReconnect<'_> {
    fn show(&mut self, text: &str) {
        let screen = &mut *self.screen;
        let _ = self.term.draw(|f| blit(f, screen, Some(text)));
    }
    async fn next_input(&mut self) -> UiInput {
        tokio::select! {
            _ = self.signals.hup.recv() => UiInput::Closed,
            _ = self.signals.term.recv() => UiInput::Closed,
            ev = self.events.next() => match ev {
                Some(Ok(Event::Key(k))) if k.code == KeyCode::Char('c') && k.modifiers.contains(KeyModifiers::CONTROL) => UiInput::Cancel,
                Some(Ok(Event::Resize(c, r))) => {
                    let _ = self.term.autoresize();
                    UiInput::Resize(c.clamp(1, MAX_ATTACH_COLS), r.clamp(1, MAX_ATTACH_ROWS))
                }
                Some(Ok(_)) => UiInput::Other,
                Some(Err(_)) | None => UiInput::Closed,
            },
        }
    }
}

async fn run_with(target: &Target, link: ThinLink, side: &mut Side) -> Outcome {
    let mut signals = match Signals::new() {
        Ok(s) => s,
        Err(e) => return out(EXIT_IO, format!("cannot install signal handlers: {e}")),
    };
    let mut term: Term = match Terminal::new(CrosstermBackend::new(io::stdout())) {
        Ok(t) => t,
        Err(e) => return out(EXIT_IO, format!("cannot start terminal: {e}")),
    };
    let mut events = EventStream::new();
    let mut screen = Screen::default();
    let mut link = link;
    let first = side.up.on_attach(&link.info.host_version);
    let mut pending: Option<String> = join_notices(target.connector.attached_notice(), first);
    loop {
        match drive(&mut term, &mut events, &mut signals, &mut screen, &mut link, side, pending.take()).await {
            Drive::Exit(o) => return o,
            Drive::Lost { why, deliberate } => {
                // A remote relay's own words (`ssh: ...`) say more than "host closed the connection".
                let why = target.connector.explain(&why).await;
                let old_pid = link.info.host_pid;
                let _ = side.view.render(&mut io::stdout(), false, terminal_size()); // pixels would sit over the notice
                let window = if side.up.task.is_some() { UPGRADE_WINDOW } else if deliberate { SHUTDOWN_GRACE } else { RECONNECT_WINDOW };
                side.up.asking = None;
                side.up.held = None;
                let mut ui = TermReconnect { term: &mut term, events: &mut events, signals: &mut signals, screen: &mut screen };
                match reconnect(&mut ui, &target.connector, &target.opts, terminal_size(), &why, deliberate, window).await {
                    Ok(l) => {
                        let restarted = restart_notice(deliberate, old_pid, l.info.host_pid);
                        if restarted.is_some() {
                            write_terminal(b"\x07"); // a crashed host that came back is worth a bell
                        }
                        pending = join_notices(restarted, side.up.on_attach(&l.info.host_version));
                        link = l;
                    }
                    Err(o) => return o,
                }
            }
        }
    }
}

async fn drive(term: &mut Term, events: &mut EventStream, signals: &mut Signals, screen: &mut Screen, link: &mut ThinLink, side: &mut Side, first_notice: Option<String>) -> Drive {
    let mut st = LinkState::new(link.info.caps.iter().any(|c| c == CAP_IMAGE_UPLOAD), first_notice);
    st.local_files = side.local_files;
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        if st.dirty {
            st.dirty = false;
            let text = st.notice_text();
            if let Err(e) = term.draw(|f| blit(f, screen, text)) {
                return Drive::Exit(out(EXIT_IO, format!("terminal error: {e}")));
            }
        }
        // Pixels (kitty graphics) go over the cells just drawn; cheap when nothing changed. A
        // terminal write failure here is not worth ending the session for.
        let _ = side.view.render(&mut io::stdout(), st.notice.is_none(), terminal_size());
        let lost: String = tokio::select! {
            _ = signals.hup.recv() => return Drive::Exit(out(EXIT_DETACHED, "")),
            _ = signals.term.recv() => return Drive::Exit(out(EXIT_DETACHED, "")),
            ev = events.next() => {
                match ev {
                    Some(Ok(ev)) => {
                        if let Some(state) = side.up.asking {
                            use super::upgrade::Step as UpStep;
                            let name = side.up.host.as_ref().map_or("main", |(_, n)| n.as_str()).to_string();
                            match super::upgrade::step(state, &ev) {
                                UpStep::Arm => {
                                    side.up.asking = Some(super::upgrade::Prompt::Armed);
                                    side.up.held = Some(ev);
                                    st.say_long(super::upgrade::armed_notice(&name));
                                    continue;
                                }
                                UpStep::Accept => {
                                    side.up.asking = None;
                                    side.up.held = None;
                                    if let Some((dir, _)) = side.up.host.clone() {
                                        side.up.task = Some(super::upgrade::start(dir, name.clone()));
                                        st.say_long(super::upgrade::started_notice(&name));
                                    }
                                    continue;
                                }
                                UpStep::Decline { forward } => {
                                    side.up.asking = None;
                                    side.up.declined = true;
                                    st.say(super::upgrade::declined_notice(&name));
                                    // The held `y` and this key were meant for the shell.
                                    let held = side.up.held.take();
                                    if !forward {
                                        continue;
                                    }
                                    if let Some(Ok(list)) = held.map(|h| translate(&h, pixel_size())) {
                                        st.push(list);
                                    }
                                }
                                UpStep::Wait => continue,
                                UpStep::PassThrough => {}
                            }
                        }
                        if matches!(ev, Event::Resize(..)) {
                            let _ = term.autoresize();
                            let _ = side.view.invalidate(&mut io::stdout()); // a resize clears the terminal's images
                            st.dirty = true;
                        }
                        st.on_input(&ev, pixel_size(), side.limits);
                        if let Err(e) = super::session_core::flush(link, &mut st.queue).await { e.to_string() } else { continue }
                    }
                    // The terminal is gone (closed window, hangup): nothing to draw on, nothing to keep.
                    Some(Err(_)) | None => return Drive::Exit(out(EXIT_DETACHED, "")),
                }
            }
            res = super::upgrade::done(&mut side.up.task) => {
                side.up.task = None;
                let name = side.up.host.as_ref().map_or("main", |(_, n)| n.as_str()).to_string();
                let text = match res {
                    Ok(r) => super::upgrade::done_notice(&r),
                    Err(e) => {
                        write_terminal(b"\x07");
                        super::upgrade::failed_notice(&name, &e)
                    }
                };
                st.say_long(text);
                continue
            }
            cap = st.probe_done() => {
                st.on_probe(cap, &mut side.next_upload);
                if let Err(e) = super::session_core::flush(link, &mut st.queue).await { e.to_string() } else { continue }
            }
            msg = link.recv() => match msg {
                Ok(m) => {
                    let applied = match screen.apply(m) {
                        Ok(a) => a,
                        Err(e) => return Drive::Exit(out(EXIT_PROTOCOL, format!("protocol error: {e}"))),
                    };
                    match st.on_applied(applied, &mut TermSink { view: &mut side.view }) {
                        Step::Continue => continue,
                        Step::Frame(seq) => {
                            if let Some(t) = screen.take_title() {
                                write_terminal(title_sequence(&t).as_bytes());
                            }
                            match link.send(&ClientMsg::Ack { pane: SCREEN_PANE, seq }).await { Ok(()) => continue, Err(e) => e.to_string() }
                        }
                        Step::Exit(o) => return Drive::Exit(o),
                        Step::Lost { why, deliberate } => return Drive::Lost { why, deliberate },
                    }
                }
                Err(LinkError::Frame(_) | LinkError::Msg(_)) => return Drive::Exit(out(EXIT_PROTOCOL, "malformed data from the host")),
                Err(e) => e.to_string(),
            },
            _ = tick.tick() => {
                let now = Instant::now();
                if st.expire_notice(now) && side.up.asking.take().is_some() {
                    // An unanswered prompt is a no: nothing happens to the host.
                    side.up.declined = true;
                    if let Some(Ok(list)) = side.up.held.take().map(|h| translate(&h, pixel_size())) {
                        st.push(list);
                    }
                }
                match st.on_tick(link, now).await { Ok(()) => continue, Err(e) => e.to_string() }
            }
        };
        return super::session_core::lost(link, lost).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_older_than_this_build_without_a_local_host_only_gets_the_skew_notice() {
        let mut up = Up::default();
        assert_eq!(up.on_attach("0.0.1"), skew_notice("0.0.1"));
        assert!(up.asking.is_none() && up.task.is_none());
    }
}
