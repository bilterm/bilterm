//! Draws the popup prompt editor (`Modal::PromptPopup`): a frame naming the target pane, the
//! shared editor painted through a private terminal grid (or the history list), and footer chips.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

use crate::config::BiltermConfig;
use crate::input::prompt_popup::{EDIT_CHIPS, HISTORY_FOOTER, history_first_row, popup_areas};
use crate::ui::find_ui::render_frame;
use crate::ui::glyphs::GlyphSet;
use crate::ui::theme::ThemePalette;
use crate::vt::VtParser;
use crate::wm::WindowManager;

pub(super) fn render_prompt_popup(
    wm: &WindowManager,
    workspace_area: Rect,
    cfg: &BiltermConfig,
    palette: &ThemePalette,
    glyphs: &GlyphSet,
    buf: &mut Buffer,
) {
    if !wm.is_prompt_popup_visible() {
        return;
    }
    let Some(outer) = wm.active_modal_rect(workspace_area) else { return };
    let title = match wm.prompt_popup_target_label() {
        Some(target) => format!(" PROMPT -> {target} "),
        None => " PROMPT -> (target pane closed) ".to_string(),
    };
    render_frame(&title, outer, workspace_area, cfg, palette, glyphs, buf);
    let (body, footer) = popup_areas(outer);
    if body.width == 0 || body.height == 0 {
        return;
    }
    let base = Style::default().fg(palette.text_fg.unwrap_or(Color::White)).bg(palette.window_frame_bg);
    let chip = base.fg(palette.prompt_prefix_fg);
    buf.set_style(crate::wm::inset_window_frame(outer), base);
    if let Some(view) = wm.prompt_popup_history() {
        let first = history_first_row(view.selected, body.height);
        for row in 0..body.height {
            let index = first + usize::from(row);
            let line = match view.entries.get(index) {
                Some(entry) => {
                    let lines = entry.lines().count();
                    let head = entry.lines().next().unwrap_or_default();
                    format!("{:>3}  [{lines}L] {head}", index + 1)
                }
                None if index == 0 => "  no prompts sent yet".to_string(),
                None => continue,
            };
            let style = if index == view.selected && !view.entries.is_empty() { base.add_modifier(Modifier::REVERSED) } else { base };
            let line: String = line.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
            buf.set_stringn(body.x, body.y + row, line, usize::from(body.width), style);
        }
        if footer.height > 0 {
            buf.set_stringn(footer.x, footer.y, HISTORY_FOOTER, usize::from(footer.width), chip);
        }
        return;
    }
    if let Some(editor) = wm.prompt_popup_editor() {
        paint_editor(&mut editor.borrow_mut(), body, base, buf);
    }
    let mut x = footer.x;
    for (label, _) in EDIT_CHIPS {
        if footer.height == 0 || x >= footer.right() {
            break;
        }
        buf.set_stringn(x, footer.y, label, usize::from(footer.right() - x), chip);
        x += label.chars().count() as u16 + 1;
    }
}

fn paint_editor(ed: &mut crate::editor::EditorState, area: Rect, base: Style, buf: &mut Buffer) {
    let mut vt = VtParser::new(area.height, area.width, 0);
    let ansi = ed.render(area.height, area.width);
    vt.process(ansi.as_bytes());
    let cursor = vt.is_cursor_visible().then(|| vt.cursor_position());
    for row in 0..area.height {
        for col in 0..area.width {
            let Some(cell) = vt.cell_view(row, col) else { continue };
            let Some(dst) = buf.cell_mut((area.x + col, area.y + row)) else { continue };
            if cell.is_wide_continuation() {
                dst.set_symbol("");
                continue;
            }
            let mut style = cell.to_ratatui_style();
            if style.fg == Some(Color::Reset) {
                style.fg = base.fg;
            }
            if style.bg == Some(Color::Reset) {
                style.bg = base.bg;
            }
            if cursor == Some((row, col)) {
                style = style.add_modifier(Modifier::REVERSED);
            }
            dst.set_symbol(if cell.grapheme.is_empty() { " " } else { cell.grapheme });
            dst.set_style(style);
        }
    }
}
