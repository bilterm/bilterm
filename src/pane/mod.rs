pub mod browser_canvas;
mod content_pane;
mod editor_hooks;
pub mod copy_motion;
pub mod copy_search;
mod host_info;
mod output_tap;
mod password_prompt;
mod traffic_tap;
pub mod transport;
pub mod canvas_scene;
pub mod capture;
pub mod completion;
pub mod exit_guard;
pub mod fuzzy_history;
pub mod highlight;
mod image_paste;
mod activity;
mod alias;
pub(crate) mod api_write;
mod mail_name;
#[cfg(unix)]
pub mod handover;
pub mod history_store;
pub mod modes;
mod prompt_api;
pub mod prompt_editor;
pub mod prompt_selection;
pub mod redact;
pub mod scroll;
pub mod typography;
pub mod video_canvas;

pub use browser_canvas::{BrowserCanvasState, BrowserOp};
pub use scroll::CwdSource;
pub use content_pane::WindowKind;
pub use canvas_scene::{
    CandlestickBar, CanvasRenderBackend, CanvasSubcellMode, DeclarativePlot, InteractiveImageView,
    PaneCanvasScene, PlotKind, Sprite2D, VectorPrimitive,
};
pub use exit_guard::{
    ExitGuardChoice, ExitGuardState, ExitProtectionPolicy, HeldExitedShellState, LinkBanner,
};
pub use activity::{IdSource, PaneActivity, SavedAgent};
pub use mail_name::PaneMailName;
pub use modes::{CanvasSearchState, CopyModeState, CopyOrigin, CopySelectionKind, HintsMode, HintsModeState};
pub use prompt_editor::{FloatingPromptState, PromptAnchor, PromptMode, PromptMouseDrag};
pub use transport::{PaneTransport, RemotePaneBridge};
pub use scroll::{PaneScrollMode, PaneScrollState};
pub use typography::{
    CanvasResolution, FontFamilyPreset, PaneFontOptions, probe_terminal_pixel_size,
    refresh_terminal_pixel_size,
};
pub use video_canvas::{VideoCanvasState, VideoOp, VideoPlaybackSnapshot};

use std::path::PathBuf;

use ratatui::layout::Rect;

use crate::error::Result;
use crate::pane::history_store::HistoryStore;
#[cfg(unix)]
use crate::pty::line_discipline::inspect_pty_fd;
use crate::pty::line_discipline::{InputRoutingMode, LineDisciplineState};
use crate::pty::{PtyConfig, PtyEvent, PtySession};
use crate::clipboard::{MAX_PENDING_CLIPBOARD_RECORDS, push_capped};
use crate::vt::VtParser;

/// Process-wide count of command submissions (every [`CompositePane::submit_command`] call that
/// passes the read-only guard). Monotonic, so a watcher can tell "something was submitted since I
/// last looked" without a per-pane scan; the host journal flushes on a change so a just-submitted
/// prompt draft is never left in the crash journal (ccecho).
static SUBMIT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Current value of the process-wide submit counter (see `SUBMIT_SEQ`).
pub fn submit_sequence() -> u64 {
    SUBMIT_SEQ.load(std::sync::atomic::Ordering::Relaxed)
}

/// Unique identifier for a `CompositePane`.
pub type PaneId = usize;

/// Delivery path chosen by [`CompositePane::inject_prompt`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptInjectionKind {
    /// Shell pane: submitted through the command prompt path.
    ShellPrompt,
    /// Raw TUI with DECSET 2004: `ESC[200~ text ESC[201~ CR`.
    RawBracketedPaste,
    /// Raw TUI without bracketed paste: text then CR.
    RawPlain,
}

impl PromptInjectionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ShellPrompt => "shell_prompt",
            Self::RawBracketedPaste => "raw_bracketed_paste",
            Self::RawPlain => "raw_plain",
        }
    }
}

/// A single composite terminal pane combining:
/// 1. Full-height `OutputCanvas` (`VtParser` + `PtySession`)
/// 2. Overlaid `FloatingCommandPrompt` (`FloatingPromptState`)
/// 3. Bottom 1-row Operator Information Area (`OiaStatusBar`)
pub struct CompositePane {
    id: PaneId,
    /// Process-unique spawn serial (`pane_key` generation; a reused `id` gets a new one).
    spawn_gen: u64,
    title: String,
    /// When true, user explicitly renamed this pane/window (`:window rename`, `:pane rename`, drawer Rename),
    /// so automatic shell OSC 0/2 `TitleChanged` sequences must not overwrite `title`.
    title_locked: bool,
    /// Agent-mailbox name carried with the pane (`crate::wm::pane_names`).
    mail_name: Option<PaneMailName>,
    /// User alias for semantic addressing (`:alias`); persisted with the layout.
    alias: Option<String>,
    /// Agent and foreground program (`crate::wm::pane_activity`).
    activity: PaneActivity,
    /// Conversation identity of the agent in this pane, cached by the checkpoint probe.
    agent_ident: activity::AgentIdentSlot,
    pub(crate) vt: VtParser,
    /// Local PTY / remote link bridge / nothing (`GUARD-02`).
    transport: PaneTransport,
    /// Lazily created payload traffic cell (tmux-mapped panes, events); see `traffic_tap.rs`.
    payload_traffic: std::sync::OnceLock<crate::traffic::TrafficTap>,
    prompt: FloatingPromptState,
    history_store: HistoryStore,
    line_discipline: LineDisciplineState,
    mouse_drag: Option<PromptMouseDrag>,
    /// Interactive scrollback search & match highlighting state (`VAL-02`).
    canvas_search: CanvasSearchState,
    /// Keyboard-driven Vi Copy Mode & rectangular block selection state (`VAL-04`).
    copy_mode: CopyModeState,
    /// Keyboard-driven QuickSelect 3270 Field Hints state (`ECO-01`).
    hints_mode: HintsModeState,
    /// Modern 2026/2027 retained vector, 2D sprite, declarative plotting & image scene-graph (`CANV-01`).
    pub(crate) canvas_scene: PaneCanvasScene,
    /// Per-pane / per-window selectable font family, size, scale, and style options (`FONT-02`).
    pub(crate) font_options: PaneFontOptions,
    /// Per-pane smooth kinetic scrolling & mainframe block/page-mode (`MORE...`/`HOLDING`) state (`SCRL-01..02`).
    pub(crate) scroll: PaneScrollState,
    /// Read-Only / Protected 3270 Field Lock (`:lock` / `Alt+L`, `ECO-04`).
    read_only: bool,
    /// Displays the Bilterm version badge (`vX.Y.Z`) in the 3270 OIA status bar (`:version [on|off]`).
    show_version_badge: bool,
    /// Optional remote SSH / `tmux -CC` destination badge (`🌐 SSH:<host>`, `v1.4.0`).
    remote_target: Option<String>,
    /// Shell executable running in this pane (`$SHELL`, `/bin/zsh`, `fish`, `pwsh`, `ssh`, etc.).
    pub(crate) shell_program: String,
    /// Arguments passed to the pane's shell executable.
    pub(crate) shell_args: Vec<String>,
    /// Tracked working directory (`cwd`) updated on spawn, session restore, `:session cwd`, and `cd` commands.
    pub(crate) tracked_cwd: Option<PathBuf>,
    /// Pending multi-line or escape-containing raw PTY paste awaiting user confirmation (`FND-01`).
    pending_unsafe_paste: Option<String>,
    /// Keeps a visible canvas password-prompt lock across `:clear` until real PTY output arrives.
    pub(super) cleared_canvas_password_lock: bool,
    /// Optional status feedback message displayed in the OIA bar (e.g. `:command` result or yank feedback).
    status_message: Option<String>,
    /// Last outbound `OSC 52` clipboard escape sequence emitted by `:yank` or child PTY passthrough.
    last_osc52_sequence: Option<String>,
    /// Last raw byte payload written to the underlying PTY (`write_to_pty`).
    last_pty_write: Vec<u8>,
    /// Count of PTY output batches fed to the VT (restore readiness probe).
    output_seq: u64,
    last_canvas_size: (u16, u16),
    /// Number of canvas resizes applied to the VT/PTY (SIGWINCH sources); read by Phase 70 no-resize tests.
    resize_events: u64,
    exited: bool,
    /// True when this pane hosts a DOS emulator (`:dos run`): keeps black/default backgrounds uniform.
    is_dos: bool,
    /// Inert stand-in that holds an empty session open (`:session on-empty keep`); not a window.
    pub(crate) empty_placeholder: bool,
    /// Hold-on-exit state when a final/root pane shell exits under `ExitProtectionPolicy::Guard` (`SAFE-01`).
    pub(crate) held_exited_shell: Option<HeldExitedShellState>,
    /// Commands submitted since the last registry tick (bounded by `PANE_OUTBOX_CAP`, Phase 50.1).
    captured: Vec<capture::CapturedCommand>,
    /// Secret-looking commands withheld from `captured` since the last drain (count only, D-U2).
    captured_masked: u32,
    /// Opt-in raw output mirror for web clients (`WEB-FE-01`); bounded by `OUTPUT_TAP_CAP`.
    output_tap: Option<Vec<u8>>,
    /// Link state banner drawn (independent of transport: orphaned/held panes keep theirs) on the pane's bottom row (Phase 51.1).
    link_banner: Option<LinkBanner>,
    /// Exit code of the PTY child once known (hold path).
    exit_code: Option<i32>,
    /// Intercepts `Ctrl+V` in `RawPtyPassthrough` / `ALT_SCREEN` to paste text unless media is on the clipboard (`CLIP-01`).
    smart_ctrl_v_paste: bool,
    /// `Some` while the window manager collects this pane's key commands to run them itself.
    window_commands: Option<Vec<crate::action::Action>>,
    /// Image paste delivery and budgets (`[clipboard.images]`).
    image_paste: crate::clipboard_image::ImagePasteSettings,
    /// Effective key bindings pushed by the owning workspace before each key (Phase 63); `legacy` standalone.
    keymap: crate::input::keyprofile::EffectiveKeymap,
    /// Pending clipboard/yank events waiting to be drained into `ClipboardRegistry`.
    pending_clipboard_records: Vec<(crate::clipboard::ClipboardSource, String)>,
    /// Pending media passthrough events waiting to be drained into `ClipboardRegistry`.
    pending_media_records: Vec<(String, usize)>,
    /// Live STT status badge rendered in the 3270 OIA status bar (`STT-02`, `STT-03`).
    stt_badge: Option<String>,
    /// Remote-origin status text (`⇄[R:host] ssh`), pushed by `WindowManager::sync_origin_badges`.
    origin_badge: Option<String>,
    /// Host-link summary (`SOS 2/3`: links up/total), pushed by `WindowManager::sync_origin_badges`.
    sos_badge: Option<String>,
    mouse_select_sticky: bool,
    toast_expires_at: Option<u64>,
    last_tick_ms: u64,
    last_click: Option<(u64, u16, u16, u8)>,
    pub(crate) browser_canvas: Option<browser_canvas::BrowserCanvasState>,
    pub(crate) video_canvas: Option<video_canvas::VideoCanvasState>,
    /// Built-in text editor window state (`EDIT-01`); `None` for terminal panes.
    pub(crate) editor: Option<crate::editor::EditorState>,
    /// Built as a browser window (`new_content`, BW1): no PTY, the browser canvas is the content.
    pub(crate) browser_window: bool,
}

impl CompositePane {
    fn new_base(
        id: PaneId,
        title: String,
        canvas_rows: u16,
        canvas_cols: u16,
        scrollback_lines: usize,
        pty: Option<PtySession>,
        history_store: HistoryStore,
    ) -> Self {
        let is_live = pty.is_some();
        let transport = pty.map_or(PaneTransport::None, |p| PaneTransport::Local(Box::new(p)));
        Self {
            id,
            spawn_gen: host_info::next_spawn_generation(),
            title,
            title_locked: false,
            mail_name: None,
            alias: None,
            activity: PaneActivity::default(),
            agent_ident: activity::AgentIdentSlot::default(),
            vt: VtParser::new(canvas_rows, canvas_cols, scrollback_lines),
            transport,
            payload_traffic: std::sync::OnceLock::new(),
            prompt: FloatingPromptState::default(),
            history_store,
            line_discipline: LineDisciplineState::default(),
            mouse_drag: None,
            canvas_search: CanvasSearchState::default(),
            copy_mode: CopyModeState::default(),
            hints_mode: HintsModeState::default(),
            canvas_scene: PaneCanvasScene::default(),
            font_options: PaneFontOptions::default(),
            scroll: PaneScrollState::default(),
            read_only: false,
            show_version_badge: is_live,
            remote_target: None,
            shell_program: PtyConfig::default().program,
            shell_args: Vec::new(),
            tracked_cwd: None,
            pending_unsafe_paste: None,
            cleared_canvas_password_lock: false,
            status_message: None,
            last_osc52_sequence: None,
            last_pty_write: Vec::new(),
            output_seq: 0,
            last_canvas_size: (canvas_rows, canvas_cols),
            resize_events: 0,
            exited: false,
            is_dos: false,
            empty_placeholder: false,
            held_exited_shell: None,
            captured: Vec::new(),
            captured_masked: 0,
            output_tap: None,
            link_banner: None,
            exit_code: None,
            smart_ctrl_v_paste: true,
            window_commands: None,
            image_paste: crate::clipboard_image::ImagePasteSettings::on(),
            keymap: crate::input::keyprofile::EffectiveKeymap::legacy_default(),
            pending_clipboard_records: Vec::new(),
            pending_media_records: Vec::new(),
            stt_badge: None,
            origin_badge: None,
            sos_badge: None,
            mouse_select_sticky: false,
            toast_expires_at: None,
            last_tick_ms: 0,
            last_click: None,
            browser_canvas: None,
            video_canvas: None,
            editor: None,
            browser_window: false,
        }
    }

    /// Creates a headless `CompositePane` (without spawning an OS process) for deterministic unit/snapshot testing.
    pub fn new_headless(id: PaneId, rows: u16, cols: u16) -> Self {
        let canvas_rows = rows.saturating_sub(1).max(1);
        let canvas_cols = cols.max(1);
        Self::new_base(
            id,
            format!("PANE #{id}"),
            canvas_rows,
            canvas_cols,
            2000,
            None,
            HistoryStore::new_headless(id),
        )
    }

    /// Spawns a live `CompositePane` backed by a `portable-pty` shell process.
    pub fn spawn(id: PaneId, mut pty_config: PtyConfig) -> Result<Self> {
        let canvas_rows = pty_config.rows.saturating_sub(1).max(1);
        let canvas_cols = pty_config.cols.max(1);
        pty_config.rows = canvas_rows;
        pty_config.cols = canvas_cols;
        crate::pty::inject_live_env(&mut pty_config.env, id);
        let shell_program = pty_config.program.clone();
        let shell_args = pty_config.args.clone();
        let tracked_cwd = pty_config.cwd.clone();
        let title = format!("{} [#{id}]", pty_config.program);
        let session = PtySession::spawn(pty_config)?;
        let mut pane = Self::new_base(
            id,
            title,
            canvas_rows,
            canvas_cols,
            crate::vt::scrollback::DEFAULT_INITIAL_LINES,
            Some(session),
            HistoryStore::new_live(id),
        );
        pane.shell_program = shell_program;
        pane.shell_args = shell_args;
        pane.tracked_cwd = tracked_cwd;
        pane.restore_persisted_history();
        Ok(pane)
    }

    /// Submits `cmd` to this pane: enforces the read-only guard, updates `running_command` and
    /// in-memory `prompt.history`, resets scrollback, records the command block in `VtParser`
    /// and `HistoryStore`, and writes `cmd + "\n"` to the PTY.
    pub fn submit_command(&mut self, cmd: &str) -> Result<()> {
        // Before anything is recorded: a refused command leaves no history.
        self.api_write_gate().map_err(crate::error::BiltermError::Pty)?;
        if self.read_only {
            self.status_message = Some(
                "🔒 PROTECTED: Pane is locked read-only (:lock off or Alt+L to unlock)"
                    .to_string(),
            );
            return Err(crate::error::BiltermError::Pty(format!(
                "pane #{} is locked read-only (🔒 PROT)",
                self.id
            )));
        }
        SUBMIT_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let cmd_str = cmd.to_string();
        // Decided before the PTY write: the prompt state belongs to the previous program.
        let decision = self.capture_decision(&cmd_str);
        if decision == capture::Decision::PasswordInput {
            // Password input is recorded nowhere (D-U2, P-04); it is only written to the PTY.
            self.vt.reset_scrollback();
            self.reset_page_anchor();
            let payload = self.build_submission_payload(&cmd_str);
            return self.write_to_pty(&payload);
        }
        let api_authored = crate::pane::api_write::is_typing()
            || self.prompt.is_api_typed()
            || self.prompt.is_known_api_history(&cmd_str);
        if !cmd_str.trim().is_empty() {
            if api_authored { self.prompt.note_api_history_text(&cmd_str); }
            if self.prompt.history.last() != Some(&cmd_str) {
                self.prompt.history.push(cmd_str.clone());
            }
            if !cmd_str.trim().starts_with(':') {
                self.track_submitted_command_state(&cmd_str);
                self.prompt.force_command_prompt = false;
                if cmd_str.trim() == "clear"
                    || self
                        .vt
                        .tektronix()
                        .labels
                        .iter()
                        .any(|l| l.text == "TEK 4014 STORAGE TUBE")
                {
                    self.vt.tektronix_mut().clear_all();
                    self.canvas_scene.clear();
                    self.canvas_scene.active = false;
                }
            }
        }
        self.vt.reset_scrollback();
        self.reset_page_anchor();
        self.vt.record_command_submission(cmd_str.clone());
        match decision {
            capture::Decision::Capture => self.record_captured(&cmd_str, api_authored),
            capture::Decision::Secret => self.note_masked(),
            _ => {
                let _ = self.history_store.record_command_with_author(&cmd_str, api_authored);
            }
        }
        let payload = self.build_submission_payload(&cmd_str);
        self.write_to_pty(&payload)
    }

    /// How [`Self::inject_prompt`] delivered text (`HERDR-03`).
    pub fn prompt_injection_kind(&self) -> PromptInjectionKind {
        let raw_tui = !self.line_discipline.canonical_mode
            && (self.line_discipline.has_foreground_subcommand()
                || self.vt.is_bracketed_paste()
                || self.vt.kitty_keyboard_flags() > 0);
        if raw_tui || self.vt.is_alternate_screen() {
            if self.vt.is_bracketed_paste() {
                PromptInjectionKind::RawBracketedPaste
            } else {
                PromptInjectionKind::RawPlain
            }
        } else {
            PromptInjectionKind::ShellPrompt
        }
    }

    /// Smart prompt injection for an agent pane: a shell `FloatingPrompt` pane submits through
    /// [`Self::submit_command`] (history, blocks, newline); a raw TUI (`claude`, `agy`) receives the
    /// text as a bracketed paste when it enabled DECSET 2004, else as plain text, followed by CR.
    pub fn inject_prompt(&mut self, text: &str) -> Result<PromptInjectionKind> {
        let kind = self.prompt_injection_kind();
        match kind {
            PromptInjectionKind::ShellPrompt => self.submit_command(text)?,
            PromptInjectionKind::RawBracketedPaste | PromptInjectionKind::RawPlain => {
                if self.read_only {
                    return Err(crate::error::BiltermError::Pty(format!(
                        "pane #{} is locked read-only (PROT)",
                        self.id
                    )));
                }
                let clean = text.replace("\x1b[201~", "");
                let mut bytes = Vec::with_capacity(clean.len() + 14);
                if kind == PromptInjectionKind::RawBracketedPaste {
                    bytes.extend_from_slice(b"\x1b[200~");
                    bytes.extend_from_slice(clean.as_bytes());
                    bytes.extend_from_slice(b"\x1b[201~");
                } else {
                    bytes.extend_from_slice(clean.replace("\r\n", "\r").replace('\n', "\r").as_bytes());
                }
                bytes.push(b'\r');
                self.write_to_pty(&bytes)?;
            }
        }
        Ok(kind)
    }

    fn build_submission_payload(&self, cmd_str: &str) -> Vec<u8> {
        let non_canonical_tui = !self.line_discipline.canonical_mode
            && (self.line_discipline.has_foreground_subcommand()
                || self.vt.is_bracketed_paste()
                || self.vt.kitty_keyboard_flags() > 0);
        if non_canonical_tui {
            if self.vt.is_bracketed_paste() && !cmd_str.is_empty() {
                let clean = cmd_str.replace("\x1b[201~", "");
                let mut bytes = Vec::with_capacity(clean.len() + 14);
                bytes.extend_from_slice(b"\x1b[200~");
                bytes.extend_from_slice(clean.as_bytes());
                bytes.extend_from_slice(b"\x1b[201~\r");
                return bytes;
            }
            let mut bytes = cmd_str.replace("\r\n", "\r").replace('\n', "\r").into_bytes();
            bytes.push(b'\r');
            return bytes;
        }
        #[cfg(windows)]
        {
            let mut bytes = cmd_str.replace("\r\n", "\r").replace('\n', "\r").into_bytes();
            bytes.push(b'\r');
            bytes
        }
        #[cfg(not(windows))]
        {
            let mut bytes = cmd_str.as_bytes().to_vec();
            bytes.push(b'\n');
            bytes
        }
    }

    /// Takes the current text from `prompt` and submits it via [`Self::submit_command`].
    pub fn submit_prompt(&mut self) -> Result<String> {
        if self.read_only {
            self.status_message = Some(
                "🔒 PROTECTED: Pane is locked read-only (:lock off or Alt+L to unlock)"
                    .to_string(),
            );
            return Err(crate::error::BiltermError::Pty(format!(
                "pane #{} is locked read-only (🔒 PROT)",
                self.id
            )));
        }
        let submitted = self.prompt.take_submission();
        self.submit_command(&submitted)?;
        Ok(submitted)
    }

    /// Computes the `OutputCanvas` rectangle.
    ///
    /// - In floating modes (`Top`, `Bottom`, `Floating`) or when the prompt is hidden (`ALT_SCREEN` / `!ECHO`),
    ///   occupies `100%` of pane height minus 1 row for the OIA status bar.
    /// - In non-overlapping split modes (`SplitTop`, `SplitBottom`) while the prompt is visible,
    ///   occupies the dedicated remaining height so there is zero overlap with `prompt_rect`.
    pub fn canvas_rect(&self, pane_area: Rect) -> Rect {
        let usable_h = pane_area.height.saturating_sub(1).max(1);
        if self.is_prompt_visible() && self.prompt.anchor.is_split() && usable_h >= 4 {
            let prompt_h = self
                .prompt
                .effective_height(usable_h.saturating_sub(1))
                .min(usable_h.saturating_sub(1));
            let canvas_h = usable_h.saturating_sub(prompt_h).max(1);
            match self.prompt.anchor {
                PromptAnchor::SplitTop => Rect {
                    x: pane_area.x,
                    y: pane_area.y + prompt_h,
                    width: pane_area.width,
                    height: canvas_h,
                },
                PromptAnchor::SplitBottom => Rect {
                    x: pane_area.x,
                    y: pane_area.y,
                    width: pane_area.width,
                    height: canvas_h,
                },
                _ => unreachable!(),
            }
        } else {
            Rect {
                x: pane_area.x,
                y: pane_area.y,
                width: pane_area.width,
                height: usable_h,
            }
        }
    }

    /// Computes the bottom 1-row Operator Information Area (OIA) status bar rectangle.
    pub fn status_bar_rect(&self, pane_area: Rect) -> Rect {
        let y = pane_area.y + pane_area.height.saturating_sub(1);
        Rect {
            x: pane_area.x,
            y,
            width: pane_area.width,
            height: 1.min(pane_area.height),
        }
    }

    /// Computes the rectangle of the command prompt (either overlaid in floating modes or
    /// partitioned with zero overlap in `SplitTop` / `SplitBottom` modes).
    pub fn prompt_rect(&self, pane_area: Rect) -> Rect {
        let usable_h = pane_area.height.saturating_sub(1).max(1);
        if self.prompt.anchor.is_split() && usable_h >= 4 {
            let prompt_h = self
                .prompt
                .effective_height(usable_h.saturating_sub(1))
                .min(usable_h.saturating_sub(1));
            let canvas_h = usable_h.saturating_sub(prompt_h).max(1);
            let y = match self.prompt.anchor {
                PromptAnchor::SplitTop => pane_area.y,
                PromptAnchor::SplitBottom => pane_area.y + canvas_h,
                _ => pane_area.y,
            };
            return Rect {
                x: pane_area.x,
                y,
                width: pane_area.width.max(1),
                height: prompt_h,
            };
        }

        let canvas = self.canvas_rect(pane_area);
        let height = self.prompt.effective_height(canvas.height);
        let max_y_offset = canvas.height.saturating_sub(height);
        let y_offset = match self.prompt.anchor {
            PromptAnchor::Top | PromptAnchor::SplitTop => 0,
            PromptAnchor::Bottom | PromptAnchor::SplitBottom => max_y_offset,
            PromptAnchor::Floating { y_offset } => y_offset.min(max_y_offset),
        };
        let default_margin_x = if canvas.width > 6 { 1 } else { 0 };
        let default_w = canvas.width.saturating_sub(default_margin_x * 2).max(1);
        let width = self
            .prompt
            .width_cols
            .map(|w| w.clamp(16.min(canvas.width), canvas.width.max(1)))
            .unwrap_or(default_w);
        let max_x_off = canvas.width.saturating_sub(width);
        let x_off = self
            .prompt
            .x_offset
            .map(|x| x.min(max_x_off))
            .unwrap_or_else(|| default_margin_x.min(max_x_off));
        let mut y = canvas.y + y_offset;
        // Keep the 1-row browser nav bar visible beneath a Top-anchored prompt.
        if self.browser_canvas.is_some()
            && matches!(self.prompt.anchor, PromptAnchor::Top)
            && canvas.height > height
        {
            y = canvas.y + 1;
        }
        if self.copy_mode.active {
            let cr = canvas.y + self.copy_mode.cursor_row;
            if cr >= y && cr < y + height {
                y = if y <= canvas.y + canvas.height / 2 {
                    canvas.y + max_y_offset
                } else {
                    canvas.y
                };
            }
        }
        Rect {
            x: canvas.x + x_off,
            y,
            width,
            height,
        }
    }

    /// Resizes the pane's outer viewport.
    ///
    /// Crucial `PANE-01` invariant: Only resizes the underlying `VtParser` and `PtySession`
    /// (`SIGWINCH`) if the `OutputCanvas` `(rows, cols)` actually changed. Moving, pinning,
    /// resizing, or hiding the `FloatingCommandPrompt` never triggers `SIGWINCH`.
    pub fn resize_viewport(&mut self, pane_area: Rect) -> Result<bool> {
        let canvas = self.canvas_rect(pane_area);
        let new_size = (canvas.height.max(1), canvas.width.max(1));
        if new_size == self.last_canvas_size {
            return Ok(false);
        }
        self.last_canvas_size = new_size;
        self.resize_events += 1;
        self.vt.set_size(new_size.0, new_size.1);
        self.sync_browser_viewport();
        self.paint_editor();
        self.transport.resize(new_size.0, new_size.1)
    }

    /// Canvas resizes applied so far (each may deliver `SIGWINCH`).
    pub fn resize_events(&self) -> u64 {
        self.resize_events
    }

    /// Changes the prompt's anchor (`Top`, `Bottom`, `Floating`, `SplitTop`, or `SplitBottom`)
    /// and ensures the command prompt is visible (exiting Regular Terminal mode if active).
    pub fn set_prompt_anchor(&mut self, anchor: PromptAnchor) {
        self.prompt.manual_raw_override = false;
        self.prompt.force_command_prompt = true;
        self.prompt.anchor = anchor;
    }

    /// Toggles the command prompt between floating mode and non-overlapping fixed/split mode (`Alt+S` / `:prompt split`).
    pub fn toggle_split_prompt(&mut self) {
        self.prompt.manual_raw_override = false;
        self.prompt.force_command_prompt = true;
        self.prompt.anchor = match self.prompt.anchor {
            PromptAnchor::Top | PromptAnchor::Floating { .. } => PromptAnchor::SplitTop,
            PromptAnchor::Bottom => PromptAnchor::SplitBottom,
            PromptAnchor::SplitTop => PromptAnchor::Top,
            PromptAnchor::SplitBottom => PromptAnchor::Bottom,
        };
    }

    /// Returns the active high-level `PromptMode` (`Floating`, `Fixed`, or `RegularTerminal`).
    pub fn prompt_mode(&self) -> PromptMode {
        if self.prompt.manual_raw_override
            || (!self.vt.is_alternate_screen()
                && self.effective_routing_mode() == InputRoutingMode::RawPtyPassthrough)
        {
            PromptMode::RegularTerminal
        } else if self.prompt.anchor.is_split() {
            PromptMode::Fixed
        } else {
            PromptMode::Floating
        }
    }

    /// Explicitly switches the pane to `Floating` prompt, `Fixed` (docked/split) prompt, or `RegularTerminal` mode.
    pub fn set_prompt_mode(&mut self, mode: PromptMode) {
        match mode {
            PromptMode::Floating => {
                self.prompt.manual_raw_override = false;
                self.prompt.force_command_prompt = true;
                if self.prompt.anchor.is_split() {
                    self.prompt.anchor = match self.prompt.anchor {
                        PromptAnchor::SplitBottom => PromptAnchor::Bottom,
                        _ => PromptAnchor::Top,
                    };
                }
                self.status_message = Some(
                    "MODE: FLOATING PROMPT — overlays terminal canvas (F4/Alt+E to cycle, F12 for Regular Terminal)"
                        .to_string(),
                );
            }
            PromptMode::Fixed => {
                self.prompt.manual_raw_override = false;
                self.prompt.force_command_prompt = true;
                if !self.prompt.anchor.is_split() {
                    self.prompt.anchor = match self.prompt.anchor {
                        PromptAnchor::Bottom => PromptAnchor::SplitBottom,
                        _ => PromptAnchor::SplitTop,
                    };
                }
                self.status_message = Some(
                    "MODE: FIXED (DOCKED) PROMPT — zero overlap with terminal output (F4/Alt+E to cycle)"
                        .to_string(),
                );
            }
            PromptMode::RegularTerminal => {
                self.prompt.manual_raw_override = true;
                self.prompt.force_command_prompt = false;
                self.status_message = Some(
                    "MODE: REGULAR TERMINAL — direct shell input (press F4, Alt+E, or F12/Ctrl+G to restore Command Prompt)"
                        .to_string(),
                );
            }
        }
    }

    /// Cycles through the 3 terminal modes: `Floating Prompt` -> `Fixed Prompt` -> `Regular Terminal` -> `Floating Prompt` (`F4` / `Alt+E` / `:mode`).
    pub fn cycle_prompt_mode(&mut self) -> PromptMode {
        let next = match self.prompt_mode() {
            PromptMode::Floating => PromptMode::Fixed,
            PromptMode::Fixed => PromptMode::RegularTerminal,
            PromptMode::RegularTerminal => PromptMode::Floating,
        };
        self.set_prompt_mode(next);
        next
    }

    /// Sets the base height (`3..=12` rows) of the floating command prompt without resizing the PTY (`PANE-03`).
    pub fn set_prompt_height(&mut self, rows: u16) {
        self.prompt.height = rows.clamp(3, 12);
    }

    /// Adjusts the base height of the floating command prompt by `delta_rows` (`Alt+Plus` / `Alt+Minus`).
    pub fn resize_prompt_height(&mut self, delta_rows: i16) {
        let next = (i32::from(self.prompt.height) + i32::from(delta_rows)).clamp(3, 12) as u16;
        self.prompt.height = next;
    }

    /// Sets the custom width in columns (`Some(cols)` or `None` for full-width) of the floating command prompt.
    pub fn set_prompt_width(&mut self, cols: Option<u16>) {
        let max_w = self.vt.size().1.max(16);
        self.prompt.width_cols = cols.map(|c| c.clamp(16, max_w));
    }

    /// Adjusts the floating command prompt width by `delta_cols` (`Alt+[` / `Alt+]`).
    pub fn resize_prompt_width(&mut self, delta_cols: i16) {
        let canvas_w = self.vt.size().1.max(16);
        let default_w = canvas_w.saturating_sub(2).max(16);
        let current = self.prompt.width_cols.unwrap_or(default_w);
        let next = (i32::from(current) + i32::from(delta_cols)).clamp(16, i32::from(canvas_w)) as u16;
        self.prompt.width_cols = Some(next);
    }

    /// Moves the floating prompt vertically by `delta_rows` (switching to `PromptAnchor::Floating`).
    pub fn move_prompt_vertical(&mut self, delta_rows: i16, pane_height: u16) {
        let canvas_h = pane_height.saturating_sub(1).max(1);
        let eff_h = self.prompt.effective_height(canvas_h);
        let max_y = canvas_h.saturating_sub(eff_h);
        let current_y = match self.prompt.anchor {
            PromptAnchor::Top | PromptAnchor::SplitTop => 0,
            PromptAnchor::Bottom | PromptAnchor::SplitBottom => max_y,
            PromptAnchor::Floating { y_offset } => y_offset.min(max_y),
        };
        let next_y = (i32::from(current_y) + i32::from(delta_rows)).clamp(0, i32::from(max_y)) as u16;
        self.prompt.anchor = PromptAnchor::Floating { y_offset: next_y };
    }

    /// Toggles manual Raw PTY passthrough (`Ctrl+G` / `F12`).
    pub fn toggle_manual_raw_override(&mut self) {
        if !self.prompt.manual_raw_override
            && !self.vt.is_alternate_screen()
            && self.effective_routing_mode() == InputRoutingMode::RawPtyPassthrough
        {
            self.prompt.force_command_prompt = true;
        } else {
            self.prompt.manual_raw_override = !self.prompt.manual_raw_override;
            self.prompt.force_command_prompt = !self.prompt.manual_raw_override;
        }
    }

    /// Refreshes three-signal line-discipline telemetry (`OSC 133` + `tcgetpgrp` + `termios !ECHO`).
    pub fn refresh_line_discipline(&mut self) {
        let osc = self.vt.osc133_phase();
        let osc_finished = matches!(
            osc,
            Some(crate::vt::Osc133Phase::CommandFinished(_) | crate::vt::Osc133Phase::PromptStart)
        );
        #[cfg(unix)]
        if let Some(pty) = self.transport.local_pty()
            && let Some(fd) = pty.master_raw_fd()
        {
            let prev_sub = self.line_discipline.has_foreground_subcommand();
            self.line_discipline = inspect_pty_fd(fd, pty.child_pid(), osc);
            if !self.vt.shell_reports_osc133() {
                self.line_discipline.settle_unreported_command();
            }
            if (prev_sub && !self.line_discipline.has_foreground_subcommand()) || osc_finished {
                self.prompt.running_command = None;
            }
            // Fallback defense-in-depth: if the cursor line on the OutputCanvas is a password/passphrase
            // prompt (even if a subshell/WSL/use_pty didn't change outer pgrp or ECHO), enforce !ECHO lock.
            if self.canvas_cursor_line_looks_like_password_prompt() {
                self.line_discipline.echo_enabled = false;
                self.line_discipline.canonical_mode = true;
            }
            return;
        }
        self.line_discipline.osc133_executing =
            matches!(osc, Some(crate::vt::Osc133Phase::CommandExecuted));
        if osc_finished {
            self.prompt.running_command = None;
        }
        if (self.transport.is_local() || self.prompt.running_command.is_some())
            && self.canvas_cursor_line_looks_like_password_prompt()
        {
            self.line_discipline.echo_enabled = false;
            self.line_discipline.canonical_mode = true;
        } else if self.transport.is_local() {
            self.line_discipline.echo_enabled = true;
        }
    }

    /// Determines the active keyboard routing mode (`PTY-02`, `PTY-03`, `REC-02`).
    pub fn effective_routing_mode(&self) -> InputRoutingMode {
        if self.vt.is_alternate_screen()
            || self.prompt.manual_raw_override
            || self.is_active_canvas_password_prompt()
            || (self.line_discipline.is_password_prompt() && !self.prompt.force_command_prompt)
        {
            InputRoutingMode::RawPtyPassthrough
        } else {
            InputRoutingMode::CommandPrompt
        }
    }

    /// Returns `true` when the `FloatingCommandPrompt` overlay should be rendered over the `OutputCanvas`.
    ///
    /// Automatically hides during `DECSET 47/1047/1049` alternate screen (`vim`, `htop`, `less`),
    /// `!ECHO` password prompts (`sudo`, `ssh`), foreground sub-REPLs, or manual raw override.
    pub fn is_prompt_visible(&self) -> bool {
        self.effective_routing_mode() == InputRoutingMode::CommandPrompt && !self.content_focused()
    }

    /// Resolves the live working directory (`OSC 7`, `/proc/<pid>/cwd`, `tracked_cwd`, then `current_dir()`).
    pub fn resolve_cwd(&self) -> PathBuf {
        self.resolve_pane_cwd()
    }

    /// Resolves the live working directory together with its source (`QT2`).
    pub fn resolve_cwd_with_source(&self) -> (PathBuf, CwdSource) {
        self.resolve_pane_cwd_with_source()
    }

    /// Triggers or cycles `Tab` / `Shift+Tab` completion inside the floating prompt using the pane's live `cwd`.
    pub fn complete_prompt_tab(&mut self, reverse: bool) -> bool {
        let cwd = self.resolve_cwd();
        self.prompt.complete_tab(&cwd, reverse)
    }

    /// Feeds raw PTY output bytes into the pane's `VtParser` and updates line-discipline state.
    pub fn process_pty_output(&mut self, bytes: &[u8]) {
        self.cleared_canvas_password_lock = false;
        self.output_seq = self.output_seq.wrapping_add(1);
        self.observe_ingest(bytes);
        self.mirror_output_tap(bytes);
        self.vt.process(bytes);
        self.drain_osc52_decoded();
        self.vt
            .drain_canvas_osc(|tek, seq| self.canvas_scene.scan_osc_canvas_sequences(tek, seq));
        if !self.title_locked
            && let Some(wt) = self.vt.window_title()
        {
            self.title = format!("{wt} [#{}]", self.id);
        }
        if let Some(pty) = self.transport.local_pty() {
            for resp in self.vt.take_query_responses() {
                crate::pane::transport::send_query_reply(pty, &resp);
            }
        }
        self.sync_page_hold_after_output();
        self.refresh_line_discipline();
    }

    /// Drains pending events from the live `PtySession` with a bounded per-frame budget so
    /// high-throughput streams (`tail -f /dev/random`, `yes`) never starve the UI loop.
    pub fn poll_pty_events(&mut self) -> bool {
        let events = if let Some(pty) = self.transport.local_pty_mut() {
            pty.drain_with_status(self.remote_target.is_some())
        } else {
            Vec::new()
        };
        self.ingest_pty_events(events)
    }

    /// Feeds a batch of drained `PtyEvent`s into the VT state machine in order.
    pub fn ingest_pty_events(&mut self, events: Vec<PtyEvent>) -> bool {
        let mut coalesced = Vec::new();
        let mut exited_now = false;
        for ev in events {
            match ev {
                PtyEvent::Output(bytes) => {
                    coalesced.extend_from_slice(&bytes);
                }
                PtyEvent::Exited(code_opt) => {
                    self.exited = true;
                    exited_now = true;
                    if let Some(c) = code_opt {
                        self.exit_code = Some(c as i32);
                    }
                }
            }
        }
        if !coalesced.is_empty() {
            // Every byte must reach the parser in order: truncating the stream splits escape
            // sequences and loses mode changes (DECSET 1049/2004, OSC 133). Per-frame work is
            // already bounded by `PtySession::drain_events` plus the bounded reader channel.
            self.process_pty_output(&coalesced);
            return true;
        }
        exited_now
    }

    /// The key bindings this pane routes with (`legacy` until its workspace pushes the active profile).
    pub fn keymap(&self) -> &crate::input::keyprofile::EffectiveKeymap {
        &self.keymap
    }

    pub(crate) fn collect_commands(&mut self, on: bool) {
        self.window_commands = on.then(Vec::new);
    }

    /// Keeps `cmd` for the window manager while it is collecting; else gives it back to run here.
    pub(crate) fn hand_over_command(&mut self, cmd: crate::action::Action) -> Option<crate::action::Action> {
        match self.window_commands.as_mut() {
            Some(kept) => {
                kept.push(cmd);
                None
            }
            None => Some(cmd),
        }
    }

    pub(crate) fn take_commands(&mut self) -> Vec<crate::action::Action> {
        self.window_commands.take().unwrap_or_default()
    }

    pub fn set_keymap(&mut self, keymap: crate::input::keyprofile::EffectiveKeymap) {
        self.keymap = keymap;
    }

    pub fn record_clipboard_event(
        &mut self,
        source: crate::clipboard::ClipboardSource,
        text: impl Into<String>,
    ) {
        let text = text.into();
        if !text.is_empty() {
            self.count_event(text.len());
            push_capped(&mut self.pending_clipboard_records, (source, text), MAX_PENDING_CLIPBOARD_RECORDS);
        }
    }

    pub fn record_media_passthrough(&mut self, mime: impl Into<String>, bytes_len: usize) {
        self.count_event(bytes_len);
        push_capped(&mut self.pending_media_records, (mime.into(), bytes_len), MAX_PENDING_CLIPBOARD_RECORDS);
    }

    pub fn take_pending_clipboard_records(
        &mut self,
    ) -> Vec<(crate::clipboard::ClipboardSource, String)> {
        std::mem::take(&mut self.pending_clipboard_records)
    }

    pub fn take_pending_media_records(&mut self) -> Vec<(String, usize)> {
        std::mem::take(&mut self.pending_media_records)
    }

    fn drain_osc52_decoded(&mut self) {
        for decoded in self.vt.take_osc52_decoded() {
            self.count_event(decoded.len());
            crate::clipboard::set_system_clipboard(&decoded);
            self.prompt.push_yank_entry(&decoded);
            let _ = self.history_store.record_clipboard_entry(&decoded);
            push_capped(
                &mut self.pending_clipboard_records,
                (crate::clipboard::ClipboardSource::Osc52, decoded),
                MAX_PENDING_CLIPBOARD_RECORDS,
            );
        }
    }

    /// Returns the most recent byte payload passed to [`Self::write_to_pty`].
    pub fn last_pty_write(&self) -> &[u8] {
        &self.last_pty_write
    }

    pub fn has_exited(&self) -> bool {
        self.exited
    }

    /// Returns the active hold-on-exit banner state if this pane's shell exited under `ExitProtectionPolicy::Guard` (`SAFE-01`).
    pub fn held_exited_shell(&self) -> Option<&HeldExitedShellState> {
        self.held_exited_shell.as_ref()
    }

    /// Transitions this pane into hold-on-exit mode (`🔒 [SHELL EXITED ...]`) instead of closing it (`SAFE-01`).
    pub fn hold_exited_shell(&mut self, exit_code: Option<i32>) {
        // Drop live PTY handle so the background `bilterm-pty-reaper` reaps it non-blockingly.
        let mut held = HeldExitedShellState::new(exit_code);
        held.had_pty = self.transport.is_local();
        self.transport.drop_local();
        self.exited = false;
        self.status_message = Some(held.banner_message.clone());
        self.held_exited_shell = Some(held);
    }

    /// Resets stale `TerminalBackend` state (`DECSET 1049`, `BlockPage` `MORE...` anchor, line discipline)
    /// and respawns or resets the shell inside this pane (`SAFE-01`).
    pub fn respawn_shell_in_place(&mut self) -> Result<()> {
        let had_pty = self.held_exited_shell.take().is_some_and(|h| h.had_pty);
        self.exited = false;
        // Leave alternate screen & reset scrollback/page anchor so stale TUI/page-hold state never leaks.
        self.process_pty_output(b"\x1b[?1049l\r\n[SHELL RESPAWNED]\r\n");
        self.line_discipline = LineDisciplineState::default();
        let _ = self.prompt.take_submission();
        self.reset_page_anchor();
        if had_pty || !self.is_headless() {
            let (rows, cols) = self.vt.size();
            let mut pty_cfg = PtyConfig {
                rows: rows.max(1),
                cols: cols.max(1),
                program: self.shell_program.clone(),
                args: self.shell_args.clone(),
                cwd: Some(self.resolve_cwd()),
                ..PtyConfig::default()
            };
            crate::pty::inject_live_env(&mut pty_cfg.env, self.id);
            self.transport = PaneTransport::Local(Box::new(PtySession::spawn(pty_cfg)?));
        }
        self.status_message = Some("Shell respawned cleanly".to_string());
        Ok(())
    }

    /// Turns the remote-input tap on or off; turning it off drops buffered bytes (Phase 51.1).
    pub fn set_remote_input_tap(&mut self, on: bool) {
        if on {
            self.transport.link_remote();
        } else {
            self.transport.unlink_remote();
        }
    }

    /// `true` while typed bytes are mirrored to the tmux link.
    pub fn remote_input_tap(&self) -> bool {
        self.transport.is_remote()
    }

    /// Drains the bytes mirrored since the last call (the input pump, plan 51.1-13).
    pub fn take_remote_input(&mut self) -> Vec<u8> {
        self.transport.remote_bridge_mut().map(RemotePaneBridge::take_input).unwrap_or_default()
    }

    /// The pane's byte transport (`GUARD-02`).
    pub fn transport(&self) -> &PaneTransport {
        &self.transport
    }

    /// Returns the exit code of the child process once known.
    pub fn exit_code(&self) -> Option<i32> {
        self.exit_code
    }

    /// Sets or clears the link banner drawn on the pane's bottom row.
    pub fn set_link_banner(&mut self, b: Option<LinkBanner>) {
        self.link_banner = b.map(|banner| LinkBanner {
            text: crate::vt::sanitize_display(&banner.text, 160),
            interactive: banner.interactive,
        });
    }

    pub fn link_banner(&self) -> Option<&LinkBanner> {
        self.link_banner.as_ref()
    }

    /// Forces raw PTY input so typed ssh passwords never reach the prompt, history or capture ring.
    pub fn set_link_raw_input(&mut self, on: bool) {
        self.prompt.manual_raw_override = on;
        self.prompt.force_command_prompt = !on;
    }

    /// Number of output batches this pane's VT has processed (changes whenever output arrives).
    pub fn output_seq(&self) -> u64 {
        self.output_seq
    }

    /// Visible screen text (plain, unsanitised) for pattern probes such as the restore breaker.
    pub fn screen_text(&self) -> String {
        self.vt.contents()
    }

    /// Last non-empty screen row, sanitised and at most 80 characters.
    pub fn last_output_line(&self) -> Option<String> {
        let contents = self.vt.contents();
        let line = contents.lines().rev().find(|l| !l.trim().is_empty())?;
        Some(crate::vt::sanitize_display(line.trim(), 80))
    }

    /// Holds a remote pane whose child exited, with a banner naming the code and reason.
    pub fn hold_remote_exit(&mut self, exit_code: Option<i32>, reason: Option<&str>) {
        let mut held = HeldExitedShellState::remote(exit_code, reason);
        held.had_pty = self.transport.is_local();
        self.transport.drop_local();
        self.exited = false;
        self.exit_code = exit_code;
        self.status_message = Some(held.banner_message.clone());
        self.held_exited_shell = Some(held);
    }

    /// Restores previously saved held-on-exit state (e.g. after a failed reconnect).
    pub fn restore_held_shell(&mut self, held: HeldExitedShellState) {
        self.status_message = Some(held.banner_message.clone());
        self.held_exited_shell = Some(held);
    }

    /// Returns `true` when this pane is headless (not backed by a live OS `PtySession`).
    pub fn is_headless(&self) -> bool {
        !self.transport.is_local()
    }

    /// Returns the live STT badge string if active or enabled on this pane.
    pub fn stt_badge(&self) -> Option<&str> {
        self.stt_badge.as_deref()
    }

    /// Sets the live STT badge string displayed on the OIA status bar.
    pub fn set_stt_badge(&mut self, badge: Option<String>) {
        self.stt_badge = badge;
    }

    /// Stages dictated speech text into the FloatingCommandPrompt without executing it.
    pub fn insert_dictated_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if !self.vt.is_alternate_screen() {
            self.prompt.force_command_prompt = true;
            self.prompt.manual_raw_override = false;
        }
        let current = self.prompt.text();
        if !current.is_empty() && !current.ends_with(' ') && !text.starts_with(' ') {
            self.prompt.insert_char(' ');
        }
        self.prompt.insert_str(text);
    }

    pub fn open_browser(&mut self, url: &str) {
        self.open_browser_canvas(url);
    }

    pub fn close_browser(&mut self) {
        self.browser_canvas = None;
    }

    pub fn open_video(&mut self, source: &str) {
        let (cols, rows) = self.vt.size();
        let width_px = cols.saturating_mul(10).max(320);
        let height_px = rows.saturating_mul(18).max(240);
        self.video_canvas = Some(video_canvas::VideoCanvasState::new(
            source, width_px, height_px,
        ));
    }

    pub fn close_video(&mut self) {
        self.video_canvas = None;
    }

    pub fn tick_media_canvases(&mut self, now_ms: u64) -> bool {
        let mut changed = false;
        if let Some(v) = self.video_canvas_mut()
            && v.tick(now_ms)
        {
            changed = true;
        }
        if let Some(b) = self.browser_canvas_mut()
            && b.poll_screencast_frame()
        {
            changed = true;
        }
        changed
    }
}

#[cfg(test)]
mod tests;
