//! Drawer rows for SOS host links (`docs/plans/swarm-of-swarms.md`, phase 2): one machine row per link,
//! then that machine's panes from its cached `workspace.status`. Rows are read-only: they show what
//! is running elsewhere; acting on it is `:hosts call` (phase 3 adds `--on`).

use super::{DrawerRow, DrawerRowKind};
use crate::hosts::{remote_panes, remote_sessions};
use crate::vt::sanitize_display;
use crate::wm::WindowManager;

/// Longest remote-controlled text shown (remote titles are untrusted).
const TEXT_MAX_CHARS: usize = 64;

fn row(kind: DrawerRowKind, title: String, connector: &str) -> DrawerRow {
    DrawerRow {
        activity: String::new(),
        kind,
        connector: connector.to_string(),
        gutter: "",
        focus_rank_badge: String::new(),
        spinner: ' ',
        sparkline: String::new(),
        cmd_badge: String::new(),
        mode_badges: Vec::new(),
        transport_badges: Vec::new(),
        title,
        is_focused_pane: false,
        navigator: None,
    }
}

/// `✓ UP`, `… CONNECTING` or `✗ DOWN` for a link state.
fn state_badge(state: &str) -> &'static str {
    match state {
        "up" => "✓ UP",
        "down" => "✗ DOWN",
        _ => "… CONNECTING",
    }
}

impl WindowManager {
    /// Machine rows (`HostLink`), each followed by its remote sessions (`RemoteSession`) when
    /// reported and the active session's remote panes (`RemotePane`); empty without links.
    pub(crate) fn host_link_rows(&self) -> Vec<DrawerRow> {
        let mut rows = Vec::new();
        for s in self.host_links().snapshots() {
            let safe_name = sanitize_display(&s.name, TEXT_MAX_CHARS);
            let mut head = row(DrawerRowKind::HostLink(s.name.clone()), safe_name.clone(), "");
            head.spinner = '⇄';
            head.focus_rank_badge = format!("[@{safe_name}]");
            head.cmd_badge = state_badge(s.state).to_string();
            head.transport_badges = vec!["⇄ SOS".to_string(), format!("[R:{}]", sanitize_display(&s.destination, TEXT_MAX_CHARS))];
            rows.push(head);
            if s.state != "up" {
                continue;
            }
            let status_json = s.status_json.as_deref().unwrap_or_default();
            let sessions = remote_sessions(status_json);
            let panes = remote_panes(status_json);
            let remote_tag = format!("[R:{safe_name}]");
            if sessions.is_empty() {
                // Backward-compatible flat fallback for older remotes without session metadata.
                let n = panes.len();
                for (i, p) in panes.into_iter().enumerate() {
                    let mut r = row(
                        DrawerRowKind::RemotePane { host: s.name.clone(), id: p.id },
                        sanitize_display(&format!("#{} {}", p.id, p.title), TEXT_MAX_CHARS),
                        if i + 1 == n { "└─ " } else { "├─ " },
                    );
                    r.activity = sanitize_display(&p.label, TEXT_MAX_CHARS);
                    r.transport_badges = vec![remote_tag.clone()];
                    r.is_focused_pane = p.active;
                    rows.push(r);
                }
            } else {
                let s_count = sessions.len();
                let mut panes_opt = Some(panes);
                for (si, sess) in sessions.into_iter().enumerate() {
                    let last_sess = si + 1 == s_count;
                    let mut sr = row(
                        DrawerRowKind::RemoteSession { host: s.name.clone(), name: sess.name.clone() },
                        sanitize_display(&sess.name, TEXT_MAX_CHARS),
                        if last_sess { "└─ " } else { "├─ " },
                    );
                    sr.is_focused_pane = sess.active;
                    if sess.active {
                        sr.cmd_badge = "active".to_string();
                    }
                    rows.push(sr);
                    if sess.active
                        && let Some(active_panes) = panes_opt.take()
                    {
                        let p_count = active_panes.len();
                        let prefix = if last_sess { "   " } else { "│  " };
                        for (pi, p) in active_panes.into_iter().enumerate() {
                            let branch = if pi + 1 == p_count { "└─ " } else { "├─ " };
                            let mut r = row(
                                DrawerRowKind::RemotePane { host: s.name.clone(), id: p.id },
                                sanitize_display(&format!("#{} {}", p.id, p.title), TEXT_MAX_CHARS),
                                &format!("{prefix}{branch}"),
                            );
                            r.activity = sanitize_display(&p.label, TEXT_MAX_CHARS);
                            r.transport_badges = vec![remote_tag.clone()];
                            r.is_focused_pane = p.active;
                            rows.push(r);
                        }
                    }
                }
            }
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_links_adds_no_rows_in_either_style() {
        let wm = WindowManager::new_headless(24, 80);
        assert!(wm.host_link_rows().is_empty());
        assert!(!wm.drawer_rows().iter().any(|r| matches!(r.kind, DrawerRowKind::HostLink(_) | DrawerRowKind::RemotePane { .. })));
    }

    #[test]
    fn rows_format_and_untrusted_text_is_sanitised() {
        let mut head = row(DrawerRowKind::HostLink("monster".into()), "monster".into(), "");
        head.spinner = '⇄';
        head.cmd_badge = state_badge("up").into();
        head.transport_badges = vec!["⇄ SOS".into()];
        assert_eq!(head.formatted_line(), "  ⇄ monster ✓ UP ⇄ SOS");
        let mut sr = row(DrawerRowKind::RemoteSession { host: "monster".into(), name: "work".into() }, "work".into(), "└─ ");
        sr.cmd_badge = "active".into();
        assert_eq!(sr.formatted_line(), "  └─ work active");
        let mut p = row(DrawerRowKind::RemotePane { host: "monster".into(), id: 3 }, sanitize_display("#3 \x1b[31mred", TEXT_MAX_CHARS), "   └─ ");
        p.activity = "claude".into();
        p.transport_badges = vec!["[R:monster]".into()];
        let line = p.formatted_line();
        assert!(!line.contains('\x1b'), "{line:?}");
        assert!(line.contains("claude [R:monster]"), "{line:?}");
        assert_eq!(state_badge("down"), "✗ DOWN");
        assert_eq!(state_badge("connecting"), "… CONNECTING");
    }
}
