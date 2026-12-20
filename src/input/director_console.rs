//! Key, paste, and mouse routing for `Modal::DirectorConsole` (Spec 1 §4.1).

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use crate::action::Action;
use crate::error::Result;
use crate::input::AppAction;
use crate::ui::director_console::{queue_scroll_offset, split_left_width};
use crate::wm::director::op::DirectorOp;
use crate::wm::director::PaneTargetKey;
use crate::wm::WindowManager;

fn has_chord_mod(modifiers: KeyModifiers) -> bool {
    modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
}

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
                    // Only override !ECHO LOCK when the live pane matches the cached prompt hash
                    // and remains writable + password-locked; `director_apply` re-checks PROT.
                    let cached = wm.director().snapshots().get(&target).cloned();
                    let force_echo_lock = match cached.as_ref() {
                        Some(s) if s.password_locked && !s.read_only => {
                            if wm.is_live_echo_lock_matching(&target, s.prompt_hash) {
                                true
                            } else {
                                wm.refresh_director_snapshots(true);
                                wm.director_mut().console.last_message = Some(
                                    "Refused: prompt changed since reply started (!ECHO LOCK)".into(),
                                );
                                return Ok(Some(AppAction::Handled));
                            }
                        }
                        _ => false,
                    };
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
            KeyCode::Char(c) if !has_chord_mod(key.modifiers) => {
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
            KeyCode::Char(c) if !has_chord_mod(key.modifiers) => {
                wm.director_mut().console.filter.push(c);
                wm.director_mut().console.selected = 0;
            }
            _ => {}
        }
        return Ok(Some(AppAction::Handled));
    }

    if matches!(key.code, KeyCode::Char(_)) && has_chord_mod(key.modifiers) {
        return Ok(Some(AppAction::Handled));
    }

    if let Some(action) = crate::input::keymap::director_advice_key_action(key) {
        return handle_director_advice_action(wm, action);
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
                if target.0 != "local" {
                    wm.director_mut().console.last_message =
                        Some("Cannot focus federated pane directly".into());
                    return Ok(Some(AppAction::Handled));
                }
                let cur = wm.config().history_session.clone();
                if target.1 != cur {
                    if let Err(e) = crate::secure_fs::validate_safe_name(&target.1) {
                        wm.director_mut().console.last_message =
                            Some(format!("Session switch failed: {e}"));
                        return Ok(Some(AppAction::Handled));
                    }
                    if let Err(e) = wm.switch_to_session_preserving_panes(&target.1) {
                        wm.director_mut().console.last_message =
                            Some(format!("Session switch failed: {e}"));
                        return Ok(Some(AppAction::Handled));
                    }
                }
                wm.close_modal();
                wm.focus_and_raise(target.2);
            }
        }
        (_, KeyCode::Char('r')) => {
            if selected_key(wm).is_some() {
                wm.director_mut().console.reply_open = true;
                wm.director_mut().console.reply_text.clear();
            } else {
                wm.director_mut().console.last_message =
                    Some("No blocked session selected".into());
            }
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
            if let Some(target) = selected_key(wm) {
                let active_session = wm.config().history_session.clone();
                if target.0 == "local" && target.1 == active_session {
                    let res = wm.apply(Action::AgentInterrupt {
                        pane: Some(target.2),
                        source: Some("director".into()),
                    });
                    let msg = match res {
                        Ok(_) => wm
                            .active_pane()
                            .status_message()
                            .map(|s| s.to_string())
                            .unwrap_or_else(|| format!("Interrupted #{}", target.2)),
                        Err(e) => e.to_string(),
                    };
                    wm.director_mut().console.last_message = Some(msg);
                } else {
                    wm.director_mut().console.last_message = Some(
                        "Interrupt only supported for active-session local panes".into(),
                    );
                }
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

fn handle_director_advice_action(
    wm: &mut WindowManager,
    action: Action,
) -> Result<Option<AppAction>> {
    let Some(target) = selected_key(wm) else {
        wm.director_mut().console.last_message = Some("No blocked session selected".into());
        return Ok(Some(AppAction::Handled));
    };
    let snap = wm.director().snapshots().get(&target).cloned();
    match &action {
        Action::Director(DirectorOp::AcceptTopAdvice) => {
            let Some(snap) = snap else {
                wm.director_mut().console.last_message = Some("No blocker snapshot selected".into());
                return Ok(Some(AppAction::Handled));
            };
            let Some(prop) = crate::wm::director::advisor::top_proposal(&snap) else {
                wm.director_mut().console.last_message = Some("No advice proposal attached".into());
                return Ok(Some(AppAction::Handled));
            };
            // Enforce can_auto_accept plus explicit Destructive / SecretInput guards.
            if !crate::wm::director::advisor::can_auto_accept(&snap, prop)
                || matches!(
                    prop.risk_class,
                    crate::wm::director::RiskClass::Destructive
                        | crate::wm::director::RiskClass::SecretInput
                )
            {
                let warning = if snap.password_locked {
                    "!ECHO locked"
                } else if snap.read_only {
                    "read-only PROT"
                } else if prop.risk_class == crate::wm::director::RiskClass::Destructive {
                    "warning: confirm manually (destructive)"
                } else if prop.risk_class == crate::wm::director::RiskClass::SecretInput {
                    "warning: confirm manually (secret input)"
                } else {
                    "escalated to human"
                };
                wm.apply(Action::Director(DirectorOp::CopyTopAdviceToReply))?;
                wm.director_mut().console.last_message = Some(warning.to_string());
                return Ok(Some(AppAction::Handled));
            }
            wm.director_mut().console.last_message = None;
            wm.apply(action)?;
            if wm.director().console.last_message.is_none()
                && let Some(err) = wm.active_pane().status_message()
            {
                wm.director_mut().console.last_message = Some(err.to_string());
            }
        }
        Action::Director(DirectorOp::CopyTopAdviceToReply) => {
            if snap
                .as_ref()
                .and_then(crate::wm::director::advisor::top_proposal)
                .is_none()
            {
                wm.director_mut().console.last_message = Some("No advice proposal attached".into());
                return Ok(Some(AppAction::Handled));
            }
            wm.apply(action)?;
        }
        _ => {
            wm.apply(action)?;
        }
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
            if !wm.director().console.reply_open {
                let st = &mut wm.director_mut().console;
                let next = st.selected.saturating_sub(1);
                if next != st.selected {
                    st.selected = next;
                    st.detail_scroll = 0;
                }
            }
            Some(AppAction::Handled)
        }
        MouseEventKind::ScrollDown => {
            if !wm.director().console.reply_open {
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
            }
            Some(AppAction::Handled)
        }
        MouseEventKind::Down(MouseButton::Left)
            if mouse.row >= modal_outer.y + 2 && mouse.row + 2 < modal_outer.bottom() =>
        {
            if wm.director().console.reply_open {
                return Some(AppAction::Handled);
            }
            let inner_x = modal_outer.x + 1;
            let inner_w = modal_outer.width.saturating_sub(2);
            let div_x = inner_x + split_left_width(inner_w);
            if mouse.column >= inner_x && mouse.column < div_x {
                let queue_rows = usize::from(modal_outer.bottom().saturating_sub(modal_outer.y + 4));
                let count = wm
                    .director()
                    .queue_sorted(&wm.director().console.filter, now_ms(), false)
                    .len();
                let offset = queue_scroll_offset(wm.director().console.selected, count, queue_rows);
                let idx = offset + usize::from(mouse.row - (modal_outer.y + 2));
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
#[path = "director_console_tests.rs"]
mod tests;
