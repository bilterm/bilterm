//! Where everything in the Wall window and its notice is; the renderer and the mouse share it.

use ratatui::layout::Rect;

use super::WallScope;

/// Footer chips.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WallChip {
    Send,
    Copy,
    Reuse,
    Resend,
    Cancel,
    Retry,
    Delete,
    Search,
    Yes,
    No,
}

impl WallChip {
    pub fn label(self) -> &'static str {
        match self {
            Self::Send => "[Enter:Send]",
            Self::Copy => "[y:Copy]",
            Self::Reuse => "[e:Reuse]",
            Self::Resend => "[r:Resend]",
            Self::Cancel => "[c:Cancel]",
            Self::Retry => "[R:Retry]",
            Self::Delete => "[x:Del]",
            Self::Search => "[/:Search]",
            Self::Yes => "[y:Yes]",
            Self::No => "[n:No]",
        }
    }
}

/// Rows of the input box.
pub const INPUT_ROWS: u16 = 3;
/// Column of the chips in the confirm footer (the question sits before them).
const CONFIRM_CHIPS_AT: u16 = 34;
/// Width of `[y:Yes] [n:No]` so both chips stay visible even at `MIN_W`.
const CONFIRM_CHIPS_W: u16 = 14;

#[derive(Clone, Debug, Default)]
pub struct WallLayout {
    pub inner: Rect,
    pub scopes: Vec<(WallScope, Rect)>,
    pub input: Rect,
    /// History header with the search box.
    pub search: Rect,
    pub list: Rect,
    /// Rule line plus the selected message's text and per-pane states.
    pub details: Option<Rect>,
    pub footer: Rect,
    pub chips: Vec<(WallChip, Rect)>,
}

/// The layout of the window `outer` (frame included).
pub fn layout(outer: Rect, details: bool, confirm: bool) -> WallLayout {
    let inner = Rect::new(
        outer.x.saturating_add(1),
        outer.y.saturating_add(1),
        outer.width.saturating_sub(2),
        outer.height.saturating_sub(2),
    );
    let row = |dy: u16| Rect::new(inner.x, inner.y.saturating_add(dy), inner.width, 1).intersection(inner);
    let mut scopes = Vec::new();
    let mut x = inner.x;
    for scope in WallScope::ALL {
        let w = scope.label().len() as u16 + 2;
        scopes.push((scope, Rect::new(x, inner.y, w, 1).intersection(inner)));
        x = x.saturating_add(w + 1);
    }
    let input = Rect::new(inner.x, inner.y.saturating_add(1), inner.width, INPUT_ROWS).intersection(inner);
    let search = row(1 + INPUT_ROWS);
    let footer = row(inner.height.saturating_sub(1));
    let top = 2 + INPUT_ROWS;
    let room = inner.height.saturating_sub(top + 1);
    let detail_rows = if details && room >= 5 { room / 2 + 1 } else { 0 };
    let list = Rect::new(inner.x, inner.y.saturating_add(top), inner.width, room - detail_rows).intersection(inner);
    let details = (detail_rows > 0)
        .then(|| Rect::new(inner.x, list.y + list.height, inner.width, detail_rows).intersection(inner));
    let (wanted, mut x): (&[WallChip], u16) = if confirm {
        let offset = CONFIRM_CHIPS_AT.min(inner.width.saturating_sub(CONFIRM_CHIPS_W));
        (&[WallChip::Yes, WallChip::No], inner.x.saturating_add(offset))
    } else {
        use WallChip as C;
        (&[C::Send, C::Copy, C::Reuse, C::Resend, C::Cancel, C::Retry, C::Delete, C::Search], inner.x)
    };
    let mut chips = Vec::new();
    for &chip in wanted {
        let w = chip.label().len() as u16;
        if x.saturating_add(w) > inner.right() {
            break;
        }
        chips.push((chip, Rect::new(x, footer.y, w, 1)));
        x += w + 1;
    }
    WallLayout { inner, scopes, input, search, list, details, footer, chips }
}

/// The input text wrapped to `width` columns: byte ranges of each visual line, and the line and
/// column of the cursor.
pub fn wrap_input(text: &str, cursor: usize, width: usize) -> (Vec<(usize, usize)>, (usize, usize)) {
    let width = width.max(2);
    let mut lines = Vec::new();
    let mut at = (0, 0);
    let (mut start, mut col) = (0, 0);
    for (i, c) in text.char_indices() {
        let w = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
        // The last column is left for the cursor.
        if c != '\n' && col + w >= width {
            lines.push((start, i));
            (start, col) = (i, 0);
        }
        if i == cursor {
            at = (lines.len(), col);
        }
        if c == '\n' {
            lines.push((start, i));
            (start, col) = (i + 1, 0);
        } else {
            col += w;
        }
    }
    if cursor >= text.len() {
        at = (lines.len(), col);
    }
    lines.push((start, text.len()));
    (lines, at)
}

/// The pop-up notice: top right of the workspace.
pub fn notice_rect(ws: Rect) -> Rect {
    let w = ws.width.min(56);
    let h = ws.height.min(5);
    Rect::new(ws.right().saturating_sub(w), ws.y, w, h)
}

/// `[Dismiss]` and `[Open wall]` on the notice.
pub fn notice_buttons(notice: Rect) -> (Rect, Rect) {
    let y = notice.y + notice.height.saturating_sub(2);
    let dismiss = Rect::new(notice.x + 2, y, 9, 1).intersection(notice);
    let open = Rect::new(notice.x + 12, y, 11, 1).intersection(notice);
    (dismiss, open)
}
