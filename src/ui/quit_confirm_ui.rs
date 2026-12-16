//! The "are you sure?" dialog shown before quitting or detaching.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::symbols::border;
use ratatui::widgets::{Block, Borders, Widget};

use crate::ui::occlusion::occlude_rect;
use crate::ui::theme::ThemePalette;
use crate::wm::WindowManager;

const NO_LABEL: &str = "[ (n)o, stay ]";
const YES_LABEL: &str = "[ (y)es ]";

/// Where the dialog and its two buttons sit on a screen of `area`.
pub struct Layout {
    pub dialog: Rect,
    pub no: Rect,
    pub yes: Rect,
}

/// Centres the dialog in `area`; the renderer and the mouse handler share this.
pub fn layout(area: Rect) -> Layout {
    let width = 52.min(area.width);
    let height = 7.min(area.height);
    let dialog = Rect::new(area.x + (area.width - width) / 2, area.y + (area.height - height) / 2, width, height);
    let row = dialog.y + height.saturating_sub(2);
    let no = Rect::new(dialog.x + 3, row, NO_LABEL.len() as u16, 1).intersection(dialog);
    let yes = Rect::new(dialog.x + 3 + NO_LABEL.len() as u16 + 3, row, YES_LABEL.len() as u16, 1).intersection(dialog);
    Layout { dialog, no, yes }
}

/// Draws the open confirmation, if any.
pub fn render(wm: &WindowManager, area: Rect, palette: &ThemePalette, buf: &mut Buffer) {
    let Some(state) = wm.quit_confirm() else { return };
    let area = area.intersection(buf.area);
    let at = layout(area);
    if at.dialog.width < 12 || at.dialog.height < 5 {
        return;
    }
    let (title, body) = wm.quit_confirm_text(state.intent);
    let frame = Style::default().fg(palette.title_fg).bg(palette.window_frame_bg).add_modifier(Modifier::BOLD);
    occlude_rect(buf, at.dialog);
    let block = Block::default()
        .title(format!(" {title} "))
        .borders(Borders::ALL)
        .border_set(if palette.is_modern_look() { border::ROUNDED } else { border::DOUBLE })
        .style(frame);
    let inner = block.inner(at.dialog);
    block.render(at.dialog, buf);
    for (i, line) in body.iter().enumerate() {
        let y = inner.y + i as u16;
        if y < at.no.y {
            buf.set_stringn(inner.x + 1, y, line, usize::from(inner.width.saturating_sub(1)), frame);
        }
    }
    let selected = Style::default().fg(palette.oia_badge_fg).bg(palette.oia_badge_bg).add_modifier(Modifier::BOLD);
    let plain = Style::default().fg(palette.title_fg).bg(palette.prompt_surface_bg);
    for (rect, label, on) in [(at.no, NO_LABEL, !state.yes), (at.yes, YES_LABEL, state.yes)] {
        if !rect.is_empty() {
            buf.set_stringn(rect.x, rect.y, label, usize::from(rect.width), if on { selected } else { plain });
        }
    }
}
