//! Heuristics that detect an interactive password prompt on the canvas.

use super::CompositePane;

impl CompositePane {
    /// Checks whether the text on the active `OutputCanvas` cursor row looks like an interactive
    /// password/passphrase prompt (`[sudo] password for ...:`, `[sudo: authenticate] Password:`,
    /// `Password:`, `Enter passphrase for key ...:`).
    pub fn canvas_cursor_line_looks_like_password_prompt(&self) -> bool {
        let (cur_r, cur_c) = self.vt.cursor_position();
        if cur_c == 0 {
            return false;
        }
        let full_row = self.vt.row_text(cur_r);
        if !full_row.contains(':') && !full_row.contains('：') {
            return false;
        }
        let (_, cols) = self.vt.size();
        let mut line = String::with_capacity(usize::from(cols));
        if cur_r > 0 {
            let prev = self.vt.row_text(cur_r - 1);
            if prev.to_ascii_lowercase().contains("[sudo") {
                line.push_str(prev.trim());
                line.push(' ');
            }
        }
        for c in 0..(cur_c + 1).min(cols) {
            if let Some(cell) = self.vt.cell_view(cur_r, c) {
                line.push_str(if cell.grapheme.is_empty() { " " } else { cell.grapheme });
            }
        }
        [line.trim(), full_row.trim()].into_iter().any(|cand| {
            let lower = cand.to_ascii_lowercase();
            (lower.ends_with(':') || lower.ends_with('：'))
                && ["password", "passphrase", "[sudo", "doas (", "verification code"]
                    .iter()
                    .any(|kw| lower.contains(kw))
        })
    }

    /// Returns `true` when an interactive password prompt (`[sudo] password...`, `Password:`)
    /// is actively running on the canvas and must never be bypassed by `force_command_prompt`.
    pub fn is_active_canvas_password_prompt(&self) -> bool {
        !self.vt.is_alternate_screen()
            && (!self.line_discipline.echo_enabled
                || self.prompt.running_command.is_some()
                || self.line_discipline.has_foreground_subcommand()
                || self.line_discipline.osc133_executing)
            && (self.cleared_canvas_password_lock || self.canvas_cursor_line_looks_like_password_prompt())
    }

    /// Clears the visible canvas (`:clear`) without lifting an active canvas password-prompt lock.
    pub fn clear_canvas(&mut self) {
        let keep_lock = self.is_active_canvas_password_prompt();
        self.process_pty_output(b"\x1b[2J\x1b[H");
        self.vt.reset_scrollback();
        self.reset_page_anchor();
        if keep_lock {
            self.cleared_canvas_password_lock = true;
        }
    }
}
