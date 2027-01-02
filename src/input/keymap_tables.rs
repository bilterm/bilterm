use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::action::{Action, BrowserOp, DrawerPreviewOp, EditorOp, VideoOp, VoiceOp, WebOp};
use crate::wm::SplitDirection;
use crate::wm::agents_cmd::{AgentsOp, KeywordEdit, SnoopFilterKind, SnoopFilterOp};
use crate::wm::agents_list_cmd::AgentsListOp;
use crate::wm::agents_window::GraphDir;
use crate::wm::drawer::DrawerNavOp;
use crate::wm::find_cmd::{FindKind, FindOp};
use crate::wm::session_list::SessionListOp;
use crate::wm::session_find::SessionFindOp;
use crate::wm::keyboard_focus::FocusOp;
use crate::wm::link_cmd::RemoteLinkOp;
use crate::wm::tmux_manage_cmd::{RemoteRef, RemoteTmuxOp};
use crate::wm::session_map::SessionMapOp;
use crate::wm::clipboard_window::ClipboardWindowOp;
use crate::wm::traffic_monitor::TrafficMonitorOp;
use crate::wm::wall::{WallOp, WindowOp};
use crate::wm::prompt_popup::PromptPopupOp;

/// Declarative leader-chord table (`<Leader> + key` -> [`Action`], `ARCH-R01.2`).
///
/// Unifies classic Borland/DOS chords, `tmux` prefix chords (`"`, `%`, `z`, `n`, `p`, `o`, `[`, `:`),
/// and `herdr` workspace chords into a single data table.
pub const DEFAULT_LEADER_BINDINGS: &[(KeyCode, Action)] = &[
    // Tmux / Herdr / Borland window & split management
    (KeyCode::Char('"'), Action::SplitHorizontal),
    (KeyCode::Char('-'), Action::SplitHorizontal),
    (KeyCode::Char('h'), Action::SplitHorizontal),
    (KeyCode::F(2), Action::SplitHorizontal),
    (KeyCode::Char('%'), Action::SplitVertical),
    (KeyCode::Char('|'), Action::SplitVertical),
    (KeyCode::Char('\\'), Action::SplitVertical),
    (KeyCode::Char('V'), Action::SplitVertical),
    (KeyCode::Char('!'), Action::DrawerNav(crate::wm::drawer::DrawerNavOp::NextAttention)),
    (KeyCode::Char('a'), Action::Agents(AgentsOp::Zoom(None))),
    // AGENTS list toggle and agent demo / stop (Phase 51-07, D-03)
    (KeyCode::Char('A'), Action::AgentsList(AgentsListOp::Toggle)),
    // Mission Control HUD toggle (`Ctrl+X *`, Phase 70; every letter is taken, `A` is the AGENTS list)
    (KeyCode::Char('*'), Action::AgentsHud(crate::wm::agents_hud_cmd::HudOp::Toggle)),
    // Hand the bilterm control guide to the focused agent pane (`Ctrl+X ^`; every letter is taken; AGUIDE-01)
    (KeyCode::Char('^'), Action::AgentGuide(crate::wm::agent_guide::AgentGuideOp::Inject(crate::wm::agent_guide::GuideTarget::Focused))),
    (KeyCode::Char('S'), Action::SessionMap(SessionMapOp::Toggle)),
    (KeyCode::Char('y'), Action::Agents(AgentsOp::Demo)),
    (KeyCode::Char('Y'), Action::Agents(AgentsOp::DemoStop)),
    // Persistent tmux link: prefill `:ssh-tmux `, reconnect, disconnect (Phase 51.1, P-16)
    (KeyCode::Char('u'), Action::RemoteLink(RemoteLinkOp::Prefill)),
    (KeyCode::Char('U'), Action::RemoteLink(RemoteLinkOp::Reconnect)),
    (KeyCode::Char('Q'), Action::RemoteLink(RemoteLinkOp::Disconnect)),
    (KeyCode::Char('z'), Action::ZoomToggle),
    (KeyCode::Char('Z'), Action::ZoomToggle),
    (KeyCode::F(5), Action::ZoomToggle),
    (KeyCode::Char('o'), Action::DeckNext),
    (KeyCode::Char('O'), Action::DeckNext),
    (KeyCode::Char('n'), Action::DeckNext),
    (KeyCode::Tab, Action::DeckNext),
    (KeyCode::F(6), Action::DeckNext),
    (KeyCode::BackTab, Action::DeckPrev),
    // Direct OS clipboard paste into active pane / Raw PTY / herdr (`Ctrl+X p` / `Ctrl+X v`)
    (KeyCode::Char('p'), Action::PasteClipboard),
    (KeyCode::Char('v'), Action::PasteClipboard),
    (KeyCode::Char(']'), Action::PasteClipboard),
    // Clipboard image: store privately and paste the file path (`Ctrl+X (`; no global chord: smart `Ctrl+V` covers it)
    (KeyCode::Char('('), Action::ClipboardWindow(ClipboardWindowOp::PasteImage)),
    // Speech-to-Text Voice Dictation toggle (`Ctrl+X ,`, STT-03)
    (KeyCode::Char(','), Action::Voice(VoiceOp::Toggle)),
    // Filterable CLIPBOARD viewer window toggle (`Ctrl+X ;`, Phase 57)
    (KeyCode::Char(';'), Action::ClipboardWindow(ClipboardWindowOp::Toggle)),
    // TRAFFIC MONITOR toggle (`Ctrl+X $`, Phase 64; `#` is ArrangeGrid)
    (KeyCode::Char('$'), Action::TrafficMonitor(TrafficMonitorOp::Toggle)),
    // Browser Canvas (leader .) & Video Player Canvas (leader ')
    (KeyCode::Char('.'), Action::Browser(BrowserOp::Toggle)),
    (KeyCode::Char('\''), Action::Video(VideoOp::Toggle)),
    (KeyCode::Char('1'), Action::FocusPane(1)),
    (KeyCode::Char('2'), Action::FocusPane(2)),
    (KeyCode::Char('3'), Action::FocusPane(3)),
    (KeyCode::Char('4'), Action::FocusPane(4)),
    (KeyCode::Char('5'), Action::FocusPane(5)),
    (KeyCode::Char('6'), Action::FocusPane(6)),
    (KeyCode::Char('7'), Action::FocusPane(7)),
    (KeyCode::Char('8'), Action::FocusPane(8)),
    (KeyCode::Char('9'), Action::FocusPane(9)),
    (KeyCode::Char('w'), Action::ClosePane),
    (KeyCode::Char('W'), Action::ClosePane),
    (KeyCode::Char('d'), Action::DrawerToggle),
    (KeyCode::Char('D'), Action::DrawerLayout(None)),
    (KeyCode::F(7), Action::DrawerToggle),
    (KeyCode::F(11), Action::VisualStyleCommand(None)),
    (KeyCode::Char('M'), Action::LayoutCycle),
    (KeyCode::Char('q'), Action::QuakeToggle),
    (KeyCode::Char('`'), Action::QuakeToggle),
    (KeyCode::Char('~'), Action::QuakeToggle),
    (KeyCode::F(10), Action::QuakeToggle),
    (KeyCode::Char(' '), Action::PaletteToggle),
    (KeyCode::Char(':'), Action::PaletteToggle),
    (KeyCode::Char('?'), Action::HelpToggle),
    (KeyCode::Char('@'), Action::Web(WebOp::Status)),
    (KeyCode::F(1), Action::HelpToggle),
    (KeyCode::Char('i'), Action::InspectorToggle(None)),
    (KeyCode::Char('I'), Action::InspectorToggle(None)),
    (KeyCode::F(9), Action::InspectorToggle(None)),
    (KeyCode::Char('x'), Action::CrosshairCycle),
    (KeyCode::Char('X'), Action::CrosshairCycle),
    (KeyCode::Char('L'), Action::spotlight_cycle()),
    (
        KeyCode::Char('}'),
        Action::Spotlight {
            mode: None,
            pixelated: None,
            fullscreen: None,
            rx: None,
            ry: None,
            delta: Some((4, 1)),
            feather_pct: None,
        },
    ),
    (
        KeyCode::Char('{'),
        Action::Spotlight {
            mode: None,
            pixelated: None,
            fullscreen: None,
            rx: None,
            ry: None,
            delta: Some((-4, -1)),
            feather_pct: None,
        },
    ),
    // Intra-pane prompt, modes & workspace recorder
    (KeyCode::Char('t'), Action::PromptTop),
    (KeyCode::Char('T'), Action::PromptTop),
    (KeyCode::Char('b'), Action::PromptBottom),
    (KeyCode::Char('B'), Action::PromptBottom),
    (KeyCode::Char('s'), Action::PromptSplitToggle),
    (KeyCode::Char('e'), Action::PromptModeSet(None)),
    (KeyCode::Char('E'), Action::PromptModeSet(None)),
    (KeyCode::Char('m'), Action::MenuOpen { category: None }),
    (KeyCode::F(4), Action::PromptModeSet(None)),
    (KeyCode::Char('g'), Action::RawToggle),
    (KeyCode::Char('G'), Action::RawToggle),
    (KeyCode::F(12), Action::RawToggle),
    (KeyCode::Char('c'), Action::CopyModeToggle),
    (KeyCode::Char('C'), Action::CopyModeToggle),
    (KeyCode::Char('['), Action::CopyModeToggle),
    (KeyCode::F(8), Action::CopyModeToggle),
    (KeyCode::Char('r'), Action::SelectCommand(None)),
    (KeyCode::Char('f'), Action::HintsToggle),
    (KeyCode::Char('F'), Action::HintsToggle),
    (KeyCode::F(3), Action::HintsToggle),
    (KeyCode::Char('l'), Action::LockToggle(None)),
    (KeyCode::Char('/'), Action::SearchPromptPrefill),
    (KeyCode::Char('N'), Action::SearchPrev),
    (KeyCode::Char('P'), Action::DrawerPreview(DrawerPreviewOp::Toggle)),
    (KeyCode::Char('H'), Action::HistoryPopupToggle),
    (KeyCode::Char('R'), Action::RecordWorkspaceStart(None)),
    (KeyCode::Left, Action::PaneFocusDirection { dx: -1, dy: 0 }),
    (KeyCode::Right, Action::PaneFocusDirection { dx: 1, dy: 0 }),
    (KeyCode::Up, Action::PaneFocusDirection { dx: 0, dy: -1 }),
    (KeyCode::Down, Action::PaneFocusDirection { dx: 0, dy: 1 }),
    (KeyCode::Char('j'), Action::PaneFocusDirection { dx: 0, dy: 1 }),
    (KeyCode::Char('k'), Action::PaneFocusDirection { dx: 0, dy: -1 }),
    (KeyCode::Char('<'), Action::PaneResize { dw: -4, dh: 0 }),
    (KeyCode::Char('>'), Action::PaneResize { dw: 4, dh: 0 }),
    (KeyCode::Char('J'), Action::PaneMove { dx: 0, dy: 2 }),
    (KeyCode::Char('K'), Action::PaneMove { dx: 0, dy: -2 }),
    (KeyCode::Char('+'), Action::PromptResizeHeight(1)),
    (KeyCode::Char('='), Action::WindowResetGeometry),
    (KeyCode::Char('#'), Action::ArrangeGrid),
    // Session find prefill (`Ctrl+X &`): Ctrl+Alt+D is GNOME/KDE "show desktop" and never reaches the terminal
    (KeyCode::Char('&'), Action::SessionFind(SessionFindOp::Prefill)),
    // Scratchpad editor (`Ctrl+X _`): Ctrl+Alt+E is not delivered by every terminal; the leader always is
    (KeyCode::Char('_'), Action::Editor(EditorOp::Scratch { name: None })),
    (KeyCode::Char('0'), Action::FontZoomReset),
    // Force a full host-terminal repaint (`Ctrl+X )`): every letter is taken and bare Ctrl+L belongs to the pane's program
    (KeyCode::Char(')'), Action::Repaint),
    // Meta+M to the focused pane (`Ctrl+X Enter`, also `Ctrl+X Ctrl+M`): Claude Code's send-message
    // chord when the OS or terminal eats Alt/Option+M. Every printable key is taken.
    (KeyCode::Enter, Action::Send(crate::wm::send_bytes::SendOp::Alt(KeyCode::Char('m')))),
    // Meta prefix (`Ctrl+X Backspace`, then a key): the next key goes to the pane as Alt+key
    (KeyCode::Backspace, Action::Send(crate::wm::send_bytes::SendOp::MetaPrefix)),
    (KeyCode::PageUp, Action::BlockPrev),
    (KeyCode::PageDown, Action::ScrollModeTogglePage),
    // Launch every parked / queued pane of the restore (`:restore all`): bare `Ctrl+R` is the prompt's
    // fuzzy history search and the pane program's readline, so the chord is `Ctrl+X Insert`.
    (KeyCode::Insert, Action::RestoreAll),
    // Popup prompt editor (`Ctrl+X End`): every printable key is taken.
    (KeyCode::End, Action::PromptPopup(PromptPopupOp::Toggle)),
    (KeyCode::Home, Action::Director(crate::wm::director::op::DirectorOp::Toggle)),
    // Migrate live sessions from a shared host onto dedicated per-session hosts (`Ctrl+X Delete`, I3c).
    (
        KeyCode::Delete,
        Action::DaemonSupervisor(crate::action::DaemonSupervisorOp::MigrateSessions {
            source: None,
            sessions: Vec::new(),
            keep_source: false,
        }),
    ),
];

/// Multi-key daemon supervisor sub-chord bindings (`Ctrl+X D <key>`, `DAEM-05..08`).
pub fn resolve_daemon_subchord(key: KeyCode) -> Option<Action> {
    match key {
        KeyCode::Char('l') | KeyCode::Char('L') => {
            Some(Action::DaemonSupervisor(crate::action::DaemonSupervisorOp::List))
        }
        KeyCode::Char('s') | KeyCode::Char('S') => {
            Some(Action::DaemonSupervisor(crate::action::DaemonSupervisorOp::Status { name: None }))
        }
        KeyCode::Char('n') | KeyCode::Char('N') => {
            Some(Action::DaemonSupervisor(crate::action::DaemonSupervisorOp::Start { name: None, restart: None, limits: None, host_ptys: false }))
        }
        KeyCode::Char('c') | KeyCode::Char('C') => {
            Some(Action::DaemonSupervisor(crate::action::DaemonSupervisorOp::New { name: None, restart: None, limits: None, host_ptys: false }))
        }
        KeyCode::Char('q') | KeyCode::Char('Q') => {
            Some(Action::DaemonSupervisor(crate::action::DaemonSupervisorOp::Stop {
                name: None,
                force: false,
            }))
        }
        KeyCode::Char('w') | KeyCode::Char('W') => {
            Some(Action::DaemonSupervisor(crate::action::DaemonSupervisorOp::Switch {
                name: "default".to_string(),
            }))
        }
        KeyCode::Char('r') | KeyCode::Char('R') => {
            Some(Action::DaemonSupervisor(crate::action::DaemonSupervisorOp::RestartLive {
                name: None,
            }))
        }
        KeyCode::Char('m') | KeyCode::Char('M') => {
            Some(Action::DaemonSupervisor(crate::action::DaemonSupervisorOp::MigrateSessions {
                source: None,
                sessions: Vec::new(),
                keep_source: false,
            }))
        }
        _ => None,
    }
}

/// Declarative global workspace shortcut table (`F1`..`F10`, `Alt+<key>`, `Ctrl+P`, `Ctrl+\\`, `ARCH-R01.2`).
pub const DEFAULT_GLOBAL_BINDINGS: &[(KeyModifiers, KeyCode, Action)] = &[
    // Direct OS clipboard paste (`Ctrl+Shift+V` / `Shift+Insert`) across CommandPrompt and Raw PTY / herdr
    (KeyModifiers::CONTROL.union(KeyModifiers::SHIFT), KeyCode::Char('v'), Action::PasteClipboard),
    (KeyModifiers::CONTROL.union(KeyModifiers::SHIFT), KeyCode::Char('V'), Action::PasteClipboard),
    (KeyModifiers::SHIFT, KeyCode::Insert, Action::PasteClipboard),
    // Global Fuzzy Command Palette & Guake/Quake quick terminal
    (KeyModifiers::ALT, KeyCode::Char(' '), Action::PaletteToggle),
    (KeyModifiers::CONTROL, KeyCode::Char('p'), Action::PaletteToggle),
    (KeyModifiers::ALT, KeyCode::Char('`'), Action::QuakeToggle),
    (KeyModifiers::CONTROL, KeyCode::Char(' '), Action::QuakeToggle),
    (KeyModifiers::CONTROL, KeyCode::Char('\\'), Action::QuakeToggle),
    (KeyModifiers::CONTROL, KeyCode::Char('\x1c'), Action::QuakeToggle),
    // Borland Turbo Vision function keys
    (KeyModifiers::NONE, KeyCode::F(1), Action::HelpToggle),
    (KeyModifiers::NONE, KeyCode::F(2), Action::SplitHorizontal),
    (KeyModifiers::NONE, KeyCode::F(5), Action::ZoomToggle),
    (KeyModifiers::NONE, KeyCode::F(6), Action::DeckNext),
    // Focus window, `F5` zoom's sibling: pop the window out centred, the same key puts it back.
    (KeyModifiers::CONTROL, KeyCode::F(5), Action::WindowManage(crate::wm::window_manage::WindowManageOp::PopOut { window_id: None, on: None })),
    // Session carousel, `F6` one level up: next / previous running session (`:session next|prev`).
    // `Shift+F6` is not free: Shift+Fn sends the plain Fn to the program.
    (KeyModifiers::CONTROL, KeyCode::F(6), Action::SessionCycle { forward: true, all: false }),
    (KeyModifiers::CONTROL.union(KeyModifiers::SHIFT), KeyCode::F(6), Action::SessionCycle { forward: false, all: false }),
    (KeyModifiers::NONE, KeyCode::F(9), Action::InspectorToggle(None)),
    (KeyModifiers::NONE, KeyCode::F(10), Action::QuakeToggle),
    // Multi-pane Window Manager Alt-chords
    (KeyModifiers::ALT, KeyCode::Char('o'), Action::spotlight_cycle()),
    (KeyModifiers::ALT, KeyCode::Char('O'), Action::focal_zoom_cycle()),
    (KeyModifiers::ALT, KeyCode::Char('}'), Action::FocalRadiusResize(4, 1)),
    (KeyModifiers::ALT, KeyCode::Char('{'), Action::FocalRadiusResize(-4, -1)),
    (KeyModifiers::ALT, KeyCode::Char('x'), Action::CrosshairCycle),
    (KeyModifiers::ALT, KeyCode::Char('X'), Action::CrosshairCycle),
    (KeyModifiers::ALT, KeyCode::Char('h'), Action::SplitHorizontal),
    (KeyModifiers::ALT, KeyCode::Char('H'), Action::SplitHorizontal),
    (KeyModifiers::ALT, KeyCode::Char('v'), Action::SplitVertical),
    (KeyModifiers::ALT, KeyCode::Char('V'), Action::SplitVertical),
    (KeyModifiers::ALT, KeyCode::Char('w'), Action::ClosePane),
    (KeyModifiers::ALT, KeyCode::Char('W'), Action::ClosePane),
    (KeyModifiers::ALT, KeyCode::Char('z'), Action::ZoomToggle),
    (KeyModifiers::ALT, KeyCode::Char('Z'), Action::ZoomToggle),
    (KeyModifiers::ALT, KeyCode::Char('m'), Action::LayoutCycle),
    (KeyModifiers::ALT, KeyCode::Char('M'), Action::LayoutCycle),
    (KeyModifiers::ALT, KeyCode::Char('D'), Action::DrawerToggle),
    (KeyModifiers::ALT, KeyCode::Char('P'), Action::DrawerPreview(DrawerPreviewOp::Toggle)),
    (KeyModifiers::ALT.union(KeyModifiers::SHIFT), KeyCode::Char('P'), Action::DrawerPreview(DrawerPreviewOp::Toggle)),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('p'), Action::DrawerPreview(DrawerPreviewOp::Toggle)),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('P'), Action::DrawerPreview(DrawerPreviewOp::Toggle)),
    // Agent traffic window toggle (every F1..F12 is taken, so a Ctrl+Alt chord; also menu View, drawer footer `@`)
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('a'), Action::Agents(AgentsOp::Toggle(None))),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('A'), Action::Agents(AgentsOp::Toggle(None))),
    // Agent guide injection into the focused pane: Ctrl+Alt+G (verified free; reserved over raw passthrough because agent TUIs are raw; AGUIDE-01)
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('g'), Action::AgentGuide(crate::wm::agent_guide::AgentGuideOp::Inject(crate::wm::agent_guide::GuideTarget::Focused))),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('G'), Action::AgentGuide(crate::wm::agent_guide::AgentGuideOp::Inject(crate::wm::agent_guide::GuideTarget::Focused))),
    // Web UI surface status: Ctrl+Alt+W (leader w/W stay ClosePane; Phase 60 UNI-R01)
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('w'), Action::Web(WebOp::Status)),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('W'), Action::Web(WebOp::Status)),
    // Accept the "Open in system browser?" offer / open the browser canvas URL externally: Ctrl+Alt+U (Ctrl+Alt+E is the scratchpad editor)
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('u'), Action::WebOpenExternal { url: None }),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('U'), Action::WebOpenExternal { url: None }),
    // AGENTS list toggle: Ctrl+Alt+N (verified free; D-03).
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('n'), Action::AgentsList(AgentsListOp::Toggle)),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('N'), Action::AgentsList(AgentsListOp::Toggle)),
    // SESSION MAP toggle: Ctrl+Alt+M (Phase 54, VIEW-02)
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('m'), Action::SessionMap(SessionMapOp::Toggle)),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('M'), Action::SessionMap(SessionMapOp::Toggle)),
    // CLIPBOARD viewer window toggle: Ctrl+Alt+V (Phase 57, CLIP-04)
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('v'), Action::ClipboardWindow(ClipboardWindowOp::Toggle)),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('V'), Action::ClipboardWindow(ClipboardWindowOp::Toggle)),
    // TRAFFIC MONITOR toggle: Ctrl+Alt+T (Phase 64, TMON-04)
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('t'), Action::TrafficMonitor(TrafficMonitorOp::Toggle)),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('T'), Action::TrafficMonitor(TrafficMonitorOp::Toggle)),
    // WALL window toggle: Ctrl+F11 (every Ctrl+Alt letter and leader key is taken)
    (KeyModifiers::CONTROL, KeyCode::F(11), Action::Wall(WallOp::Window(WindowOp::Toggle))),
    // Keyboard focus cycle: Ctrl+Alt+O, pane -> open side windows -> pane (FOCUS-01; answered early in input::focus_keys, also over raw passthrough while a side window is open)
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('o'), Action::KeyboardFocus(FocusOp::Next)),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('O'), Action::KeyboardFocus(FocusOp::Next)),
    // Speech-to-Text Voice Dictation toggle: Ctrl+Alt+S (STT-03)
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('s'), Action::Voice(VoiceOp::Toggle)),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('S'), Action::Voice(VoiceOp::Toggle)),
    // Browser Canvas (Ctrl+Alt+B) & Video Player Canvas (Ctrl+Alt+Y)
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('b'), Action::Browser(BrowserOp::Toggle)),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('B'), Action::Browser(BrowserOp::Toggle)),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('y'), Action::Video(VideoOp::Toggle)),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('Y'), Action::Video(VideoOp::Toggle)),
    // Popup prompt editor (`:compose`): Ctrl+Alt+Space (also reserved in raw passthrough: agent TUIs are raw)
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char(' '), Action::PromptPopup(PromptPopupOp::Toggle)),
    // Scratchpad editor window (`:scratch`): Ctrl+Alt+E (EDIT-01; opens or focuses the scratchpad)
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('e'), Action::Editor(EditorOp::Scratch { name: None })),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('E'), Action::Editor(EditorOp::Scratch { name: None })),
    // Find window (`:find agent`): Ctrl+Alt+F. Leader `?` is HelpToggle, so Find has no leader chord (P-06).
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('f'), Action::Find(FindOp::Open { kind: FindKind::Agent, query: String::new() })),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('F'), Action::Find(FindOp::Open { kind: FindKind::Agent, query: String::new() })),
    // Session find (`:find ...`): Ctrl+Alt+D alias (GNOME/KDE swallow it; prefer leader `&`) prefills the filters on the prompt.
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('d'), Action::SessionFind(SessionFindOp::Prefill)),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('D'), Action::SessionFind(SessionFindOp::Prefill)),
    // Reconnect the tmux link (`:ssh-tmux reconnect`): Ctrl+Alt+R, also reserved in raw passthrough.
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('r'), Action::RemoteLink(RemoteLinkOp::Reconnect)),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('R'), Action::RemoteLink(RemoteLinkOp::Reconnect)),
    // Remote tmux manager (`:tmux manager toggle`): Ctrl+Alt+Q; new window on the focused remote: Ctrl+Alt+C.
    // The leader keyspace is full, so these are global chords (also reserved in raw passthrough).
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('q'), Action::RemoteTmux(RemoteTmuxOp::Toggle)),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('Q'), Action::RemoteTmux(RemoteTmuxOp::Toggle)),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('c'), Action::RemoteTmux(RemoteTmuxOp::NewWindow { at: RemoteRef { remote: None, session: None }, name: None })),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('C'), Action::RemoteTmux(RemoteTmuxOp::NewWindow { at: RemoteRef { remote: None, session: None }, name: None })),
    (KeyModifiers::NONE, KeyCode::F(7), Action::DrawerToggle),
    (KeyModifiers::NONE, KeyCode::F(11), Action::VisualStyleCommand(None)),
    (KeyModifiers::ALT, KeyCode::F(12), Action::FkeyModeCommand(None)),
    // Next / previous window of the session: Ctrl+Tab / Ctrl+Shift+Tab (kitty keyboard protocol terminals and the GUI;
    // plain terminals send a bare Tab: use `Ctrl+Alt+X` / `Ctrl+Alt+Z` (focus all) or `Ctrl+X Tab` there)
    (KeyModifiers::CONTROL, KeyCode::Tab, Action::DeckNext),
    (KeyModifiers::CONTROL.union(KeyModifiers::SHIFT), KeyCode::Tab, Action::DeckPrev),
    (KeyModifiers::CONTROL, KeyCode::BackTab, Action::DeckPrev),
    (KeyModifiers::CONTROL.union(KeyModifiers::SHIFT), KeyCode::BackTab, Action::DeckPrev),
    // Keyboard focus across every pane and open side window (drawer, MCP console, traffic, docked panels): Ctrl+Alt+Tab / Ctrl+Alt+Shift+Tab
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Tab, Action::KeyboardFocus(FocusOp::NextAll)),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT).union(KeyModifiers::SHIFT), KeyCode::Tab, Action::KeyboardFocus(FocusOp::PrevAll)),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::BackTab, Action::KeyboardFocus(FocusOp::PrevAll)),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT).union(KeyModifiers::SHIFT), KeyCode::BackTab, Action::KeyboardFocus(FocusOp::PrevAll)),
    // PRIMARY focus-all pair, works in every terminal: Ctrl+Alt+X next / Ctrl+Alt+Z previous (ESC + control byte 0x18 / 0x1A).
    // Free of other bindings, no control-byte alias, not a readline/zsh/tmux/emacs default; Ctrl+Alt+Tab above is the kitty/GUI alias.
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('x'), Action::KeyboardFocus(FocusOp::NextAll)),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('z'), Action::KeyboardFocus(FocusOp::PrevAll)),
    (KeyModifiers::ALT, KeyCode::Tab, Action::DeckNext),
    (KeyModifiers::ALT, KeyCode::BackTab, Action::DeckPrev),
    (KeyModifiers::ALT, KeyCode::Char('1'), Action::FocusPane(1)),
    (KeyModifiers::ALT, KeyCode::Char('2'), Action::FocusPane(2)),
    (KeyModifiers::ALT, KeyCode::Char('3'), Action::FocusPane(3)),
    (KeyModifiers::ALT, KeyCode::Char('4'), Action::FocusPane(4)),
    (KeyModifiers::ALT, KeyCode::Char('5'), Action::FocusPane(5)),
    (KeyModifiers::ALT, KeyCode::Char('6'), Action::FocusPane(6)),
    (KeyModifiers::ALT, KeyCode::Char('7'), Action::FocusPane(7)),
    (KeyModifiers::ALT, KeyCode::Char('8'), Action::FocusPane(8)),
    (KeyModifiers::ALT, KeyCode::Char('9'), Action::FocusPane(9)),
    (KeyModifiers::ALT, KeyCode::Char('j'), Action::PaneFocusDirection { dx: 0, dy: 1 }),
    (KeyModifiers::ALT, KeyCode::Char('k'), Action::PaneFocusDirection { dx: 0, dy: -1 }),
    (KeyModifiers::ALT.union(KeyModifiers::SHIFT), KeyCode::Char('H'), Action::PaneFocusDirection { dx: -1, dy: 0 }),
    (KeyModifiers::ALT.union(KeyModifiers::SHIFT), KeyCode::Char('L'), Action::PaneFocusDirection { dx: 1, dy: 0 }),
    (KeyModifiers::ALT.union(KeyModifiers::SHIFT), KeyCode::Char('K'), Action::PaneFocusDirection { dx: 0, dy: -1 }),
    (KeyModifiers::ALT.union(KeyModifiers::SHIFT), KeyCode::Char('J'), Action::PaneFocusDirection { dx: 0, dy: 1 }),
    (KeyModifiers::ALT.union(KeyModifiers::SHIFT), KeyCode::Char('A'), Action::PaneFocusDirection { dx: -1, dy: 0 }),
    (KeyModifiers::ALT.union(KeyModifiers::SHIFT), KeyCode::Char('D'), Action::PaneFocusDirection { dx: 1, dy: 0 }),
    (KeyModifiers::ALT.union(KeyModifiers::SHIFT), KeyCode::Char('W'), Action::PaneFocusDirection { dx: 0, dy: -1 }),
    (KeyModifiers::ALT.union(KeyModifiers::SHIFT), KeyCode::Char('S'), Action::PaneFocusDirection { dx: 0, dy: 1 }),
    // Dynamic terminal font & text scaling (FONT-01)
    (KeyModifiers::CONTROL, KeyCode::Char('+'), Action::FontZoomIn),
    (KeyModifiers::CONTROL, KeyCode::Char('='), Action::FontZoomIn),
    (KeyModifiers::CONTROL, KeyCode::Char('-'), Action::FontZoomOut),
    (KeyModifiers::CONTROL, KeyCode::Char('_'), Action::FontZoomOut),
    (KeyModifiers::CONTROL, KeyCode::Char('\x1f'), Action::FontZoomOut),
    (KeyModifiers::CONTROL, KeyCode::Char('0'), Action::FontZoomReset),
    (KeyModifiers::CONTROL, KeyCode::Char(')'), Action::FontZoomReset),
    // Window / Pane resizing (Z-Stack floating geometry & Tiled split ratios)
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Left, Action::PaneResize { dw: -4, dh: 0 }),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Right, Action::PaneResize { dw: 4, dh: 0 }),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Up, Action::PaneResize { dw: 0, dh: -2 }),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Down, Action::PaneResize { dw: 0, dh: 2 }),
    (KeyModifiers::ALT.union(KeyModifiers::SHIFT), KeyCode::Left, Action::PaneResize { dw: -4, dh: 0 }),
    (KeyModifiers::ALT.union(KeyModifiers::SHIFT), KeyCode::Right, Action::PaneResize { dw: 4, dh: 0 }),
    (KeyModifiers::ALT.union(KeyModifiers::SHIFT), KeyCode::Up, Action::PaneResize { dw: 0, dh: -2 }),
    (KeyModifiers::ALT.union(KeyModifiers::SHIFT), KeyCode::Down, Action::PaneResize { dw: 0, dh: 2 }),
    // Window / Pane moving (Z-Stack floating position & Tiled pane swap)
    (KeyModifiers::CONTROL.union(KeyModifiers::SHIFT), KeyCode::Left, Action::PaneMove { dx: -4, dy: 0 }),
    (KeyModifiers::CONTROL.union(KeyModifiers::SHIFT), KeyCode::Right, Action::PaneMove { dx: 4, dy: 0 }),
    (KeyModifiers::CONTROL.union(KeyModifiers::SHIFT), KeyCode::Up, Action::PaneMove { dx: 0, dy: -2 }),
    (KeyModifiers::CONTROL.union(KeyModifiers::SHIFT), KeyCode::Down, Action::PaneMove { dx: 0, dy: 2 }),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('h'), Action::PaneMove { dx: -4, dy: 0 }),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('l'), Action::PaneMove { dx: 4, dy: 0 }),
    (KeyModifiers::CONTROL.union(KeyModifiers::ALT), KeyCode::Char('k'), Action::PaneMove { dx: 0, dy: -2 }),
    (
        KeyModifiers::CONTROL.union(KeyModifiers::ALT),
        KeyCode::Char('j'),
        Action::PaneMove { dx: 0, dy: 2 },
    ),
];

/// Declarative intra-pane shortcut table (`F3` and `Alt+<key>` in `CommandPrompt` mode, `ARCH-R01.2`).
pub const DEFAULT_PANE_BINDINGS: &[(KeyModifiers, KeyCode, Action)] = &[
    (KeyModifiers::NONE, KeyCode::F(3), Action::HintsToggle),
    (KeyModifiers::NONE, KeyCode::F(8), Action::CopyModeToggle),
    (KeyModifiers::ALT, KeyCode::Char('t'), Action::PromptTop),
    (KeyModifiers::ALT, KeyCode::Char('T'), Action::PromptTop),
    (KeyModifiers::ALT, KeyCode::Char('B'), Action::PromptBottom),
    (KeyModifiers::ALT, KeyCode::Char('s'), Action::PromptSplitToggle),
    (KeyModifiers::ALT, KeyCode::Char('S'), Action::PromptSplitToggle),
    (KeyModifiers::ALT, KeyCode::Char('c'), Action::CopyModeToggle),
    (KeyModifiers::ALT, KeyCode::Char('C'), Action::CopyModeToggle),
    (KeyModifiers::ALT, KeyCode::Char('r'), Action::SelectCommand(None)),
    (KeyModifiers::ALT, KeyCode::Char('R'), Action::SelectCommand(None)),
    (KeyModifiers::ALT, KeyCode::Char('F'), Action::HintsToggle),
    (KeyModifiers::ALT, KeyCode::Char('l'), Action::LockToggle(None)),
    (KeyModifiers::ALT, KeyCode::Char('L'), Action::LockToggle(None)),
    (KeyModifiers::ALT, KeyCode::Char('/'), Action::SearchPromptPrefill),
    (KeyModifiers::ALT, KeyCode::Char('n'), Action::SearchNext),
    (KeyModifiers::ALT, KeyCode::Char('N'), Action::SearchPrev),
    (KeyModifiers::ALT, KeyCode::Up, Action::PromptMoveVertical(-1)),
    (KeyModifiers::ALT, KeyCode::Down, Action::PromptMoveVertical(1)),
    (KeyModifiers::ALT, KeyCode::Char('+'), Action::PromptResizeHeight(1)),
    (KeyModifiers::ALT, KeyCode::Char('='), Action::PromptResizeHeight(1)),
    (KeyModifiers::ALT, KeyCode::Char('-'), Action::PromptResizeHeight(-1)),
    (KeyModifiers::ALT, KeyCode::Char(']'), Action::PromptResizeWidth(4)),
    (KeyModifiers::ALT, KeyCode::Char('['), Action::PromptResizeWidth(-4)),
    (KeyModifiers::ALT, KeyCode::Char('p'), Action::HistoryPopupToggle),
    (KeyModifiers::ALT, KeyCode::PageUp, Action::BlockPrev),
    (KeyModifiers::ALT, KeyCode::PageDown, Action::BlockNext),
];

/// Which part of the focused navigator drawer a key row applies to (Phase 50-06).
///
/// Scopes are tried in the order given to [`navigator_drawer_action`] (most specific first).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawerKeyScope {
    /// The workspace > session > pane tree.
    Navigator,
    /// The comms glyph of the selected pane row has keyboard focus (most specific).
    NavigatorComms,
    /// The selected row is a session row (tried before [`Self::Navigator`]).
    NavigatorSession,
}

/// Declarative key table of the focused navigator drawer (`FLT-01`, `ARCH-R01.2`).
///
/// Consulted only while the navigator drawer holds keyboard focus; keys it does not claim fall through
/// to the unchanged classic drawer handler. Every row lowers to [`Action::DrawerNav`] and runs through
/// `WindowManager::apply`; each operation has a `:drawer` colon twin.
pub const NAVIGATOR_DRAWER_BINDINGS: &[(DrawerKeyScope, KeyModifiers, KeyCode, Action)] = &[
    (DrawerKeyScope::Navigator, KeyModifiers::NONE, KeyCode::Char('j'), Action::DrawerNav(DrawerNavOp::Next)),
    (DrawerKeyScope::Navigator, KeyModifiers::NONE, KeyCode::Down, Action::DrawerNav(DrawerNavOp::Next)),
    (DrawerKeyScope::Navigator, KeyModifiers::NONE, KeyCode::Char('k'), Action::DrawerNav(DrawerNavOp::Prev)),
    (DrawerKeyScope::Navigator, KeyModifiers::NONE, KeyCode::Up, Action::DrawerNav(DrawerNavOp::Prev)),
    (DrawerKeyScope::Navigator, KeyModifiers::NONE, KeyCode::Enter, Action::DrawerNav(DrawerNavOp::Enter)),
    (DrawerKeyScope::Navigator, KeyModifiers::NONE, KeyCode::Char(' '), Action::DrawerNav(DrawerNavOp::Raise)),
    (DrawerKeyScope::Navigator, KeyModifiers::NONE, KeyCode::Char('!'), Action::DrawerNav(DrawerNavOp::NextAttention)),
    (DrawerKeyScope::Navigator, KeyModifiers::NONE, KeyCode::Char('e'), Action::DrawerNav(DrawerNavOp::Fold)),
    (DrawerKeyScope::Navigator, KeyModifiers::NONE, KeyCode::Char('E'), Action::DrawerNav(DrawerNavOp::ExpandAll)),
    (DrawerKeyScope::Navigator, KeyModifiers::NONE, KeyCode::Char('C'), Action::DrawerNav(DrawerNavOp::CollapseAll)),
    (DrawerKeyScope::Navigator, KeyModifiers::NONE, KeyCode::Char('N'), Action::DrawerNav(DrawerNavOp::NewSession)),
    (DrawerKeyScope::Navigator, KeyModifiers::NONE, KeyCode::Char('a'), Action::DrawerNav(DrawerNavOp::AddWindow(None))),
    (
        DrawerKeyScope::Navigator,
        KeyModifiers::NONE,
        KeyCode::Char('A'),
        Action::DrawerNav(DrawerNavOp::AddPane(SplitDirection::Horizontal)),
    ),
    (DrawerKeyScope::Navigator, KeyModifiers::NONE, KeyCode::Char('n'), Action::DrawerNav(DrawerNavOp::NewPane)),
    (DrawerKeyScope::Navigator, KeyModifiers::NONE, KeyCode::Char('c'), Action::DrawerNav(DrawerNavOp::NewPane)),
    (DrawerKeyScope::Navigator, KeyModifiers::NONE, KeyCode::Char('+'), Action::DrawerNav(DrawerNavOp::NewPane)),
    (DrawerKeyScope::Navigator, KeyModifiers::NONE, KeyCode::Char('w'), Action::DrawerNav(DrawerNavOp::NewPane)),
    (DrawerKeyScope::Navigator, KeyModifiers::NONE, KeyCode::Char('r'), Action::DrawerNav(DrawerNavOp::RenamePrompt)),
    (DrawerKeyScope::Navigator, KeyModifiers::NONE, KeyCode::Char('R'), Action::DrawerNav(DrawerNavOp::RenamePrompt)),
    (DrawerKeyScope::Navigator, KeyModifiers::NONE, KeyCode::Char('x'), Action::DrawerNav(DrawerNavOp::Close)),
    (DrawerKeyScope::Navigator, KeyModifiers::NONE, KeyCode::Delete, Action::DrawerNav(DrawerNavOp::Close)),
    (DrawerKeyScope::Navigator, KeyModifiers::NONE, KeyCode::Char('X'), Action::DrawerNav(DrawerNavOp::EndSession(None))),
    (DrawerKeyScope::Navigator, KeyModifiers::NONE, KeyCode::Char('D'), Action::DrawerNav(DrawerNavOp::DeleteSession(None))),
    (DrawerKeyScope::Navigator, KeyModifiers::NONE, KeyCode::PageUp, Action::DrawerNav(DrawerNavOp::Scroll(-5))),
    (DrawerKeyScope::Navigator, KeyModifiers::NONE, KeyCode::PageDown, Action::DrawerNav(DrawerNavOp::Scroll(5))),
    (DrawerKeyScope::Navigator, KeyModifiers::NONE, KeyCode::Char('{'), Action::DrawerNav(DrawerNavOp::Widen(-2))),
    (DrawerKeyScope::Navigator, KeyModifiers::NONE, KeyCode::Char('}'), Action::DrawerNav(DrawerNavOp::Widen(2))),
    // Comms glyph (Phase 50-12). Right is claimed only on a row that shows one (guard in the handler).
    (DrawerKeyScope::Navigator, KeyModifiers::NONE, KeyCode::Right, Action::DrawerNav(DrawerNavOp::CommsFocus(true))),
    // Tree walk: Right opens a session (then steps onto its first window), Left folds it or climbs to it.
    (DrawerKeyScope::NavigatorSession, KeyModifiers::NONE, KeyCode::Right, Action::DrawerNav(DrawerNavOp::Unfold)),
    (DrawerKeyScope::Navigator, KeyModifiers::NONE, KeyCode::Left, Action::DrawerNav(DrawerNavOp::FoldUp)),
    (DrawerKeyScope::Navigator, KeyModifiers::NONE, KeyCode::Char('o'), Action::DrawerNav(DrawerNavOp::OpenComms)),
    (DrawerKeyScope::NavigatorComms, KeyModifiers::NONE, KeyCode::Enter, Action::DrawerNav(DrawerNavOp::OpenComms)),
    (DrawerKeyScope::NavigatorComms, KeyModifiers::NONE, KeyCode::Left, Action::DrawerNav(DrawerNavOp::CommsFocus(false))),
    (DrawerKeyScope::NavigatorComms, KeyModifiers::NONE, KeyCode::Esc, Action::DrawerNav(DrawerNavOp::CommsFocus(false))),
];

/// Looks up `key` in [`NAVIGATOR_DRAWER_BINDINGS`] for the active `scopes` (first scope wins).
///
/// Modifiers are compared with SHIFT removed for `KeyCode::Char` (like [`super::default_pane_action`]) and
/// exactly for every other code, so Shift/Alt+Up/Down never match the plain arrow rows.
pub fn navigator_drawer_action(scopes: &[DrawerKeyScope], key: KeyEvent) -> Option<Action> {
    let lookup_mods = match key.code {
        KeyCode::Char(_) => key.modifiers - KeyModifiers::SHIFT,
        _ => key.modifiers,
    };
    scopes.iter().find_map(|scope| {
        NAVIGATOR_DRAWER_BINDINGS
            .iter()
            .find(|(s, mods, code, _)| s == scope && *mods == lookup_mods && *code == key.code)
            .map(|(_, _, _, action)| action.clone())
    })
}

/// Which part of the AGENT TRAFFIC window a key row applies to (Phase 50-08).
///
/// Scopes are tried in the order given to [`agents_window_action`] (most specific first); `Window`
/// rows apply in every window pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentsKeyScope {
    /// Applies whatever part of the window is active.
    Window,
    /// The node/edge graph cursor.
    Graph,
    /// Node grab mode (most specific): arrows nudge the selected node; `g`, Enter and Esc drop it.
    /// Its Esc row is the one allowed override of the `Window` Esc row.
    Grab,
    /// The conversation (snoop) pane has the keyboard.
    Snoop,
    /// The keyword entry line is open; printable characters edit it (`Push`). Its Esc row is the
    /// second allowed override of the `Window` Esc row.
    KeywordEntry,
    /// The `send as me` compose line has the keyboard.
    Compose,
}

/// Declarative key table of the AGENT TRAFFIC window (`FLT-01`, `ARCH-R01.2`).
///
/// Consulted only while the agents window captures input (open and focused; the window is not modal, so a click on a pane or `:agents blur` releases the keyboard).
/// Every row lowers to [`Action::Agents`] and runs through `WindowManager::apply`; each operation has
/// an `:agents` colon twin. Keys the table does not claim are swallowed while the window has the
/// keyboard; the leader key is never consumed.
pub const AGENTS_WINDOW_BINDINGS: &[(AgentsKeyScope, KeyModifiers, KeyCode, Action)] = &[
    (AgentsKeyScope::Window, KeyModifiers::NONE, KeyCode::Esc, Action::Agents(AgentsOp::Blur)),
    (AgentsKeyScope::Graph, KeyModifiers::NONE, KeyCode::Left, Action::Agents(AgentsOp::Select(GraphDir::Left))),
    (AgentsKeyScope::Graph, KeyModifiers::NONE, KeyCode::Right, Action::Agents(AgentsOp::Select(GraphDir::Right))),
    (AgentsKeyScope::Graph, KeyModifiers::NONE, KeyCode::Up, Action::Agents(AgentsOp::Select(GraphDir::Up))),
    (AgentsKeyScope::Graph, KeyModifiers::NONE, KeyCode::Down, Action::Agents(AgentsOp::Select(GraphDir::Down))),
    (AgentsKeyScope::Graph, KeyModifiers::NONE, KeyCode::Tab, Action::Agents(AgentsOp::CycleEdge(true))),
    (AgentsKeyScope::Graph, KeyModifiers::NONE, KeyCode::BackTab, Action::Agents(AgentsOp::CycleEdge(false))),
    (AgentsKeyScope::Graph, KeyModifiers::NONE, KeyCode::Enter, Action::Agents(AgentsOp::Activate)),
    (AgentsKeyScope::Graph, KeyModifiers::NONE, KeyCode::Char('g'), Action::Agents(AgentsOp::Grab(None))),
    (AgentsKeyScope::Graph, KeyModifiers::NONE, KeyCode::Char('u'), Action::Agents(AgentsOp::UnpinNode(None))),
    (AgentsKeyScope::Window, KeyModifiers::SHIFT, KeyCode::Left, Action::Agents(AgentsOp::Move { dx: -1, dy: 0 })),
    (AgentsKeyScope::Window, KeyModifiers::SHIFT, KeyCode::Right, Action::Agents(AgentsOp::Move { dx: 1, dy: 0 })),
    (AgentsKeyScope::Window, KeyModifiers::SHIFT, KeyCode::Up, Action::Agents(AgentsOp::Move { dx: 0, dy: -1 })),
    (AgentsKeyScope::Window, KeyModifiers::SHIFT, KeyCode::Down, Action::Agents(AgentsOp::Move { dx: 0, dy: 1 })),
    (AgentsKeyScope::Window, KeyModifiers::ALT, KeyCode::Left, Action::Agents(AgentsOp::Resize { dw: -1, dh: 0 })),
    (AgentsKeyScope::Window, KeyModifiers::ALT, KeyCode::Right, Action::Agents(AgentsOp::Resize { dw: 1, dh: 0 })),
    (AgentsKeyScope::Window, KeyModifiers::ALT, KeyCode::Up, Action::Agents(AgentsOp::Resize { dw: 0, dh: -1 })),
    (AgentsKeyScope::Window, KeyModifiers::ALT, KeyCode::Down, Action::Agents(AgentsOp::Resize { dw: 0, dh: 1 })),
    (AgentsKeyScope::Window, KeyModifiers::NONE, KeyCode::Char('*'), Action::Agents(AgentsOp::Pin(None))),
    (AgentsKeyScope::Window, KeyModifiers::NONE, KeyCode::Char('['), Action::Agents(AgentsOp::ScaleStep(-10))),
    (AgentsKeyScope::Window, KeyModifiers::NONE, KeyCode::Char(']'), Action::Agents(AgentsOp::ScaleStep(10))),
    (AgentsKeyScope::Window, KeyModifiers::NONE, KeyCode::Char('m'), Action::Agents(AgentsOp::Maximize)),
    (AgentsKeyScope::Window, KeyModifiers::NONE, KeyCode::Char('<'), Action::Agents(AgentsOp::SplitStep(-5))),
    (AgentsKeyScope::Window, KeyModifiers::NONE, KeyCode::Char('>'), Action::Agents(AgentsOp::SplitStep(5))),
    // Ctrl+O cycles graph -> conversation -> compose; F6 stays the global `DeckNext`.
    (AgentsKeyScope::Window, KeyModifiers::CONTROL, KeyCode::Char('o'), Action::Agents(AgentsOp::FocusPane(None))),
    (AgentsKeyScope::Snoop, KeyModifiers::NONE, KeyCode::Char('j'), Action::Agents(AgentsOp::SnoopStep(1))),
    (AgentsKeyScope::Snoop, KeyModifiers::NONE, KeyCode::Down, Action::Agents(AgentsOp::SnoopStep(1))),
    (AgentsKeyScope::Snoop, KeyModifiers::NONE, KeyCode::Char('k'), Action::Agents(AgentsOp::SnoopStep(-1))),
    (AgentsKeyScope::Snoop, KeyModifiers::NONE, KeyCode::Up, Action::Agents(AgentsOp::SnoopStep(-1))),
    (AgentsKeyScope::Snoop, KeyModifiers::NONE, KeyCode::Char('y'), Action::Agents(AgentsOp::Copy)),
    (AgentsKeyScope::Snoop, KeyModifiers::NONE, KeyCode::PageUp, Action::Agents(AgentsOp::SnoopScroll(-10))),
    (AgentsKeyScope::Snoop, KeyModifiers::NONE, KeyCode::PageDown, Action::Agents(AgentsOp::SnoopScroll(10))),
    (AgentsKeyScope::Snoop, KeyModifiers::NONE, KeyCode::Home, Action::Agents(AgentsOp::SnoopScroll(i16::MIN))),
    (AgentsKeyScope::Snoop, KeyModifiers::NONE, KeyCode::End, Action::Agents(AgentsOp::Follow(Some(true)))),
    (AgentsKeyScope::Snoop, KeyModifiers::NONE, KeyCode::Char('f'), Action::Agents(AgentsOp::Follow(None))),
    (AgentsKeyScope::Snoop, KeyModifiers::NONE, KeyCode::Char('/'), Action::Agents(AgentsOp::KeywordEdit(KeywordEdit::Begin))),
    (AgentsKeyScope::Snoop, KeyModifiers::NONE, KeyCode::Char('a'), Action::Agents(AgentsOp::Filter(SnoopFilterOp::AgentFromSelection))),
    (AgentsKeyScope::Snoop, KeyModifiers::NONE, KeyCode::Char('p'), Action::Agents(AgentsOp::Filter(SnoopFilterOp::PairFromSelection))),
    (AgentsKeyScope::Snoop, KeyModifiers::NONE, KeyCode::Char('c'), Action::Agents(AgentsOp::Filter(SnoopFilterOp::Clear))),
    (AgentsKeyScope::Snoop, KeyModifiers::NONE, KeyCode::Char('A'), Action::Agents(AgentsOp::Filter(SnoopFilterOp::Remove(SnoopFilterKind::Agent)))),
    (AgentsKeyScope::Snoop, KeyModifiers::NONE, KeyCode::Char('P'), Action::Agents(AgentsOp::Filter(SnoopFilterOp::Remove(SnoopFilterKind::Pair)))),
    (AgentsKeyScope::Snoop, KeyModifiers::NONE, KeyCode::Char('T'), Action::Agents(AgentsOp::Filter(SnoopFilterOp::Remove(SnoopFilterKind::Text)))),
    (AgentsKeyScope::Compose, KeyModifiers::NONE, KeyCode::Enter, Action::Agents(AgentsOp::ComposeSubmit)),
    (AgentsKeyScope::KeywordEntry, KeyModifiers::NONE, KeyCode::Enter, Action::Agents(AgentsOp::KeywordEdit(KeywordEdit::Commit))),
    (AgentsKeyScope::KeywordEntry, KeyModifiers::NONE, KeyCode::Esc, Action::Agents(AgentsOp::KeywordEdit(KeywordEdit::Cancel))),
    (AgentsKeyScope::KeywordEntry, KeyModifiers::NONE, KeyCode::Backspace, Action::Agents(AgentsOp::KeywordEdit(KeywordEdit::Pop))),
    (AgentsKeyScope::Grab, KeyModifiers::NONE, KeyCode::Left, Action::Agents(AgentsOp::NudgeNode(GraphDir::Left))),
    (AgentsKeyScope::Grab, KeyModifiers::NONE, KeyCode::Right, Action::Agents(AgentsOp::NudgeNode(GraphDir::Right))),
    (AgentsKeyScope::Grab, KeyModifiers::NONE, KeyCode::Up, Action::Agents(AgentsOp::NudgeNode(GraphDir::Up))),
    (AgentsKeyScope::Grab, KeyModifiers::NONE, KeyCode::Down, Action::Agents(AgentsOp::NudgeNode(GraphDir::Down))),
    (AgentsKeyScope::Grab, KeyModifiers::NONE, KeyCode::Char('g'), Action::Agents(AgentsOp::Grab(Some(false)))),
    (AgentsKeyScope::Grab, KeyModifiers::NONE, KeyCode::Enter, Action::Agents(AgentsOp::Grab(Some(false)))),
    (AgentsKeyScope::Grab, KeyModifiers::NONE, KeyCode::Esc, Action::Agents(AgentsOp::Grab(Some(false)))),
];

/// Looks up `key` in [`AGENTS_WINDOW_BINDINGS`] for the active `scopes` (first scope wins).
///
/// SHIFT is removed from the modifiers for `KeyCode::Char` and `KeyCode::BackTab` (crossterm reports
/// Shift+Tab as `BackTab` with SHIFT); every other code is compared with exact modifiers.
pub fn agents_window_action(scopes: &[AgentsKeyScope], key: KeyEvent) -> Option<Action> {
    let lookup_mods = match key.code {
        KeyCode::Char(_) | KeyCode::BackTab => key.modifiers - KeyModifiers::SHIFT,
        _ => key.modifiers,
    };
    scopes.iter().find_map(|scope| {
        AGENTS_WINDOW_BINDINGS
            .iter()
            .find(|(s, mods, code, _)| s == scope && *mods == lookup_mods && *code == key.code)
            .map(|(_, _, _, action)| action.clone())
    })
}

/// Declarative key table of the Find window, consulted while `Modal::Find` is open (Phase 50.1).
///
/// Printable characters without CONTROL/ALT are not listed: [`find_modal_key_action`] maps them to
/// `FindOp::Push`. Every row lowers to [`Action::Find`] and runs through `WindowManager::apply`
/// (`ARCH-R01`); each operation has a `:finder` colon twin. The global entry chord (`Ctrl+Alt+F`)
/// lives in [`DEFAULT_GLOBAL_BINDINGS`] and closes the window while it is open.
pub const FIND_MODAL_BINDINGS: &[(KeyModifiers, KeyCode, Action)] = &[
    (KeyModifiers::NONE, KeyCode::Esc, Action::Find(FindOp::Close)),
    (KeyModifiers::NONE, KeyCode::Enter, Action::Find(FindOp::Activate)),
    (KeyModifiers::NONE, KeyCode::Up, Action::Find(FindOp::Move(-1))),
    (KeyModifiers::NONE, KeyCode::Down, Action::Find(FindOp::Move(1))),
    (KeyModifiers::NONE, KeyCode::PageUp, Action::Find(FindOp::Move(-10))),
    (KeyModifiers::NONE, KeyCode::PageDown, Action::Find(FindOp::Move(10))),
    (KeyModifiers::NONE, KeyCode::Home, Action::Find(FindOp::Move(i16::MIN))),
    (KeyModifiers::NONE, KeyCode::End, Action::Find(FindOp::Move(i16::MAX))),
    (KeyModifiers::NONE, KeyCode::Tab, Action::Find(FindOp::CycleKind(true))),
    (KeyModifiers::NONE, KeyCode::BackTab, Action::Find(FindOp::CycleKind(false))),
    (KeyModifiers::NONE, KeyCode::Backspace, Action::Find(FindOp::Pop)),
    (KeyModifiers::CONTROL, KeyCode::Char('u'), Action::Find(FindOp::ClearQuery)),
    (KeyModifiers::CONTROL, KeyCode::Char('y'), Action::Find(FindOp::Prefill)),
    (KeyModifiers::ALT, KeyCode::Char('u'), Action::Find(FindOp::JumpDirector)),
];

/// Looks up `key` in [`FIND_MODAL_BINDINGS`]; a printable character without CONTROL/ALT becomes
/// `FindOp::Push`. SHIFT is dropped from the lookup for `Char` and `BackTab` (as for the agents window).
pub fn find_modal_key_action(key: KeyEvent) -> Option<Action> {
    let lookup_mods = match key.code {
        KeyCode::Char(_) | KeyCode::BackTab => key.modifiers - KeyModifiers::SHIFT,
        _ => key.modifiers,
    };
    if let Some((_, _, action)) = FIND_MODAL_BINDINGS
        .iter()
        .find(|(mods, code, _)| *mods == lookup_mods && *code == key.code)
    {
        return Some(action.clone());
    }
    match key.code {
        KeyCode::Char(c)
            if !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) && !c.is_control() =>
        {
            Some(Action::Find(FindOp::Push(c)))
        }
        _ => None,
    }
}

/// Declarative key table of the Session List popup modal (`Modal::SessionList`).
///
/// Printable characters without CONTROL/ALT/SUPER become `SessionListOp::Push`. Every row lowers
/// to [`Action::SessionListOp`] and runs through `WindowManager::apply` (`ARCH-R01`).
pub const SESSION_LIST_BINDINGS: &[(KeyModifiers, KeyCode, Action)] = &[
    (KeyModifiers::NONE, KeyCode::Esc, Action::SessionListOp(SessionListOp::Close)),
    (KeyModifiers::CONTROL, KeyCode::Char('c'), Action::SessionListOp(SessionListOp::Close)),
    (KeyModifiers::CONTROL, KeyCode::Char('g'), Action::SessionListOp(SessionListOp::Close)),
    (KeyModifiers::NONE, KeyCode::Enter, Action::SessionListOp(SessionListOp::Activate)),
    (KeyModifiers::NONE, KeyCode::Up, Action::SessionListOp(SessionListOp::Move(-1))),
    (KeyModifiers::NONE, KeyCode::Down, Action::SessionListOp(SessionListOp::Move(1))),
    (KeyModifiers::CONTROL, KeyCode::Char('p'), Action::SessionListOp(SessionListOp::Move(-1))),
    (KeyModifiers::CONTROL, KeyCode::Char('n'), Action::SessionListOp(SessionListOp::Move(1))),
    (KeyModifiers::NONE, KeyCode::PageUp, Action::SessionListOp(SessionListOp::Move(-5))),
    (KeyModifiers::NONE, KeyCode::PageDown, Action::SessionListOp(SessionListOp::Move(5))),
    (KeyModifiers::NONE, KeyCode::Home, Action::SessionListOp(SessionListOp::Move(i16::MIN))),
    (KeyModifiers::NONE, KeyCode::End, Action::SessionListOp(SessionListOp::Move(i16::MAX))),
    (KeyModifiers::NONE, KeyCode::Backspace, Action::SessionListOp(SessionListOp::Pop)),
    (KeyModifiers::CONTROL, KeyCode::Char('u'), Action::SessionListOp(SessionListOp::ClearQuery)),
];

/// Looks up `key` in [`SESSION_LIST_BINDINGS`]; printable chars without CONTROL/ALT/SUPER map
/// to `SessionListOp::Push`.
pub fn session_list_key_action(key: KeyEvent) -> Option<Action> {
    let lookup_mods = match key.code {
        KeyCode::Char(_) => key.modifiers - KeyModifiers::SHIFT,
        _ => key.modifiers,
    };
    if let Some((_, _, action)) = SESSION_LIST_BINDINGS
        .iter()
        .find(|(mods, code, _)| *mods == lookup_mods && *code == key.code)
    {
        return Some(action.clone());
    }
    match key.code {
        KeyCode::Char(c)
            if !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
                && !c.is_control() =>
        {
            Some(Action::SessionListOp(SessionListOp::Push(c)))
        }
        _ => None,
    }
}

/// Declarative key table of the Remote tmux manager window, consulted while
/// `Modal::TmuxManager` is open. Every row lowers to `Action::RemoteTmux` and runs through
/// `WindowManager::apply` (`ARCH-R01`); each op has a `:tmux manager <verb>` colon twin. The
/// global chord `Ctrl+Alt+Q` (toggle) closes the window while it is open.
pub const TMUX_MANAGER_BINDINGS: &[(KeyModifiers, KeyCode, Action)] = &[
    (KeyModifiers::NONE, KeyCode::Esc, Action::RemoteTmux(RemoteTmuxOp::Close)),
    (KeyModifiers::NONE, KeyCode::Char('q'), Action::RemoteTmux(RemoteTmuxOp::Close)),
    (KeyModifiers::NONE, KeyCode::Up, Action::RemoteTmux(RemoteTmuxOp::Move(-1))),
    (KeyModifiers::NONE, KeyCode::Char('k'), Action::RemoteTmux(RemoteTmuxOp::Move(-1))),
    (KeyModifiers::NONE, KeyCode::Down, Action::RemoteTmux(RemoteTmuxOp::Move(1))),
    (KeyModifiers::NONE, KeyCode::Char('j'), Action::RemoteTmux(RemoteTmuxOp::Move(1))),
    (KeyModifiers::NONE, KeyCode::PageUp, Action::RemoteTmux(RemoteTmuxOp::Move(-10))),
    (KeyModifiers::NONE, KeyCode::PageDown, Action::RemoteTmux(RemoteTmuxOp::Move(10))),
    (KeyModifiers::NONE, KeyCode::Home, Action::RemoteTmux(RemoteTmuxOp::Move(i16::MIN))),
    (KeyModifiers::NONE, KeyCode::End, Action::RemoteTmux(RemoteTmuxOp::Move(i16::MAX))),
    (KeyModifiers::NONE, KeyCode::Enter, Action::RemoteTmux(RemoteTmuxOp::Activate)),
    (KeyModifiers::NONE, KeyCode::Char('n'), Action::RemoteTmux(RemoteTmuxOp::NewWindowSel)),
    (KeyModifiers::NONE, KeyCode::Char('s'), Action::RemoteTmux(RemoteTmuxOp::NewSessionSel)),
    (KeyModifiers::NONE, KeyCode::Char('d'), Action::RemoteTmux(RemoteTmuxOp::DetachSel)),
    (KeyModifiers::NONE, KeyCode::Char('x'), Action::RemoteTmux(RemoteTmuxOp::KillSel)),
    (KeyModifiers::NONE, KeyCode::Char('r'), Action::RemoteTmux(RemoteTmuxOp::RenameSel)),
    (KeyModifiers::NONE, KeyCode::Char('R'), Action::RemoteTmux(RemoteTmuxOp::RefreshSel)),
    (KeyModifiers::NONE, KeyCode::F(5), Action::RemoteTmux(RemoteTmuxOp::RefreshSel)),
];

/// Looks up `key` in [`TMUX_MANAGER_BINDINGS`] (SHIFT dropped for `Char`/`BackTab`). `None` for
/// unbound keys, which the window swallows (Tab is a deliberate no-op).
pub fn tmux_manager_key_action(key: KeyEvent) -> Option<Action> {
    let mods = match key.code {
        KeyCode::Char(_) | KeyCode::BackTab => key.modifiers - KeyModifiers::SHIFT,
        _ => key.modifiers,
    };
    TMUX_MANAGER_BINDINGS
        .iter()
        .find(|(m, code, _)| *m == mods && *code == key.code)
        .map(|(_, _, action)| action.clone())
}

/// Declarative copy mode entry chords (Phase 63 re-points per OS).
pub const COPY_ENTRY_CHORDS: &[(KeyModifiers, KeyCode, Action)] = &[
    (
        KeyModifiers::from_bits_truncate(KeyModifiers::CONTROL.bits() | KeyModifiers::SHIFT.bits()),
        KeyCode::Char('C'),
        Action::CopyModeToggle,
    ),
    (
        KeyModifiers::from_bits_truncate(KeyModifiers::CONTROL.bits() | KeyModifiers::SHIFT.bits()),
        KeyCode::Char('c'),
        Action::CopyModeToggle,
    ),
];

/// Declarative advice key table for Spec 1's Unblock Console (`a` accept, `A` edit, `g` re-request).
/// Unlike `tmux_manager_key_action`, preserves case/`SHIFT` so `'a'` and `'A'` never collide.
pub const DIRECTOR_ADVICE_BINDINGS: &[(KeyModifiers, KeyCode, Action)] = &[
    (
        KeyModifiers::NONE,
        KeyCode::Char('a'),
        Action::Director(crate::wm::director::op::DirectorOp::AcceptTopAdvice),
    ),
    (
        KeyModifiers::SHIFT,
        KeyCode::Char('A'),
        Action::Director(crate::wm::director::op::DirectorOp::CopyTopAdviceToReply),
    ),
    (
        KeyModifiers::NONE,
        KeyCode::Char('A'),
        Action::Director(crate::wm::director::op::DirectorOp::CopyTopAdviceToReply),
    ),
    (
        KeyModifiers::NONE,
        KeyCode::Char('g'),
        Action::Director(crate::wm::director::op::DirectorOp::RequestAdvice { target: None }),
    ),
];

/// Looks up `key` in [`DIRECTOR_ADVICE_BINDINGS`], preserving `SHIFT` and character case.
pub fn director_advice_key_action(key: KeyEvent) -> Option<Action> {
    DIRECTOR_ADVICE_BINDINGS
        .iter()
        .find(|(m, c, _)| *m == key.modifiers && *c == key.code)
        .map(|(_, _, action)| action.clone())
}
