//! The one source of the tray strip layout (`TR1`): the TUI renderer, the GUI renderer and the
//! mouse planner all read [`TrayLayout`]; none computes its own rectangle.

use ratatui::layout::Rect;
use unicode_width::UnicodeWidthStr;

use crate::pane::PaneId;
use crate::vt::sanitize_display;
use crate::wm::WindowManager;
use crate::wm::tray::TrayTarget;

/// Columns of the `TRAY` label including its trailing gap.
pub const LABEL_COLS: u16 = 5;
/// Columns of an overflow marker including its gap.
const MARKER_COLS: u16 = 2;
/// Longest window title shown in a chip.
pub const TITLE_CHARS: usize = 16;

/// One chip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChipLayout {
    /// 0-based item index.
    pub item: usize,
    pub rect: Rect,
    /// `[<n> <title>]`, already clipped to `rect.width`.
    pub text: String,
    pub window: PaneId,
}

/// Where a pointer position landed on the strip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayHit {
    Outside,
    Label,
    /// The `<` marker (more items to the left).
    Left,
    /// The `>` marker (more items to the right).
    Right,
    Chip(usize),
}

/// Strip geometry for one frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayLayout {
    pub strip: Rect,
    pub label: Rect,
    pub left: Option<Rect>,
    pub right: Option<Rect>,
    pub chips: Vec<ChipLayout>,
}

fn chip_text(index: usize, title: &str) -> String {
    format!("[{} {}]", index + 1, title)
}

impl TrayLayout {
    /// Lays `titles` (one per item, in order) into `strip`, keeping `cursor` visible.
    pub fn compute(strip: Rect, titles: &[(PaneId, String)], cursor: usize) -> Self {
        let label_w = LABEL_COLS.min(strip.width);
        let label = Rect::new(strip.x, strip.y, label_w, strip.height);
        let start = strip.x + label_w;
        let end = strip.x + strip.width;
        let avail = end.saturating_sub(start);
        let n = titles.len();
        let widths: Vec<u16> = titles
            .iter()
            .enumerate()
            .map(|(i, (_, t))| chip_text(i, t).width().min(usize::from(u16::MAX)) as u16)
            .collect();
        let cursor = cursor.min(n.saturating_sub(1));
        let run = |s: usize, e: usize| -> u32 {
            (s..=e).map(|i| u32::from(widths[i])).sum::<u32>() + (e - s) as u32
        };
        let mut first = 0;
        if n > 0 {
            first = cursor;
            for s in 0..=cursor {
                let left_cost = if s > 0 { u32::from(MARKER_COLS) } else { 0 };
                let right_cost = if cursor + 1 < n { u32::from(MARKER_COLS) } else { 0 };
                if run(s, cursor) + left_cost + right_cost <= u32::from(avail) {
                    first = s;
                    break;
                }
            }
        }
        let mut chips = Vec::new();
        let mut x = start;
        let left = (first > 0 && avail >= MARKER_COLS).then(|| Rect::new(start, strip.y, 1, 1));
        if first > 0 {
            x = x.saturating_add(MARKER_COLS.min(avail));
        }
        let mut last_placed = None;
        for i in first..n {
            let reserve = if i + 1 < n { MARKER_COLS } else { 0 };
            let want = widths[i];
            let room = end.saturating_sub(x).saturating_sub(reserve);
            let w = if i == cursor { want.min(room.max(4.min(end.saturating_sub(x)))) } else { want };
            if w > room && i != cursor || w == 0 {
                break;
            }
            let text = clip(&chip_text(i, &titles[i].1), usize::from(w));
            chips.push(ChipLayout { item: i, rect: Rect::new(x, strip.y, w, 1), text, window: titles[i].0 });
            x += w + 1;
            last_placed = Some(i);
        }
        let more = last_placed.is_some_and(|l| l + 1 < n);
        let right = more.then(|| Rect::new(end.saturating_sub(1), strip.y, 1, 1));
        Self { strip, label, left, right, chips }
    }

    /// Hit test in cells.
    pub fn hit(&self, col: u16, row: u16) -> TrayHit {
        let inside = |r: Rect| col >= r.x && col < r.x + r.width && row >= r.y && row < r.y + r.height;
        if !inside(self.strip) {
            return TrayHit::Outside;
        }
        if let Some(c) = self.chips.iter().find(|c| inside(c.rect)) {
            return TrayHit::Chip(c.item);
        }
        if self.left.is_some_and(inside) {
            return TrayHit::Left;
        }
        if self.right.is_some_and(inside) {
            return TrayHit::Right;
        }
        if inside(self.label) {
            return TrayHit::Label;
        }
        TrayHit::Outside
    }
}

fn clip(s: &str, width: usize) -> String {
    if s.width() <= width {
        return s.to_string();
    }
    let mut out = String::new();
    for ch in s.chars() {
        if out.width() + unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0) + 2 > width {
            break;
        }
        out.push(ch);
    }
    out.push_str("~]");
    out
}

impl WindowManager {
    /// ASCII-only status badges for one minimized tray item (`TR2`):
    /// `!` (attention), `B`/`E`/`D` (`Blocked`/`Errored`/`Done`), `*` (unread bell or new output).
    pub fn tray_item_badges(&self, id: PaneId, min_bytes: usize) -> String {
        let mut s = String::new();
        if self.pane_needs_attention(id) {
            s.push('!');
        }
        match self.agent_state(id) {
            Some(crate::wm::agent_state::AgentState::Blocked) => s.push('B'),
            Some(crate::wm::agent_state::AgentState::Errored) => s.push('E'),
            Some(crate::wm::agent_state::AgentState::Done) => s.push('D'),
            _ => {}
        }
        if let Some(p) = self.panes.get(&id)
            && (p.vt().unread_bell() || p.vt().total_bytes_processed() > min_bytes)
        {
            s.push('*');
        }
        s
    }

    /// ASCII-only status badges for the minimized quick terminal (`QT3`):
    /// `PW` (password prompt pending), `*` (unread bell or new output).
    pub fn tray_quick_badges(&self, min_bytes: usize) -> String {
        let mut s = String::new();
        if self.quick_terminal.pane.is_password_prompt() {
            s.push_str("PW");
        }
        let vt = self.quick_terminal.pane.vt();
        if vt.unread_bell() || vt.total_bytes_processed() > min_bytes {
            s.push('*');
        }
        s
    }

    /// The strip layout for the real workspace area `real_ws`; `None` when no strip is shown.
    pub fn tray_layout(&self, real_ws: Rect) -> Option<TrayLayout> {
        let strip = self.tray_strip_rect(real_ws)?;
        let titles: Vec<(PaneId, String)> = self
            .window_manage
            .tray
            .items
            .iter()
            .map(|it| match it.target {
                TrayTarget::Window(id) => {
                    let raw = self.panes.get(&id).map(|p| p.title().to_string()).unwrap_or_default();
                    let title = sanitize_display(&raw, TITLE_CHARS);
                    // `<glyph> <label> <title>`: the agent or program leads the chip, ASCII badges trail.
                    let lead = self.pane_badge_text(id).map_or(title.clone(), |b| format!("{b} {title}"));
                    let status = self.tray_item_badges(id, it.min_bytes);
                    let label = if status.is_empty() { lead } else { format!("{lead} {status}") };
                    (id, label)
                }
                TrayTarget::QuickTerminal => {
                    let lead = "Q quick";
                    let status = self.tray_quick_badges(it.min_bytes);
                    let label = if status.is_empty() { lead.to_string() } else { format!("{lead} {status}") };
                    (0, label)
                }
            })
            .collect();
        Some(TrayLayout::compute(strip, &titles, self.window_manage.tray.cursor))
    }

    /// Hit test the strip at `(col, row)` for workspace `real_ws`.
    pub fn tray_hit(&self, real_ws: Rect, col: u16, row: u16) -> TrayHit {
        self.tray_layout(real_ws).map_or(TrayHit::Outside, |l| l.hit(col, row))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(n: usize) -> Vec<(PaneId, String)> {
        (0..n).map(|i| (i + 1, format!("window-{i}"))).collect()
    }

    #[test]
    fn few_items_fit_without_markers() {
        let l = TrayLayout::compute(Rect::new(0, 9, 80, 1), &titles(3), 0);
        assert_eq!(l.chips.len(), 3);
        assert!(l.left.is_none() && l.right.is_none());
        assert_eq!(l.hit(0, 9), TrayHit::Label);
        assert_eq!(l.hit(l.chips[1].rect.x, 9), TrayHit::Chip(1));
        assert_eq!(l.hit(0, 8), TrayHit::Outside);
    }

    #[test]
    fn overflow_scrolls_to_keep_the_cursor_visible() {
        let strip = Rect::new(0, 0, 40, 1);
        let l = TrayLayout::compute(strip, &titles(9), 8);
        assert!(l.left.is_some() && l.right.is_none());
        assert!(l.chips.iter().any(|c| c.item == 8));
        let l0 = TrayLayout::compute(strip, &titles(9), 0);
        assert!(l0.left.is_none() && l0.right.is_some());
        assert_eq!(l0.chips[0].item, 0);
        for l in [&l, &l0] {
            for c in &l.chips {
                assert!(c.rect.x + c.rect.width <= strip.width);
            }
        }
    }

    #[test]
    fn narrow_strip_never_overflows() {
        for w in 5..30 {
            let l = TrayLayout::compute(Rect::new(0, 0, w, 1), &titles(4), 2);
            for c in &l.chips {
                assert!(c.rect.x + c.rect.width <= w, "w={w}");
            }
        }
    }
}
