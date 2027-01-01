//! Framed-chunk dispatch to the VT engine and the CSI / extended SGR side handlers (`ARCH-R04`, `P2.2`).

use super::codec::{is_binary_noise_chunk, sanitize_binary_noise_chunk};
use super::framer::{FrameOutput, SeqKind, StringTerminator};
use super::snapshot::{LineSizeAttr, RgbTriplet, UnderlineKind};
use super::VtParser;

const CANVAS_OSC_PREFIX: &[u8] = b"1337;Canvas=";
/// Most bytes of `OSC 1337;Canvas=` sequences queued for the pane between drains.
const MAX_PENDING_CANVAS_OSC_BYTES: usize = 1024 * 1024;

/// `true` for sequences whose handler reads engine state, so the engine must be caught up first:
/// cursor / mode reports (`CSI .. n`, `CSI .. $p`), alternate-screen switches (they select the
/// Kitty keyboard stack), graphics placements (`DCS`, `APC`) and `ESC` line-size / reset.
fn is_alt_screen_enter(kind: SeqKind, body: &[u8]) -> bool {
    kind == SeqKind::Csi
        && matches!(
            body.split_last(),
            Some((b'h', params))
                if params
                    .strip_prefix(b"?")
                    .is_some_and(|p| p.split(|&b| b == b';').any(|m| matches!(m, b"47" | b"1047" | b"1049")))
        )
}

fn needs_engine_sync(kind: SeqKind, body: &[u8]) -> bool {
    match kind {
        SeqKind::Dcs | SeqKind::Apc | SeqKind::Esc => true,
        SeqKind::Csi => match body.split_last() {
            Some((b'n' | b'p', _)) => true,
            Some((b'J', b"2" | b"3")) => true,
            Some((b'h' | b'l', params)) => params
                .strip_prefix(b"?")
                .is_some_and(|p| p.split(|&b| b == b';').any(|m| matches!(m, b"47" | b"1047" | b"1049"))),
            _ => false,
        },
        SeqKind::Osc => body.starts_with(b"8;"),
        SeqKind::TekEnter => false,
    }
}

impl VtParser {
    pub(super) fn record_escape_sequence(&mut self, seq: impl Into<String>) {
        if self.recent_escape_sequences.len() >= 16 {
            self.recent_escape_sequences.remove(0);
        }
        self.recent_escape_sequences.push(seq.into());
    }

    /// Runs one framed chunk: engine bytes go to the VT engine, completed sequences to their
    /// side handler. A handler that reads engine state (cursor, alternate screen, modes) runs
    /// only after the engine has consumed everything up to and including its sequence, so the
    /// result does not depend on what else shared the chunk.
    pub(super) fn process_framed(&mut self, framed: &FrameOutput) {
        let engine = framed.engine.as_slice();
        if !self.is_alternate_screen() && is_binary_noise_chunk(engine) {
            // Random bytes must not trigger handlers; show them as visible glyphs instead.
            let sanitized = sanitize_binary_noise_chunk(engine);
            let newline_count = sanitized.iter().filter(|&&b| b == b'\n').count();
            self.total_lines_scrolled = self.total_lines_scrolled.saturating_add(newline_count);
            self.append_primary_stream_log(&sanitized);
            self.csi_count_clamp.reset();
            let used_before = if self.scrollback_capacity > 0 {
                self.scrollback_used_rows()
            } else {
                0
            };
            let may_scroll = sanitized.contains(&b'\n') || sanitized.len() >= usize::from(self.cols);
            self.parser.process(&sanitized);
            self.record_scrollback_after_feed(false, used_before, may_scroll);
            return;
        }
        let mut fed = 0;
        for seq in &framed.seqs {
            let body = framed.body(seq);
            if needs_engine_sync(seq.kind, body) {
                if is_alt_screen_enter(seq.kind, body) && !self.is_alternate_screen() {
                    self.sync_scrollback_tail();
                }
                self.feed_engine(&engine[fed..seq.engine_end]);
                fed = seq.engine_end;
            }
            self.dispatch_sequence(seq.kind, seq.terminator, body);
        }
        self.feed_engine(&engine[fed..]);
        if self.scroll_dirty {
            self.scroll_dirty = false;
            if !self.is_alternate_screen() && self.scrollback_capacity > 0 {
                self.sync_scrollback_tail();
            }
        }
    }

    fn feed_engine(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let was_alt = self.is_alternate_screen();
        let newline_count = bytes.iter().filter(|&&b| b == b'\n').count();
        self.total_lines_scrolled = self.total_lines_scrolled.saturating_add(newline_count);
        let normalized = normalize_extended_sgr_for_vt100(bytes);
        let normalized = map_scosc_scorc_to_decsc_decrc(normalized);
        // vt100-ctt does not clamp ICH / IL / SD counts; bound them to the grid first.
        let (grid_rows, grid_cols) = self.parser.screen().size();
        let prev_row = self.parser.screen().cursor_position().0;
        let used_before = if !was_alt && self.scrollback_capacity > 0 {
            self.scrollback_used_rows()
        } else {
            0
        };
        let normalized = self.csi_count_clamp.filter(&normalized, grid_rows.max(grid_cols));
        // CBT / CHT / HPA / HPR / VPR / REP are lowered to sequences the engine implements.
        let normalized = match super::cursor_shim::process_with_cursor_shims(&mut self.parser, &normalized) {
            Some(fed) => std::borrow::Cow::Owned(fed),
            None => {
                self.parser.process(&normalized);
                normalized
            }
        };
        let scroll_dirty = std::mem::take(&mut self.scroll_dirty);
        let may_scroll = scroll_dirty || newline_count > 0 || normalized.len() >= usize::from(grid_cols);
        self.record_scrollback_after_feed(was_alt, used_before, may_scroll);
        if !was_alt && !self.is_alternate_screen() && self.osc8.has_any(false) {
            let used_after = if self.scrollback_capacity > 0 {
                self.scrollback_used_rows()
            } else {
                0
            };
            if used_after == used_before && newline_count > 0 && !normalized.contains(&0x1b) {
                let extra = (usize::from(prev_row) + newline_count)
                    .saturating_sub(usize::from(grid_rows.saturating_sub(1)));
                if extra > 0 {
                    self.osc8.add_scroll(false, extra);
                }
            }
        }
        if !was_alt && !self.is_alternate_screen() {
            self.append_primary_stream_log(&normalized);
        }
    }

    fn dispatch_sequence(&mut self, kind: SeqKind, terminator: StringTerminator, body: &[u8]) {
        match kind {
            SeqKind::Csi => {
                // Always ASCII: the framer drops non-ASCII bytes inside a CSI, as the engine does.
                if let Ok(csi) = std::str::from_utf8(body) {
                    self.scan_csi_sequence(csi);
                }
            }
            SeqKind::Osc => {
                if body.starts_with(CANVAS_OSC_PREFIX) {
                    self.queue_canvas_osc(body);
                } else {
                    self.scan_osc_sequence(&String::from_utf8_lossy(body), terminator);
                }
            }
            SeqKind::Dcs => self.scan_dcs_sequence(&String::from_utf8_lossy(body)),
            SeqKind::Apc => self.scan_apc_sequence(&String::from_utf8_lossy(body)),
            SeqKind::Esc => self.apply_esc_sequence(body),
            SeqKind::TekEnter => self.tektronix.enter_stream_capture(),
        }
    }

    /// `ESC # 3..6` (DEC line size, applied to the cursor row) and `ESC c` (RIS).
    fn apply_esc_sequence(&mut self, body: &[u8]) {
        let (row, _) = self.parser.screen().cursor_position();
        match body {
            b"#3" => {
                self.line_size_attrs.insert(row, LineSizeAttr::DoubleHeightTop);
            }
            b"#4" => {
                self.line_size_attrs.insert(row, LineSizeAttr::DoubleHeightBottom);
            }
            b"#5" => {
                self.line_size_attrs.remove(&row);
            }
            b"#6" => {
                self.line_size_attrs.insert(row, LineSizeAttr::DoubleWidth);
            }
            b"D" | b"E" => self.scroll_dirty = true,
            b"c" => {
                self.line_size_attrs.clear();
                self.clear_scrollback_tail();
                self.osc8.clear_all();
            }
            _ => {}
        }
    }

    /// Queues a complete `OSC 1337;Canvas=` sequence for the pane; dropped once the queue is full.
    fn queue_canvas_osc(&mut self, body: &[u8]) {
        if self.pending_canvas_osc.len() + body.len() + 3 <= MAX_PENDING_CANVAS_OSC_BYTES {
            self.pending_canvas_osc.extend_from_slice(b"\x1b]");
            self.pending_canvas_osc.extend_from_slice(body);
            self.pending_canvas_osc.push(0x07);
        }
    }

    /// Applies a single DECSET (`CSI ? <mode> h`) or DECRST (`CSI ? <mode> l`) private mode flag.
    fn apply_decset_private_mode(&mut self, mode: &str, enable: bool) {
        match mode {
            "47" | "1047" | "1049" => {
                if self.alt_screen_47_or_1047 != enable {
                    self.osc8.clear_alt();
                }
                self.alt_screen_47_or_1047 = enable;
                self.record_escape_sequence(if enable {
                    "CSI ?1049h (AltScreen ON)"
                } else {
                    "CSI ?1049l (AltScreen OFF)"
                });
            }
            "2004" => {
                self.bracketed_paste_2004 = enable;
                self.record_escape_sequence(if enable {
                    "CSI ?2004h (BracketedPaste ON)"
                } else {
                    "CSI ?2004l (BracketedPaste OFF)"
                });
            }
            "1" => {
                self.application_cursor_decckm = enable;
                self.record_escape_sequence(if enable {
                    "CSI ?1h (DECCKM ON)"
                } else {
                    "CSI ?1l (DECCKM OFF)"
                });
            }
            "67" => self.backarrow_key_67 = enable,
            "1007" => self.mouse_alternate_scroll_1007 = enable,
            "1000" => {
                self.mouse_report_level = if enable {
                    super::MouseReportLevel::Press
                } else if self.mouse_report_level == super::MouseReportLevel::Press {
                    super::MouseReportLevel::None
                } else {
                    self.mouse_report_level
                };
                self.mouse_tracking_mode = self.mouse_report_level != super::MouseReportLevel::None;
                self.record_escape_sequence(if enable {
                    "CSI ?1000h (MousePress ON)"
                } else {
                    "CSI ?1000l (MousePress OFF)"
                });
            }
            "1002" => {
                self.mouse_report_level = if enable {
                    super::MouseReportLevel::Drag
                } else if self.mouse_report_level == super::MouseReportLevel::Drag {
                    super::MouseReportLevel::None
                } else {
                    self.mouse_report_level
                };
                self.mouse_tracking_mode = self.mouse_report_level != super::MouseReportLevel::None;
                self.record_escape_sequence(if enable {
                    "CSI ?1002h (MouseDrag ON)"
                } else {
                    "CSI ?1002l (MouseDrag OFF)"
                });
            }
            "1003" => {
                self.mouse_report_level = if enable {
                    super::MouseReportLevel::Motion
                } else if self.mouse_report_level == super::MouseReportLevel::Motion {
                    super::MouseReportLevel::None
                } else {
                    self.mouse_report_level
                };
                self.mouse_tracking_mode = self.mouse_report_level != super::MouseReportLevel::None;
                self.record_escape_sequence(if enable {
                    "CSI ?1003h (MouseMotion ON)"
                } else {
                    "CSI ?1003l (MouseMotion OFF)"
                });
            }
            "1006" => {
                self.mouse_sgr_1006 = enable;
                self.record_escape_sequence(if enable {
                    "CSI ?1006h (MouseSGR ON)"
                } else {
                    "CSI ?1006l (MouseSGR OFF)"
                });
            }
            "1004" => self.focus_reporting_1004 = enable,
            "2026" => {
                self.synchronized_output_2026 = enable;
                self.record_escape_sequence(if enable {
                    "CSI ?2026h (SyncOutput ON)"
                } else {
                    "CSI ?2026l (SyncOutput OFF)"
                });
            }
            "2027" => {
                self.grapheme_cluster_2027 = enable;
                self.record_escape_sequence(if enable {
                    "CSI ?2027h (GraphemeCluster ON)"
                } else {
                    "CSI ?2027l (GraphemeCluster OFF)"
                });
            }
            "2031" => {
                self.report_color_scheme_2031 = enable;
                self.record_escape_sequence(if enable {
                    "CSI ?2031h (ColorSchemeNotify ON)"
                } else {
                    "CSI ?2031l (ColorSchemeNotify OFF)"
                });
            }
            "2048" => {
                self.in_band_size_2048 = enable;
                self.record_escape_sequence(if enable {
                    "CSI ?2048h (InBandResize ON)"
                } else {
                    "CSI ?2048l (InBandResize OFF)"
                });
            }
            _ => {}
        }
    }

    /// Dispatches one complete `CSI`; `csi_rest` is its parameter, intermediate and final bytes.
    fn scan_csi_sequence(&mut self, csi_rest: &str) {
        if matches!(csi_rest, "2J" | "3J") {
            self.line_size_attrs.clear();
            if csi_rest == "2J" {
                self.osc8.clear_visible(self.is_alternate_screen());
            } else if !self.is_alternate_screen() {
                self.clear_scrollback_tail();
                self.osc8.clear_scrollback();
            }
            return;
        }
        if let Some(params) = csi_rest.strip_suffix('S')
            && params.bytes().all(|b| b.is_ascii_digit() || b == b';')
        {
            self.scroll_dirty = true;
            return;
        }
        if let Some(rest) = csi_rest.strip_prefix('?') {
            let param_len = rest
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == ';')
                .count();
            if param_len > 0 {
                let params_str = &rest[..param_len];
                let suffix = &rest[param_len..];
                if let Some(enable) = suffix
                    .strip_prefix('h')
                    .map(|_| true)
                    .or_else(|| suffix.strip_prefix('l').map(|_| false))
                {
                    for tok in params_str.split(';').filter(|s| !s.is_empty()) {
                        self.apply_decset_private_mode(tok, enable);
                    }
                    return;
                }
            }
            if rest.starts_with("996n") {
                let code = self.color_scheme_code();
                self.pending_query_responses
                    .push(format!("\x1b[?997;{code}n").into_bytes());
                self.record_escape_sequence(format!("CSI ?996n -> ?997;{code}n"));
            } else if rest.starts_with('u') {
                let flags = self.kitty_keyboard_flags();
                self.pending_query_responses
                    .push(format!("\x1b[?{flags}u").into_bytes());
                self.record_escape_sequence(format!("CSI ?u -> ?{flags}u"));
            } else {
                let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                if !digits.is_empty()
                    && rest[digits.len()..].starts_with("$p")
                    && let Ok(mode) = digits.parse::<u16>()
                {
                    let ps = self.decrpm_private_mode_state(mode);
                    self.pending_query_responses
                        .push(format!("\x1b[?{mode};{ps}$y").into_bytes());
                }
            }
            return;
        }

        let rest = csi_rest;
        if rest.starts_with("5n") {
            self.pending_query_responses.push(b"\x1b[0n".to_vec());
        } else if rest.starts_with("6n") {
            let (r, c) = self.parser.screen().cursor_position();
            self.pending_query_responses
                .push(format!("\x1b[{};{}R", r + 1, c + 1).into_bytes());
        } else if rest.starts_with('c') || rest.starts_with("0c") {
            self.pending_query_responses.push(b"\x1b[?62;22c".to_vec());
        } else if let Some(after_gt) = rest.strip_prefix('>') {
            let digits: String = after_gt
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            let tail = &after_gt[digits.len()..];
            if tail.starts_with('u') {
                let flags = digits.parse::<u8>().unwrap_or(0) & 0x1F;
                let stack = self.kitty_keyboard_stack_mut();
                if stack.len() >= 16 {
                    stack.remove(0);
                }
                stack.push(flags);
            } else if tail.starts_with('c') && (digits.is_empty() || digits == "0") {
                self.pending_query_responses
                    .push(b"\x1b[>62;260;0c".to_vec());
                self.record_escape_sequence("CSI >c -> >62;260;0c".to_string());
            } else if tail.starts_with('q') && (digits.is_empty() || digits == "0") {
                self.pending_query_responses.push(
                    format!("\x1bP>|bilterm({})\x1b\\", env!("BILTERM_VERSION")).into_bytes(),
                );
                self.record_escape_sequence("CSI >q -> XTVERSION".to_string());
            }
        } else if let Some(after_lt) = rest.strip_prefix('<') {
            let digits: String = after_lt
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if after_lt[digits.len()..].starts_with('u') {
                let count = digits.parse::<usize>().unwrap_or(1).max(1);
                let stack = self.kitty_keyboard_stack_mut();
                // Untrusted count: the stack is fully popped after `len` iterations.
                for _ in 0..count.min(stack.len().max(1)) {
                    if stack.len() > 1 {
                        stack.pop();
                    } else if let Some(first) = stack.first_mut() {
                        *first = 0;
                    } else {
                        stack.push(0);
                    }
                }
            }
        } else if let Some(after_eq) = rest.strip_prefix('=') {
            let param_str: String = after_eq
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == ';')
                .collect();
            if !param_str.is_empty() && after_eq[param_str.len()..].starts_with('u') {
                let mut parts = param_str.split(';');
                let flags = parts
                    .next()
                    .and_then(|s| s.parse::<u8>().ok())
                    .unwrap_or(0)
                    & 0x1F;
                let mode = parts
                    .next()
                    .and_then(|s| s.parse::<u8>().ok())
                    .unwrap_or(1);
                let stack = self.kitty_keyboard_stack_mut();
                if stack.is_empty() {
                    stack.push(0);
                }
                if let Some(top) = stack.last_mut() {
                    match mode {
                        2 => *top |= flags,
                        3 => *top &= !flags,
                        _ => *top = flags,
                    }
                }
            }
        } else {
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !digits.is_empty()
                && rest[digits.len()..].starts_with("$p")
                && let Ok(mode) = digits.parse::<u16>()
            {
                let ps = match mode {
                    4 | 20 => 2u8,
                    _ => 0u8,
                };
                self.pending_query_responses
                    .push(format!("\x1b[{mode};{ps}$y").into_bytes());
            } else {
                let sgr_params: String = rest
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || *c == ';' || *c == ':')
                    .collect();
                if rest[sgr_params.len()..].starts_with('m') {
                    self.apply_extended_sgr(&sgr_params);
                }
            }
        }
    }

    fn decrpm_private_mode_state(&self, mode: u16) -> u8 {
        let is_set = match mode {
            1 => self.is_application_cursor(),
            7 => true,
            25 => !self.parser.screen().hide_cursor(),
            47 | 1047 | 1049 => self.is_alternate_screen(),
            67 => self.backarrow_key_67,
            1000 | 1002 | 1003 | 1006 => self.is_mouse_sgr_or_tracking(),
            1004 => self.focus_reporting_1004,
            1007 => self.mouse_alternate_scroll_1007,
            2004 => self.is_bracketed_paste(),
            2026 => self.synchronized_output_2026,
            2027 => self.grapheme_cluster_2027,
            2031 => self.report_color_scheme_2031,
            2048 => self.in_band_size_2048,
            _ => return 0,
        };
        if is_set { 1 } else { 2 }
    }

    fn apply_extended_sgr(&mut self, params: &str) {
        if params.is_empty() {
            self.active_underline_kind = UnderlineKind::None;
            self.active_underline_color = None;
            self.active_overline = false;
            return;
        }
        let tokens: Vec<&str> = params.split(';').collect();
        let mut idx = 0usize;
        while idx < tokens.len() {
            let tok = tokens[idx];
            if let Some(sub) = tok.strip_prefix("4:") {
                self.active_underline_kind = match sub {
                    "0" => UnderlineKind::None,
                    "1" => UnderlineKind::Single,
                    "2" => UnderlineKind::Double,
                    "3" => UnderlineKind::Curly,
                    "4" => UnderlineKind::Dotted,
                    "5" => UnderlineKind::Dashed,
                    _ => UnderlineKind::Single,
                };
                if self.active_underline_kind.is_underlined() {
                    self.last_styled_underline_kind = self.active_underline_kind;
                }
            } else if let Some(sub) = tok.strip_prefix("58:2:") {
                let nums: Vec<u8> = sub
                    .split(':')
                    .filter(|s| !s.is_empty())
                    .filter_map(|s| s.parse::<u8>().ok())
                    .collect();
                if nums.len() >= 3 {
                    let n = nums.len();
                    let rgb = RgbTriplet::new(nums[n - 3], nums[n - 2], nums[n - 1]);
                    self.active_underline_color = Some(rgb);
                    self.last_styled_underline_color = Some(rgb);
                }
            } else if matches!(tok, "38" | "48") && idx + 1 < tokens.len() {
                match tokens[idx + 1] {
                    "5" => idx += 2,
                    "2" => idx += 4,
                    _ => {}
                }
            } else if tok == "58" && idx + 4 < tokens.len() && tokens[idx + 1] == "2" {
                if let (Ok(r), Ok(g), Ok(b)) = (
                    tokens[idx + 2].parse::<u8>(),
                    tokens[idx + 3].parse::<u8>(),
                    tokens[idx + 4].parse::<u8>(),
                ) {
                    let rgb = RgbTriplet::new(r, g, b);
                    self.active_underline_color = Some(rgb);
                    self.last_styled_underline_color = Some(rgb);
                }
                idx += 4;
            } else if tok == "58" && idx + 2 < tokens.len() && tokens[idx + 1] == "5" {
                idx += 2;
            } else {
                match tok {
                    "0" | "" => {
                        self.active_underline_kind = UnderlineKind::None;
                        self.active_underline_color = None;
                        self.active_overline = false;
                    }
                    "4" => {
                        self.active_underline_kind = UnderlineKind::Single;
                        self.last_styled_underline_kind = UnderlineKind::Single;
                    }
                    "21" => {
                        self.active_underline_kind = UnderlineKind::Double;
                        self.last_styled_underline_kind = UnderlineKind::Double;
                    }
                    "24" => self.active_underline_kind = UnderlineKind::None,
                    "53" => self.active_overline = true,
                    "55" => self.active_overline = false,
                    "59" => self.active_underline_color = None,
                    _ => {}
                }
            }
            idx += 1;
        }
    }
}

/// Splits off any trailing incomplete multi-byte UTF-8 sequence (`1..=3` bytes) at the end of a PTY read chunk
/// so markers such as `❯` (`0xE2 0x9D 0xAF`) split across two OS `read()` calls are reassembled cleanly.
pub(super) fn split_incomplete_utf8_tail(bytes: &[u8]) -> (&[u8], &[u8]) {
    let len = bytes.len();
    if len == 0 {
        return (bytes, &[]);
    }
    let mut cont = 0usize;
    while cont < 3 && cont < len && (bytes[len - 1 - cont] & 0xC0) == 0x80 {
        cont += 1;
    }
    if cont < len {
        let lead_idx = len - 1 - cont;
        let lead = bytes[lead_idx];
        let expected_len = match lead {
            0xC2..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF4 => 4,
            _ => 0,
        };
        if expected_len > cont + 1 {
            return (&bytes[..lead_idx], &bytes[lead_idx..]);
        }
    }
    (bytes, &[])
}

/// vt100-ctt implements `ESC 7` / `ESC 8` (DECSC / DECRC) but ignores the equivalent bare
/// `CSI s` / `CSI u` (SCOSC / SCORC), so agents that save/restore the cursor that way drift and
/// scroll. Input is whole sequences, so a literal bare `ESC [ s` / `ESC [ u` is exactly those.
/// Parameterised forms (`CSI ? u`, `CSI > 1 u`, `CSI 1;2 s` DECSLRM) are left untouched.
pub(super) fn map_scosc_scorc_to_decsc_decrc(bytes: Vec<u8>) -> Vec<u8> {
    if !bytes.windows(3).any(|w| w == b"\x1b[s" || w == b"\x1b[u") {
        return bytes;
    }
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0x1b && bytes.get(i + 1) == Some(&b'[') && matches!(bytes.get(i + 2), Some(b's' | b'u')) {
            out.extend_from_slice(if bytes[i + 2] == b's' { b"\x1b7" } else { b"\x1b8" });
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    out
}

/// Rewrites extended SGR sub-parameters (`4:1..4:5` -> `4`, `4:0` -> `24`, and strips `58;2;r;g;b` / `58:2:...`)
/// so `vt100_ctt::Parser` applies standard attributes. Input is whole sequences (the framer withholds
/// partial ones and removes APC / DCS envelopes before this stage).
pub(super) fn normalize_extended_sgr_for_vt100(bytes: &[u8]) -> Vec<u8> {
    let raw_cow = std::str::from_utf8(bytes)
        .map(std::borrow::Cow::Borrowed)
        .unwrap_or_else(|_| String::from_utf8_lossy(bytes));
    let raw_text = raw_cow.as_ref();
    let text = raw_text;
    if !text.contains("\x1b[")
        || (!text.contains("4:") && !text.contains("58") && !text.contains("38:") && !text.contains("48:"))
    {
        return text.as_bytes().to_vec();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find("\x1b[") {
        out.push_str(&rest[..pos]);
        out.push_str("\x1b[");
        let after_csi = &rest[pos + 2..];
        let param_len = after_csi
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == ';' || *c == ':')
            .map(char::len_utf8)
            .sum::<usize>();
        if after_csi[param_len..].starts_with('m') {
            let params = &after_csi[..param_len];
            let tokens: Vec<&str> = params.split(';').collect();
            let mut norm_tokens = Vec::with_capacity(tokens.len());
            let mut idx = 0usize;
            while idx < tokens.len() {
                let tok = tokens[idx];
                if let Some(sub) = tok.strip_prefix("4:") {
                    if sub == "0" {
                        norm_tokens.push("24".to_string());
                    } else {
                        norm_tokens.push("4".to_string());
                    }
                } else if tok.starts_with("58:") {
                    // Strip colon-style underline color for vt100-ctt
                } else if (tok.starts_with("38:2:") || tok.starts_with("48:2:")) && tok.len() > 5 {
                    let prefix = &tok[..2];
                    let nums: Vec<&str> = tok[5..].split(':').filter(|s| !s.is_empty()).collect();
                    if nums.len() >= 3 {
                        let n = nums.len();
                        norm_tokens.push(format!("{prefix};2;{};{};{}", nums[n - 3], nums[n - 2], nums[n - 1]));
                    }
                } else if (tok.starts_with("38:5:") || tok.starts_with("48:5:")) && tok.len() > 5 {
                    norm_tokens.push(tok.replacen(':', ";", 2));
                } else if matches!(tok, "38" | "48") && idx + 4 < tokens.len() && tokens[idx + 1] == "2" {
                    for k in 0..=4 {
                        norm_tokens.push(tokens[idx + k].to_string());
                    }
                    idx += 4;
                } else if matches!(tok, "38" | "48") && idx + 2 < tokens.len() && tokens[idx + 1] == "5" {
                    for k in 0..=2 {
                        norm_tokens.push(tokens[idx + k].to_string());
                    }
                    idx += 2;
                } else if tok == "58" && idx + 4 < tokens.len() && tokens[idx + 1] == "2" {
                    idx += 4;
                } else if tok == "58" && idx + 2 < tokens.len() && tokens[idx + 1] == "5" {
                    idx += 2;
                } else {
                    norm_tokens.push(tok.to_string());
                }
                idx += 1;
            }
            out.push_str(&norm_tokens.join(";"));
            out.push('m');
            rest = &after_csi[param_len + 1..];
        } else {
            rest = after_csi;
        }
    }
    out.push_str(rest);
    out.into_bytes()
}
