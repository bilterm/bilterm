//! Is an agent's input box empty? Read from its screen, positively: a state is `Empty` only when
//! the agent's own input box is found with nothing typed in it. Anything else, an unknown agent
//! included, is treated as a draft and waits.
//!
//! Only `claude` and `codex` layouts are modelled on those programs; `grok`, `agy`, `pi` and
//! `opencode` are assumptions (`docs/USER_GUIDE.md`, Wall). A wrong assumption means waiting.

use crate::pane::CompositePane;
use crate::wm::prompt_queue::{BlockedReason, classify_blocked};

/// What the screen says about typing into an agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptState {
    /// The input box is there and empty.
    Empty,
    /// Text in the box, or the box cannot be recognised.
    Draft,
    /// An approval or selection dialog is open.
    Question,
    /// The agent says it is working.
    Working,
}

#[derive(Clone, Copy)]
struct Cell {
    ch: char,
    faint: bool,
    inverse: bool,
}

struct Screen {
    rows: Vec<Vec<Cell>>,
    cursor: Option<(usize, usize)>,
}

impl Screen {
    fn read(pane: &CompositePane) -> Self {
        let vt = pane.vt();
        let (rows, cols) = vt.size();
        let rows = (0..rows)
            .map(|r| {
                (0..cols)
                    .map(|c| match vt.cell_view(r, c) {
                        Some(v) => Cell {
                            ch: v.grapheme.chars().next().unwrap_or(' '),
                            faint: vt.is_cell_faint(r, c),
                            inverse: v.inverse,
                        },
                        None => Cell { ch: ' ', faint: false, inverse: false },
                    })
                    .collect()
            })
            .collect();
        let cursor = vt.is_cursor_visible().then(|| {
            let (r, c) = vt.cursor_position();
            (usize::from(r), usize::from(c))
        });
        Self { rows, cursor }
    }

    fn text(&self, row: usize) -> String {
        self.rows[row].iter().map(|c| c.ch).collect::<String>().trim_end().to_string()
    }

    /// The non-blank rows, trimmed and lower-cased.
    fn lines(&self) -> Vec<String> {
        (0..self.rows.len()).map(|r| self.text(r).trim().to_lowercase()).filter(|l| !l.is_empty()).collect()
    }
}

/// Nothing typed: blanks, or placeholder text (faint, possibly with the drawn cursor on its first
/// character). A lone highlighted character is a draft with the cursor on it.
fn blank_or_placeholder(cells: &[Cell]) -> bool {
    let mut text = cells.iter().filter(|c| !c.ch.is_whitespace());
    let Some(first) = text.next() else { return true };
    let mut rest = text.peekable();
    let head_ok = first.faint || (first.inverse && rest.peek().is_some());
    head_ok && rest.all(|c| c.faint)
}

fn is_rule(line: &str) -> bool {
    let t = line.trim();
    (t.starts_with("───") || t.starts_with('╭') || t.starts_with('╰')) && t.chars().filter(|c| *c == '─').count() >= 10
}

/// The cells of a row inside the box sides, if it has them.
fn inside(row: &[Cell]) -> &[Cell] {
    let first = row.iter().position(|c| !c.ch.is_whitespace());
    let last = row.iter().rposition(|c| !c.ch.is_whitespace());
    match (first, last) {
        (Some(a), Some(b)) if a < b && row[a].ch == '│' && row[b].ch == '│' => &row[a + 1..b],
        _ => row,
    }
}

/// An input box between the two lowest horizontal rules, opened by a prompt marker.
fn ruled_box(s: &Screen) -> PromptState {
    let rules: Vec<usize> = (0..s.rows.len()).filter(|&r| is_rule(&s.text(r))).collect();
    let [.., top, bottom] = rules[..] else { return PromptState::Draft };
    if bottom - top < 2 || bottom - top > 13 {
        return PromptState::Draft;
    }
    // Modal editing: text typed in normal mode would be read as commands.
    if (bottom + 1..s.rows.len()).any(|r| {
        let l = s.text(r).to_lowercase();
        l.contains("-- normal --") || l.contains("-- visual")
    }) {
        return PromptState::Draft;
    }
    for r in top + 1..bottom {
        let mut cells = inside(&s.rows[r]);
        if r == top + 1 {
            let Some(at) = cells.iter().position(|c| !c.ch.is_whitespace()) else { return PromptState::Draft };
            if !matches!(cells[at].ch, '❯' | '>') {
                return PromptState::Draft;
            }
            cells = &cells[at + 1..];
        }
        if !blank_or_placeholder(cells) {
            return PromptState::Draft;
        }
    }
    PromptState::Empty
}

/// codex: the last `›` line, only placeholder and muted footer below it, the cursor at its start.
fn codex_box(s: &Screen) -> PromptState {
    let Some(at) = (0..s.rows.len()).rev().find(|&r| s.rows[r].first().is_some_and(|c| c.ch == '›')) else {
        return PromptState::Draft;
    };
    let typed = !blank_or_placeholder(&s.rows[at][1..]);
    let below = s.rows[at + 1..].iter().all(|row| row.iter().all(|c| c.ch.is_whitespace() || c.faint));
    if !typed && below && s.cursor == Some((at, 2)) { PromptState::Empty } else { PromptState::Draft }
}

/// pi: one blank line with the drawn cursor between two rules (assumed).
fn pi_box(s: &Screen) -> PromptState {
    let rules: Vec<usize> = (0..s.rows.len()).filter(|&r| is_rule(&s.text(r))).collect();
    let [.., top, bottom] = rules[..] else { return PromptState::Draft };
    if bottom != top + 2 {
        return PromptState::Draft;
    }
    let row = &s.rows[top + 1];
    let blank = row.iter().all(|c| c.ch.is_whitespace());
    if blank && row.iter().filter(|c| c.inverse).count() == 1 { PromptState::Empty } else { PromptState::Draft }
}

/// opencode: the muted `Ask anything` placeholder behind the `┃` bar, cursor on it (assumed).
fn opencode_box(s: &Screen) -> PromptState {
    for (r, row) in s.rows.iter().enumerate() {
        let Some(bar) = row.iter().position(|c| !c.ch.is_whitespace()) else { continue };
        if row[bar].ch != '┃' {
            continue;
        }
        let Some(at) = row.iter().skip(bar + 1).position(|c| !c.ch.is_whitespace()).map(|i| i + bar + 1) else {
            continue;
        };
        let text: String = row[at..].iter().map(|c| c.ch).collect();
        let muted = row[at..].iter().all(|c| c.ch.is_whitespace() || c.faint || c.ch == '┃');
        if text.starts_with("Ask anything") && muted && s.cursor == Some((r, at)) {
            return PromptState::Empty;
        }
    }
    PromptState::Draft
}

fn question_open(lines: &[String]) -> bool {
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    if matches!(
        classify_blocked(&refs),
        Some(
            BlockedReason::YesNoConfirm
                | BlockedReason::ToolApproval
                | BlockedReason::FileWritePermission
                | BlockedReason::McpPermission
                | BlockedReason::SudoPassword
        )
    ) {
        return true;
    }
    lines.iter().rev().take(12).any(|l| {
        let l = l.trim_start_matches('│').trim_start();
        ["❯ 1.", "› 1.", "> 1.", "● 1."].iter().any(|m| l.starts_with(m))
            || l.contains("esc to cancel")
            || l.contains("enter to confirm")
            || l.contains("enter to select")
    })
}

fn says_working(lines: &[String]) -> bool {
    lines.iter().rev().take(10).any(|l| {
        ["esc to interrupt", "esc interrupt", "ctrl+c to interrupt", "ctrl+c to stop"].iter().any(|m| l.contains(m))
    })
}

/// The state of `agent`'s input box on `pane`'s screen.
pub fn prompt_state(agent: &str, pane: &CompositePane) -> PromptState {
    // A scrolled view shows old output, not the prompt as it is now.
    if pane.vt().scrollback_offset() != 0 {
        return PromptState::Draft;
    }
    let screen = Screen::read(pane);
    let lines = screen.lines();
    if question_open(&lines) {
        return PromptState::Question;
    }
    if says_working(&lines) {
        return PromptState::Working;
    }
    match agent {
        "claude" | "grok" | "agy" => ruled_box(&screen),
        "codex" => codex_box(&screen),
        "pi" => pi_box(&screen),
        "opencode" => opencode_box(&screen),
        _ => PromptState::Draft,
    }
}

#[cfg(test)]
#[path = "prompt_tests.rs"]
mod tests;
