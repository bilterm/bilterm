pub mod backend;
pub mod bounded;
pub mod codec;
mod cursor_shim;
pub mod derived;
pub mod detect;
pub mod url_detect;
mod framer;
pub mod ghostty_backend;
pub mod graphics;
mod link_hit;
pub mod osc8;
pub mod recording;
pub mod scan;
mod scan_osc_dcs;
pub mod scrollback;
pub mod snapshot;
pub mod tektronix;
pub mod worker;

pub use backend::*;
pub use codec::*;
pub use detect::*;
pub use graphics::*;
pub use osc8::Osc8Span;
pub use tektronix::{
    TEK_MAX_X, TEK_MAX_Y, TekAlphaLabel, TekLineStyle, TekMode, TekVectorSegment, TektronixState,
    encode_tek_10bit_point, encode_tek_12bit_point,
};

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::vt::scan::split_incomplete_utf8_tail;
pub use crate::vt::scrollback::PaneScrollMode;
pub use crate::vt::snapshot::{LineSizeAttr, scan_dec_line_size_escapes};
use crate::vt::snapshot::{
    CellColor, CellSnapshot, CursorShape, CursorSnapshot, GridSnapshot, RgbTriplet, RowSnapshot,
    UnderlineKind,
};

pub use crate::pty::line_discipline::Osc133Phase;

/// Recorded command block boundary in scrollback/screen history (`PANE-05`, `VAL-06`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandBlockRecord {
    pub index: usize,
    pub command: String,
    pub absolute_row: usize,
    pub exit_code: Option<i32>,
    pub duration_ms: Option<u64>,
}

/// ConEmu / Ghostty `OSC 9;4;<state>;<progress>` terminal progress indicator state (`BEL-02`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Osc9Progress {
    /// `OSC 9;4;1;<pct>` — Normal progress percentage (`0..=100`).
    Normal(u8),
    /// `OSC 9;4;2;<pct>` — Error progress state (`0..=100`).
    Error(u8),
    /// `OSC 9;4;3` — Indeterminate / pulsing progress indicator.
    Indeterminate,
    /// `OSC 9;4;4;<pct>` — Paused progress percentage (`0..=100`).
    Paused(u8),
}

/// Desktop / OIA notification emitted via `OSC 9;<msg>` or `OSC 777;notify;<title>;<body>` (`v0.7.0`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalNotification {
    pub title: String,
    pub body: String,
}

/// Mouse reporting tracking mode level for terminal child processes (`COPY-01`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MouseReportLevel {
    #[default]
    None,
    /// DECSET ?1000 - Press and release reporting.
    Press,
    /// DECSET ?1002 - Button-event (drag) reporting.
    Drag,
    /// DECSET ?1003 - Any-event (motion) reporting.
    Motion,
}

/// Virtual terminal state machine wrapping `vt100-ctt` with explicit `DECSET 47/1047/1049`
/// alternate screen tracking, `DECSET 2004` bracketed paste tracking, `DECSET 1007` alternate scroll,
/// `DECRPM` mode reporting, Kitty keyboard protocol stacks, `XTGETTCAP`/`DECRQSS`, `OSC 4/10/11/12`
/// color queries, `OSC 8` hyperlinks, `OSC 9;4` progress bars, `OSC 52` clipboard passthrough, and `OSC 133` command blocks.
pub struct VtParser {
    parser: vt100_ctt::Parser,
    rows: u16,
    cols: u16,
    scrollback_capacity: usize,
    alt_screen_47_or_1047: bool,
    bracketed_paste_2004: bool,
    application_cursor_decckm: bool,
    mouse_tracking_mode: bool,
    mouse_report_level: MouseReportLevel,
    mouse_sgr_1006: bool,
    mouse_alternate_scroll_1007: bool,
    focus_reporting_1004: bool,
    synchronized_output_2026: bool,
    grapheme_cluster_2027: bool,
    report_color_scheme_2031: bool,
    in_band_size_2048: bool,
    backarrow_key_67: bool,
    kitty_kbd_stack_main: Vec<u8>,
    kitty_kbd_stack_alt: Vec<u8>,
    theme_fg_rgb: (u8, u8, u8),
    theme_bg_rgb: (u8, u8, u8),
    theme_cursor_rgb: (u8, u8, u8),
    window_title: Option<String>,
    reported_cwd: Option<PathBuf>,
    reported_cwd_host: Option<String>,
    osc133_phase: Option<Osc133Phase>,
    /// The shell itself emitted an `OSC 133` mark (integration active), so phases are real.
    shell_reports_osc133: bool,
    command_blocks: Vec<CommandBlockRecord>,
    last_command_started_at: Option<Instant>,
    last_exit_code: Option<i32>,
    last_duration_ms: Option<u64>,
    selected_block_index: Option<usize>,
    osc8_links: Vec<Osc8Hyperlink>,
    osc8: osc8::Osc8Tracker,
    osc9_progress: Option<Osc9Progress>,
    graphic_placements: Vec<TerminalGraphicPlacement>,
    next_graphic_id: u32,
    notifications: Vec<TerminalNotification>,
    notifications_received: u64,
    unread_bell: bool,
    recording_started_at: Option<Instant>,
    recording_path: Option<PathBuf>,
    recording_private: bool,
    recording_events: Vec<(f64, String)>,
    recording_bytes: usize,
    recording_max_bytes: usize,
    recording_notice: Option<String>,
    recent_escape_sequences: Vec<String>,
    pending_osc52: Vec<String>,
    pending_osc52_decoded: Vec<String>,
    pending_query_responses: Vec<Vec<u8>>,
    total_lines_scrolled: usize,
    total_bytes_processed: usize,
    generation: u64,
    active_underline_kind: UnderlineKind,
    active_underline_color: Option<RgbTriplet>,
    active_overline: bool,
    last_styled_underline_kind: UnderlineKind,
    last_styled_underline_color: Option<RgbTriplet>,
    line_size_attrs: std::collections::BTreeMap<u16, LineSizeAttr>,
    tektronix: TektronixState,
    csi_count_clamp: codec::CsiCountClamp,
    /// Incomplete trailing UTF-8 char of the recorded stream (recording only).
    utf8_carry: Vec<u8>,
    framer: framer::SeqFramer,
    framed: framer::FrameOutput,
    /// Complete `OSC 1337;Canvas=` sequences awaiting [`VtParser::drain_canvas_osc`].
    pending_canvas_osc: Vec<u8>,
    primary_stream_log: Vec<u8>,
    /// `false` once `primary_stream_log` has been truncated or invalidated by a rebuild, after
    /// which column changes reflow via [`VtParser::rebuild`] instead of replaying the log.
    primary_log_complete: bool,
    /// Bounded ring of scrolled-off primary-screen lines so `&self` snapshots capture real scrollback.
    scrollback_tail: VecDeque<String>,
    /// Set when `ESC D` / `ESC E` / `CSI S` may scroll the primary screen at capacity.
    scroll_dirty: bool,
    derived: derived::DerivedSlot,
}

/// Smallest grid dimension handed to `vt100-ctt` (1-row grids panic on soft-wrap).
pub const MIN_GRID_DIM: u16 = 2;
/// Maximum scrolled-off primary-screen lines retained for `&self` snapshot capture.
pub const MAX_SCROLLBACK_TAIL_LINES: usize = 512;
const MAX_SCROLLBACK_TAIL_LINE_BYTES: usize = 1024;
/// Most `OSC 8` hyperlinks retained per terminal; the oldest are dropped first.
pub const MAX_OSC8_LINKS: usize = 1024;
/// Most `OSC 9` / `OSC 777` notifications retained per terminal; the oldest are dropped first.
pub const MAX_NOTIFICATIONS: usize = 256;

impl VtParser {
    pub fn new(rows: u16, cols: u16, scrollback_capacity: usize) -> Self {
        // vt100-ctt underflows (`grid.rs` col_wrap) on 1-row/1-col grids; enforce >= 2x2.
        let clamped_rows = rows.max(MIN_GRID_DIM);
        let clamped_cols = cols.max(MIN_GRID_DIM);
        Self {
            parser: vt100_ctt::Parser::new(clamped_rows, clamped_cols, scrollback_capacity),
            rows: clamped_rows,
            cols: clamped_cols,
            scrollback_capacity,
            alt_screen_47_or_1047: false,
            bracketed_paste_2004: false,
            application_cursor_decckm: false,
            mouse_tracking_mode: false,
            mouse_report_level: MouseReportLevel::None,
            mouse_sgr_1006: false,
            mouse_alternate_scroll_1007: true,
            focus_reporting_1004: false,
            synchronized_output_2026: false,
            grapheme_cluster_2027: false,
            report_color_scheme_2031: false,
            in_band_size_2048: false,
            backarrow_key_67: false,
            kitty_kbd_stack_main: vec![0],
            kitty_kbd_stack_alt: vec![0],
            theme_fg_rgb: (0xFF, 0xFF, 0xFF),
            theme_bg_rgb: (0x00, 0x00, 0x84),
            theme_cursor_rgb: (0xFF, 0xFF, 0x55),
            window_title: None,
            reported_cwd: None,
            reported_cwd_host: None,
            osc133_phase: None,
            shell_reports_osc133: false,
            command_blocks: Vec::new(),
            last_command_started_at: None,
            last_exit_code: None,
            last_duration_ms: None,
            selected_block_index: None,
            osc8_links: Vec::new(),
            osc8: osc8::Osc8Tracker::default(),
            osc9_progress: None,
            graphic_placements: Vec::new(),
            next_graphic_id: 1,
            notifications: Vec::new(),
            notifications_received: 0,
            unread_bell: false,
            recording_started_at: None,
            recording_path: None,
            recording_private: false,
            recording_events: Vec::new(),
            recording_bytes: 0,
            recording_max_bytes: recording::DEFAULT_RECORDING_MAX_BYTES,
            recording_notice: None,
            recent_escape_sequences: Vec::new(),
            pending_osc52: Vec::new(),
            pending_osc52_decoded: Vec::new(),
            pending_query_responses: Vec::new(),
            total_lines_scrolled: 0,
            total_bytes_processed: 0,
            generation: 0,
            active_underline_kind: UnderlineKind::None,
            active_underline_color: None,
            active_overline: false,
            last_styled_underline_kind: UnderlineKind::None,
            last_styled_underline_color: None,
            line_size_attrs: std::collections::BTreeMap::new(),
            tektronix: TektronixState::new(),
            csi_count_clamp: codec::CsiCountClamp::default(),
            utf8_carry: Vec::new(),
            framer: framer::SeqFramer::default(),
            framed: framer::FrameOutput::default(),
            pending_canvas_osc: Vec::new(),
            primary_stream_log: Vec::new(),
            primary_log_complete: true,
            scrollback_tail: VecDeque::new(),
            scroll_dirty: false,
            derived: derived::DerivedSlot::default(),
        }
    }

    /// Processes a chunk of raw PTY output bytes, updating the VT100 grid, `DECSET 47/1047/1049`,
    /// `DECSET 2004`, `OSC 52`, and `OSC 133` semantic prompt markers.
    ///
    /// Bytes pass through the stateful [`framer::SeqFramer`], so a control sequence split across
    /// two calls is handled exactly as if it had arrived whole (see `framer.rs`).
    ///
    /// When a raw binary noise stream (such as `tail -f /dev/random` or `cat /dev/urandom`) is
    /// detected while not in alternate screen mode, stray `0x1b` (`ESC`) and raw C0/C1 control
    /// bytes are sanitized into visible glyphs so random bytes cannot falsely trigger `DECSET`
    /// alternate screen mode or lock the VT100 scroll region (`DECSTBM`).
    pub fn process(&mut self, raw_bytes: &[u8]) {
        self.generation = self.generation.wrapping_add(1);
        self.total_bytes_processed = self.total_bytes_processed.saturating_add(raw_bytes.len());
        if let Some(t0) = self.recording_started_at {
            let mut combined = std::mem::take(&mut self.utf8_carry);
            combined.extend_from_slice(raw_bytes);
            let (bytes, tail) = split_incomplete_utf8_tail(&combined);
            self.utf8_carry.extend_from_slice(tail);
            if !bytes.is_empty() {
                let elapsed = t0.elapsed().as_secs_f64();
                self.push_recording_event(elapsed, String::from_utf8_lossy(bytes).into_owned());
            }
        }
        let mut framed = std::mem::take(&mut self.framed);
        let mut rest = raw_bytes;
        while !rest.is_empty() {
            // In-band Tektronix capture (`CSI ?38h`) has its own grammar; it bypasses the framer.
            let used = if self.tektronix.stream_capture {
                self.tektronix.consume_captured(rest)
            } else {
                let used = self.framer.feed(rest, &mut framed);
                self.process_framed(&framed);
                used
            };
            rest = &rest[used..];
        }
        self.framed = framed;
    }

    pub(super) fn append_primary_stream_log(&mut self, bytes: &[u8]) {
        const MAX_PRIMARY_LOG: usize = 65_536;
        self.primary_stream_log.extend_from_slice(bytes);
        if self.primary_stream_log.len() > MAX_PRIMARY_LOG {
            let excess = self.primary_stream_log.len() - (MAX_PRIMARY_LOG / 2);
            let cut = self.primary_stream_log[excess..]
                .iter()
                .position(|&b| b == b'\n')
                .map(|i| excess + i + 1)
                .unwrap_or(excess);
            self.primary_stream_log.drain(..cut);
            self.primary_log_complete = false;
        }
    }

    /// Total number of output bytes processed by this pane's VT100 parser.
    pub fn total_bytes_processed(&self) -> usize {
        self.total_bytes_processed
    }

    /// Total number of newline transitions observed in the output stream.
    pub fn total_lines_scrolled(&self) -> usize {
        self.total_lines_scrolled
    }

    /// Total output line count (lines scrolled + current active cursor row).
    pub fn output_line_count(&self) -> usize {
        let (cur_r, cur_c) = self.parser.screen().cursor_position();
        let active_line = if cur_r > 0 || cur_c > 0 || self.total_bytes_processed > 0 {
            usize::from(cur_r) + 1
        } else {
            0
        };
        self.total_lines_scrolled.max(active_line)
    }

    /// Resizes the virtual terminal screen dimensions, reflowing soft-wrapped lines on the primary
    /// screen when horizontal columns change (`FND-08`) and emitting in-band size reports when
    /// `DECSET ?2048` is active (`VAL-05`).
    pub fn set_size(&mut self, rows: u16, cols: u16) {
        // vt100-ctt underflows (`grid.rs` col_wrap) on 1-row/1-col grids; enforce >= 2x2.
        let clamped_rows = rows.max(MIN_GRID_DIM);
        let clamped_cols = cols.max(MIN_GRID_DIM);
        if (self.rows, self.cols) != (clamped_rows, clamped_cols) {
            let rows_changed = self.rows != clamped_rows;
            let cols_changed = self.cols != clamped_cols;
            let prev_offset = if self.is_alternate_screen() {
                0
            } else {
                self.scrollback_offset()
            };
            self.rows = clamped_rows;
            self.cols = clamped_cols;
            self.generation = self.generation.wrapping_add(1);
            let reflow = cols_changed
                && clamped_rows >= 2
                && clamped_cols >= 4
                && !self.is_alternate_screen();
            let used_before = if !self.is_alternate_screen() && self.scrollback_capacity > 0 {
                self.scrollback_used_rows()
            } else {
                0
            };
            if cols_changed {
                self.osc8.clear_screen_on_reflow(self.is_alternate_screen());
            }
            if reflow && self.primary_log_complete && !self.primary_stream_log.is_empty() {
                let mut replayed =
                    vt100_ctt::Parser::new(clamped_rows, clamped_cols, self.scrollback_capacity);
                replayed.process(&self.primary_stream_log);
                self.parser = replayed;
                self.sync_scrollback_tail();
            } else if reflow && !self.primary_log_complete {
                self.rebuild(clamped_rows, clamped_cols, self.scrollback_capacity);
            } else {
                self.parser
                    .screen_mut()
                    .set_size(clamped_rows, clamped_cols);
                if rows_changed && !self.is_alternate_screen() {
                    self.sync_scrollback_tail();
                }
            }
            if rows_changed && !self.is_alternate_screen() {
                let used_after = self.scrollback_used_rows();
                if used_after > used_before {
                    self.osc8.sync_scroll_base(false, used_after);
                }
            }
            if prev_offset > 0 && !self.is_alternate_screen() {
                self.set_scrollback_offset(prev_offset);
            }
            if self.in_band_size_2048 {
                self.pending_query_responses.push(
                    format!("\x1b[48;{clamped_rows};{clamped_cols};0;0t").into_bytes(),
                );
            }
        }
    }

    /// Maximum scrollback rows this parser retains.
    pub fn scrollback_capacity(&self) -> usize {
        self.scrollback_capacity
    }

    /// Rows currently held in scrollback history (clamped probe via `set_scrollback`).
    pub fn scrollback_used_rows(&mut self) -> usize {
        let screen = self.parser.screen_mut();
        let offset = screen.scrollback();
        screen.set_scrollback(usize::MAX);
        let used = screen.scrollback();
        screen.set_scrollback(offset);
        used
    }

    /// Returns the absolute scrollback row corresponding to row 0 of the visible viewport (`COPY-02`).
    pub fn viewport_top_abs(&mut self) -> usize {
        let used = self.scrollback_used_rows();
        let off = self.parser.screen().scrollback();
        used.saturating_sub(off)
    }

    /// Total rows accessible in this terminal (retained scrollback rows + visible rows).
    pub fn total_available_rows(&mut self) -> usize {
        self.scrollback_used_rows() + usize::from(self.rows)
    }

    /// Reads the plain text of absolute row `abs_row` from scrollback or active screen (`COPY-02`).
    pub fn abs_row_text(&mut self, abs_row: usize) -> Option<String> {
        let (rows, cols) = self.parser.screen().size();
        let used = self.scrollback_used_rows();
        let total = used + usize::from(rows);
        if abs_row >= total {
            return None;
        }
        let saved_offset = self.parser.screen().scrollback();
        let (screen_r, temp_offset) = if abs_row < used {
            (0u16, used - abs_row)
        } else {
            ((abs_row - used) as u16, 0)
        };
        self.parser.screen_mut().set_scrollback(temp_offset);
        let mut row_str = String::with_capacity(usize::from(cols));
        for c in 0..cols {
            if let Some(cell) = self.parser.screen().cell(screen_r, c) {
                if cell.is_wide_continuation() {
                    continue;
                }
                if cell.has_contents() {
                    row_str.push_str(cell.contents());
                } else {
                    row_str.push(' ');
                }
            }
        }
        self.parser.screen_mut().set_scrollback(saved_offset);
        Some(row_str)
    }

    /// Estimated heap bytes held by scrollback history.
    pub fn estimated_scrollback_bytes(&mut self) -> u64 {
        self.scrollback_used_rows() as u64 * scrollback::row_bytes(self.cols)
    }

    /// Changes the scrollback capacity, rebuilding the parser and keeping the newest history.
    /// Returns `false` (no-op) while the alternate screen is active.
    pub fn set_scrollback_capacity(&mut self, capacity: usize) -> bool {
        if self.is_alternate_screen() {
            return false;
        }
        if capacity != self.scrollback_capacity {
            self.rebuild(self.rows, self.cols, capacity);
        }
        true
    }

    /// Drops all scrollback history, keeping the visible screen. Returns `false` on the alt screen.
    pub fn clear_scrollback(&mut self) -> bool {
        if self.is_alternate_screen() {
            return false;
        }
        let capacity = self.scrollback_capacity;
        self.rebuild_keeping(self.rows, self.cols, capacity, 0);
        true
    }

    /// Rebuilds the underlying parser at `rows`x`cols` with `capacity` scrollback rows, keeping
    /// the newest `min(used, capacity)` history rows. Soft-wrapped rows are rejoined into logical
    /// lines so a column change genuinely reflows history. The viewport snaps to the bottom.
    pub fn rebuild(&mut self, rows: u16, cols: u16, capacity: usize) {
        self.rebuild_keeping(rows, cols, capacity, usize::MAX);
    }

    /// Byte stream that rebuilds this terminal's history and screen in a fresh parser of
    /// `rows`x`cols` (history rows serialised, then `state_formatted`). Used by [`rebuild`](Self::rebuild)
    /// and by live session transfer. Leaves the viewport at the bottom.
    fn replay_bytes(&mut self, rows: u16, cols: u16, capacity: usize, max_history: usize) -> Vec<u8> {
        let rows = rows.max(1);
        let cols = cols.max(1);
        let used = self.scrollback_used_rows();
        let keep = used.min(capacity).min(max_history);
        let (old_rows, old_cols) = self.parser.screen().size();
        let same_size = (old_rows, old_cols) == (rows, cols);

        let mut lines: Vec<Vec<u8>> = Vec::new();
        let mut current: Vec<u8> = Vec::new();
        let mut current_width = 0usize;
        {
            let screen = self.parser.screen_mut();
            let mut j = used - keep;
            while j < used {
                let off = used - j;
                screen.set_scrollback(off);
                let take = usize::from(old_rows).min(off);
                for r in 0..take {
                    let r = r as u16;
                    let wrapped = screen.row_wrapped(r);
                    current_width += scrollback::serialize_row(screen, r, wrapped, &mut current);
                    if !wrapped {
                        lines.push(std::mem::take(&mut current));
                        current_width = 0;
                    }
                }
                j += take;
            }
            screen.set_scrollback(0);
        }

        let mut out: Vec<u8> = Vec::new();
        let screen = self.parser.screen();
        if same_size {
            if !current.is_empty() {
                lines.push(std::mem::take(&mut current));
            }
            for line in &lines {
                out.extend_from_slice(line);
                out.extend_from_slice(b"\x1b[0m\r\n");
            }
            if !lines.is_empty() {
                out.extend(std::iter::repeat_n(b'\n', usize::from(rows) - 1));
            }
            out.extend_from_slice(&screen.state_formatted());
        } else {
            let (cur_row, cur_col) = screen.cursor_position();
            let mut cursor_offset = 0usize;
            for r in 0..=cur_row.min(old_rows.saturating_sub(1)) {
                if r == cur_row {
                    cursor_offset = current_width + usize::from(cur_col);
                    current_width += scrollback::serialize_row(screen, r, false, &mut current);
                } else {
                    let wrapped = screen.row_wrapped(r);
                    current_width += scrollback::serialize_row(screen, r, wrapped, &mut current);
                    if !wrapped {
                        lines.push(std::mem::take(&mut current));
                        current_width = 0;
                    }
                }
            }
            for line in &lines {
                out.extend_from_slice(line);
                out.extend_from_slice(b"\x1b[0m\r\n");
            }
            out.extend_from_slice(&current);
            out.extend_from_slice(b"\x1b[0m");
            let cols_usize = usize::from(cols);
            if cursor_offset != current_width {
                let end_row = current_width.saturating_sub(1) / cols_usize;
                let target_row = cursor_offset / cols_usize;
                if end_row > target_row {
                    out.extend_from_slice(format!("\x1b[{}A", end_row - target_row).as_bytes());
                } else if target_row > end_row {
                    out.extend_from_slice(format!("\x1b[{}B", target_row - end_row).as_bytes());
                }
                out.extend_from_slice(
                    format!("\x1b[{}G", (cursor_offset % cols_usize) + 1).as_bytes(),
                );
            }
            out.extend_from_slice(&screen.input_mode_formatted());
            out.extend_from_slice(&screen.attributes_formatted());
        }
        out
    }

    /// Everything needed to recreate this terminal elsewhere at its current size: feed the result
    /// to `VtParser::new(rows, cols, capacity)` via [`process`](Self::process). Not preserved:
    /// a partially received escape sequence, alt-screen contents (apps repaint after SIGWINCH),
    /// scroll regions, tab stops, charsets.
    pub fn export_replay(&mut self) -> Vec<u8> {
        let (rows, cols, cap) = (self.rows, self.cols, self.scrollback_capacity);
        self.replay_bytes(rows, cols, cap, usize::MAX)
    }

    fn rebuild_keeping(&mut self, rows: u16, cols: u16, capacity: usize, max_history: usize) {
        let rows = rows.max(1);
        let cols = cols.max(1);
        let cols_changed = self.cols != cols;
        let out = self.replay_bytes(rows, cols, capacity, max_history);
        let mut rebuilt = vt100_ctt::Parser::new(rows, cols, capacity);
        rebuilt.process(&out);
        self.parser = rebuilt;
        self.rows = rows;
        self.cols = cols;
        self.scrollback_capacity = capacity;
        self.generation = self.generation.wrapping_add(1);
        self.primary_log_complete &= self.primary_stream_log.is_empty();
        self.primary_stream_log.clear();
        if cols_changed {
            self.osc8.clear_screen_on_reflow(false);
        }
        if max_history == 0 {
            self.scrollback_tail.clear();
            self.osc8.reset_primary_history();
        } else {
            self.sync_scrollback_tail();
        }
        self.selected_block_index = None;
        let retained = self.scrollback_used_rows();
        let oldest = self.total_lines_scrolled.saturating_sub(retained);
        let before = self.command_blocks.len();
        self.command_blocks.retain(|b| b.absolute_row >= oldest);
        if self.command_blocks.len() != before {
            for (i, b) in self.command_blocks.iter_mut().enumerate() {
                b.index = i;
            }
        }
    }

    /// Returns the most recently set extended SGR underline style (`SGR 4:0..4:5`, `FND-09`).
    pub fn active_underline_kind(&self) -> UnderlineKind {
        self.active_underline_kind
    }

    /// Returns the most recently set extended SGR underline RGB color (`SGR 58;2;r;g;b`, `FND-09`).
    pub fn active_underline_color(&self) -> Option<RgbTriplet> {
        self.active_underline_color
    }

    /// Returns `true` when `SGR 53` overline is currently active (`FND-09`).
    pub fn is_overline(&self) -> bool {
        self.active_overline
    }

    /// Materializes a renderer-agnostic point-in-time [`GridSnapshot`] of the current viewport (`ARCH-01`).
    pub fn snapshot(&self) -> GridSnapshot {
        let screen = self.parser.screen();
        let (rows, cols) = screen.size();
        let r_max = rows.max(1);
        let c_max = cols.max(1);
        let mut grid_rows = Vec::with_capacity(usize::from(r_max));

        for r in 0..r_max {
            let mut row_cells = Vec::with_capacity(usize::from(c_max));
            for c in 0..c_max {
                if let Some(cell) = screen.cell(r, c) {
                    let width = if cell.is_wide_continuation() {
                        0
                    } else if cell.is_wide() {
                        2
                    } else {
                        1
                    };
                    let grapheme = if cell.is_wide_continuation() {
                        String::new()
                    } else if cell.contents().is_empty() {
                        " ".to_string()
                    } else {
                        cell.contents().to_string()
                    };
                    let underline = if cell.underline() {
                        if self.active_underline_kind.is_underlined() {
                            self.active_underline_kind
                        } else if self.last_styled_underline_kind.is_underlined() {
                            self.last_styled_underline_kind
                        } else {
                            UnderlineKind::Single
                        }
                    } else {
                        UnderlineKind::None
                    };
                    let ul_color = if cell.underline() {
                        self.active_underline_color.or(self.last_styled_underline_color)
                    } else {
                        None
                    };
                    row_cells.push(CellSnapshot {
                        grapheme,
                        width,
                        fg: vt_color_to_cell_color(cell.fgcolor()),
                        bg: vt_color_to_cell_color(cell.bgcolor()),
                        underline_color: ul_color,
                        bold: cell.bold(),
                        dim: false,
                        italic: cell.italic(),
                        underline,
                        overline: self.active_overline,
                        inverse: cell.inverse(),
                        strikethrough: false,
                    });
                } else {
                    row_cells.push(CellSnapshot::default());
                }
            }
            grid_rows.push(RowSnapshot {
                cells: row_cells,
                dirty: true,
                wrapped: screen.row_wrapped(r),
                line_size: self.line_size_attr(r),
            });
        }

        let (cur_r, cur_c) = screen.cursor_position();
        GridSnapshot {
            rows: r_max,
            cols: c_max,
            grid_rows,
            cursor: CursorSnapshot {
                row: cur_r,
                col: cur_c,
                visible: !screen.hide_cursor(),
                blinking: false,
                shape: CursorShape::Block,
                at_wide_tail: false,
            },
            alternate_screen: self.is_alternate_screen(),
            scrollback_offset: screen.scrollback(),
            total_scrollback_rows: self.total_lines_scrolled,
            generation: self.generation,
        }
    }

    pub fn size(&self) -> (u16, u16) { (self.rows, self.cols) }
    pub fn generation(&self) -> u64 { self.generation }
    pub fn derived(&self) -> &derived::DerivedSlot { &self.derived }
    pub fn line_size_attr(&self, row: u16) -> LineSizeAttr {
        self.line_size_attrs.get(&row).copied().unwrap_or_default()
    }
    pub fn tektronix(&self) -> &TektronixState { &self.tektronix }
    pub fn tektronix_mut(&mut self) -> &mut TektronixState { &mut self.tektronix }

    #[cfg(test)]
    pub(in crate::vt) fn screen(&self) -> &vt100_ctt::Screen { self.parser.screen() }

    pub fn is_alternate_screen(&self) -> bool {
        self.parser.screen().alternate_screen() || self.alt_screen_47_or_1047
    }

    pub fn is_bracketed_paste(&self) -> bool {
        self.parser.screen().bracketed_paste() || self.bracketed_paste_2004
    }

    pub fn is_application_cursor(&self) -> bool {
        self.parser.screen().application_cursor() || self.application_cursor_decckm
    }

    pub fn mouse_report_level(&self) -> MouseReportLevel {
        if self.mouse_report_level != MouseReportLevel::None {
            return self.mouse_report_level;
        }
        match self.parser.screen().mouse_protocol_mode() {
            vt100_ctt::MouseProtocolMode::AnyMotion => MouseReportLevel::Motion,
            vt100_ctt::MouseProtocolMode::ButtonMotion => MouseReportLevel::Drag,
            vt100_ctt::MouseProtocolMode::Press | vt100_ctt::MouseProtocolMode::PressRelease => {
                MouseReportLevel::Press
            }
            _ => MouseReportLevel::None,
        }
    }

    pub fn is_mouse_sgr_or_tracking(&self) -> bool {
        self.mouse_report_level() != MouseReportLevel::None || self.mouse_sgr_1006
    }

    pub fn is_focus_reporting(&self) -> bool { self.focus_reporting_1004 }
    pub fn is_synchronized_output(&self) -> bool { self.synchronized_output_2026 }
    pub fn is_mouse_alternate_scroll(&self) -> bool { self.mouse_alternate_scroll_1007 }
    pub fn is_grapheme_cluster_2027(&self) -> bool { self.grapheme_cluster_2027 }
    pub fn is_report_color_scheme_2031(&self) -> bool { self.report_color_scheme_2031 }
    pub fn is_in_band_size_2048(&self) -> bool { self.in_band_size_2048 }
    pub fn is_backarrow_key_67(&self) -> bool { self.backarrow_key_67 }
    /// Bytes of an incomplete control sequence currently withheld by the scanner (bounded).
    pub fn osc52_carry_len(&self) -> usize { self.framer.carry_len() }
    /// Input bytes the control-sequence scanner has consumed; each byte counts exactly once.
    pub fn scanner_steps(&self) -> u64 { self.framer.steps() }
    /// Control sequences dropped for exceeding the scanner's length limits.
    pub fn scanner_dropped_sequences(&self) -> u64 { self.framer.dropped() }
    /// Hands each complete, queued `OSC 1337;Canvas=` sequence to `apply` and clears the queue.
    pub fn drain_canvas_osc(&mut self, mut apply: impl FnMut(&mut TektronixState, &[u8])) {
        let queued = std::mem::take(&mut self.pending_canvas_osc);
        if !queued.is_empty() {
            apply(&mut self.tektronix, &queued);
        }
    }

    pub fn kitty_keyboard_flags(&self) -> u8 {
        let stack = if self.is_alternate_screen() {
            &self.kitty_kbd_stack_alt
        } else {
            &self.kitty_kbd_stack_main
        };
        stack.last().copied().unwrap_or(0)
    }

    pub(super) fn kitty_keyboard_stack_mut(&mut self) -> &mut Vec<u8> {
        if self.is_alternate_screen() {
            &mut self.kitty_kbd_stack_alt
        } else {
            &mut self.kitty_kbd_stack_main
        }
    }

    pub fn set_theme_colors(&mut self, fg: (u8, u8, u8), bg: (u8, u8, u8), cursor: (u8, u8, u8)) {
        self.theme_fg_rgb = fg;
        self.theme_bg_rgb = bg;
        self.theme_cursor_rgb = cursor;
    }

    pub fn color_scheme_code(&self) -> u8 {
        let (r, g, b) = self.theme_bg_rgb;
        let luma = (299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b)) / 1000;
        if luma >= 128 { 2 } else { 1 }
    }

    pub fn notify_color_scheme_changed(
        &mut self,
        fg: (u8, u8, u8),
        bg: (u8, u8, u8),
        cursor: (u8, u8, u8),
    ) {
        self.set_theme_colors(fg, bg, cursor);
        if self.report_color_scheme_2031 {
            let code = self.color_scheme_code();
            self.pending_query_responses
                .push(format!("\x1b[?997;{code}n").into_bytes());
        }
    }

    pub fn osc9_progress(&self) -> Option<Osc9Progress> { self.osc9_progress }
    pub fn notifications(&self) -> &[TerminalNotification] { &self.notifications }
    /// Monotonic count of notifications ever received, unaffected by retention or clearing.
    pub fn notifications_received(&self) -> u64 { self.notifications_received }

    pub fn clear_notifications(&mut self) {
        self.notifications.clear();
        self.unread_bell = false;
    }

    pub fn unread_bell(&self) -> bool { self.unread_bell }
    /// Raises the unread-bell indicator (session find `beep`); cleared by `clear_notifications`.
    pub fn ring_bell(&mut self) { self.unread_bell = true; }
    pub fn recent_escape_sequences(&self) -> &[String] { &self.recent_escape_sequences }
    pub fn last_exit_code(&self) -> Option<i32> { self.last_exit_code }
    pub fn last_duration_ms(&self) -> Option<u64> { self.last_duration_ms }
    pub fn window_title(&self) -> Option<&str> { self.window_title.as_deref() }
    pub fn reported_cwd(&self) -> Option<&Path> { self.reported_cwd.as_deref() }
    /// Host part parsed from the latest `OSC 7;file://host/path` (`None` when empty or omitted).
    pub fn reported_cwd_host(&self) -> Option<&str> { self.reported_cwd_host.as_deref() }
    /// `true` when `OSC 7` reported no foreign host (empty, `localhost`, or this machine's hostname).
    pub fn reported_cwd_is_local(&self) -> bool {
        match self.reported_cwd_host.as_deref() {
            None => true,
            Some(host) => crate::links::fileurl::is_local_host(host, &crate::links::fileurl::local_hostname()),
        }
    }
    /// Finalized `OSC 8` hyperlink spans recorded on the active screen (`LINK-04`).
    pub fn osc8_spans(&self) -> &[Osc8Span] {
        self.osc8.spans(self.is_alternate_screen())
    }
    pub fn take_query_responses(&mut self) -> Vec<Vec<u8>> { std::mem::take(&mut self.pending_query_responses) }
    pub fn osc133_phase(&self) -> Option<Osc133Phase> { self.osc133_phase }
    /// Whether the shell has emitted any `OSC 133` mark; otherwise every phase is synthetic.
    pub fn shell_reports_osc133(&self) -> bool { self.shell_reports_osc133 }

    pub fn record_command_submission(&mut self, command: impl Into<String>) {
        let (cursor_row, _) = self.parser.screen().cursor_position();
        let abs_row = self.total_lines_scrolled + usize::from(cursor_row);
        let index = self.command_blocks.len();
        let now = Instant::now();
        self.last_command_started_at = Some(now);
        self.osc133_phase = Some(Osc133Phase::CommandExecuted);
        self.command_blocks.push(CommandBlockRecord {
            index,
            command: command.into(),
            absolute_row: abs_row,
            exit_code: None,
            duration_ms: None,
        });
        self.selected_block_index = None;
    }

    pub fn command_blocks(&self) -> &[CommandBlockRecord] {
        &self.command_blocks
    }

    pub fn selected_command_block(&self) -> Option<&CommandBlockRecord> {
        self.selected_block_index
            .and_then(|idx| self.command_blocks.get(idx))
    }

    pub fn jump_to_prev_command_block(&mut self) -> Option<&CommandBlockRecord> {
        if self.command_blocks.is_empty() {
            return None;
        }
        let target_idx = match self.selected_block_index {
            None => self.command_blocks.len() - 1,
            Some(0) => 0,
            Some(i) => i - 1,
        };
        self.selected_block_index = Some(target_idx);
        self.scroll_to_command_block(target_idx);
        self.command_blocks.get(target_idx)
    }

    pub fn jump_to_next_command_block(&mut self) -> Option<&CommandBlockRecord> {
        let curr = self.selected_block_index?;
        if curr + 1 < self.command_blocks.len() {
            let next_idx = curr + 1;
            self.selected_block_index = Some(next_idx);
            self.scroll_to_command_block(next_idx);
            self.command_blocks.get(next_idx)
        } else {
            self.selected_block_index = None;
            self.reset_scrollback();
            None
        }
    }

    fn scroll_to_command_block(&mut self, idx: usize) {
        if let Some(block) = self.command_blocks.get(idx) {
            let current_bottom =
                self.total_lines_scrolled + usize::from(self.parser.screen().cursor_position().0);
            let offset = current_bottom
                .saturating_sub(block.absolute_row)
                .min(self.scrollback_capacity);
            self.parser.screen_mut().set_scrollback(offset);
        }
    }

    /// Scrolls the viewport so the absolute output row `row` is at the bottom edge, the same offset
    /// math as block navigation but without touching the block selection (Find jumps, Phase 50.1).
    /// Returns `false` (and leaves the viewport alone) when the row has already been evicted from
    /// the scrollback.
    pub fn scroll_to_absolute_row(&mut self, row: usize) -> bool {
        let current_bottom =
            self.total_lines_scrolled + usize::from(self.parser.screen().cursor_position().0);
        let offset = current_bottom.saturating_sub(row);
        if offset > self.scrollback_capacity {
            return false;
        }
        self.parser.screen_mut().set_scrollback(offset);
        true
    }

    pub fn take_outbound_osc52(&mut self) -> Vec<String> {
        std::mem::take(&mut self.pending_osc52)
    }

    pub fn take_osc52_decoded(&mut self) -> Vec<String> {
        std::mem::take(&mut self.pending_osc52_decoded)
    }

    pub fn scrollback_offset(&self) -> usize {
        self.parser.screen().scrollback()
    }

    pub fn set_scrollback_offset(&mut self, offset: usize) {
        let clamped = offset.min(self.scrollback_capacity);
        self.parser.screen_mut().set_scrollback(clamped);
        if self.scrollback_offset() == 0 {
            self.selected_block_index = None;
        }
    }

    pub fn scroll_up(&mut self, lines: usize) {
        let next = self
            .scrollback_offset()
            .saturating_add(lines)
            .min(self.scrollback_capacity);
        self.parser.screen_mut().set_scrollback(next);
    }

    pub fn scroll_down(&mut self, lines: usize) {
        let next = self.scrollback_offset().saturating_sub(lines);
        self.parser.screen_mut().set_scrollback(next);
        if self.scrollback_offset() == 0 {
            self.selected_block_index = None;
        }
    }

    pub fn reset_scrollback(&mut self) {
        self.parser.screen_mut().set_scrollback(0);
        self.selected_block_index = None;
    }

    /// Captures up to `max_lines` of newest non-empty lines: scrolled-off primary history
    /// followed by the live visible screen (or last visible alternate screen when active).
    pub fn capture_history_and_screen(&self, max_lines: usize) -> Vec<String> {
        if max_lines == 0 {
            return Vec::new();
        }
        let mut out: Vec<String> = self.scrollback_tail.iter().cloned().collect();
        let (rows, _cols) = self.size();
        let start_row = if self.is_alternate_screen() {
            0
        } else {
            self.scrollback_offset().min(usize::from(rows)) as u16
        };
        for r in start_row..rows {
            let line = self.row_text(r);
            let trimmed = line.trim_end();
            if !trimmed.is_empty() {
                out.push(truncate_utf8(trimmed, MAX_SCROLLBACK_TAIL_LINE_BYTES).to_string());
            }
        }
        let skip = out.len().saturating_sub(max_lines);
        if skip > 0 {
            out.drain(..skip);
        }
        out
    }

    pub(super) fn clear_scrollback_tail(&mut self) {
        self.scrollback_tail.clear();
    }

    pub(super) fn record_scrollback_after_feed(&mut self, was_alt: bool, used_before: usize, may_scroll: bool) {
        if was_alt || self.is_alternate_screen() {
            return;
        }
        if self.scrollback_capacity == 0 {
            return;
        }
        let used_after = self.scrollback_used_rows();
        if used_after > used_before {
            self.osc8.sync_scroll_base(false, used_after);
        }
        if used_after == 0 {
            if !self.scrollback_tail.is_empty() {
                self.scrollback_tail.clear();
            }
            return;
        }
        if used_after > used_before {
            let delta = (used_after - used_before).min(MAX_SCROLLBACK_TAIL_LINES);
            self.append_newest_scrollback_rows(delta);
        } else if used_after == self.scrollback_capacity && may_scroll {
            self.sync_scrollback_tail();
        }
    }

    pub(super) fn sync_scrollback_tail(&mut self) {
        self.scrollback_tail.clear();
        if self.scrollback_capacity == 0 {
            return;
        }
        let used = self.scrollback_used_rows();
        let take = used.min(MAX_SCROLLBACK_TAIL_LINES);
        if take > 0 {
            self.append_newest_scrollback_rows(take);
        }
    }

    fn append_newest_scrollback_rows(&mut self, count: usize) {
        let (rows, cols) = self.parser.screen().size();
        let rows_usize = usize::from(rows.max(1));
        let screen = self.parser.screen_mut();
        let saved_offset = screen.scrollback();
        let mut remaining = count;
        while remaining > 0 {
            screen.set_scrollback(remaining);
            let take = rows_usize.min(remaining);
            for r in 0..take {
                let line = screen_row_text(screen, r as u16, cols);
                if !line.is_empty() {
                    if self.scrollback_tail.len() >= MAX_SCROLLBACK_TAIL_LINES {
                        self.scrollback_tail.pop_front();
                    }
                    self.scrollback_tail
                        .push_back(truncate_utf8(&line, MAX_SCROLLBACK_TAIL_LINE_BYTES).to_string());
                }
            }
            remaining -= take;
        }
        screen.set_scrollback(saved_offset);
    }
}

fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn screen_row_text(screen: &vt100_ctt::Screen, row: u16, cols: u16) -> String {
    let mut line = String::with_capacity(usize::from(cols));
    for c in 0..cols {
        if let Some(cell) = screen.cell(row, c) {
            if cell.is_wide_continuation() {
                continue;
            }
            let contents = cell.contents();
            line.push_str(if contents.is_empty() { " " } else { contents });
        } else {
            line.push(' ');
        }
    }
    line.trim_end().to_string()
}

fn vt_color_to_cell_color(color: vt100_ctt::Color) -> CellColor {
    match color {
        vt100_ctt::Color::Default => CellColor::Default,
        vt100_ctt::Color::Idx(idx) => CellColor::Indexed(idx),
        vt100_ctt::Color::Rgb(r, g, b) => CellColor::Rgb(r, g, b),
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod chunking_tests;
#[cfg(test)]
mod garble_tests;
