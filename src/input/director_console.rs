//! Key, paste, and mouse routing for `Modal::DirectorConsole` (Spec 1 §4.1).

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use crate::action::Action;
use crate::error::Result;
use crate::input::AppAction;
use crate::ui::director_console::split_left_width;
use crate::wm::director::op::DirectorOp;
use crate::wm::director::PaneTargetKey;
use crate::wm::WindowManager;

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn selected_key(wm: &WindowManager) -> Option<PaneTargetKey> {
    let filter = &wm.director().console.filter;
    let items = wm.director().queue_sorted(filter, now_ms(), false);
    if items.is_empty() {
        return None;
    }
    let idx = wm.director().console.selected.min(items.len() - 1);
    Some(items[idx].target_key())
}

pub fn handle_director_console_paste(wm: &mut WindowManager, text: &str) {
    let clean: String = crate::vt::sanitize_paste_bytes(text)
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    let st = &mut wm.director_mut().console;
    if st.reply_open {
        st.reply_text.push_str(&clean);
    } else if st.filter_active {
        st.filter.push_str(&clean);
        st.selected = 0;
    }
}

pub fn handle_director_console_key(
    wm: &mut WindowManager,
    key: KeyEvent,
) -> Result<Option<AppAction>> {
    if wm.director().console.reply_open {
        match key.code {
            KeyCode::Esc => {
                wm.director_mut().console.reply_open = false;
                wm.director_mut().console.reply_text.clear();
            }
            KeyCode::Enter => {
                let text = std::mem::take(&mut wm.director_mut().console.reply_text);
                wm.director_mut().console.reply_open = false;
                if let Some(target) = selected_key(wm) {
                    // Only allow overriding !ECHO LOCK on explicit human reply submit when the
                    // snapshot is password-locked and not read-only; `director_apply` re-checks PROT.
                    let force_echo_lock = wm
                        .director()
                        .snapshots()
                        .get(&target)
                        .is_some_and(|s| s.password_locked && !s.read_only);
                    let res = wm.director_apply(DirectorOp::Unblock {
                        key: target,
                        choice: None,
                        text: Some(text),
                        force_echo_lock,
                    });
                    wm.director_mut().console.last_message = Some(match res {
                        Ok(_) => "Reply sent".into(),
                        Err(e) => e,
                    });
                }
            }
            KeyCode::Backspace => {
                wm.director_mut().console.reply_text.pop();
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                wm.director_mut().console.reply_text.push(c);
            }
            _ => {}
        }
        return Ok(Some(AppAction::Handled));
    }

    if wm.director().console.filter_active {
        match key.code {
            KeyCode::Esc | KeyCode::Enter => {
                wm.director_mut().console.filter_active = false;
            }
            KeyCode::Backspace => {
                wm.director_mut().console.filter.pop();
                wm.director_mut().console.selected = 0;
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                wm.director_mut().console.filter.push(c);
                wm.director_mut().console.selected = 0;
            }
            _ => {}
        }
        return Ok(Some(AppAction::Handled));
    }

    match (key.modifiers, key.code) {
        (_, KeyCode::Esc | KeyCode::Char('q')) => {
            wm.apply(Action::Director(DirectorOp::Close))?;
        }
        (_, KeyCode::Char('/')) => {
            wm.director_mut().console.filter_active = true;
        }
        (_, KeyCode::Up | KeyCode::Char('k')) => {
            let st = &mut wm.director_mut().console;
            st.selected = st.selected.saturating_sub(1);
            st.detail_scroll = 0;
        }
        (_, KeyCode::Down | KeyCode::Char('j')) => {
            let count = wm
                .director()
                .queue_sorted(&wm.director().console.filter, now_ms(), false)
                .len();
            let st = &mut wm.director_mut().console;
            if count > 0 {
                st.selected = (st.selected + 1).min(count - 1);
                st.detail_scroll = 0;
            }
        }
        (_, KeyCode::PageUp) => {
            wm.director_mut().console.detail_scroll =
                wm.director().console.detail_scroll.saturating_sub(5);
        }
        (_, KeyCode::PageDown) => {
            wm.director_mut().console.detail_scroll =
                wm.director().console.detail_scroll.saturating_add(5);
        }
        (_, KeyCode::Char(' ')) => {
            if let Some(target) = selected_key(wm) {
                let sel = &mut wm.director_mut().console.multi_select;
                if !sel.remove(&target) {
                    sel.insert(target);
                }
            }
        }
        (m, KeyCode::Enter) if m.contains(KeyModifiers::CONTROL) => {
            let keys: Vec<_> = wm.director().console.multi_select.iter().cloned().collect();
            let msg = match wm.director_apply(DirectorOp::BatchUnblock {
                keys,
                choice: "y".into(),
            }) {
                Ok(s) => s,
                Err(e) => e,
            };
            wm.director_mut().console.multi_select.clear();
            wm.director_mut().console.last_message = Some(msg);
        }
        (_, KeyCode::Enter) => {
            if let Some(target) = selected_key(wm) {
                wm.close_modal();
                if target.0 == "local" {
                    let cur = wm.config().history_session.clone();
                    if target.1 != cur {
                        let _ = wm.switch_to_session_preserving_panes(&target.1);
                    }
                    wm.focus_and_raise(target.2);
                }
            }
        }
        (_, KeyCode::Char('r')) => {
            wm.director_mut().console.reply_open = true;
            wm.director_mut().console.reply_text.clear();
        }
        (_, KeyCode::Char('s')) => {
            if let Some(target) = selected_key(wm) {
                let secs = wm.config().director.snooze_default_secs;
                let msg = match wm.director_apply(DirectorOp::Snooze {
                    key: target,
                    secs: None,
                }) {
                    Ok(_) if secs.is_multiple_of(60) => format!("Snoozed {}m", secs / 60),
                    Ok(_) => format!("Snoozed {secs}s"),
                    Err(e) => e,
                };
                wm.director_mut().console.last_message = Some(msg);
            }
        }
        (_, KeyCode::Char('i')) => {
            if let Some(target) = selected_key(wm)
                && target.0 == "local"
            {
                let _ = wm.apply(Action::AgentInterrupt {
                    pane: Some(target.2),
                    source: Some("director".into()),
                });
            }
        }
        (_, KeyCode::Char(c @ ('1'..='9' | 'y' | 'n'))) => {
            if let Some(target) = selected_key(wm) {
                let msg = match wm.director_apply(DirectorOp::Unblock {
                    key: target,
                    choice: Some(c.to_string()),
                    text: None,
                    force_echo_lock: false,
                }) {
                    Ok(_) => format!("Sent '{c}'"),
                    Err(e) => e,
                };
                wm.director_mut().console.last_message = Some(msg);
            }
        }
        _ => {}
    }
    Ok(Some(AppAction::Handled))
}

pub fn handle_director_console_mouse(
    wm: &mut WindowManager,
    mouse: MouseEvent,
    modal_outer: Rect,
) -> Option<AppAction> {
    match mouse.kind {
        MouseEventKind::ScrollUp => {
            let st = &mut wm.director_mut().console;
            let next = st.selected.saturating_sub(1);
            if next != st.selected {
                st.selected = next;
                st.detail_scroll = 0;
            }
            Some(AppAction::Handled)
        }
        MouseEventKind::ScrollDown => {
            let count = wm
                .director()
                .queue_sorted(&wm.director().console.filter, now_ms(), false)
                .len();
            let st = &mut wm.director_mut().console;
            if count > 0 {
                let next = (st.selected + 1).min(count - 1);
                if next != st.selected {
                    st.selected = next;
                    st.detail_scroll = 0;
                }
            }
            Some(AppAction::Handled)
        }
        MouseEventKind::Down(MouseButton::Left)
            if mouse.row >= modal_outer.y + 2 && mouse.row + 2 < modal_outer.bottom() =>
        {
            let inner_x = modal_outer.x + 1;
            let inner_w = modal_outer.width.saturating_sub(2);
            let div_x = inner_x + split_left_width(inner_w);
            if mouse.column >= inner_x && mouse.column < div_x {
                let idx = usize::from(mouse.row - (modal_outer.y + 2));
                let count = wm
                    .director()
                    .queue_sorted(&wm.director().console.filter, now_ms(), false)
                    .len();
                if idx < count {
                    wm.director_mut().console.selected = idx;
                    wm.director_mut().console.detail_scroll = 0;
                }
            }
            Some(AppAction::Handled)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{DEFAULT_GLOBAL_BINDINGS, DEFAULT_LEADER_BINDINGS};
    use crate::wm::link_cmd::RemoteLinkOp;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn ctrl(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::CONTROL)
    }

    fn wm_with_active_blocker() -> (WindowManager, PaneTargetKey) {
        let mut wm = WindowManager::new_headless(24, 100);
        let id = wm.active_pane_id();
        wm.pane_mut(id)
            .unwrap()
            .process_pty_output(b"Do you want to proceed? [y/N]\r\n");
        wm.director_apply(DirectorOp::Open).unwrap();
        let target = ("local".into(), wm.config().history_session.clone(), id);
        (wm, target)
    }

    #[test]
    fn leader_home_binds_director_toggle_without_disturbing_u_bindings() {
        let home: Vec<_> = DEFAULT_LEADER_BINDINGS
            .iter()
            .filter(|(k, _)| *k == KeyCode::Home)
            .collect();
        assert_eq!(home, vec![&(KeyCode::Home, Action::Director(DirectorOp::Toggle))]);
        assert!(DEFAULT_LEADER_BINDINGS.iter().any(|(k, a)| {
            *k == KeyCode::Char('u') && *a == Action::RemoteLink(RemoteLinkOp::Prefill)
        }));
        assert!(DEFAULT_GLOBAL_BINDINGS.iter().any(|(m, k, a)| {
            *m == KeyModifiers::CONTROL.union(KeyModifiers::ALT)
                && *k == KeyCode::Char('u')
                && *a == Action::WebOpenExternal { url: None }
        }));

        let mut wm = WindowManager::new_headless(24, 100);
        assert!(!wm.is_director_console_visible());
        crate::input::handle_wm_key_event(&mut wm, ctrl(KeyCode::Char('x'))).unwrap();
        crate::input::handle_wm_key_event(&mut wm, key(KeyCode::Home)).unwrap();
        assert!(wm.is_director_console_visible());
        crate::input::handle_wm_key_event(&mut wm, key(KeyCode::Char('q'))).unwrap();
        assert!(!wm.is_director_console_visible());
    }

    #[test]
    fn filter_paste_sanitizes_control_bytes_and_quick_reply_enforces_locks() {
        let (mut wm, target) = wm_with_active_blocker();

        // Filter mode + paste sanitization (matches `sanitize_paste_bytes`: ESC -> space, C0 stripped).
        handle_director_console_key(&mut wm, key(KeyCode::Char('/'))).unwrap();
        crate::input::handle_wm_paste_event(&mut wm, "alp\x1b[31mha\r\n").unwrap();
        assert_eq!(wm.director().console.filter, "alp [31mha");
        handle_director_console_key(&mut wm, key(KeyCode::Backspace)).unwrap();
        assert_eq!(wm.director().console.filter, "alp [31mh");
        handle_director_console_key(&mut wm, key(KeyCode::Enter)).unwrap();
        assert!(!wm.director().console.filter_active);
        wm.director_mut().console.filter.clear();

        // Password-locked writable pane refuses blind 'y' and batch Ctrl+Enter, allows explicit reply.
        let id = target.2;
        {
            let p = wm.pane_mut(id).unwrap();
            p.process_pty_output(b"[sudo] password for root: ");
            p.prompt_mut().running_command = Some("sudo ls".into());
        }
        wm.refresh_director_snapshots(true);
        handle_director_console_key(&mut wm, key(KeyCode::Char('y'))).unwrap();
        assert!(
            wm.director().console.last_message.as_deref().unwrap().contains("ECHO"),
            "{:?}",
            wm.director().console.last_message
        );

        handle_director_console_key(&mut wm, key(KeyCode::Char(' '))).unwrap();
        assert!(wm.director().console.multi_select.contains(&target));
        handle_director_console_key(&mut wm, ctrl(KeyCode::Enter)).unwrap();
        assert!(
            wm.director().console.last_message.as_deref().unwrap().contains("ECHO"),
            "{:?}",
            wm.director().console.last_message
        );
        assert!(wm.director().console.multi_select.is_empty());

        handle_director_console_key(&mut wm, key(KeyCode::Char('r'))).unwrap();
        handle_director_console_paste(&mut wm, "sec\r\nret");
        assert_eq!(wm.director().console.reply_text, "secret");
        handle_director_console_key(&mut wm, key(KeyCode::Enter)).unwrap();
        assert_eq!(wm.pane(id).unwrap().last_pty_write(), b"secret\r");
        assert_eq!(wm.director().console.last_message.as_deref(), Some("Reply sent"));

        // Read-only (PROT) pane refuses even explicit reply.
        wm.pane_mut(id).unwrap().set_read_only(true);
        wm.refresh_director_snapshots(true);
        handle_director_console_key(&mut wm, key(KeyCode::Char('r'))).unwrap();
        handle_director_console_paste(&mut wm, "nope");
        handle_director_console_key(&mut wm, key(KeyCode::Enter)).unwrap();
        assert!(
            wm.director().console.last_message.as_deref().unwrap().contains("PROT"),
            "{:?}",
            wm.director().console.last_message
        );
    }

    #[test]
    fn mouse_click_and_scroll_select_left_queue_rows_only() {
        let mut wm = WindowManager::new_headless(24, 100);
        wm.director_apply(DirectorOp::Open).unwrap();
        for (sess, pid) in [("a", 1), ("b", 2)] {
            wm.director_mut().snapshots.insert(
                ("daemon:n".into(), sess.into(), pid),
                crate::wm::director::BlockerSnapshot {
                    origin: "daemon:n".into(),
                    session: sess.into(),
                    pane_id: pid,
                    pane_key: format!("k{pid}"),
                    coords: format!("P{pid}"),
                    tool_id: None,
                    binding_kind: "auto".into(),
                    state: "blocked".into(),
                    blocker_kind: crate::wm::tool_registry::BlockerKind::YesNo,
                    password_locked: false,
                    read_only: false,
                    prompt_tail: vec!["q?".into()],
                    prompt_hash: pid as u64,
                    parsed_choices: vec![],
                    blocked_since_ms: pid as u64,
                    snoozed_until_ms: None,
                    advice: vec![],
                },
            );
        }
        let outer = Rect::new(2, 1, 96, 22);
        // Click row 1 in left pane selects second item.
        let click_left = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: outer.x + 3,
            row: outer.y + 3,
            modifiers: KeyModifiers::NONE,
        };
        assert_eq!(handle_director_console_mouse(&mut wm, click_left, outer), Some(AppAction::Handled));
        assert_eq!(wm.director().console.selected, 1);

        // Click in right pane does not alter selected row.
        let click_right = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: outer.right() - 4,
            row: outer.y + 2,
            modifiers: KeyModifiers::NONE,
        };
        assert_eq!(handle_director_console_mouse(&mut wm, click_right, outer), Some(AppAction::Handled));
        assert_eq!(wm.director().console.selected, 1);

        // Title bar click returns None so parent window manager handles close/move.
        let click_title = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: outer.x + 10,
            row: outer.y,
            modifiers: KeyModifiers::NONE,
        };
        assert_eq!(handle_director_console_mouse(&mut wm, click_title, outer), None);

        let scroll_up = MouseEvent {
            kind: MouseEventKind::ScrollUp,
            column: outer.x + 3,
            row: outer.y + 3,
            modifiers: KeyModifiers::NONE,
        };
        assert_eq!(handle_director_console_mouse(&mut wm, scroll_up, outer), Some(AppAction::Handled));
        assert_eq!(wm.director().console.selected, 0);
    }
}
