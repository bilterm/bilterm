use super::*;
use crate::api::{AutomationControlPlane, JsonValue};
use crate::colon_command::parse_colon_command;
use crate::input::{
    DEFAULT_GLOBAL_BINDINGS, DEFAULT_LEADER_BINDINGS, DEFAULT_PANE_BINDINGS, handle_wm_key_event,
    is_leader_key_with_tmux,
};
use crate::pty::line_discipline::InputRoutingMode;
use crate::ui::WorkspaceWidget;
use crate::wm::WindowManager;
use crate::wm::find_cmd::{FindKind, FindOp};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::widgets::Widget;

fn open_path_sample(how: crate::links::OpenHow) -> Action {
    Action::OpenPath { path: "/tmp/x".to_string(), line: None, col: None, how }
}

fn assert_action_reachable(action: &Action) {
    let in_keymap = DEFAULT_LEADER_BINDINGS.iter().any(|(_, a)| a == action)
        || DEFAULT_GLOBAL_BINDINGS.iter().any(|(_, _, a)| a == action)
        || DEFAULT_PANE_BINDINGS.iter().any(|(_, _, a)| a == action);

    let colon_expr: Option<&str> = match action {
        Action::PromptTop => Some(":top"),
        Action::PromptBottom => Some(":bottom"),
        Action::PromptSplitTop => Some(":prompt split-top"),
        Action::PromptSplitBottom => Some(":prompt split-bottom"),
        Action::PromptSplitToggle => Some(":prompt split"),
        Action::PromptModeSet(None) => Some(":mode"),
        Action::PromptModeSet(Some(PromptMode::Floating)) => Some(":mode float"),
        Action::PromptModeSet(Some(PromptMode::Fixed)) => Some(":mode fixed"),
        Action::PromptModeSet(Some(PromptMode::RegularTerminal)) => Some(":mode terminal"),
        Action::PromptFloat(_) => Some(":prompt float 5"),
        Action::PromptHeight(_) => Some(":prompt height 5"),
        Action::PromptWidth(_) => Some(":prompt width 60"),
        Action::PromptMoveVertical(_) => Some(":prompt move up"),
        Action::PromptResizeHeight(_) => Some(":prompt resize-height +1"),
        Action::PromptResizeWidth(_) => Some(":prompt resize-width +4"),
        Action::BlockPrev => Some(":prev"),
        Action::BlockNext => Some(":next"),
        Action::Yank => Some(":yank"),
        Action::PasteClipboard => Some(":paste"),
        Action::Clear => Some(":clear"),
        Action::Repaint => Some(":repaint"),
        Action::Scrollback { clear: false } => Some(":scrollback"),
        Action::Scrollback { clear: true } => Some(":scrollback clear"),
        Action::ScrollModeSet(None) => Some(":scroll"),
        Action::ScrollModeSet(Some(PaneScrollMode::Smooth)) => Some(":scroll smooth"),
        Action::ScrollModeSet(Some(PaneScrollMode::BlockPage)) => Some(":scroll page"),
        Action::ScrollModeSet(Some(PaneScrollMode::Instant)) => Some(":scroll instant"),
        Action::ScrollModeTogglePage => Some(":scroll toggle"),
        Action::ScrollPageAdvance => Some(":scroll next"),
        Action::ScrollPageBack => Some(":scroll prev"),
        Action::RawToggle => Some(":raw"),
        Action::SplitHorizontal => Some(":split h"),
        Action::SplitVertical => Some(":split v"),
        Action::DeckNext => Some(":deck next"),
        Action::DeckPrev => Some(":deck prev"),
        Action::SessionCycle { .. } => Some(":session next"),
        Action::FocusPane(_) => Some(":focus 1"),
        Action::FocusPaneNamed(_) => Some(":focus @shell-1"),
        Action::PaneFocusDirection { .. } => Some(":focus right"),
        Action::ZoomToggle => Some(":zoom"),
        Action::ClosePane => Some(":close"),
        Action::LayoutMode(_) => Some(":layout tiled"),
        Action::LayoutCycle => Some(":layout cycle"),
        Action::TabSelect(_) => Some(":tab 2"),
        Action::QuakeToggle => Some(":quake"),
        Action::HelpToggle => Some(":help"),
        Action::HistoryPopupToggle => Some(":history"),
        Action::HistorySave(_) => Some(":history save"),
        Action::HistoryToggle(_) => Some(":history toggle"),
        Action::HistoryMaxFiles(_) => Some(":history max-files 10"),
        Action::HistoryRuns => Some(":history runs"),
        Action::Theme(_) => Some(":theme borland"),
        Action::Glyphs(_) => Some(":glyphs unicode"),
        Action::Appearance(_) => Some(":appearance obsidian"),
        Action::AppearanceManage(_) => Some(":appearance list"),
        Action::Mode(_) => Some(":mode zen"),
        Action::PanelScale(_) => Some(":panel scale 125"),
        Action::PanelScaleOf(..) => Some(":drawer scale 125"),
        Action::PanelScaleStepOf(..) => Some(":mcp scale +"),
        Action::ChromeTitle(_) => Some(":chrome title focused"),
        Action::ChromeRing(_) => Some(":chrome ring on"),
        Action::DragZones(_) => Some(":drag zones on"),
        Action::Dim(_) => Some(":dim panes off"),
        Action::LightCycles(_) => Some(":cycles 20"),
        Action::Cursor(_) => Some(":cursor block"),
        Action::Outline { .. } => Some(":outline double"),
        Action::CrosshairToggle { .. } => Some(":crosshair"),
        Action::CrosshairCycle => Some(":crosshair cycle"),
        Action::Spotlight { .. } => Some(":spotlight"),
        Action::FocalZoom { .. } => Some(":focalzoom"),
        Action::FocalRadiusResize(_, _) => Some(":focal radius +4 +1"),
        Action::Shadows(_) => Some(":shadows"),
        Action::FKeyBarToggle(_) => Some(":fkeybar"),
        Action::SearchQuery(_) => Some(":search foo"),
        Action::SearchPromptPrefill => Some(":search prefill"),
        Action::ConfigGet(_) => Some(":get appearance.profile"),
        Action::ConfigSet(..) => Some(":set theme turbo-blue"),
        Action::ConfigList => Some(":config list"),
        Action::ConfigSave => Some(":config save"),
        Action::AppearanceSave => Some(":appearance save"),
        Action::StateQuery => Some(":state"),
        Action::SearchNext => Some(":search next"),
        Action::SearchPrev => Some(":search prev"),
        Action::SearchOff => Some(":search off"),
        Action::CopyModeToggle => Some(":copy"),
        Action::SelectCommand(_) => Some(":rect"),
        Action::LinksYank => Some(":links"),
        Action::InspectorToggle(_) => Some(":inspector"),
        Action::HintsToggle => Some(":hints"),
        Action::HintsSet(_) => Some(":hints open"),
        Action::LockToggle(_) => Some(":lock"),
        Action::BroadcastToggle(_) => Some(":broadcast"),
        Action::MenuBarToggle(_) => Some(":menubar"),
        Action::VersionToggle(_) => Some(":version on"),
        Action::VersionInfo => Some(":version"),
        Action::SessionSave(_) => Some(":session save demo"),
        Action::SessionRestore(_) => Some(":session restore demo"),
        Action::SessionList => Some(":session list"),
        Action::SessionListOp(_) => Some(":session list"),
        Action::CrtToggle(_) => Some(":crt"),
        Action::PaletteToggle => Some(":palette"),
        Action::NotificationsClear => Some(":notifications clear"),
        Action::TriggerAdd(_) => Some(":trigger add ERROR"),
        Action::TriggerClear => Some(":trigger clear"),
        Action::RecordStart(_) => Some(":record start"),
        Action::RecordWorkspaceStart(_) => Some(":record workspace"),
        Action::RecordPaneStart(_) => Some(":record pane"),
        Action::RecordStop => Some(":record stop"),
        Action::SshConnect { .. } => Some(":ssh user@host"),
        Action::SshTmuxConnect { .. } => Some(":ssh-tmux user@host main"),
        Action::RemoteAdd { .. } => Some(":remote add web1 user@host prod"),
        Action::RemoteList => Some(":remote list"),
        Action::RemoteStatus { .. } => Some(":remote status"),
        Action::RemoteExec { .. } => Some(":remote exec @all uptime"),
        Action::RemoteDisconnect(_) => Some(":remote disconnect web1"),
        Action::RemoteLink(_) => Some(":ssh-tmux info"),
        Action::RemoteTmux(_) => Some(":tmux list"),
        Action::DrawerToggle => Some(":drawer"),
        Action::DrawerFocus => Some(":drawer focus"),
        Action::DrawerDock(_) => Some(":drawer left"),
        Action::DrawerVisibility(_) => Some(":drawer fixed"),
        Action::DrawerLayout(_) => Some(":drawer push"),
        Action::DrawerSize(_) => Some(":drawer size 32"),
        Action::DrawerNav(_) => Some(":drawer attention"),
        Action::DrawerStyle(_) => Some(":drawer style navigator"),
        Action::DrawerRows(_) => Some(":drawer rows 2"),
        Action::Agents(_) => Some(":agents list"),
        Action::AgentsList(_) => Some(":agents list toggle"),
        Action::SessionMap(_) => Some(":sessions map toggle"),
        Action::FontsWindow(_) => Some(":fonts toggle"),
        Action::CommandWindow(_) => Some(":commands toggle"),
        Action::ClipboardWindow(_) => Some(":clipboard toggle"),
        Action::Wall(_) => Some(":wall toggle"),
        Action::QuickTerminal(crate::wm::quick_terminal::QuickOp::Minimize) => Some(":quake min"),
        Action::QuickTerminal(crate::wm::quick_terminal::QuickOp::Restore) => Some(":quake restore"),
        Action::QuickTerminal(crate::wm::quick_terminal::QuickOp::Size(
            crate::wm::quick_terminal::QuickPreset::Minimize,
        )) => Some(":quake size min"),
        Action::QuickTerminal(_) => Some(":quake size full"),
        Action::TrafficMonitor(_) => Some(":traffic toggle"),
        Action::Tray(crate::wm::tray::TrayOp::Minimize {
            target: Some(crate::wm::tray::TrayTarget::QuickTerminal),
        }) => Some(":window minimize quick"),
        Action::Tray(_) => Some(":tray list"),
        Action::GroupView(_) => Some(":groupview toggle"),
        Action::KeyboardFocus(_) => Some(":focus cycle"),
        Action::Coords(_) => Some(":coords compact"),
        Action::Context(_) => Some(":context list"),
        Action::AgentQueue(_) => Some(":agent queue list"),
        Action::AgentGate(_) => Some(":agent approve"),
        Action::AgentGuide(_) => Some(":agent guide"),
        Action::AgentInterrupt { .. } => Some(":agent interrupt"),
        Action::Send(_) => Some(":send \\em"),
        Action::Swarm(_) => Some(":swarm status"),
        Action::Dispatch(crate::wm::dispatch::DispatchOp::List) => Some(":dispatch list"),
        Action::Dispatch(crate::wm::dispatch::DispatchOp::Status { .. }) => {
            Some(":dispatch status build-1")
        }
        Action::Dispatch(crate::wm::dispatch::DispatchOp::Cancel { .. }) => {
            Some(":dispatch cancel build-1")
        }
        Action::Dispatch(crate::wm::dispatch::DispatchOp::Spawn(_)) => {
            Some(r#":dispatch spawn {"job_id":"b1","kind":"build","command":"cargo test -q"}"#)
        }
        Action::Dispatch(crate::wm::dispatch::DispatchOp::Batch(_)) => {
            Some(r#":dispatch batch {"version":1,"jobs":[{"job_id":"b1","kind":"build"}]}"#)
        }
        Action::Hosts(_) => Some(":hosts list"),
        Action::AgentsHud(_) => Some(":agents hud toggle"),
        Action::AgentsReplay(_) => Some(":agent replay show"),
        Action::AgentsWatchdog(_) => Some(":agents watchdog"),
        Action::ToolRegistry(_) => Some(":tool list"),
        Action::Director(_) => Some(":director"),
        Action::ScriptStudio(_) => Some(":script toggle"),
        Action::Find(_) => Some(":find agent"),
        Action::SessionFind(_) => Some(":find --pid 1"),
        Action::Semantic(_) => Some(":sem resolve @build"),
        Action::FontZoomIn => Some(":fontsize +"),
        Action::FontZoomOut => Some(":fontsize -"),
        Action::FontZoomReset => Some(":fontsize reset"),
        Action::FontSetSize(_) => Some(":fontsize 18"),
        Action::PaneFontCommand(_) => Some(":font ibm3270 16pt"),
        Action::CanvasCommand(_) => Some(":canvas tek demo"),
        Action::PaneResize { .. } => Some(":resize +w"),
        Action::PaneMove { .. } => Some(":move right"),
        Action::WindowResetGeometry => Some(":cascade"),
        Action::ArrangeGrid => Some(":arrange grid"),
        Action::ForceQuit => Some(":quit!"),
        Action::DetachClient => Some(":detach"),
        Action::AttachResize { .. } => None, // host-side only, built from the attach wire message
        Action::PaneInputBytes { .. } => None, // host-side only, built from the attach wire message
        Action::ExitProtectionSet(_) => Some(":exit-guard guard"),
        Action::RespawnPaneInPlace => Some(":respawn-pane"),
        Action::ThemeCommand(_) => Some(":theme list"),
        Action::WindowStyle(_) => Some(":window outline dashed"),
        Action::SessionTreeCommand(_) => Some(":session tree"),
        Action::SessionEnd { .. } => Some(":session kill"),
        Action::SessionOnEmpty(_) => Some(":session on-empty keep"),
        Action::LayoutProfileCommand(_) => Some(":profile list"),
        Action::McpCommand(_) => Some(":mcp status"),
        Action::FkeyModeCommand(_) => Some(":fkeys bilterm"),
        Action::VisualStyleCommand(_) => Some(":style snazzy"),
        Action::AgentMail(_) => Some(":agent list"),
        Action::PaneMail(_) => Some(":mail status"),
        Action::WindowManage(_) => Some(":window undo"),
        Action::SessionManage(_) => Some(":session undo"),
        Action::DaemonSupervisor(crate::action::DaemonSupervisorOp::SessionTransfer { .. })
        | Action::Daemon(crate::action::DaemonSupervisorOp::SessionTransfer { .. }) => {
            Some(":daemon transfer default --to backup")
        }
        Action::DaemonSupervisor(crate::action::DaemonSupervisorOp::RestartLive { .. })
        | Action::Daemon(crate::action::DaemonSupervisorOp::RestartLive { .. }) => {
            Some(":daemon restart --live")
        }
        Action::DaemonSupervisor(crate::action::DaemonSupervisorOp::MigrateSessions { .. })
        | Action::Daemon(crate::action::DaemonSupervisorOp::MigrateSessions { .. }) => {
            Some(":daemon migrate")
        }
        Action::DaemonSupervisor(_) | Action::Daemon(_) => Some(":daemon list"),
        Action::Editor(_) => Some(":scratch"),
        Action::PromptPopup(_) => Some(":compose"),
        Action::DosRun { .. } => Some(":dos run"),
        Action::DosSetup { .. } => Some(":dos setup --yes"),
        Action::DosDoctor => Some(":dos doctor"),
        Action::DosRemove { .. } => Some(":dos remove --yes"),
        Action::DosStatus => Some(":dos status"),
        Action::RestoreStatus => Some(":restore status"),
        Action::RestoreNow(_) => Some(":restore now"),
        Action::RestoreAll => Some(":restore all"),
        Action::RestorePause => Some(":restore pause"),
        Action::RestoreResume => Some(":restore resume"),
        Action::DosReset { .. } => Some(":dos reset --yes"),
        Action::DosSnapshot { .. } => Some(":dos snapshot"),
        Action::DosRestore { .. } => Some(":dos restore --tag t --yes"),
        Action::Web(WebOp::Status) => Some(":web status"),
        Action::Web(WebOp::OpenBrowser) => Some(":web open"),
        Action::WebOpenExternal { .. } => Some(":web external https://example.com"),
        Action::OpenUrl { .. } => Some(":open-url https://example.com"),
        Action::LinkMenu(_) => Some(":link-menu close"),
        Action::OpenPath { .. } => Some(":open-path /tmp/x copy"),
        Action::Web(WebOp::SetPort(_)) => Some(":web port 9000"),
        Action::Web(WebOp::Stop) => Some(":web stop"),
        Action::Explorer(_) => Some(":explorer list"),
        Action::WindowMode(_) => Some(":wmode"),
        Action::MenuOpen { .. } => Some(":menu open"),
        Action::Keys(_) => Some(":keys check"),
        Action::DrawerPreview(DrawerPreviewOp::On) => Some(":drawer preview on"),
        Action::DrawerPreview(DrawerPreviewOp::Off) => Some(":drawer preview off"),
        Action::DrawerPreview(DrawerPreviewOp::Toggle) => Some(":drawer preview toggle"),
        Action::DrawerPreview(DrawerPreviewOp::Commit) => Some(":drawer preview commit"),
        Action::DrawerPreview(DrawerPreviewOp::AutoToggle) => Some(":drawer preview auto"),
        Action::DrawerPreview(DrawerPreviewOp::Row(_)) => Some(":drawer preview row 0"),
        Action::DrawerPreview(DrawerPreviewOp::Pane(_)) => Some(":drawer preview pane 1"),
        Action::DrawerPreview(DrawerPreviewOp::Session(_)) => {
            Some(":drawer preview session default")
        }
        Action::Voice(VoiceOp::Toggle) => Some(":voice toggle"),
        Action::Voice(VoiceOp::Start { pane_id: None }) => Some(":voice start"),
        Action::Voice(VoiceOp::Start { pane_id: Some(_) }) => None,
        Action::Voice(VoiceOp::Stop) => Some(":voice stop"),
        Action::Voice(VoiceOp::Cancel) => Some(":voice cancel"),
        Action::Voice(VoiceOp::Status) => Some(":voice status"),
        Action::Voice(VoiceOp::SetProvider { .. }) => Some(":voice provider openai"),
        Action::Voice(VoiceOp::ApplyTranscript { .. }) => None,
        Action::Voice(VoiceOp::UpdateTelemetry { .. }) => None,
        Action::Voice(VoiceOp::InjectWav { .. }) => None,
        Action::Speech(SpeechOp::Say { .. }) => Some(":say hello world"),
        Action::Speech(SpeechOp::Stop) => Some(":say stop"),
        Action::Speech(SpeechOp::Status) => Some(":say status"),
        Action::Speech(SpeechOp::Voices) => Some(":say voices"),
        Action::Browser(op) => Some(match op {
            BrowserOp::Toggle => ":browser",
            BrowserOp::Window { .. } => ":browser window",
            BrowserOp::Open { .. } => ":browser open https://example.com",
            BrowserOp::Back { .. } => ":browser back",
            BrowserOp::Forward { .. } => ":browser forward",
            BrowserOp::Reload { .. } => ":browser reload",
            BrowserOp::Stop { .. } => ":browser stop",
            BrowserOp::FocusViewport { .. } => ":browser focus on",
            BrowserOp::Zoom { .. } => ":browser zoom +10",
            BrowserOp::Close { .. } => ":browser close",
            // Viewport input goes directly to dispatch_mouse in input/mouse_media.rs.
            // These internal operations have no colon spelling. Never count a toggle as one.
            BrowserOp::Click { .. } | BrowserOp::Scroll { .. } => panic!("see browser_pointer_actions_reach_engine"),
        }),
        Action::Video(op) => Some(match op {
            VideoOp::Toggle => ":video",
            VideoOp::Open { .. } => ":video open demo://smpte",
            VideoOp::Play { .. } => ":video play",
            VideoOp::Pause { .. } => ":video pause",
            VideoOp::TogglePlayPause { .. } => ":video toggle",
            VideoOp::SeekRelative { .. } => ":video seek +5",
            VideoOp::SeekPercent { .. } => ":video seek 50%",
            VideoOp::SeekAbsolute { .. } => ":video seek 10",
            VideoOp::VolumeDelta { .. } => ":video volume +5",
            VideoOp::ToggleMute { .. } => ":video mute",
            VideoOp::ToggleLoop { .. } => ":video loop",
            VideoOp::SetSpeed { .. } => ":video speed 1x",
            VideoOp::Close { .. } => ":video close",
        }),
        Action::Quit => Some(":quit"),
        Action::QuitEnd => Some(":quit --end"),
    };

    let parsed = colon_expr.and_then(parse_colon_command).and_then(Result::ok);
    if matches!(action, Action::Browser(_) | Action::Video(_)) {
        assert_eq!(parsed.as_ref(), Some(action), "wrong media operation for {colon_expr:?}");
    }
    let in_colon = parsed.is_some();

    if let Some(first) = colon_expr
        .filter(|_| in_colon)
        .and_then(|e| e.split_whitespace().next())
    {
        assert!(
            crate::pane::completion::colon_command_names().contains(&first),
            "{action:?}: `{first}` parses but is missing from the completion list (COLON_COMMANDS)"
        );
    }

    assert!(
        in_keymap || in_colon,
        "Action variant {action:?} must be reachable from keymap or colon/RPC parser"
    );
}

#[test]
fn key_only_actions_round_trip_through_colon_strings() {
    use crate::input::keymap::{
        DEFAULT_GLOBAL_BINDINGS, DEFAULT_LEADER_BINDINGS, DEFAULT_PANE_BINDINGS,
    };
    let colon_for = |a: &Action| -> Option<String> {
        Some(match a {
            Action::CrosshairCycle => ":crosshair cycle".into(),
            Action::LayoutCycle => ":layout cycle".into(),
            Action::SearchPromptPrefill => ":search prefill".into(),
            Action::FocalRadiusResize(x, y) => format!(":focal radius {x:+} {y:+}"),
            Action::PromptMoveVertical(d) => {
                format!(":prompt move {}", if *d < 0 { "up" } else { "down" })
            }
            Action::PromptResizeHeight(d) => format!(":prompt resize-height {d:+}"),
            Action::PromptResizeWidth(d) => format!(":prompt resize-width {d:+}"),
            _ => return None,
        })
    };
    let all: Vec<&Action> = DEFAULT_LEADER_BINDINGS
        .iter()
        .map(|(_, a)| a)
        .chain(DEFAULT_GLOBAL_BINDINGS.iter().map(|(_, _, a)| a))
        .chain(DEFAULT_PANE_BINDINGS.iter().map(|(_, _, a)| a))
        .collect();
    let mut seen = 0;
    for a in all {
        if let Some(cmd) = colon_for(a) {
            seen += 1;
            assert_eq!(
                parse_colon_command(&cmd).and_then(|r| r.ok()).as_ref(),
                Some(a),
                "{cmd}"
            );
        }
    }
    assert!(seen >= 10);
}

#[test]
fn every_completion_entry_is_a_command_the_parser_recognises() {
    for name in crate::pane::completion::colon_command_names() {
        assert!(
            parse_colon_command(name).is_some(),
            "`{name}` is offered by completion but the parser does not know it"
        );
    }
}

#[test]
fn every_action_is_reachable_from_keymap_colon_or_rpc() {
    let samples = vec![
        Action::PromptTop,
        Action::PromptBottom,
        Action::PromptSplitTop,
        Action::PromptSplitBottom,
        Action::PromptSplitToggle,
        Action::PromptModeSet(None),
        Action::PromptFloat(5),
        Action::PromptHeight(5),
        Action::PromptWidth(Some(60)),
        Action::PromptMoveVertical(-1),
        Action::PromptResizeHeight(1),
        Action::PromptResizeWidth(4),
        Action::BlockPrev,
        Action::BlockNext,
        Action::Yank,
        Action::PasteClipboard,
        Action::Clear,
        Action::Repaint,
        Action::Scrollback { clear: false },
        Action::Scrollback { clear: true },
        Action::ScrollModeSet(None),
        Action::ScrollModeSet(Some(PaneScrollMode::Smooth)),
        Action::ScrollModeSet(Some(PaneScrollMode::BlockPage)),
        Action::ScrollModeSet(Some(PaneScrollMode::Instant)),
        Action::ScrollModeTogglePage,
        Action::ScrollPageAdvance,
        Action::ScrollPageBack,
        Action::RawToggle,
        Action::SplitHorizontal,
        Action::SplitVertical,
        Action::DeckNext,
        Action::DeckPrev,
        Action::FocusPane(1),
        Action::FocusPaneNamed("shell-1".to_string()),
        Action::PaneFocusDirection { dx: 1, dy: 0 },
        Action::ZoomToggle,
        Action::ClosePane,
        Action::LayoutMode(WorkspaceLayoutMode::Tiled),
        Action::LayoutCycle,
        Action::LayoutMode(WorkspaceLayoutMode::Tabbed),
        Action::TabSelect(2),
        Action::QuakeToggle,
        Action::HelpToggle,
        Action::HistoryPopupToggle,
        Action::HistorySave(None),
        Action::HistoryToggle(None),
        Action::HistoryMaxFiles(10),
        Action::HistoryRuns,
        Action::Theme(ThemePreset::default()),
        Action::Glyphs(GlyphPack::Unicode),
        Action::Appearance(crate::ui::design::AppearanceProfile::Obsidian),
        Action::AppearanceManage(AppearanceOp::List),
        Action::Mode(crate::ui::design::DisplayMode::Zen),
        Action::PanelScale(125),
        Action::PanelScaleOf(crate::ui::typography::PanelTarget::Mcp, 125),
        Action::PanelScaleStepOf(crate::ui::typography::PanelTarget::Mcp, 10),
        Action::ChromeTitle(Some(crate::ui::design::TitlePolicy::Focused)),
        Action::ChromeRing(true),
        Action::DragZones(false),
        Action::Dim(crate::ui::focus_dim::DimOp::Toggle(crate::ui::focus_dim::DimTarget::Panes)),
        Action::LightCycles(crate::ui::lightcycle::LightCycleOp::Speed(20)),
        Action::Cursor(CaretStyle::SolidBlock),
        Action::Outline {
            window: Some(OutlineStyle::Double),
            prompt: Some(OutlineStyle::Double),
        },
        Action::CrosshairToggle {
            enabled: None,
            fullscreen: None,
        },
        Action::CrosshairCycle,
        Action::spotlight_cycle(),
        Action::focal_zoom_cycle(),
        Action::FocalRadiusResize(4, 1),
        Action::Shadows(None),
        Action::FKeyBarToggle(None),
        Action::SearchQuery("foo".to_string()),
        Action::SearchPromptPrefill,
        Action::ConfigGet("theme".to_string()),
        Action::ConfigSet("theme".to_string(), "turbo-blue".to_string()),
        Action::ConfigList,
        Action::ConfigSave,
        Action::AppearanceSave,
        Action::StateQuery,
        Action::SearchNext,
        Action::SearchPrev,
        Action::SearchOff,
        Action::CopyModeToggle,
        Action::SelectCommand(None),
        Action::LinksYank,
        Action::InspectorToggle(None),
        Action::HintsToggle,
        Action::HintsSet(crate::pane::HintsMode::Insert),
        Action::HintsSet(crate::pane::HintsMode::Open),
        Action::LockToggle(None),
        Action::BroadcastToggle(None),
        Action::MenuBarToggle(None),
        Action::VersionToggle(None),
        Action::VersionInfo,
        Action::SessionSave("demo".to_string()),
        Action::SessionRestore("demo".to_string()),
        Action::SessionCycle { forward: true, all: false },
        Action::SessionList,
        Action::SessionListOp(crate::wm::session_list::SessionListOp::Open),
        Action::SessionListOp(crate::wm::session_list::SessionListOp::Close),
        Action::SessionListOp(crate::wm::session_list::SessionListOp::Push('a')),
        Action::SessionListOp(crate::wm::session_list::SessionListOp::Pop),
        Action::SessionListOp(crate::wm::session_list::SessionListOp::ClearQuery),
        Action::SessionListOp(crate::wm::session_list::SessionListOp::Move(1)),
        Action::SessionListOp(crate::wm::session_list::SessionListOp::Select(0)),
        Action::SessionListOp(crate::wm::session_list::SessionListOp::Activate),
        Action::CrtToggle(None),
        Action::Send(crate::wm::send_bytes::SendOp::Bytes(b"\x1bm".to_vec())),
        Action::Send(crate::wm::send_bytes::SendOp::Alt(crossterm::event::KeyCode::Char('m'))),
        Action::Send(crate::wm::send_bytes::SendOp::MetaPrefix),
        Action::PaletteToggle,
        Action::NotificationsClear,
        Action::TriggerAdd("ERROR".to_string()),
        Action::TriggerClear,
        Action::RecordStart(None),
        Action::RecordWorkspaceStart(None),
        Action::RecordPaneStart(None),
        Action::RecordStop,
        Action::SshConnect {
            target: "user@host".to_string(),
            port: None,
        },
        Action::SshTmuxConnect {
            target: "user@host".to_string(),
            session: "main".to_string(),
        },
        Action::RemoteAdd {
            name: "web1".to_string(),
            destination: "user@host".to_string(),
            tags: vec!["prod".to_string()],
        },
        Action::RemoteList,
        Action::RemoteStatus { pane: None },
        Action::RemoteExec {
            selector: "@all".to_string(),
            command: "uptime".to_string(),
        },
        Action::RemoteDisconnect("web1".to_string()),
        Action::RemoteLink(crate::wm::link_cmd::RemoteLinkOp::Prefill),
        Action::RemoteLink(crate::wm::link_cmd::RemoteLinkOp::Reconnect),
        Action::RemoteLink(crate::wm::link_cmd::RemoteLinkOp::Disconnect),
        Action::RemoteLink(crate::wm::link_cmd::RemoteLinkOp::Info),
        Action::RemoteTmux(crate::wm::tmux_manage_cmd::RemoteTmuxOp::Toggle),
        Action::RemoteTmux(crate::wm::tmux_manage_cmd::RemoteTmuxOp::List { remote: None }),
        Action::DrawerToggle,
        Action::DrawerFocus,
        Action::DrawerDock(Some(DrawerEdge::Left)),
        Action::DrawerVisibility(Some(DrawerVisibilityMode::Fixed)),
        Action::DrawerLayout(Some(DrawerLayoutMode::Push)),
        Action::DrawerSize(32),
        Action::DrawerNav(crate::wm::drawer::DrawerNavOp::NextAttention),
        Action::DrawerNav(crate::wm::drawer::DrawerNavOp::ExpandAll),
        Action::DrawerNav(crate::wm::drawer::DrawerNavOp::CollapseAll),
        Action::DrawerStyle(Some(crate::wm::drawer::DrawerStyle::Navigator)),
        Action::DrawerRows(2),
        Action::Agents(crate::wm::agents_cmd::AgentsOp::List),
        Action::AgentsList(crate::wm::agents_list_cmd::AgentsListOp::Toggle),
        Action::SessionMap(crate::wm::session_map::SessionMapOp::Toggle),
        Action::FontsWindow(crate::wm::fonts_window::FontsWindowOp::Toggle),
        Action::CommandWindow(crate::wm::command_window::CommandWindowOp::Toggle),
        Action::ClipboardWindow(crate::wm::clipboard_window::ClipboardWindowOp::Toggle),
        Action::Wall(crate::wm::wall::WallOp::Window(crate::wm::wall::WindowOp::Toggle)),
        Action::QuickTerminal(crate::wm::quick_terminal::QuickOp::Size(crate::wm::quick_terminal::QuickPreset::Full)),
        Action::QuickTerminal(crate::wm::quick_terminal::QuickOp::Minimize),
        Action::QuickTerminal(crate::wm::quick_terminal::QuickOp::Restore),
        Action::QuickTerminal(crate::wm::quick_terminal::QuickOp::Size(
            crate::wm::quick_terminal::QuickPreset::Minimize,
        )),
        Action::QuickTerminal(crate::wm::quick_terminal::QuickOp::State),
        Action::QuickTerminal(crate::wm::quick_terminal::QuickOp::Picker),
        Action::QuickTerminal(crate::wm::quick_terminal::QuickOp::Cwds),
        Action::QuickTerminal(crate::wm::quick_terminal::QuickOp::Cd { path: ".".to_string(), new: false }),
        Action::ClipboardWindow(crate::wm::clipboard_window::ClipboardWindowOp::PasteImage),
        Action::TrafficMonitor(crate::wm::traffic_monitor::TrafficMonitorOp::Toggle),
        Action::Tray(crate::wm::tray::TrayOp::List),
        Action::Tray(crate::wm::tray::TrayOp::Minimize {
            target: Some(crate::wm::tray::TrayTarget::QuickTerminal),
        }),
        Action::Tray(crate::wm::tray::TrayOp::MinimizeOthers),
        Action::Tray(crate::wm::tray::TrayOp::RestoreAll),
        Action::Tray(crate::wm::tray::TrayOp::MenuOpen { item: 0, anchor: None }),
        Action::Tray(crate::wm::tray::TrayOp::MenuPick { entry: 0 }),
        Action::Tray(crate::wm::tray::TrayOp::MenuClose),
        Action::GroupView(crate::wm::group_view::op::GroupViewOp::Toggle),
        Action::KeyboardFocus(crate::wm::keyboard_focus::FocusOp::Next),
        Action::KeyboardFocus(crate::wm::keyboard_focus::FocusOp::Window(crate::wm::keyboard_focus::KeyboardOwner::AgentsList)),
        Action::Coords(crate::wm::coordinates::CoordsOp::Show),
        Action::Context(crate::wm::context_queue_ops::ContextOp::List { prefix: None }),
        Action::AgentQueue(crate::wm::context_queue_ops::AgentQueueOp::List),
        Action::AgentGate(crate::wm::context_queue_ops::AgentGateOp::Approve),
        Action::AgentGuide(crate::wm::agent_guide::AgentGuideOp::Inject(crate::wm::agent_guide::GuideTarget::Focused)),
        Action::Swarm(crate::wm::swarm_surface::SwarmOp::Status),
        Action::Dispatch(crate::wm::dispatch::DispatchOp::List),
        Action::Dispatch(crate::wm::dispatch::DispatchOp::Status {
            job_id: "build-1".to_string(),
        }),
        Action::Dispatch(crate::wm::dispatch::DispatchOp::Cancel {
            job_id: "build-1".to_string(),
            signal_only: false,
        }),
        Action::Dispatch(crate::wm::dispatch::DispatchOp::Spawn(Box::new(
            crate::wm::dispatch::DispatchJobSpec::default_build("b1"),
        ))),
        Action::Dispatch(crate::wm::dispatch::DispatchOp::Batch(
            crate::wm::dispatch::DispatchBatchSpec {
                version: crate::wm::dispatch::DISPATCH_SPEC_VERSION,
                batch_id: None,
                best_effort: false,
                jobs: vec![crate::wm::dispatch::DispatchJobSpec::default_build("b1")],
            },
        )),
        Action::Hosts(crate::hosts::HostsOp::List),
        Action::Hosts(crate::hosts::HostsOp::Result("00ff".into())),
        Action::Hosts(crate::hosts::HostsOp::Call { name: "@gpu".into(), method: "a.b".into(), params: "{}".into(), async_call: true }),
        Action::AgentsHud(crate::wm::agents_hud_cmd::HudOp::Toggle),
        Action::AgentsReplay(crate::wm::agents_hud_cmd::ReplayOp::Open(1)),
        Action::AgentsWatchdog(crate::wm::agents_hud_cmd::WatchdogOp::Status),
        Action::ToolRegistry(crate::wm::tool_registry::op::ToolRegistryOp::List),
        Action::Director(crate::wm::director::op::DirectorOp::Toggle),
        Action::Director(crate::wm::director::op::DirectorOp::SetAdvice {
            target: ("local".into(), "main".into(), 1),
            prompt_hash: 1,
            proposals: Vec::new(),
        }),
        Action::Director(crate::wm::director::op::DirectorOp::ClearAdvice {
            target: ("local".into(), "main".into(), 1),
        }),
        Action::Director(crate::wm::director::op::DirectorOp::RequestAdvice { target: None }),
        Action::Director(crate::wm::director::op::DirectorOp::AcceptTopAdvice),
        Action::Director(crate::wm::director::op::DirectorOp::CopyTopAdviceToReply),
        Action::Director(crate::wm::director::op::DirectorOp::Learning(crate::wm::director::LearningOp::PolicyShow)),
        Action::Director(crate::wm::director::op::DirectorOp::Learning(crate::wm::director::LearningOp::AutoPause)),
        Action::Director(crate::wm::director::op::DirectorOp::Learning(crate::wm::director::LearningOp::AutoResume)),
        Action::Director(crate::wm::director::op::DirectorOp::Learning(crate::wm::director::LearningOp::AutoEvaluate)),
        Action::Director(crate::wm::director::op::DirectorOp::Learning(crate::wm::director::LearningOp::RulesList)),
        Action::Director(crate::wm::director::op::DirectorOp::Learning(crate::wm::director::LearningOp::RulesCandidates)),
        Action::Director(crate::wm::director::op::DirectorOp::Learning(crate::wm::director::LearningOp::History {
            auto_only: true,
            limit: 20,
        })),
        Action::Director(crate::wm::director::op::DirectorOp::Learning(crate::wm::director::LearningOp::RuleApprove {
            rule_id: "rule-demo".to_string(),
            decision: crate::config::director_auto::RuleDecision::Allow,
        })),
        Action::Director(crate::wm::director::op::DirectorOp::Learning(crate::wm::director::LearningOp::RuleReject {
            rule_id: "rule-demo".to_string(),
        })),
        Action::ScriptStudio(crate::wm::script_studio::ScriptStudioOp::Toggle),
        Action::Find(FindOp::Open {
            kind: FindKind::Agent,
            query: String::new(),
        }),
        Action::Find(FindOp::Open {
            kind: FindKind::Session,
            query: "x".to_string(),
        }),
        Action::Find(FindOp::Open {
            kind: FindKind::History,
            query: String::new(),
        }),
        Action::Find(FindOp::Open {
            kind: FindKind::Dir,
            query: String::new(),
        }),
        Action::Find(FindOp::SetKind(FindKind::Session)),
        Action::Find(FindOp::CycleKind(true)),
        Action::Find(FindOp::SetQuery("x".to_string())),
        Action::Find(FindOp::Push('a')),
        Action::Find(FindOp::Pop),
        Action::Find(FindOp::ClearQuery),
        Action::Find(FindOp::Move(1)),
        Action::Find(FindOp::Select(0)),
        Action::Find(FindOp::Activate),
        Action::Find(FindOp::Prefill),
        Action::Find(FindOp::Close),
        Action::SessionFind(crate::wm::session_find::SessionFindOp::Prefill),
        Action::SessionFind(crate::wm::session_find::SessionFindOp::Locate(Box::default())),
        Action::SessionFind(crate::wm::session_find::SessionFindOp::ClearSelection),
        Action::Semantic(crate::wm::semantic::SemOp::Resolve("build".to_string())),
        Action::Semantic(crate::wm::semantic::SemOp::Explain("build".to_string())),
        Action::Semantic(crate::wm::semantic::SemOp::Go("build".to_string())),
        Action::Semantic(crate::wm::semantic::SemOp::Alias { name: Some("build".to_string()), pane: None }),
        Action::Semantic(crate::wm::semantic::SemOp::Alias { name: None, pane: Some(2) }),
        Action::FontZoomIn,
        Action::FontZoomOut,
        Action::FontZoomReset,
        Action::FontSetSize(18),
        Action::PaneFontCommand("ibm3270 16pt".to_string()),
        Action::CanvasCommand("tek demo".to_string()),
        Action::PaneResize { dw: 4, dh: 0 },
        Action::PaneMove { dx: 4, dy: 0 },
        Action::WindowResetGeometry,
        Action::ArrangeGrid,
        Action::ForceQuit,
        Action::DetachClient,
        Action::ExitProtectionSet(ExitProtectionPolicy::Guard),
        Action::RespawnPaneInPlace,
        Action::ThemeCommand("list".to_string()),
        Action::WindowStyle("outline dashed".to_string()),
        Action::SessionTreeCommand("tree".to_string()),
        Action::SessionEnd { name: None, delete: false },
        Action::SessionOnEmpty(Some(crate::config::SessionOnEmpty::Keep)),
        Action::LayoutProfileCommand("list".to_string()),
        Action::McpCommand("status".to_string()),
        Action::FkeyModeCommand(None),
        Action::VisualStyleCommand(None),
        Action::AgentMail(crate::wm::agent_mail::AgentMailOp::List),
        Action::WindowManage(crate::wm::window_manage::WindowManageOp::List),
        Action::WindowManage(crate::wm::window_manage::WindowManageOp::Move {
            window_id: Some(1),
            from_session: Some("beta".to_string()),
            target_session: "gamma".to_string(),
            switch: false,
        }),
        Action::WindowManage(crate::wm::window_manage::WindowManageOp::Float { window_id: None, on: None }),
        Action::WindowManage(crate::wm::window_manage::WindowManageOp::Float { window_id: Some(2), on: Some(true) }),
        Action::WindowManage(crate::wm::window_manage::WindowManageOp::PopOut { window_id: None, on: None }),
        Action::WindowManage(crate::wm::window_manage::WindowManageOp::PopOut { window_id: Some(2), on: Some(true) }),
        Action::WindowManage(crate::wm::window_manage::WindowManageOp::Unfloat { window_id: None }),
        Action::WindowManage(crate::wm::window_manage::WindowManageOp::Undo),
        Action::SessionManage(crate::wm::window_manage::SessionManageOp::Undo),
        Action::DaemonSupervisor(DaemonSupervisorOp::List),
        Action::DaemonSupervisor(DaemonSupervisorOp::SessionTransfer {
            sessions: vec!["default".to_string()],
            all: false,
            to: "backup".to_string(),
            takeover: false,
            retire: false,
        }),
        Action::DaemonSupervisor(DaemonSupervisorOp::RestartLive { name: None }),
        Action::DaemonSupervisor(DaemonSupervisorOp::MigrateSessions {
            source: None,
            sessions: Vec::new(),
            keep_source: false,
        }),
        Action::Daemon(DaemonSupervisorOp::List),
        Action::Daemon(DaemonSupervisorOp::MigrateSessions {
            source: Some("main".to_string()),
            sessions: vec!["work".to_string()],
            keep_source: true,
        }),
        Action::Web(WebOp::Status),
        Action::Web(WebOp::OpenBrowser),
        Action::WebOpenExternal { url: None },
        Action::WebOpenExternal { url: Some("https://example.com".to_string()) },
        Action::OpenUrl { url: None, browser: None },
        Action::OpenUrl { url: Some("https://example.com".to_string()), browser: Some("firefox".to_string()) },
        Action::LinkMenu(crate::wm::link_menu::LinkMenuOp::Open { target: Some("https://example.com".to_string()), at: None }),
        Action::LinkMenu(crate::wm::link_menu::LinkMenuOp::Next),
        Action::LinkMenu(crate::wm::link_menu::LinkMenuOp::Prev),
        Action::LinkMenu(crate::wm::link_menu::LinkMenuOp::Pick(Some(1))),
        Action::LinkMenu(crate::wm::link_menu::LinkMenuOp::Pick(None)),
        Action::LinkMenu(crate::wm::link_menu::LinkMenuOp::Close),
        Action::LinkMenu(crate::wm::link_menu::LinkMenuOp::CopyTarget),
        Action::LinkMenu(crate::wm::link_menu::LinkMenuOp::CopyFound { target: crate::links::LinkTarget::Url("https://example.com".to_string()) }),
        open_path_sample(crate::links::OpenHow::Default),
        open_path_sample(crate::links::OpenHow::Editor),
        open_path_sample(crate::links::OpenHow::Pager),
        open_path_sample(crate::links::OpenHow::App),
        open_path_sample(crate::links::OpenHow::With),
        open_path_sample(crate::links::OpenHow::Reveal),
        open_path_sample(crate::links::OpenHow::NewPaneHere),
        open_path_sample(crate::links::OpenHow::Copy),
        open_path_sample(crate::links::OpenHow::Insert),
        Action::Web(WebOp::SetPort(9000)),
        Action::Web(WebOp::Stop),
        Action::Explorer(crate::action::ExplorerOp::List),
        Action::Explorer(crate::action::ExplorerOp::Open { external: true }),
        Action::Explorer(crate::action::ExplorerOp::Focus { session: "s".to_string(), window: Some(2) }),
        Action::Editor(crate::editor::EditorOp::Scratch { name: None }),
        Action::PromptPopup(crate::wm::prompt_popup::PromptPopupOp::Toggle),
        Action::DosRun { name: None, image: None, drive_c: None, backend: None },
        Action::DosSetup { yes: true, full: false, entries: vec![] },
        Action::DosDoctor,
        Action::DosRemove { all: false, yes: true },
        Action::DosStatus,
        Action::RestoreStatus,
        Action::RestoreNow(None),
        Action::RestoreAll,
        Action::RestorePause,
        Action::RestoreResume,
        Action::DosReset { args: vec!["--yes".into()] },
        Action::DosSnapshot { args: vec![] },
        Action::DosRestore { args: vec!["--tag".into(), "t".into(), "--yes".into()] },
        Action::WindowMode(WindowModeOp::Enter),
        Action::WindowMode(WindowModeOp::Exit),
        Action::WindowMode(WindowModeOp::Toggle),
        Action::WindowMode(WindowModeOp::Sub(WinSub::Resize)),
        Action::MenuOpen { category: None },
        Action::MenuOpen { category: Some(2) },
        Action::Keys(KeysOp::List),
        Action::Keys(KeysOp::Check),
        Action::Keys(KeysOp::Explain("Ctrl+X".to_string())),
        Action::Keys(KeysOp::Profile(None)),
        Action::Keys(KeysOp::Profile(Some("mac".to_string()))),
        Action::DrawerPreview(DrawerPreviewOp::On),
        Action::DrawerPreview(DrawerPreviewOp::Off),
        Action::DrawerPreview(DrawerPreviewOp::Toggle),
        Action::DrawerPreview(DrawerPreviewOp::Commit),
        Action::DrawerPreview(DrawerPreviewOp::AutoToggle),
        Action::DrawerPreview(DrawerPreviewOp::Row(0)),
        Action::DrawerPreview(DrawerPreviewOp::Pane(1)),
        Action::DrawerPreview(DrawerPreviewOp::Session("default".to_string())),
        Action::Voice(VoiceOp::Toggle),
        Action::Speech(SpeechOp::Stop),
        Action::Speech(SpeechOp::Status),
        Action::Speech(SpeechOp::Voices),
        Action::Speech(SpeechOp::Say {
            text: "hello world".to_string(),
            voice: None,
            speed_pct: None,
            pitch_hz: None,
            wav: None,
        }),
        Action::Browser(BrowserOp::Toggle),
        Action::Browser(BrowserOp::Window { url: None }),
        Action::Browser(BrowserOp::Open {
            url: "https://example.com".to_string(),
            pane_id: None,
        }),
        Action::Browser(BrowserOp::Back { pane_id: None }),
        Action::Browser(BrowserOp::Forward { pane_id: None }),
        Action::Browser(BrowserOp::Reload { pane_id: None }),
        Action::Browser(BrowserOp::Stop { pane_id: None }),
        Action::Browser(BrowserOp::FocusViewport {
            pane_id: None,
            focused: Some(true),
        }),
        Action::Browser(BrowserOp::Zoom {
            delta_pct: 10,
            pane_id: None,
        }),
        // Click and Scroll are tested against the recording engine in browser_pointer_actions_reach_engine.
        Action::Browser(BrowserOp::Close { pane_id: None }),
        Action::Video(VideoOp::Toggle),
        Action::Video(VideoOp::Open {
            source: "demo://smpte".to_string(),
            pane_id: None,
        }),
        Action::Video(VideoOp::Play { pane_id: None }),
        Action::Video(VideoOp::Pause { pane_id: None }),
        Action::Video(VideoOp::TogglePlayPause { pane_id: None }),
        Action::Video(VideoOp::SeekRelative {
            delta_ms: 5000,
            pane_id: None,
        }),
        Action::Video(VideoOp::SeekPercent {
            pct: 50,
            pane_id: None,
        }),
        Action::Video(VideoOp::SeekAbsolute {
            position_ms: 10000,
            pane_id: None,
        }),
        Action::Video(VideoOp::VolumeDelta {
            delta_pct: 5,
            pane_id: None,
        }),
        Action::Video(VideoOp::ToggleMute { pane_id: None }),
        Action::Video(VideoOp::ToggleLoop { pane_id: None }),
        Action::Video(VideoOp::SetSpeed {
            speed_x100: 100,
            pane_id: None,
        }),
        Action::Video(VideoOp::Close { pane_id: None }),
        Action::Quit,
        Action::QuitEnd,
    ];

    for action in &samples {
        assert_action_reachable(action);
    }

    // Also verify RPC wm.command lowers through WindowManager::apply(Action)
    let mut cp = AutomationControlPlane::new_headless(24, 80);
    let res = cp
        .dispatch_method(
            "wm.command",
            &JsonValue::obj([("command", JsonValue::String(":split v".to_string()))]),
        )
        .expect("wm.command split v");
    assert_eq!(res.get("pane_count").and_then(JsonValue::as_usize), Some(2));
}

#[test]
fn dual_leader_ctrl_b_and_ctrl_x_with_tmux_fallback_and_held_ctrl_chords_work() {
    let ctrl_b = KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL);
    let ctrl_x = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL);

    // Standalone (!inside_tmux): both Ctrl+B and Ctrl+X trigger leader mode
    assert!(is_leader_key_with_tmux(ctrl_b, "Ctrl+X", false));
    assert!(is_leader_key_with_tmux(ctrl_x, "Ctrl+X", false));

    // Inside outer tmux (inside_tmux == true): Ctrl+B passes through to outer tmux; Ctrl+X is Bilterm leader
    assert!(!is_leader_key_with_tmux(ctrl_b, "Ctrl+X", true));
    assert!(is_leader_key_with_tmux(ctrl_x, "Ctrl+X", true));

    let mut wm = WindowManager::new_headless(24, 80);
    // Ctrl+B % splits vertically (tmux chord parity)
    handle_wm_key_event(&mut wm, ctrl_b).unwrap();
    assert!(wm.is_leader_pending());
    handle_wm_key_event(
        &mut wm,
        KeyEvent::new(KeyCode::Char('%'), KeyModifiers::NONE),
    )
    .unwrap();
    assert_eq!(wm.pane_count(), 2);

    // Ctrl+B " splits horizontally (tmux chord parity)
    handle_wm_key_event(&mut wm, ctrl_b).unwrap();
    handle_wm_key_event(
        &mut wm,
        KeyEvent::new(KeyCode::Char('"'), KeyModifiers::NONE),
    )
    .unwrap();
    assert_eq!(wm.pane_count(), 3);

    // Held-Ctrl leader chords: Ctrl+X Ctrl+Z toggles zoom, Ctrl+B Ctrl+P / Ctrl+B Ctrl+N cycle deck
    handle_wm_key_event(&mut wm, ctrl_x).unwrap();
    handle_wm_key_event(
        &mut wm,
        KeyEvent::new(KeyCode::Char('z'), KeyModifiers::CONTROL),
    )
    .unwrap();
    assert!(wm.zoomed_pane().is_some());

    handle_wm_key_event(&mut wm, ctrl_b).unwrap();
    handle_wm_key_event(
        &mut wm,
        KeyEvent::new(KeyCode::Char('z'), KeyModifiers::CONTROL),
    )
    .unwrap();
    assert!(wm.zoomed_pane().is_none());

    let before = wm.active_pane_id();
    handle_wm_key_event(&mut wm, ctrl_b).unwrap();
    handle_wm_key_event(
        &mut wm,
        KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL),
    )
    .unwrap();
    assert_ne!(wm.active_pane_id(), before);
}

#[test]
fn asciinema_pty_wrapper_override_restores_floating_prompt_without_breaking_sudo_lock() {
    let mut wm = WindowManager::new_headless(24, 80);
    // Simulate asciinema rec / script PTY wrapper disabling ECHO on outer PTY without ALT_SCREEN or password prompt
    wm.active_pane_mut().line_discipline_mut().echo_enabled = false;
    assert_eq!(
        wm.active_pane().effective_routing_mode(),
        InputRoutingMode::RawPtyPassthrough
    );

    // Pressing Ctrl+X Ctrl+E (or F4 / F12) explicitly restores CommandPrompt over the asciinema wrapper
    handle_wm_key_event(
        &mut wm,
        KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL),
    )
    .unwrap();
    handle_wm_key_event(
        &mut wm,
        KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL),
    )
    .unwrap();
    assert!(wm.active_pane().is_prompt_visible());
    assert_eq!(
        wm.active_pane().effective_routing_mode(),
        InputRoutingMode::CommandPrompt
    );

    // When an actual [sudo] password prompt appears on the canvas while a command is running,
    // is_active_canvas_password_prompt() still enforces RawPtyPassthrough so secrets never leak!
    wm.active_pane_mut().prompt_mut().running_command = Some("sudo ls".to_string());
    wm.active_pane_mut()
        .process_pty_output(b"[sudo] password for user: ");
    assert_eq!(
        wm.active_pane().effective_routing_mode(),
        InputRoutingMode::RawPtyPassthrough
    );

    // Regression test (WSL `sudo apt install ...` from 3270 prompt after F4 mode cycle):
    // Even if the shell was at PromptStart (OSC 133;A) and force_command_prompt was true from F4,
    // submitting `sudo apt install htop` from the 3270 prompt and ticking refresh_line_discipline
    // before `[sudo] password for user: ` arrives must switch to RawPtyPassthrough and route
    // password keystrokes to the PTY instead of the 3270 prompt editor.
    let mut wsl_wm = WindowManager::new_headless(24, 80);
    wsl_wm
        .active_pane_mut()
        .process_pty_output(b"\x1b]133;A\x07bills@wsl:~$ ");
    // User cycles F4 back to Floating Prompt (setting force_command_prompt = true)
    for _ in 0..3 {
        handle_wm_key_event(
            &mut wsl_wm,
            KeyEvent::new(KeyCode::F(4), KeyModifiers::NONE),
        )
        .unwrap();
    }
    assert!(wsl_wm.active_pane().is_prompt_visible());

    for ch in "sudo apt install htop".chars() {
        handle_wm_key_event(
            &mut wsl_wm,
            KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE),
        )
        .unwrap();
    }
    handle_wm_key_event(
        &mut wsl_wm,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    )
    .unwrap();
    assert!(!wsl_wm.active_pane().prompt().force_command_prompt);

    // Simulate 16ms tick before sudo prints password prompt
    wsl_wm.active_pane_mut().refresh_line_discipline();
    assert_eq!(
        wsl_wm.active_pane().prompt().running_command.as_deref(),
        Some("sudo apt install htop")
    );

    // sudo prints password prompt on canvas
    wsl_wm
        .active_pane_mut()
        .process_pty_output(b"\r\n[sudo] password for bills: ");
    assert!(!wsl_wm.active_pane().is_prompt_visible());
    assert_eq!(
        wsl_wm.active_pane().effective_routing_mode(),
        InputRoutingMode::RawPtyPassthrough
    );

    for ch in "my_wsl_pw".chars() {
        handle_wm_key_event(
            &mut wsl_wm,
            KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE),
        )
        .unwrap();
    }
    assert_eq!(wsl_wm.active_pane().prompt().input, "");
}

#[test]
fn whole_workspace_asciicast_v2_recorder_captures_multi_pane_buffer_frames() {
    let mut wm = WindowManager::new_headless(24, 80);
    wm.apply(Action::SplitVertical).unwrap();
    wm.pane_mut(1)
        .unwrap()
        .process_pty_output(b"\r\n\r\n\r\n\r\nLEFT_PANE_3270\r\n");
    wm.pane_mut(2)
        .unwrap()
        .process_pty_output(b"\r\n\r\n\r\n\r\nRIGHT_PANE_BORLAND\r\n");

    let dir = tempfile::tempdir().expect("tempdir");
    let cast_path = dir.path().join("workspace-demo.cast");
    wm.apply(Action::RecordWorkspaceStart(Some(
        cast_path.to_string_lossy().into_owned(),
    )))
    .unwrap();
    assert!(wm.is_workspace_recording());

    let viewport = Rect::new(0, 0, 80, 24);
    let mut buf = Buffer::empty(viewport);
    WorkspaceWidget::new(&wm).render(viewport, &mut buf);
    assert!(wm.has_recorded_workspace_frames());

    wm.apply(Action::RecordStop).unwrap();
    assert!(!wm.is_workspace_recording());

    let content = std::fs::read_to_string(&cast_path).expect("read workspace .cast");
    let lines: Vec<&str> = content.lines().collect();
    assert!(lines.len() >= 2, "expected header + frame event");
    assert!(lines[0].contains("\"version\":2"));
    assert!(lines[0].contains("\"width\":80"));
    assert!(lines[0].contains("\"height\":24"));
    assert!(content.contains("LEFT_PANE_3270"));
    assert!(content.contains("RIGHT_PANE_BORLAND"));
}
