//! Advice card & left-pane badge renderer for Spec 1's Central Unblock Console (Spec 3).

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Widget, Wrap};

use crate::ui::theme::ThemePalette;
use crate::wm::director::advisor::{can_auto_accept, top_proposal};
use crate::wm::director::{AdviceProposal, BlockerSnapshot, RiskClass};

/// Returns true only when `a` may execute `prop` directly without manual reply-bar review.
/// Layers explicit `Destructive`, `SecretInput`, and `Unknown` guards on top of `advisor::can_auto_accept`.
pub(crate) fn is_auto_accept_safe(snapshot: &BlockerSnapshot, prop: &AdviceProposal) -> bool {
    can_auto_accept(snapshot, prop)
        && !matches!(
            prop.risk_class,
            RiskClass::Destructive | RiskClass::SecretInput | RiskClass::Unknown
        )
}

/// Compact queue-row badge: `"[★]"` when a safe auto-acceptable proposal is attached, `"[!]"` on warning, `""` if none.
pub fn advice_badge(snapshot: &BlockerSnapshot) -> &'static str {
    let Some(prop) = top_proposal(snapshot) else {
        return "";
    };
    if is_auto_accept_safe(snapshot, prop) {
        "[★]"
    } else {
        "[!]"
    }
}

/// Short uppercase risk badge shown in the advice card header.
pub fn risk_badge(risk: &RiskClass) -> &'static str {
    match risk {
        RiskClass::SafeRead => "SAFE",
        RiskClass::WorkspaceWrite => "WRITE",
        RiskClass::ShellExec => "EXEC",
        RiskClass::Destructive => "DESTR!",
        RiskClass::SecretInput => "SECRET!",
        RiskClass::Unknown => "UNKNOWN!",
    }
}

/// Renders the primary `AdviceProposal` card inside `area` on the console right pane.
pub fn render_advice_card(
    snapshot: &BlockerSnapshot,
    area: Rect,
    buf: &mut Buffer,
    palette: &ThemePalette,
) {
    if area.height < 3 || area.width < 12 {
        return;
    }
    let bg = palette.window_frame_bg;
    let fg = palette.text_fg.unwrap_or(palette.title_fg);
    let base_style = Style::default().fg(fg).bg(bg);

    let Some(prop) = top_proposal(snapshot) else {
        Paragraph::new(Line::from("No advice attached — press [g] to request"))
            .style(base_style)
            .wrap(Wrap { trim: true })
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(" Advisor ")
                    .border_style(Style::default().fg(palette.inactive_border_fg).bg(bg))
                    .style(base_style),
            )
            .render(area, buf);
        return;
    };

    let auto_ok = is_auto_accept_safe(snapshot, prop);
    let pct = (prop.confidence.clamp(0.0, 1.0) * 100.0).round() as u8;
    let action_hint = if auto_ok {
        "[a] Accept  [A] Edit  [g] Re-ask"
    } else {
        "[a] Review in reply  [A] Edit  [g] Re-ask"
    };
    let title = if auto_ok { " Advisor [★] " } else { " Advisor [!] " };
    let block = Block::default()
        .borders(Borders::ALL)
        .title(title)
        .border_style(Style::default().fg(palette.active_border_fg).bg(bg))
        .style(base_style);
    let inner = block.inner(area);
    block.render(area, buf);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let header = Line::from(vec![
        Span::styled(
            format!("#{} {} {}%", prop.rank, risk_badge(&prop.risk_class), pct),
            Style::default()
                .fg(palette.title_fg)
                .bg(bg)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!("  {}", prop.source), base_style),
    ]);
    Paragraph::new(header)
        .style(base_style)
        .render(Rect::new(inner.x, inner.y, inner.width, 1), buf);

    if inner.height >= 2 {
        let footer_y = inner.bottom() - 1;
        Paragraph::new(Line::from(action_hint))
            .style(Style::default().fg(palette.active_border_fg).bg(bg))
            .render(Rect::new(inner.x, footer_y, inner.width, 1), buf);

        if inner.height >= 3 {
            let body_area = Rect::new(inner.x, inner.y + 1, inner.width, inner.height - 2);
            Paragraph::new(prop.rationale.as_str())
                .style(base_style)
                .wrap(Wrap { trim: true })
                .render(body_area, buf);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::ThemePreset;
    use crate::wm::director::{AdviceAction, BlockerKind};
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn snap_with(risk: RiskClass, locked: bool, read_only: bool) -> BlockerSnapshot {
        BlockerSnapshot {
            origin: "local".into(),
            session: "s1".into(),
            pane_id: 1,
            pane_key: "local:s1:1".into(),
            coords: "D:(1,0,0,1)".into(),
            tool_id: Some("claude".into()),
            binding_kind: "auto".into(),
            state: "blocked".to_string(),
            blocker_kind: BlockerKind::ToolApproval,
            password_locked: locked,
            read_only,
            prompt_tail: vec!["Allow?".into()],
            prompt_hash: 1,
            parsed_choices: Vec::new(),
            blocked_since_ms: 0,
            snoozed_until_ms: None,
            advice: vec![AdviceProposal {
                id: "p1".into(),
                rank: 1,
                action: AdviceAction::SendChoice("1".into()),
                payload: "1".into(),
                confidence: 0.92,
                risk_class: risk,
                rationale: "Matches approved read".into(),
                source: "mcp:claude".into(),
                created_at_ms: 0,
            }],
        }
    }

    fn buffer_text(terminal: &Terminal<TestBackend>) -> String {
        terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect()
    }

    #[test]
    fn badge_and_card_reflect_risk_and_lock_state() {
        assert_eq!(advice_badge(&snap_with(RiskClass::SafeRead, false, false)), "[★]");
        assert_eq!(advice_badge(&snap_with(RiskClass::WorkspaceWrite, false, false)), "[★]");
        assert_eq!(advice_badge(&snap_with(RiskClass::ShellExec, false, false)), "[★]");
        assert_eq!(advice_badge(&snap_with(RiskClass::Destructive, false, false)), "[!]");
        assert_eq!(advice_badge(&snap_with(RiskClass::SecretInput, false, false)), "[!]");
        assert_eq!(advice_badge(&snap_with(RiskClass::Unknown, false, false)), "[!]");
        assert_eq!(advice_badge(&snap_with(RiskClass::SafeRead, true, false)), "[!]");
        assert_eq!(advice_badge(&snap_with(RiskClass::SafeRead, false, true)), "[!]");

        let mut empty = snap_with(RiskClass::SafeRead, false, false);
        empty.advice.clear();
        assert_eq!(advice_badge(&empty), "");

        assert_eq!(risk_badge(&RiskClass::SafeRead), "SAFE");
        assert_eq!(risk_badge(&RiskClass::WorkspaceWrite), "WRITE");
        assert_eq!(risk_badge(&RiskClass::ShellExec), "EXEC");
        assert_eq!(risk_badge(&RiskClass::Destructive), "DESTR!");
        assert_eq!(risk_badge(&RiskClass::SecretInput), "SECRET!");
        assert_eq!(risk_badge(&RiskClass::Unknown), "UNKNOWN!");

        let backend = TestBackend::new(60, 5);
        let mut terminal = Terminal::new(backend).unwrap();
        let pal = ThemePreset::TurboBlue.palette();
        let snap = snap_with(RiskClass::SafeRead, false, false);
        terminal
            .draw(|f| render_advice_card(&snap, f.area(), f.buffer_mut(), &pal))
            .unwrap();
        let text = buffer_text(&terminal);
        assert!(text.contains("SAFE"), "{text}");
        assert!(text.contains("92%"), "{text}");
        assert!(text.contains("Matches approved read"), "{text}");
        assert!(text.contains("[a] Accept"), "{text}");

        let secret_snap = snap_with(RiskClass::SecretInput, false, false);
        terminal
            .draw(|f| render_advice_card(&secret_snap, f.area(), f.buffer_mut(), &pal))
            .unwrap();
        let secret_text = buffer_text(&terminal);
        assert!(secret_text.contains("SECRET!"), "{secret_text}");
        assert!(secret_text.contains("Advisor [!]"), "{secret_text}");
        assert!(secret_text.contains("[a] Review in reply"), "{secret_text}");

        terminal
            .draw(|f| render_advice_card(&empty, f.area(), f.buffer_mut(), &pal))
            .unwrap();
        let empty_text = buffer_text(&terminal);
        assert!(empty_text.contains("No advice attached"), "{empty_text}");
        assert!(empty_text.contains("[g]"), "{empty_text}");
    }
}
