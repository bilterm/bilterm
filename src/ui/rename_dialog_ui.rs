//! Interactive TUI Rename / Move Popup Dialog renderer and hit-testing (`SES-01..05`).

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

use crate::ui::theme::ThemePalette;

use crate::ui::chrome::{ShadowStyle, render_borland_frame_styled, render_drop_shadow_styled};
use crate::ui::occlusion::occlude_rect;
use crate::ui::visual_style::{
    apply_frosted_glass_surface, polish_glass_panel_rect, render_liquid_ambient_halo,
};
use crate::wm::rename_dialog::{NEW_SESSION_LABEL, RenameDialogKind, RenameDialogState};
use crate::wm::{inset_window_frame, rect_contains, WindowManager};

/// Hit-test target inside the interactive Rename / Move dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenameDialogHit {
    /// Top-right `[X]` close button.
    Close,
    /// Click inside the editable input box at character offset `0..`.
    InputField(usize),
    /// `[ Enter: Save ]` button.
    SaveButton,
    /// `[ Esc: Cancel ]` button.
    CancelButton,
    /// `[ Ctrl+U: Clear ]` button.
    ClearButton,
    /// Session choice row (index relative to the first visible row).
    Choice(usize),
}

const MIN_W: u16 = 56;
const BASE_H: u16 = 8;
/// Most session choices shown at once; more scroll.
const MAX_LIST: usize = 6;

/// Computes the bounding [`Rect`] of the Rename / Move popup dialog within `area`: sized to its content
/// (title, subtitle, session choices), centred, and clamped so the box plus its drop shadow (2 columns
/// right, 1 row below) stays inside `area` whenever the terminal allows it.
pub fn rename_dialog_rect(area: Rect, d: &RenameDialogState) -> Rect {
    let chars = |s: &str| u16::try_from(s.chars().count()).unwrap_or(u16::MAX);
    let want_w = chars(&d.title).saturating_add(10).max(chars(&d.subtitle).saturating_add(4)).clamp(MIN_W, 80);
    let w = want_w.min(area.width.saturating_sub(2)).max(1);
    let list_n = (d.choices.len() + usize::from(d.offers_new_session())).min(MAX_LIST) as u16;
    let want_h = BASE_H + if list_n > 0 { 1 + list_n } else { 0 };
    let h = want_h.min(area.height.saturating_sub(1)).max(1);
    let slack = area.width.saturating_sub(w);
    let x = area.x + (slack / 2).min(slack.saturating_sub(2));
    let slack_y = area.height.saturating_sub(h);
    let y = area.y + (slack_y / 2).min(slack_y.saturating_sub(1));
    Rect::new(x, y, w, h)
}

/// Number of session-choice rows visible inside a dialog of this height.
pub fn choice_rows(dialog_rect: Rect) -> usize {
    usize::from(dialog_rect.height.saturating_sub(BASE_H + 1)).min(MAX_LIST)
}

/// First visible choice so the selected one (if any) stays in view.
pub fn choice_window_start(selected: Option<usize>, total: usize, rows: usize) -> usize {
    if rows == 0 || total <= rows {
        return 0;
    }
    (selected.unwrap_or(0) + 1).saturating_sub(rows).min(total - rows)
}

/// Returns the `(save_rect, cancel_rect, clear_rect)` button rectangles inside `dialog_rect`.
pub fn rename_dialog_button_rects(dialog_rect: Rect) -> (Rect, Rect, Rect) {
    let btn_y = dialog_rect.bottom().saturating_sub(2).max(dialog_rect.y);
    let save_rect = Rect::new(dialog_rect.x + 2, btn_y, 15, 1);
    let cancel_rect = Rect::new(dialog_rect.x + 19, btn_y, 15, 1);
    let clear_rect = Rect::new(dialog_rect.x + 36, btn_y, 17, 1);
    (save_rect, cancel_rect, clear_rect)
}

/// Hit-tests `(col, row)` inside `dialog_rect`.
pub fn hit_test_rename_dialog(dialog_rect: Rect, col: u16, row: u16) -> Option<RenameDialogHit> {
    if !rect_contains(dialog_rect, col, row) {
        return None;
    }
    if row == dialog_rect.y && col >= dialog_rect.right().saturating_sub(6) {
        return Some(RenameDialogHit::Close);
    }
    if dialog_rect.height >= 6 {
        let (save_r, cancel_r, clear_r) = rename_dialog_button_rects(dialog_rect);
        for (r, hit) in [
            (save_r, RenameDialogHit::SaveButton),
            (cancel_r, RenameDialogHit::CancelButton),
            (clear_r, RenameDialogHit::ClearButton),
        ] {
            if r.right() <= dialog_rect.right().saturating_sub(1) && rect_contains(r, col, row) {
                return Some(hit);
            }
        }
    }
    let input_rows = if dialog_rect.height >= BASE_H { 3 } else { 1 };
    if row >= dialog_rect.y + 2 && row < dialog_rect.y + 2 + input_rows {
        let text_start = dialog_rect.x + 4;
        let offset = usize::from(col.saturating_sub(text_start));
        return Some(RenameDialogHit::InputField(offset));
    }
    let first = dialog_rect.y + 6;
    if row >= first && usize::from(row - first) < choice_rows(dialog_rect) {
        return Some(RenameDialogHit::Choice(usize::from(row - first)));
    }
    None
}

fn truncate_ellipsis(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let keep = max.saturating_sub(1);
    let mut t: String = text.chars().take(keep).collect();
    if max > 0 {
        t.push('…');
    }
    t
}

fn put_str_clipped(buf: &mut Buffer, x: u16, y: u16, max_w: u16, text: &str, style: Style) {
    if max_w == 0 || y >= buf.area.bottom() {
        return;
    }
    let limit = (x + max_w).min(buf.area.right());
    for (col, ch) in (x..).zip(text.chars()) {
        if col >= limit {
            break;
        }
        if let Some(cell) = buf.cell_mut((col, y)) {
            let mut tmp = [0u8; 4];
            cell.set_symbol(ch.encode_utf8(&mut tmp));
            cell.set_style(style);
        }
    }
}

/// Renders the interactive Rename / Move popup dialog on top of `buf` when open.
pub fn render_rename_dialog(wm: &WindowManager, area: Rect, buf: &mut Buffer) {
    let Some(dialog) = wm.rename_dialog() else {
        return;
    };
    if area.width < 20 || area.height < 6 {
        return;
    }

    let cfg = wm.config();
    let palette = cfg.palette();
    let glyphs = cfg.glyph_set();
    let bounds = area.intersection(buf.area);
    let rect = rename_dialog_rect(bounds, dialog).intersection(bounds);
    if rect.width < 4 || rect.height < 3 {
        return;
    }

    if cfg.liquid_glass {
        render_liquid_ambient_halo(buf, rect, area, &palette);
    }
    // The dialog is modal: always cast a shadow (theme-tinted unless the user picked a style).
    let shadow = if cfg.drop_shadows && cfg.shadow_style != ShadowStyle::None {
        cfg.shadow_style
    } else {
        ShadowStyle::ThemeTinted
    };
    render_drop_shadow_styled(buf, rect, bounds, shadow, &palette);
    occlude_rect(buf, rect);
    if cfg.is_glass() {
        apply_frosted_glass_surface(buf, rect, palette.window_frame_bg, &palette);
    }

    let title = truncate_ellipsis(&dialog.title, usize::from(rect.width.saturating_sub(10)));
    render_borland_frame_styled(
        rect,
        &title,
        true,
        cfg.window_outline,
        &palette,
        &glyphs,
        buf,
    );

    let inner = inset_window_frame(rect);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let base_style = Style::default()
        .fg(palette.text_fg.unwrap_or(palette.title_fg))
        .bg(palette.window_frame_bg);
    if !cfg.is_glass() {
        for y in inner.y..inner.bottom() {
            for x in inner.x..inner.right() {
                if let Some(c) = buf.cell_mut((x, y)) {
                    c.set_symbol(" ");
                    c.set_style(base_style);
                }
            }
        }
    }

    // Top-right [X] close badge on border
    if rect.width >= 12 {
        let close_x = rect.right().saturating_sub(5);
        let close_style = Style::default()
            .fg(palette.active_border_fg)
            .bg(palette.window_frame_bg)
            .add_modifier(Modifier::BOLD);
        put_str_clipped(buf, close_x, rect.y, 3, "[X]", close_style);
    }

    // Row 1: Subtitle
    let sub_style = Style::default()
        .fg(palette.title_fg)
        .bg(palette.window_frame_bg);
    put_str_clipped(
        buf,
        inner.x + 1,
        rect.y + 1,
        inner.width.saturating_sub(2),
        &truncate_ellipsis(&dialog.subtitle, usize::from(inner.width.saturating_sub(2))),
        sub_style,
    );

    // A confirmation has no input field; its second line names the target.
    let confirmation = dialog.is_confirmation();
    if let RenameDialogKind::ConfirmMove { target, .. } = &dialog.kind {
        let max = inner.width.saturating_sub(2);
        let line = truncate_ellipsis(&format!("to session '{target}'?"), usize::from(max));
        put_str_clipped(buf, inner.x + 1, rect.y + 2, max, &line, sub_style);
    }

    // Rows 2..=4: 3-row boxed editable input field
    let boxed = rect.height >= BASE_H && !confirmation;
    if rect.height >= 4 && inner.width >= 6 && rect.height < BASE_H && !confirmation {
        compact_input(buf, rect, dialog, &palette);
    }
    if boxed && inner.width >= 6 {
        let box_x = rect.x + 2;
        let box_w = rect.width.saturating_sub(4);
        let border_style = Style::default()
            .fg(palette.active_border_fg)
            .bg(palette.window_frame_bg);
        let field_bg = Color::Rgb(16, 24, 40);
        let field_style = Style::default()
            .fg(Color::White)
            .bg(field_bg)
            .add_modifier(Modifier::BOLD);

        let top_y = rect.y + 2;
        let mid_y = rect.y + 3;
        let bot_y = rect.y + 4;

        // Top box border: ┌───┐
        put_str_clipped(buf, box_x, top_y, 1, "┌", border_style);
        for x in (box_x + 1)..(box_x + box_w.saturating_sub(1)) {
            put_str_clipped(buf, x, top_y, 1, "─", border_style);
        }
        put_str_clipped(
            buf,
            box_x + box_w.saturating_sub(1),
            top_y,
            1,
            "┐",
            border_style,
        );

        // Middle input row: │ text█ │
        put_str_clipped(buf, box_x, mid_y, 1, "│", border_style);
        for x in (box_x + 1)..(box_x + box_w.saturating_sub(1)) {
            if let Some(cell) = buf.cell_mut((x, mid_y)) {
                cell.set_symbol(" ");
                cell.set_style(field_style);
            }
        }
        put_str_clipped(
            buf,
            box_x + box_w.saturating_sub(1),
            mid_y,
            1,
            "│",
            border_style,
        );

        let text_x = box_x + 2;
        let text_max_w = box_w.saturating_sub(4);
        let chars: Vec<char> = dialog.current_input.chars().collect();
        let cursor = dialog.cursor.min(chars.len());
        let visible_cap = usize::from(text_max_w.saturating_sub(1)).max(1);
        let scroll = cursor.saturating_sub(visible_cap.saturating_sub(1));

        for (i, &ch) in chars.iter().skip(scroll).take(usize::from(text_max_w)).enumerate() {
            let cx = text_x + i as u16;
            if let Some(cell) = buf.cell_mut((cx, mid_y)) {
                let mut tmp = [0u8; 4];
                cell.set_symbol(ch.encode_utf8(&mut tmp));
                cell.set_style(field_style);
            }
        }

        // Render visible block/reversed caret at cursor position
        let caret_col = text_x + (cursor.saturating_sub(scroll) as u16).min(text_max_w.saturating_sub(1));
        if let Some(cell) = buf.cell_mut((caret_col, mid_y)) {
            let caret_ch = chars.get(cursor).copied().unwrap_or('█');
            let mut tmp = [0u8; 4];
            cell.set_symbol(caret_ch.encode_utf8(&mut tmp));
            if cursor < chars.len() {
                cell.set_style(
                    Style::default()
                        .fg(Color::Black)
                        .bg(palette.active_border_fg)
                        .add_modifier(Modifier::BOLD),
                );
            } else {
                cell.set_style(
                    Style::default()
                        .fg(palette.active_border_fg)
                        .bg(field_bg)
                        .add_modifier(Modifier::BOLD),
                );
            }
        }

        // Bottom box border: └───┘
        put_str_clipped(buf, box_x, bot_y, 1, "└", border_style);
        for x in (box_x + 1)..(box_x + box_w.saturating_sub(1)) {
            put_str_clipped(buf, x, bot_y, 1, "─", border_style);
        }
        put_str_clipped(
            buf,
            box_x + box_w.saturating_sub(1),
            bot_y,
            1,
            "┘",
            border_style,
        );
    }

    // Row 6: Action buttons
    render_choices(buf, rect, dialog, &palette);
    let (save_r, cancel_r, clear_r) = rename_dialog_button_rects(rect);
    let save_style = Style::default()
        .fg(Color::Black)
        .bg(palette.active_border_fg)
        .add_modifier(Modifier::BOLD);
    let btn_style = Style::default()
        .fg(palette.title_fg)
        .bg(palette.oia_bg)
        .add_modifier(Modifier::BOLD);

    let save_label = if confirmation { "[ Enter: Move ]" } else { "[ Enter: Save ]" };
    if rect.height >= 6 {
        let room = rect.right().saturating_sub(1).saturating_sub(save_r.x);
        put_str_clipped(buf, save_r.x, save_r.y, save_r.width.min(room), save_label, save_style);
    }
    if rect.height >= 6 && cancel_r.right() <= rect.right().saturating_sub(1) {
        put_str_clipped(
            buf,
            cancel_r.x,
            cancel_r.y,
            cancel_r.width,
            "[ Esc: Cancel ]",
            btn_style,
        );
    }
    if !confirmation && rect.height >= 6 && clear_r.right() <= rect.right().saturating_sub(1) {
        put_str_clipped(
            buf,
            clear_r.x,
            clear_r.y,
            clear_r.width,
            "[ Ctrl+U: Clear ]",
            btn_style,
        );
    }

    if dialog.offers_new_session() && rect.width >= 40 {
        let hint = " Up/Down: pick session ";
        let st = Style::default().fg(palette.title_fg).bg(palette.window_frame_bg);
        put_str_clipped(buf, rect.x + 3, rect.bottom() - 1, rect.width.saturating_sub(6), hint, st);
    }

    if cfg.is_glass() {
        polish_glass_panel_rect(buf, rect, palette.window_frame_bg, &palette, true);
    }
}

/// Single-row input field used when the terminal is too short for the boxed field.
fn compact_input(buf: &mut Buffer, rect: Rect, dialog: &RenameDialogState, palette: &ThemePalette) {
    let y = rect.y + 2;
    let x = rect.x + 2;
    let w = rect.width.saturating_sub(4);
    let style = Style::default().fg(Color::White).bg(Color::Rgb(16, 24, 40)).add_modifier(Modifier::BOLD);
    for cx in x..x + w {
        if let Some(c) = buf.cell_mut((cx, y)) {
            c.set_symbol(" ");
            c.set_style(style);
        }
    }
    let shown = truncate_ellipsis(&dialog.current_input, usize::from(w.saturating_sub(2)));
    put_str_clipped(buf, x + 1, y, w.saturating_sub(2), &format!("{shown}█"), style.fg(palette.active_border_fg));
}

/// Session choices: header plus a scrolling window of rows, the typed one highlighted.
fn render_choices(buf: &mut Buffer, rect: Rect, dialog: &RenameDialogState, palette: &ThemePalette) {
    let rows = choice_rows(rect);
    if rows == 0 || !dialog.offers_new_session() {
        return;
    }
    let inner_w = rect.width.saturating_sub(4);
    let matches = dialog.matches();
    let header = if matches.is_empty() && dialog.on_new_session_row() && !dialog.current_input.is_empty() {
        "No match (Enter creates a new session)".to_string()
    } else if matches.is_empty() && !dialog.current_input.is_empty() {
        "No match (Enter uses the typed name)".to_string()
    } else if matches.len() == dialog.choices.len() {
        format!("Sessions ({}):", matches.len())
    } else {
        format!("Sessions ({}/{}):", matches.len(), dialog.choices.len())
    };
    let head_style = Style::default().fg(palette.title_fg).bg(palette.window_frame_bg).add_modifier(Modifier::BOLD);
    put_str_clipped(buf, rect.x + 2, rect.y + 5, inner_w, &header, head_style);
    let sel = dialog.highlighted();
    let mut list = matches;
    list.push(NEW_SESSION_LABEL);
    let start = choice_window_start(sel, list.len(), rows);
    let more_below = start + rows < list.len();
    for (i, name) in list.iter().enumerate().skip(start).take(rows) {
        let y = rect.y + 6 + (i - start) as u16;
        let selected = sel == Some(i);
        let style = if selected {
            Style::default().fg(Color::Black).bg(palette.active_border_fg).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(palette.text_fg.unwrap_or(palette.title_fg)).bg(palette.window_frame_bg)
        };
        for cx in rect.x + 2..rect.x + 2 + inner_w {
            if let Some(c) = buf.cell_mut((cx, y)) {
                c.set_symbol(" ");
                c.set_style(style);
            }
        }
        let mark = if selected { "> " } else { "  " };
        let scroll_mark = if i == start && start > 0 {
            " ^"
        } else if i + 1 == start + rows && more_below {
            " v"
        } else {
            ""
        };
        let label = truncate_ellipsis(name, usize::from(inner_w).saturating_sub(2 + scroll_mark.len()));
        put_str_clipped(buf, rect.x + 2, y, inner_w, &format!("{mark}{label}"), style);
        if !scroll_mark.is_empty() {
            put_str_clipped(buf, rect.x + 2 + inner_w - 2, y, 2, scroll_mark, style);
        }
    }
}

#[cfg(test)]
#[path = "rename_dialog_tests.rs"]
mod tests;
