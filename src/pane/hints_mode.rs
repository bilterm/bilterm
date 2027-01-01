//! QuickSelect 3270 Field Hints (`ECO-01`, `LINK-03`): the hint list and what picking one does in
//! the pane. Opening a link needs the `WindowManager` (`wm/hints.rs`).

use crate::links::{LinkSpan, LinkTarget};
use crate::pane::CompositePane;
use crate::vt::url_detect::RowText;
use crate::vt::{CanvasHint, CanvasHintKind, hint_index_to_label};

/// What a label on a link hint does (`[links] hints_default`, `Tab`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum HintsMode {
    #[default]
    Open,
    Insert,
}

/// Keyboard-driven QuickSelect 3270 Field Hints overlay state (`Alt+F` / `:hints`, `ECO-01`).
#[derive(Clone, Debug, Default)]
pub struct HintsModeState {
    pub active: bool,
    pub hints: Vec<CanvasHint>,
    pub typed_prefix: String,
    pub selected: usize,
    pub mode: HintsMode,
    /// The typed label held an uppercase letter: copy instead of the mode's action.
    pub copy: bool,
    /// The pane on its own was asked for hints: the workspace then scans again, even when the
    /// pane's scan found nothing.
    pub requested: bool,
    /// Built for an API caller without the write gate: `Insert` only, for everyone.
    blind: bool,
}

impl HintsModeState {
    pub fn blind(&self) -> bool {
        self.blind
    }
}

/// `a`..`z`, then `aa`..`zz`: past this, labels repeat and could not be typed.
const MAX_HINTS: usize = 26 * 27;

/// The text shown on the cells of `span`.
fn shown_text(rows: &[RowText], span: &LinkSpan) -> String {
    let mut text = String::new();
    for (r, row) in rows.iter().enumerate() {
        let r = r as u16;
        for (c, cell) in row.cells.iter().enumerate() {
            if span.start <= (r, c as u16) && (r, c as u16) <= span.end {
                text.push_str(cell);
            }
        }
    }
    text
}

impl CompositePane {
    /// Hints without any look for local files: URLs open nothing here, a label inserts.
    pub fn enter_hints_mode(&mut self) {
        self.hints_mode.requested = true;
        let spans = self.vt.visible_link_spans(&|_| false);
        self.enter_hints_with(spans, HintsMode::Insert);
    }

    /// Enters hints mode with `spans` as link hints, plus the IPv4, git SHA and path-like tokens
    /// that overlap none of them, labelled in reading order.
    pub fn enter_hints_with(&mut self, spans: Vec<LinkSpan>, mode: HintsMode) {
        let rows = self.vt.visible_row_texts();
        let cols = self.vt.size().1;
        let mut hints: Vec<CanvasHint> = self.vt.detect_visible_hints();
        hints.retain(|h| {
            h.kind != CanvasHintKind::Url
                && !spans.iter().any(|s| (h.row, h.start_col) <= s.end && s.start <= (h.row, h.end_col))
        });
        for span in spans {
            let text = shown_text(&rows, &span);
            let (row, start_col) = span.start;
            // A wrapped link's badge covers its first row segment.
            let end_col = if span.end.0 == row { span.end.1 } else { cols.saturating_sub(1) };
            let kind = match span.target {
                LinkTarget::Url(_) | LinkTarget::Osc8 { .. } => CanvasHintKind::Url,
                LinkTarget::Path { .. } => CanvasHintKind::Path,
            };
            hints.push(CanvasHint { label: String::new(), row, start_col, end_col, text, kind, link: Some(span.target) });
        }
        hints.sort_by_key(|h| (h.row, h.start_col));
        hints.truncate(MAX_HINTS);
        for (i, hint) in hints.iter_mut().enumerate() {
            hint.label = hint_index_to_label(i);
        }
        self.hints_mode.typed_prefix.clear();
        self.hints_mode.selected = 0;
        self.hints_mode.copy = false;
        self.hints_mode.blind = false;
        self.hints_mode.mode = mode;
        self.hints_mode.active = !hints.is_empty();
        self.hints_mode.hints = hints;
        if self.hints_mode.active {
            self.set_hints_status();
        } else {
            self.status_message = Some("No actionable field hints found on canvas".to_string());
        }
    }

    /// Marks the list just built as one an API caller without the write gate chose.
    pub(crate) fn mark_hints_blind(&mut self) {
        self.hints_mode.blind = true;
    }

    /// Switches what a label does, keeping the hints. A blind list never opens.
    pub fn set_hints_mode(&mut self, mode: HintsMode) {
        if self.hints_mode.blind && mode == HintsMode::Open {
            self.status_message = Some("HINTS INSERT: list made over the API; Esc, then enter hints again to open".to_string());
            return;
        }
        self.hints_mode.mode = mode;
        self.set_hints_status();
    }

    /// The mode, whether the label copies, the selected hint and the keys.
    fn set_hints_status(&mut self) {
        let state = &self.hints_mode;
        let mode = match state.mode {
            HintsMode::Open => "OPEN",
            HintsMode::Insert => "INSERT",
        };
        let copy = if state.copy { " COPY" } else { "" };
        let selected = state.hints.get(state.selected).map_or_else(String::new, |h| {
            format!(" [{}: {}]", h.label, if h.link.is_some() { "link" } else { "text" })
        });
        self.status_message = Some(format!("HINTS {mode}{copy}{selected} Tab mode, Shift+label copy, Enter, Esc"));
    }

    /// Moves the selection by `by` hints, wrapping.
    pub fn move_hint_selection(&mut self, by: isize) {
        let len = self.hints_mode.hints.len() as isize;
        if len > 0 {
            self.hints_mode.selected = (self.hints_mode.selected as isize + by).rem_euclid(len) as usize;
            self.set_hints_status();
        }
    }

    /// Takes back the last typed label letter; with none left there is nothing to copy.
    pub fn pop_hint_char(&mut self) {
        self.hints_mode.typed_prefix.pop();
        self.hints_mode.copy &= !self.hints_mode.typed_prefix.is_empty();
        self.set_hints_status();
    }

    /// Exits QuickSelect 3270 Field Hints mode (`ECO-01`).
    pub fn exit_hints_mode(&mut self) {
        self.hints_mode.active = false;
        self.hints_mode.typed_prefix.clear();
        self.status_message = Some("Exited 3270 Field Hints".to_string());
    }

    /// Accepts the hint at `idx`, inserting its text into `prompt` (when not `read_only`) and yanking via `OSC 52` (`ECO-01`).
    pub fn accept_hint_index(&mut self, idx: usize) -> Option<String> {
        let hint = self.hints_mode.hints.get(idx)?.clone();
        self.yank_hint(idx)?;
        if !self.read_only {
            self.prompt.insert_str(&hint.text);
        }
        self.status_message = Some(format!("Selected hint [{}]: {}", hint.label, hint.text));
        Some(hint.text)
    }

    /// Leaves hints mode and yanks the text of hint `idx` without inserting it.
    pub fn yank_hint(&mut self, idx: usize) -> Option<String> {
        let text = self.hints_mode.hints.get(idx)?.text.clone();
        self.hints_mode.active = false;
        self.hints_mode.typed_prefix.clear();
        self.record_yank(&text);
        self.status_message = Some(format!("Copied: {text}"));
        Some(text)
    }

    /// Processes a typed hint label character; an uppercase letter means copy. Returns the index
    /// of the hint the label now names unambiguously (`ECO-01`).
    pub fn push_hint_char(&mut self, ch: char) -> Option<usize> {
        let lower = ch.to_ascii_lowercase();
        if !lower.is_ascii_lowercase() {
            return None;
        }
        let state = &mut self.hints_mode;
        state.copy = ch.is_ascii_uppercase() || state.copy && !state.typed_prefix.is_empty();
        state.typed_prefix.push(lower);
        let prefix = state.typed_prefix.as_str();
        let mut matching = state.hints.iter().enumerate().filter(|(_, h)| h.label.starts_with(prefix));
        let Some((first, hint)) = matching.next() else {
            state.typed_prefix.clear();
            state.copy = false;
            self.set_hints_status();
            return None;
        };
        state.selected = first;
        let done = matching.next().is_none() && hint.label == prefix;
        self.set_hints_status();
        done.then_some(first)
    }
}

#[cfg(test)]
mod tests {
    use crate::links::LinkTarget;
    use crate::pane::CompositePane;
    use crate::vt::CanvasHintKind as Kind;

    use super::HintsMode;

    #[test]
    fn link_spans_and_plain_tokens_merge_in_reading_order() {
        let mut pane = CompositePane::new_headless(1, 12, 40);
        pane.process_pty_output(
            b"\r\nmain.rs:42 gone/nope.rs d974c7f 10.0.0.1\r\nsee https://example.com/0123456789/0123456789 end\r\n",
        );
        let spans = pane.vt().visible_link_spans(&|p| p.raw != "gone/nope.rs");
        pane.enter_hints_with(spans, HintsMode::Open);
        let hints = &pane.hints_mode().hints;
        let got: Vec<_> = hints.iter().map(|h| (h.label.as_str(), h.kind, h.text.as_str(), h.link.is_some())).collect();
        assert_eq!(
            got,
            [
                ("a", Kind::Path, "main.rs:42", true),
                ("b", Kind::Path, "gone/nope.rs", false),
                ("c", Kind::GitSha, "d974c7f", false),
                ("d", Kind::IpAddr, "10.0.0.1", false),
                ("e", Kind::Url, "https://example.com/0123456789/0123456789", true),
            ]
        );
        assert_eq!(hints[0].link, Some(LinkTarget::Path { raw: "main.rs".into(), line: Some(42), col: None }));
        // A wrapped link's badge covers its first row segment.
        assert_eq!((hints[4].start_col, hints[4].end_col), (4, 39));
        assert_eq!(pane.hints_mode().mode, HintsMode::Open);
        assert!(pane.hints_mode().active);
    }

    #[test]
    fn old_detector_has_no_link_and_an_empty_screen_does_not_enter() {
        let mut pane = CompositePane::new_headless(1, 6, 40);
        pane.enter_hints_with(Vec::new(), HintsMode::Open);
        assert!(!pane.hints_mode().active);
        pane.process_pty_output(b"https://a.example/x\r\n");
        assert!(pane.vt().detect_visible_hints().iter().all(|h| h.link.is_none()));
    }
}
