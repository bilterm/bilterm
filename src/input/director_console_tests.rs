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

fn remote_snap(session: &str, pid: usize, password_locked: bool) -> crate::wm::director::BlockerSnapshot {
    crate::wm::director::BlockerSnapshot {
        origin: "daemon:n".into(),
        session: session.into(),
        pane_id: pid,
        pane_key: format!("k{pid}"),
        coords: format!("P{pid}"),
        tool_id: None,
        binding_kind: "auto".into(),
        state: "blocked".into(),
        blocker_kind: if password_locked {
            crate::wm::tool_registry::BlockerKind::SudoPassword
        } else {
            crate::wm::tool_registry::BlockerKind::YesNo
        },
        password_locked,
        read_only: false,
        prompt_tail: vec!["q?".into()],
        prompt_hash: pid as u64,
        parsed_choices: vec![],
        blocked_since_ms: pid as u64,
        snoozed_until_ms: None,
        advice: vec![],
    }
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
        wm.director_mut()
            .snapshots
            .insert(("daemon:n".into(), sess.into(), pid), remote_snap(sess, pid, false));
    }
    let outer = Rect::new(2, 1, 96, 22);
    let click_left = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: outer.x + 3,
        row: outer.y + 3,
        modifiers: KeyModifiers::NONE,
    };
    assert_eq!(handle_director_console_mouse(&mut wm, click_left, outer), Some(AppAction::Handled));
    assert_eq!(wm.director().console.selected, 1);

    let click_right = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: outer.right() - 4,
        row: outer.y + 2,
        modifiers: KeyModifiers::NONE,
    };
    assert_eq!(handle_director_console_mouse(&mut wm, click_right, outer), Some(AppAction::Handled));
    assert_eq!(wm.director().console.selected, 1);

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

#[test]
fn mouse_selection_is_locked_while_reply_open_and_close_clears_reply_draft() {
    let mut wm = WindowManager::new_headless(24, 100);
    wm.director_apply(DirectorOp::Open).unwrap();
    wm.director_mut()
        .snapshots
        .insert(("daemon:n".into(), "locked".into(), 1), remote_snap("locked", 1, true));
    wm.director_mut()
        .snapshots
        .insert(("daemon:n".into(), "plain".into(), 2), remote_snap("plain", 2, false));

    handle_director_console_key(&mut wm, key(KeyCode::Char('r'))).unwrap();
    handle_director_console_paste(&mut wm, "topsecret");
    assert!(wm.director().console.reply_open);
    assert_eq!(wm.director().console.selected, 0);

    let outer = Rect::new(2, 1, 96, 22);
    let click_row1 = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: outer.x + 3,
        row: outer.y + 3,
        modifiers: KeyModifiers::NONE,
    };
    let scroll_down = MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: outer.x + 3,
        row: outer.y + 3,
        modifiers: KeyModifiers::NONE,
    };
    assert_eq!(handle_director_console_mouse(&mut wm, click_row1, outer), Some(AppAction::Handled));
    assert_eq!(handle_director_console_mouse(&mut wm, scroll_down, outer), Some(AppAction::Handled));
    assert_eq!(wm.director().console.selected, 0, "selection must stay locked while reply_open");

    wm.close_modal();
    assert!(!wm.director().console.reply_open);
    assert!(wm.director().console.reply_text.is_empty());

    wm.director_apply(DirectorOp::Open).unwrap();
    handle_director_console_key(&mut wm, key(KeyCode::Char('r'))).unwrap();
    handle_director_console_paste(&mut wm, "another");
    wm.director_apply(DirectorOp::Toggle).unwrap();
    assert!(!wm.director().console.reply_open);
    assert!(wm.director().console.reply_text.is_empty());
}

#[test]
fn interrupt_refuses_parked_session_sharing_active_pane_id() {
    let mut wm = WindowManager::new_headless(24, 100);
    let active_id = wm.active_pane_id();
    wm.director_apply(DirectorOp::Open).unwrap();
    let mut parked = remote_snap("other-session", active_id, false);
    parked.origin = "local".into();
    wm.director_mut().snapshots.insert(parked.target_key(), parked);

    handle_director_console_key(&mut wm, key(KeyCode::Char('i'))).unwrap();
    assert_eq!(wm.pane(active_id).unwrap().last_pty_write(), b"", "must not ^C active pane");
    assert!(
        wm.director()
            .console
            .last_message
            .as_deref()
            .unwrap()
            .contains("active-session"),
        "{:?}",
        wm.director().console.last_message
    );
}

#[test]
fn reply_refuses_force_echo_lock_when_live_prompt_hash_changed() {
    let (mut wm, target) = wm_with_active_blocker();
    let id = target.2;
    {
        let p = wm.pane_mut(id).unwrap();
        p.process_pty_output(b"[sudo] password for alice: ");
        p.prompt_mut().running_command = Some("sudo ls".into());
    }
    wm.refresh_director_snapshots(true);
    handle_director_console_key(&mut wm, key(KeyCode::Char('r'))).unwrap();
    handle_director_console_paste(&mut wm, "secret");

    wm.pane_mut(id)
        .unwrap()
        .process_pty_output(b"\r\n[sudo] password for root: ");
    handle_director_console_key(&mut wm, key(KeyCode::Enter)).unwrap();
    assert_eq!(wm.pane(id).unwrap().last_pty_write(), b"", "stale !ECHO LOCK must refuse write");
    assert!(
        wm.director()
            .console
            .last_message
            .as_deref()
            .unwrap()
            .contains("prompt changed"),
        "{:?}",
        wm.director().console.last_message
    );
}

#[test]
fn enter_keeps_console_open_on_federated_and_failed_session_switch() {
    let mut wm = WindowManager::new_headless(24, 100);
    wm.director_apply(DirectorOp::Open).unwrap();
    wm.director_mut()
        .snapshots
        .insert(("daemon:n".into(), "s1".into(), 1), remote_snap("s1", 1, false));
    handle_director_console_key(&mut wm, key(KeyCode::Enter)).unwrap();
    assert!(wm.is_director_console_visible(), "federated Enter must keep console open");
    assert!(
        wm.director()
            .console
            .last_message
            .as_deref()
            .unwrap()
            .contains("federated"),
        "{:?}",
        wm.director().console.last_message
    );

    wm.director_mut().snapshots.clear();
    let mut invalid_local = remote_snap("../bad", 1, false);
    invalid_local.origin = "local".into();
    wm.director_mut()
        .snapshots
        .insert(invalid_local.target_key(), invalid_local);
    handle_director_console_key(&mut wm, key(KeyCode::Enter)).unwrap();
    assert!(wm.is_director_console_visible(), "failed session switch must keep console open");
    assert!(
        wm.director()
            .console
            .last_message
            .as_deref()
            .unwrap()
            .contains("Session switch failed"),
        "{:?}",
        wm.director().console.last_message
    );
}

#[test]
fn mouse_click_uses_scrolled_queue_offset() {
    let mut wm = WindowManager::new_headless(12, 100);
    wm.director_apply(DirectorOp::Open).unwrap();
    for i in 1..=9 {
        wm.director_mut()
            .snapshots
            .insert(("daemon:n".into(), format!("s{i}"), i), remote_snap(&format!("s{i}"), i, false));
    }
    wm.director_mut().console.selected = 8;
    let outer = Rect::new(2, 1, 96, 10);
    let click_first_visible = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: outer.x + 3,
        row: outer.y + 2,
        modifiers: KeyModifiers::NONE,
    };
    assert_eq!(
        handle_director_console_mouse(&mut wm, click_first_visible, outer),
        Some(AppAction::Handled)
    );
    assert_eq!(wm.director().console.selected, 3);
}

#[test]
fn reply_key_on_empty_queue_reports_error_instead_of_opening_reply() {
    let mut wm = WindowManager::new_headless(24, 100);
    wm.director_apply(DirectorOp::Open).unwrap();
    assert!(wm.director().snapshots.is_empty());

    handle_director_console_key(&mut wm, key(KeyCode::Char('r'))).unwrap();
    assert!(!wm.director().console.reply_open);
    assert_eq!(
        wm.director().console.last_message.as_deref(),
        Some("No blocked session selected")
    );
}

#[test]
fn chord_modifiers_block_pty_unblock_and_input_mutation() {
    let (mut wm, target) = wm_with_active_blocker();
    let id = target.2;
    let chord = |m, c| KeyEvent::new(KeyCode::Char(c), m);

    for (mods, ch) in [
        (KeyModifiers::CONTROL, 'y'),
        (KeyModifiers::ALT, 'y'),
        (KeyModifiers::ALT, '1'),
        (KeyModifiers::SUPER, 'n'),
        (KeyModifiers::CONTROL, 'q'),
        (KeyModifiers::ALT, 'q'),
    ] {
        handle_director_console_key(&mut wm, chord(mods, ch)).unwrap();
        assert_eq!(wm.pane(id).unwrap().last_pty_write(), b"", "chord {mods:?}+{ch} wrote PTY");
        assert!(wm.is_director_console_visible(), "chord {mods:?}+{ch} closed console");
    }

    // Filter mode rejects Ctrl/Alt/Super chars while keeping shifted uppercase chars.
    handle_director_console_key(&mut wm, key(KeyCode::Char('/'))).unwrap();
    for mods in [KeyModifiers::CONTROL, KeyModifiers::ALT, KeyModifiers::SUPER] {
        handle_director_console_key(&mut wm, chord(mods, 'a')).unwrap();
    }
    assert!(wm.director().console.filter.is_empty());
    handle_director_console_key(&mut wm, chord(KeyModifiers::SHIFT, 'A')).unwrap();
    assert_eq!(wm.director().console.filter, "A");
    handle_director_console_key(&mut wm, key(KeyCode::Esc)).unwrap();

    // Reply mode rejects Ctrl/Alt/Super chars while keeping shifted uppercase chars.
    handle_director_console_key(&mut wm, key(KeyCode::Char('r'))).unwrap();
    for mods in [KeyModifiers::CONTROL, KeyModifiers::ALT, KeyModifiers::SUPER] {
        handle_director_console_key(&mut wm, chord(mods, 'a')).unwrap();
    }
    assert!(wm.director().console.reply_text.is_empty());
    handle_director_console_key(&mut wm, chord(KeyModifiers::SHIFT, 'S')).unwrap();
    assert_eq!(wm.director().console.reply_text, "S");
}

#[test]
fn top_right_border_clicks_do_not_close_or_maximize_director_console() {
    let mut wm = WindowManager::new_headless(24, 100);
    let ws = Rect::new(0, 0, 100, 24);
    wm.director_apply(DirectorOp::Open).unwrap();
    let outer = wm.active_modal_rect(ws).unwrap();

    let badge_cols: Vec<u16> = (outer.x..outer.right())
        .filter(|&col| crate::input::mouse_wm::detect_title_bar_badge_click(&wm, outer, col).is_some())
        .collect();
    assert!(!badge_cols.is_empty(), "expected non-empty badge hit range for width {}", outer.width);

    for col in badge_cols {
        let click = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: col,
            row: outer.y,
            modifiers: KeyModifiers::NONE,
        };
        assert_eq!(
            crate::input::mouse_wm::handle_modal_mouse_event(&mut wm, click, ws),
            Some(AppAction::Handled)
        );
        assert!(wm.is_director_console_visible(), "invisible badge at col {col} closed console");
        assert_eq!(
            wm.active_modal_rect(ws),
            Some(outer),
            "invisible badge at col {col} resized/maximized console"
        );
    }
}

#[test]
fn advice_keys_preserve_shift_case_distinction_and_enforce_safety_guards() {
    use crate::input::keymap::director_advice_key_action;
    use crate::wm::director::{AdviceAction, AdviceProposal, RiskClass};

    assert_eq!(
        director_advice_key_action(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE)),
        Some(Action::Director(DirectorOp::AcceptTopAdvice))
    );
    assert_eq!(
        director_advice_key_action(KeyEvent::new(KeyCode::Char('A'), KeyModifiers::SHIFT)),
        Some(Action::Director(DirectorOp::CopyTopAdviceToReply))
    );
    assert_eq!(
        director_advice_key_action(KeyEvent::new(KeyCode::Char('A'), KeyModifiers::NONE)),
        Some(Action::Director(DirectorOp::CopyTopAdviceToReply))
    );
    assert_eq!(
        director_advice_key_action(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE)),
        Some(Action::Director(DirectorOp::RequestAdvice { target: None }))
    );
    assert_eq!(
        director_advice_key_action(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::SHIFT)),
        None
    );
    assert_eq!(
        director_advice_key_action(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL)),
        None
    );

    let (mut wm, target) = wm_with_active_blocker();
    let id = target.2;
    let hash = wm.director().snapshots().get(&target).unwrap().prompt_hash;

    // 'g' queues advice request.
    handle_director_console_key(&mut wm, key(KeyCode::Char('g'))).unwrap();
    assert_eq!(wm.director_mut().take_advice_requests(), vec![target.clone()]);

    // Attach SafeRead proposal: 'A' copies to reply bar without writing PTY.
    let safe_prop = AdviceProposal {
        id: "p1".into(),
        rank: 1,
        action: AdviceAction::SendChoice("y".into()),
        payload: "y".into(),
        confidence: 0.94,
        risk_class: RiskClass::SafeRead,
        rationale: "Read-only".into(),
        source: "mcp:advisor".into(),
        created_at_ms: 100,
    };
    wm.director_apply(DirectorOp::SetAdvice {
        target: target.clone(),
        prompt_hash: hash,
        proposals: vec![safe_prop],
    })
    .unwrap();

    handle_director_console_key(&mut wm, KeyEvent::new(KeyCode::Char('A'), KeyModifiers::SHIFT)).unwrap();
    assert!(wm.director().console.reply_open);
    assert_eq!(wm.director().console.reply_text, "y");
    assert_eq!(wm.pane(id).unwrap().last_pty_write(), b"");
    // Inside reply mode, typing 'a', 'A', 'g' appends text instead of dispatching advice ops.
    handle_director_console_key(&mut wm, key(KeyCode::Char('a'))).unwrap();
    handle_director_console_key(&mut wm, KeyEvent::new(KeyCode::Char('A'), KeyModifiers::SHIFT)).unwrap();
    handle_director_console_key(&mut wm, key(KeyCode::Char('g'))).unwrap();
    assert_eq!(wm.director().console.reply_text, "yaAg");
    handle_director_console_key(&mut wm, key(KeyCode::Esc)).unwrap();

    // 'a' auto-accepts SafeRead proposal and writes to PTY.
    handle_director_console_key(&mut wm, key(KeyCode::Char('a'))).unwrap();
    assert_eq!(wm.pane(id).unwrap().last_pty_write(), b"y\r");

    // 'a' must NOT auto-accept Destructive or SecretInput; opens reply bar with warning instead.
    for (risk, expected_warn, payload) in [
        (RiskClass::Destructive, "destructive", "rm -rf /"),
        (RiskClass::SecretInput, "secret input", "token-123"),
    ] {
        let guarded_prop = AdviceProposal {
            id: format!("p-{expected_warn}"),
            rank: 1,
            action: AdviceAction::SendText(payload.into()),
            payload: payload.into(),
            confidence: 0.9,
            risk_class: risk,
            rationale: "Needs human review".into(),
            source: "mcp:advisor".into(),
            created_at_ms: 200,
        };
        wm.director_apply(DirectorOp::SetAdvice {
            target: target.clone(),
            prompt_hash: hash,
            proposals: vec![guarded_prop],
        })
        .unwrap();
        handle_director_console_key(&mut wm, key(KeyCode::Char('a'))).unwrap();
        assert!(wm.director().console.reply_open);
        assert_eq!(wm.director().console.reply_text, payload);
        assert_eq!(wm.pane(id).unwrap().last_pty_write(), b"y\r");
        assert!(
            wm.director()
                .console
                .last_message
                .as_deref()
                .unwrap_or("")
                .contains(expected_warn),
            "{:?}",
            wm.director().console.last_message
        );
        handle_director_console_key(&mut wm, key(KeyCode::Esc)).unwrap();
    }
}

// ---- floating (non-modal) console ----

use crate::wm::keyboard_focus::KeyboardOwner;
use crate::wm::overlays::Overlay;

fn floated_wm() -> WindowManager {
    let mut wm = WindowManager::new_headless(30, 120);
    wm.apply(Action::Director(DirectorOp::Float)).unwrap();
    wm
}

fn press(col: u16, row: u16) -> MouseEvent {
    MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: col, row, modifiers: KeyModifiers::NONE }
}

#[test]
fn float_opens_a_non_modal_window_that_owns_the_keyboard() {
    let wm = floated_wm();
    assert!(wm.is_director_window_open() && wm.is_director_console_visible());
    assert!(matches!(wm.modal(), crate::wm::Modal::None), "floating console is not a modal");
    assert_eq!(wm.keyboard_owner(), KeyboardOwner::Director);
}

#[test]
fn float_turns_an_open_modal_into_the_window_and_unfloat_back() {
    let mut wm = WindowManager::new_headless(30, 120);
    wm.apply(Action::Director(DirectorOp::Open)).unwrap();
    assert!(matches!(wm.modal(), crate::wm::Modal::DirectorConsole));
    handle_director_console_key(&mut wm, key(KeyCode::Char('f'))).unwrap();
    assert!(wm.is_director_window_open());
    assert!(matches!(wm.modal(), crate::wm::Modal::None));
    handle_director_console_key(&mut wm, key(KeyCode::Char('f'))).unwrap();
    assert!(!wm.is_director_window_open());
    assert!(matches!(wm.modal(), crate::wm::Modal::DirectorConsole));
}

#[test]
fn esc_releases_the_keyboard_but_q_and_close_end_the_floating_console() {
    let mut wm = floated_wm();
    handle_director_console_key(&mut wm, key(KeyCode::Esc)).unwrap();
    assert!(wm.is_director_window_open(), "Esc only hands the keyboard back");
    assert_eq!(wm.keyboard_owner(), KeyboardOwner::Pane);
    assert!(wm.take_keyboard(KeyboardOwner::Director));
    handle_director_console_key(&mut wm, key(KeyCode::Char('q'))).unwrap();
    assert!(!wm.is_director_console_visible());
    wm.apply(Action::Director(DirectorOp::Float)).unwrap();
    wm.apply(Action::Director(DirectorOp::Close)).unwrap();
    assert!(!wm.is_director_console_visible());
    wm.apply(Action::Director(DirectorOp::Float)).unwrap();
    wm.apply(Action::Director(DirectorOp::Toggle)).unwrap();
    assert!(!wm.is_director_console_visible(), ":director toggle closes the floating window");
}

#[test]
fn floating_console_persists_across_a_session_switch() {
    let mut wm = floated_wm();
    wm.apply(Action::Director(DirectorOp::Float)).unwrap();
    wm.create_new_session(Some("other"), false).unwrap();
    assert!(wm.is_director_window_open(), "the window is not tied to a session");
}

#[test]
fn floating_console_is_in_the_overlay_registry_and_swallows_pointer_events() {
    let mut wm = floated_wm();
    let screen = Rect::new(0, 0, 120, 30);
    let rect = Overlay::Director.rect(&wm, screen).expect("overlay rect while open");
    assert_eq!(wm.director_window_rect(wm.shell_layout(screen).workspace), Some(rect));
    // A press on the window focuses it and never reaches the pane below.
    wm.release_keyboard();
    let res = crate::input::handle_wm_mouse_event(&mut wm, press(rect.x + 3, rect.y + 1), screen).unwrap();
    assert_eq!(res, AppAction::Handled);
    assert_eq!(wm.keyboard_owner(), KeyboardOwner::Director);
    // A press on a pane outside it releases the keyboard again.
    let _ = crate::input::handle_wm_mouse_event(&mut wm, press(1, 5), screen).unwrap();
    assert_eq!(wm.keyboard_owner(), KeyboardOwner::Pane);
    wm.apply(Action::Director(DirectorOp::Close)).unwrap();
    assert!(Overlay::Director.rect(&wm, screen).is_none());
}

#[test]
fn focus_command_reaches_the_floating_console() {
    assert_eq!(KeyboardOwner::parse("director"), Some(KeyboardOwner::Director));
    let mut wm = floated_wm();
    wm.release_keyboard();
    assert!(wm.take_keyboard(KeyboardOwner::Director));
    assert_eq!(wm.keyboard_owner(), KeyboardOwner::Director);
}

// ---- floating console: drag, resize, persistence ----

fn pointer(kind: MouseEventKind, col: u16, row: u16) -> MouseEvent {
    MouseEvent { kind, column: col, row, modifiers: KeyModifiers::NONE }
}

fn ws_of(wm: &WindowManager, screen: Rect) -> Rect {
    wm.shell_layout(screen).workspace
}

#[test]
fn dragging_the_top_border_moves_the_window_and_it_stays_inside_the_workspace() {
    let mut wm = floated_wm();
    let screen = Rect::new(0, 0, 120, 30);
    wm.apply(Action::Director(DirectorOp::Size { size: Some([60, 12]) })).unwrap();
    let before = wm.director_window_rect(ws_of(&wm, screen)).unwrap();
    let (grab_col, grab_row) = (before.x + 10, before.y);
    let _ = crate::input::handle_wm_mouse_event(&mut wm, press(grab_col, grab_row), screen).unwrap();
    assert!(wm.director_window().grab.is_some(), "a press on the top border takes hold");
    let drag = |c, r| pointer(MouseEventKind::Drag(MouseButton::Left), c, r);
    let _ = crate::input::handle_wm_mouse_event(&mut wm, drag(grab_col - 5, grab_row + 3), screen).unwrap();
    let moved = wm.director_window_rect(ws_of(&wm, screen)).unwrap();
    assert_eq!((moved.x, moved.y), (before.x - 5, before.y + 3));
    assert_eq!((moved.width, moved.height), (before.width, before.height));
    // Dragged far off screen: clamped, never lost.
    let _ = crate::input::handle_wm_mouse_event(&mut wm, drag(500, 500), screen).unwrap();
    let ws = ws_of(&wm, screen);
    let far = wm.director_window_rect(ws).unwrap();
    assert!(far.right() <= ws.right() && far.bottom() <= ws.bottom(), "{far:?} not inside {ws:?}");
    let up = pointer(MouseEventKind::Up(MouseButton::Left), 500, 500);
    assert_eq!(crate::input::handle_wm_mouse_event(&mut wm, up, screen).unwrap(), AppAction::Handled);
    assert!(wm.director_window().grab.is_none());
}

#[test]
fn dragging_the_corner_resizes_within_the_minimum_and_the_workspace() {
    let mut wm = floated_wm();
    let screen = Rect::new(0, 0, 120, 30);
    let ws = ws_of(&wm, screen);
    let r = wm.director_window_rect(ws).unwrap();
    let _ = crate::input::handle_wm_mouse_event(&mut wm, press(r.right() - 1, r.bottom() - 1), screen).unwrap();
    let drag = |c, r| pointer(MouseEventKind::Drag(MouseButton::Left), c, r);
    let _ = crate::input::handle_wm_mouse_event(&mut wm, drag(r.x + 59, r.y + 14), screen).unwrap();
    let sized = wm.director_window_rect(ws).unwrap();
    assert_eq!((sized.x, sized.y, sized.width, sized.height), (r.x, r.y, 60, 15));
    let _ = crate::input::handle_wm_mouse_event(&mut wm, drag(r.x + 1, r.y + 1), screen).unwrap();
    let tiny = wm.director_window_rect(ws).unwrap();
    assert_eq!((tiny.width, tiny.height), (crate::wm::director::window::MIN_SIZE.0, crate::wm::director::window::MIN_SIZE.1));
}

#[test]
fn move_and_size_commands_set_clamp_and_reset_the_geometry() {
    let mut wm = floated_wm();
    let screen = Rect::new(0, 0, 120, 30);
    let ws = ws_of(&wm, screen);
    let default = wm.director_window_rect(ws).unwrap();
    let run = |wm: &mut WindowManager, cmd: &str| wm.apply(crate::colon_command::parse_colon_command(cmd).unwrap().unwrap()).unwrap();
    run(&mut wm, ":director size 70 20");
    run(&mut wm, ":director move 2 3");
    let r = wm.director_window_rect(ws).unwrap();
    assert_eq!((r.x - ws.x, r.y - ws.y, r.width, r.height), (2, 3, 70, 20));
    run(&mut wm, ":director size 999 999");
    run(&mut wm, ":director move 999 999");
    let r = wm.director_window_rect(ws).unwrap();
    assert!(r.right() <= ws.right() && r.bottom() <= ws.bottom() && r.width <= ws.width && r.height <= ws.height);
    run(&mut wm, ":director size default");
    run(&mut wm, ":director move default");
    assert_eq!(wm.director_window_rect(ws), Some(default));
    for bad in [":director move", ":director move 1", ":director size a b", ":director size 1 2 3"] {
        assert!(matches!(crate::colon_command::parse_colon_command(bad), Some(Err(_))), "{bad} must be a usage error");
    }
}

#[test]
fn open_state_and_geometry_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = WindowManager::new_headless(30, 120);
    wm.config_mut().session_dir = Some(dir.path().to_str().unwrap().to_string());
    wm.apply(Action::Director(DirectorOp::Float)).unwrap();
    wm.apply(Action::Director(DirectorOp::Size { size: Some([66, 18]) })).unwrap();
    wm.apply(Action::Director(DirectorOp::Move { pos: Some([4, 2]) })).unwrap();
    let file = dir.path().join("ui").join("director_window.toml");
    assert!(file.exists(), "state is written under the session dir");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    }
    let screen = Rect::new(0, 0, 120, 30);
    let want = wm.director_window_rect(ws_of(&wm, screen)).unwrap();

    let mut next = WindowManager::new_headless(30, 120);
    next.config_mut().session_dir = Some(dir.path().to_str().unwrap().to_string());
    assert!(!next.is_director_window_open());
    next.load_director_window();
    assert!(next.is_director_window_open(), "reopened where it was left");
    assert_eq!(next.keyboard_owner(), KeyboardOwner::Pane, "a restored window does not grab the keyboard");
    assert_eq!(next.director_window_rect(ws_of(&next, screen)), Some(want));

    // Closed at quit: it stays closed but keeps its geometry for the next float.
    next.apply(Action::Director(DirectorOp::Close)).unwrap();
    let mut third = WindowManager::new_headless(30, 120);
    third.config_mut().session_dir = Some(dir.path().to_str().unwrap().to_string());
    third.load_director_window();
    assert!(!third.is_director_window_open());
    third.apply(Action::Director(DirectorOp::Float)).unwrap();
    assert_eq!(third.director_window_rect(ws_of(&third, screen)), Some(want));
}

/// A person may answer a password prompt from the console; text an API caller left there may not.
#[test]
fn a_reply_typed_over_the_api_does_not_answer_a_password_prompt() {
    for (over_api, api_enter) in [(false, false), (true, false), (true, true)] {
        let (mut wm, target) = wm_with_active_blocker();
        let id = target.2;
        let p = wm.pane_mut(id).unwrap();
        p.process_pty_output(b"[sudo] password for alice: ");
        p.prompt_mut().running_command = Some("sudo ls".into());
        wm.refresh_director_snapshots(true);
        wm.set_api_origin(over_api);
        handle_director_console_key(&mut wm, key(KeyCode::Char('r'))).unwrap();
        handle_director_console_paste(&mut wm, "secret");
        wm.set_api_origin(false);
        wm.set_api_origin(api_enter);
        crate::input::handle_wm_key_event(&mut wm, key(KeyCode::Enter)).unwrap();
        wm.set_api_origin(false);
        let wrote = !wm.pane(id).unwrap().last_pty_write().is_empty();
        assert_eq!(wrote, !over_api, "{:?}", wm.director().console.last_message);
        assert!(!wm.director().console.reply_open);
    }
}
