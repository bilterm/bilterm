//! Split-pane Central Unblock Command Console (`Modal::DirectorConsole`, Spec 1 §4.1).

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

use crate::config::BiltermConfig;
use crate::ui::glyphs::GlyphSet;
use crate::ui::occlusion::occlude_rect;
use crate::ui::theme::ThemePalette;
use crate::wm::director::{DaemonHealth, DirectorTab};
use crate::wm::WindowManager;

pub const MIN_AREA: (u16, u16) = (48, 10);

/// Shared left-queue column width inside the console's inner rect (used by render and mouse hit-test).
pub(crate) fn split_left_width(inner_width: u16) -> u16 {
    (inner_width * 42 / 100)
        .max(20)
        .min(inner_width.saturating_sub(20))
}

/// Shared scroll window offset for the left queue pane so render and mouse hit-testing agree.
pub(crate) fn queue_scroll_offset(selected: usize, items_len: usize, queue_rows: usize) -> usize {
    if queue_rows == 0 || items_len <= queue_rows {
        return 0;
    }
    let sel = selected.min(items_len - 1);
    sel.saturating_add(1)
        .saturating_sub(queue_rows)
        .min(items_len - queue_rows)
}

fn format_age(now_ms: u64, since_ms: u64) -> String {
    let secs = now_ms.saturating_sub(since_ms) / 1000;
    if secs >= 3600 {
        format!("{}h{}m", secs / 3600, (secs % 3600) / 60)
    } else if secs >= 60 {
        format!("{}m{:02}s", secs / 60, secs % 60)
    } else {
        format!("{secs}s")
    }
}

fn put_line(buf: &mut Buffer, x: u16, y: u16, max_w: u16, text: &str, style: Style) {
    if max_w == 0 {
        return;
    }
    let truncated: String = text.chars().take(usize::from(max_w)).collect();
    buf.set_stringn(x, y, truncated, usize::from(max_w), style);
}

/// The floating console (non-modal side window); the modal is drawn by [`render_director_console`].
pub fn render_director_window(
    wm: &WindowManager,
    workspace_area: Rect,
    cfg: &BiltermConfig,
    palette: &ThemePalette,
    glyphs: &GlyphSet,
    buf: &mut Buffer,
) {
    if wm.is_director_window_open() {
        render_director_console(wm, workspace_area, cfg, palette, glyphs, buf);
    }
}

pub fn render_director_console(
    wm: &WindowManager,
    workspace_area: Rect,
    cfg: &BiltermConfig,
    palette: &ThemePalette,
    _glyphs: &GlyphSet,
    buf: &mut Buffer,
) {
    if !wm.is_director_console_visible()
        || workspace_area.width < MIN_AREA.0
        || workspace_area.height < MIN_AREA.1
    {
        return;
    }
    let Some(outer) = wm.director_console_rect(workspace_area) else {
        return;
    };
    if outer.width < MIN_AREA.0 || outer.height < MIN_AREA.1 {
        return;
    }
    occlude_rect(buf, outer);

    let bg = palette.window_frame_bg;
    let fg = palette.text_fg.unwrap_or(palette.title_fg);
    let border = Style::default().fg(palette.active_border_fg).bg(bg);
    let base = Style::default().fg(fg).bg(bg);
    let sel_style = Style::default()
        .fg(Color::Black)
        .bg(palette.active_border_fg)
        .add_modifier(Modifier::BOLD);
    let warn_style = Style::default()
        .fg(Color::Black)
        .bg(Color::Rgb(255, 190, 60))
        .add_modifier(Modifier::BOLD);

    for y in outer.y..outer.bottom() {
        for x in outer.x..outer.right() {
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_symbol(" ").set_style(base);
            }
        }
    }
    for x in outer.x..outer.right() {
        buf[(x, outer.y)].set_symbol("═").set_style(border);
        buf[(x, outer.bottom() - 1)].set_symbol("═").set_style(border);
    }
    for y in outer.y..outer.bottom() {
        buf[(outer.x, y)].set_symbol("║").set_style(border);
        buf[(outer.right() - 1, y)].set_symbol("║").set_style(border);
    }
    buf[(outer.x, outer.y)].set_symbol("╔").set_style(border);
    buf[(outer.right() - 1, outer.y)].set_symbol("╗").set_style(border);
    buf[(outer.x, outer.bottom() - 1)].set_symbol("╚").set_style(border);
    buf[(outer.right() - 1, outer.bottom() - 1)].set_symbol("╝").set_style(border);

    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let st = &wm.director().console;
    let items = wm.director().queue_sorted(&st.filter, now_ms, false);
    let daemon_warns = wm
        .director()
        .daemon_health()
        .values()
        .filter(|h| matches!(h, DaemonHealth::Unreachable { .. }))
        .count();
    let auto_badge = crate::ui::director_views::auto_status_badge(
        cfg.director.auto.auto_approve,
        wm.director().is_auto_paused() || cfg.director.auto.auto_paused,
        wm.director().auto_count(),
    );
    let title = if daemon_warns > 0 {
        format!(" DIRECTOR CONSOLE ({}) [{} daemon down] {auto_badge} ", items.len(), daemon_warns)
    } else {
        format!(" DIRECTOR CONSOLE ({}) {auto_badge} ", items.len())
    };
    put_line(
        buf,
        outer.x + 2,
        outer.y,
        outer.width.saturating_sub(4),
        &title,
        border.add_modifier(Modifier::BOLD),
    );

    let inner = Rect::new(
        outer.x + 1,
        outer.y + 1,
        outer.width.saturating_sub(2),
        outer.height.saturating_sub(2),
    );
    let footer_y = inner.bottom() - 1;
    let tab = wm.director().learning().tab;
    crate::ui::director_views::render_tab_strip(
        buf,
        outer,
        tab,
        border,
        sel_style,
    );
    if tab != DirectorTab::Queue {
        let body = crate::ui::director_views::tab_body_rect(outer);
        match tab {
            DirectorTab::Rules => crate::ui::director_views::render_rules_tab(wm, body, palette, buf),
            _ => crate::ui::director_views::render_history_tab(wm, body, palette, buf),
        }
        let help = st.last_message.clone().unwrap_or_else(|| {
            "Q queue  R rules  H history  P pause/resume auto  Ctrl+C pause  Esc close".to_string()
        });
        put_line(buf, inner.x, footer_y, inner.width, &help, border);
        return;
    }
    let left_w = split_left_width(inner.width);
    let div_x = inner.x + left_w;
    let right_x = div_x + 1;
    let right_w = inner.right().saturating_sub(right_x);

    for y in inner.y..footer_y {
        buf[(div_x, y)].set_symbol("│").set_style(border);
    }

    let filter_line = if st.filter_active {
        format!("Filter: /{}_", st.filter)
    } else if !st.filter.is_empty() {
        format!("Filter: {}", st.filter)
    } else {
        "/ filter  Space multi  1-9/y/n".to_string()
    };
    put_line(buf, inner.x, inner.y, left_w, &filter_line, base.add_modifier(Modifier::DIM));

    let selected = st.selected.min(items.len().saturating_sub(1));
    let queue_rows = usize::from(footer_y.saturating_sub(inner.y + 1));
    let queue_offset = queue_scroll_offset(selected, items.len(), queue_rows);
    for (row_idx, (i, snap)) in items
        .iter()
        .enumerate()
        .skip(queue_offset)
        .take(queue_rows)
        .enumerate()
    {
        let mark = if st.multi_select.contains(&snap.target_key()) {
            "*"
        } else {
            " "
        };
        let tool = snap.tool_id.as_deref().unwrap_or("shell");
        let badge = crate::ui::director_console_advice::advice_badge(snap);
        let star = if badge.is_empty() {
            String::new()
        } else {
            format!(" {badge}")
        };
        let age = format_age(now_ms, snap.blocked_since_ms);
        let row = format!(
            "{mark}[{}] {} {} {}/{} {}{star}",
            i + 1,
            snap.blocker_kind.badge(),
            tool,
            snap.session,
            snap.coords,
            age
        );
        let sty = if i == selected { sel_style } else { base };
        put_line(buf, inner.x, inner.y + 1 + row_idx as u16, left_w, &row, sty);
    }

    if let Some(snap) = items.get(selected) {
        let mut y = inner.y;
        let hdr = format!(
            "{} | {} | {} | hash:{:016x}",
            snap.origin, snap.session, snap.coords, snap.prompt_hash
        );
        put_line(buf, right_x, y, right_w, &hdr, border);
        y += 1;
        if (snap.password_locked || snap.read_only) && y < footer_y {
            let mut flags = Vec::new();
            if snap.password_locked {
                flags.push("!ECHO LOCK");
            }
            if snap.read_only {
                flags.push("PROT");
            }
            put_line(buf, right_x, y, right_w, &format!(" {} ", flags.join(" | ")), warn_style);
            y += 1;
        }
        let reply_h = u16::from(st.reply_open);
        let choices_h = 1u16;
        let avail = footer_y.saturating_sub(y);
        let card_h = if avail > 5 + choices_h + reply_h {
            5
        } else if avail >= 3 + choices_h + reply_h {
            3
        } else {
            0
        };
        let tail_h = avail.saturating_sub(card_h + choices_h + reply_h);
        let skip = st.detail_scroll.min(snap.prompt_tail.len().saturating_sub(1));
        for line in snap.prompt_tail.iter().skip(skip).take(usize::from(tail_h)) {
            put_line(buf, right_x, y, right_w, line, base);
            y += 1;
        }
        if card_h > 0 && y + card_h <= footer_y {
            let card_area = Rect::new(right_x, y, right_w, card_h);
            crate::ui::director_console_advice::render_advice_card(snap, card_area, buf, palette);
            y += card_h;
        }
        if y < footer_y {
            let opts: String = snap
                .parsed_choices
                .iter()
                .map(|c| format!("[{}] {} ", c.key, c.label))
                .collect();
            let line = if opts.is_empty() {
                "[r] reply  [i] Ctrl-C  [s] snooze".to_string()
            } else {
                opts
            };
            put_line(buf, right_x, y, right_w, &line, border);
            y += 1;
        }
        if st.reply_open && y < footer_y {
            // Visually mask reply input on password-locked panes to avoid shoulder-surfing.
            let shown = if snap.password_locked {
                "*".repeat(st.reply_text.chars().count())
            } else {
                st.reply_text.clone()
            };
            put_line(buf, right_x, y, right_w, &format!("Reply> {shown}_"), sel_style);
        }
    } else {
        put_line(buf, right_x, inner.y + 1, right_w, "No blocked sessions.", base);
    }

    let help = st.last_message.clone().unwrap_or_else(|| {
        "1-9/y/n send  a/A/g advice  r reply  Space sel  Ctrl+Enter batch  s snooze  i int  Enter jump  Esc"
            .to_string()
    });
    put_line(buf, inner.x, footer_y, inner.width, &help, border);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wm::director::{AdviceAction, AdviceProposal, BlockerSnapshot, DaemonHealth, PromptChoice};
    use crate::wm::tool_registry::{BlockerKind, RiskClass};

    fn sample_snapshot() -> BlockerSnapshot {
        BlockerSnapshot {
            origin: "local".into(),
            session: "main".into(),
            pane_id: 1,
            pane_key: "k1".into(),
            coords: "D0:(W0,main,Y1,P1)".into(),
            tool_id: Some("grok-build".into()),
            binding_kind: "auto".into(),
            state: "blocked".into(),
            blocker_kind: BlockerKind::McpPermission,
            password_locked: true,
            read_only: true,
            prompt_tail: vec!["Allow MCP call?".into(), "1. Allow once".into()],
            prompt_hash: 99,
            parsed_choices: vec![PromptChoice {
                key: "1".into(),
                label: "Allow once".into(),
                payload: "1\r".into(),
                risk_hint: "safe_read".into(),
            }],
            blocked_since_ms: 1000,
            snoozed_until_ms: None,
            advice: vec![AdviceProposal {
                id: "a1".into(),
                rank: 1,
                action: AdviceAction::SendChoice("1".into()),
                payload: "1".into(),
                confidence: 0.95,
                risk_class: RiskClass::SafeRead,
                rationale: "Read-only query".into(),
                source: "advisor".into(),
                created_at_ms: 1000,
            }],
        }
    }

    #[test]
    fn renders_split_pane_queue_context_locks_and_advice_card() {
        let mut wm = WindowManager::new_headless(30, 120);
        wm.director_apply(crate::wm::director::op::DirectorOp::Open).unwrap();
        wm.director_mut()
            .snapshots
            .insert(("local".into(), "main".into(), 1), sample_snapshot());
        wm.director_mut().daemon_health.insert(
            "node-b".into(),
            DaemonHealth::Unreachable {
                reason: "conn refused".into(),
                backoff_ms: 2000,
            },
        );
        let area = Rect::new(0, 0, 120, 30);
        let mut buf = Buffer::empty(area);
        let cfg = wm.config();
        render_director_console(&wm, area, cfg, &cfg.palette(), &cfg.glyph_set(), &mut buf);
        let snap = crate::ui::buffer_to_snapshot_string(&buf);
        assert!(snap.contains("DIRECTOR CONSOLE"), "{snap}");
        assert!(snap.contains("1 daemon down"), "{snap}");
        assert!(snap.contains("grok-build"), "{snap}");
        assert!(snap.contains("[MCP]"), "{snap}");
        assert!(snap.contains("!ECHO LOCK"), "{snap}");
        assert!(snap.contains("PROT"), "{snap}");
        assert!(snap.contains("Read-only query"), "{snap}");
    }

    #[test]
    fn masks_reply_input_when_password_locked_and_handles_empty_queue() {
        let mut wm = WindowManager::new_headless(30, 120);
        wm.director_apply(crate::wm::director::op::DirectorOp::Open).unwrap();
        let area = Rect::new(0, 0, 120, 30);
        let mut empty_buf = Buffer::empty(area);
        let cfg = wm.config();
        render_director_console(&wm, area, cfg, &cfg.palette(), &cfg.glyph_set(), &mut empty_buf);
        let empty_snap = crate::ui::buffer_to_snapshot_string(&empty_buf);
        assert!(empty_snap.contains("No blocked sessions."), "{empty_snap}");

        wm.director_mut()
            .snapshots
            .insert(("local".into(), "main".into(), 1), sample_snapshot());
        wm.director_mut().console.reply_open = true;
        wm.director_mut().console.reply_text = "hunter2".into();
        let mut buf = Buffer::empty(area);
        let cfg = wm.config();
        render_director_console(&wm, area, cfg, &cfg.palette(), &cfg.glyph_set(), &mut buf);
        let snap = crate::ui::buffer_to_snapshot_string(&buf);
        assert!(!snap.contains("hunter2"), "password reply must be masked:\n{snap}");
        assert!(snap.contains("Reply> *******_"), "{snap}");
    }

    #[test]
    fn scrolls_left_queue_window_to_keep_selected_row_visible() {
        let mut wm = WindowManager::new_headless(12, 100);
        wm.director_apply(crate::wm::director::op::DirectorOp::Open).unwrap();
        // outer height is 10 -> inner height 8 -> queue_rows = 6.
        for i in 1..=9 {
            let mut s = sample_snapshot();
            s.origin = "daemon:n".into();
            s.session = format!("s{i}");
            s.pane_id = i;
            s.tool_id = Some(format!("tool-{i}"));
            s.blocked_since_ms = i as u64;
            s.password_locked = false;
            s.read_only = false;
            wm.director_mut().snapshots.insert(s.target_key(), s);
        }
        wm.director_mut().console.selected = 8;
        let area = Rect::new(0, 0, 100, 12);
        let mut buf = Buffer::empty(area);
        let cfg = wm.config();
        render_director_console(&wm, area, cfg, &cfg.palette(), &cfg.glyph_set(), &mut buf);
        let snap = crate::ui::buffer_to_snapshot_string(&buf);
        assert!(snap.contains("[9] [MCP] tool-9"), "selected row 9 must be visible:\n{snap}");
        assert!(snap.contains("[4] [MCP] tool-4"), "window should start at row 4:\n{snap}");
        assert!(!snap.contains("[1] [MCP] tool-1"), "row 1 should be scrolled out:\n{snap}");
    }

    #[test]
    fn shows_auto_badge_tab_strip_and_switches_to_rules_and_history_views() {
        let mut wm = WindowManager::new_headless(30, 120);
        wm.director_apply(crate::wm::director::op::DirectorOp::Open).unwrap();
        let area = Rect::new(0, 0, 120, 30);
        let render = |wm: &WindowManager| {
            let mut buf = Buffer::empty(area);
            let cfg = wm.config();
            render_director_console(wm, area, cfg, &cfg.palette(), &cfg.glyph_set(), &mut buf);
            crate::ui::buffer_to_snapshot_string(&buf)
        };
        let queue = render(&wm);
        assert!(queue.contains("Auto: OFF"), "{queue}");
        assert!(queue.contains("Queue") && queue.contains("Rules") && queue.contains("History"), "{queue}");
        wm.director_mut().learning_mut().tab = DirectorTab::Rules;
        assert!(render(&wm).contains("RULES"));
        wm.director_mut().learning_mut().tab = DirectorTab::History;
        assert!(render(&wm).contains("HISTORY"));
        wm.director_mut().set_auto_paused(true);
        assert!(render(&wm).contains("AUTO:PAUSED"));
    }
}
