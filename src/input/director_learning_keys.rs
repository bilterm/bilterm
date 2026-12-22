//! Keys and mouse for the Director console `Rules` / `History` tabs and the global auto pause (Spec 4).
//!
//! The keys are a declarative table ([`CONSOLE_KEYS`]); `a`, `A` and `g` stay reserved for the advisor.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use crate::input::AppAction;
use crate::ui::director_views::{rule_index_at, tab_at, tab_body_rect};
use crate::wm::WindowManager;
use crate::wm::director::op::DirectorOp;
use crate::wm::director::{DirectorTab, LearningOp};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConsoleCmd {
    Tab(DirectorTab),
    TogglePause,
    ApproveRule,
    RejectRule,
    ToggleAutoFilter,
    RuleNext,
    RulePrev,
}

/// `(key, tab it applies to (None = every tab), command)`.
pub const CONSOLE_KEYS: &[(char, Option<DirectorTab>, ConsoleCmd)] = &[
    ('Q', None, ConsoleCmd::Tab(DirectorTab::Queue)),
    ('R', None, ConsoleCmd::Tab(DirectorTab::Rules)),
    ('H', None, ConsoleCmd::Tab(DirectorTab::History)),
    ('P', None, ConsoleCmd::TogglePause),
    ('p', Some(DirectorTab::Rules), ConsoleCmd::ApproveRule),
    ('x', Some(DirectorTab::Rules), ConsoleCmd::RejectRule),
    ('j', Some(DirectorTab::Rules), ConsoleCmd::RuleNext),
    ('k', Some(DirectorTab::Rules), ConsoleCmd::RulePrev),
    ('f', Some(DirectorTab::History), ConsoleCmd::ToggleAutoFilter),
];

fn set_message(wm: &mut WindowManager, msg: String) {
    wm.director_mut().console.last_message = Some(msg);
}

fn selected_rule_id(wm: &WindowManager) -> Option<String> {
    let rules = wm.director().all_rules();
    let idx = wm.director().learning().rules_selected.min(rules.len().checked_sub(1)?);
    rules.get(idx).map(|r| r.id.clone())
}

fn step_rule(wm: &mut WindowManager, delta: isize) {
    let count = wm.director().all_rules().len();
    let l = wm.director_mut().learning_mut();
    l.rules_selected = if count == 0 { 0 } else { l.rules_selected.saturating_add_signed(delta).min(count - 1) };
}

/// Runs one console command (shared by keys and mouse).
pub fn run_console_cmd(wm: &mut WindowManager, cmd: ConsoleCmd) {
    match cmd {
        ConsoleCmd::Tab(t) => wm.director_mut().learning_mut().tab = t,
        ConsoleCmd::TogglePause => {
            let op = if wm.director().is_auto_paused() { LearningOp::AutoResume } else { LearningOp::AutoPause };
            let paused = matches!(op, LearningOp::AutoPause);
            let msg = match wm.director_apply(DirectorOp::Learning(op)) {
                Ok(_) if paused => "Auto-unblock PAUSED".to_string(),
                Ok(_) => "Auto-unblock resumed".to_string(),
                Err(e) => e,
            };
            set_message(wm, msg);
        }
        ConsoleCmd::ApproveRule | ConsoleCmd::RejectRule => {
            let Some(rule_id) = selected_rule_id(wm) else {
                return set_message(wm, "No rule selected".to_string());
            };
            let approve = cmd == ConsoleCmd::ApproveRule;
            let op = if approve {
                LearningOp::RuleApprove { rule_id: rule_id.clone(), decision: crate::config::director_auto::RuleDecision::Allow }
            } else {
                LearningOp::RuleReject { rule_id: rule_id.clone() }
            };
            let msg = match wm.director_apply(DirectorOp::Learning(op)) {
                Ok(_) if approve => format!("Approved {rule_id} (allow)"),
                Ok(_) => format!("Rejected {rule_id}"),
                Err(e) => e,
            };
            set_message(wm, msg);
        }
        ConsoleCmd::ToggleAutoFilter => {
            let l = wm.director_mut().learning_mut();
            l.history_auto_only = !l.history_auto_only;
        }
        ConsoleCmd::RuleNext => step_rule(wm, 1),
        ConsoleCmd::RulePrev => step_rule(wm, -1),
    }
}

/// Handles a console key before the queue handler. Returns `true` when consumed. On the Rules and
/// History tabs everything except `Esc`/`q` is consumed so no queue action can reach a hidden row.
pub fn handle_learning_console_key(wm: &mut WindowManager, key: KeyEvent) -> bool {
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
        run_console_cmd(wm, ConsoleCmd::TogglePause);
        return true;
    }
    let tab = wm.director().learning().tab;
    if key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER) {
        return false;
    }
    if let KeyCode::Char(c) = key.code
        && let Some(&(_, _, cmd)) = CONSOLE_KEYS.iter().find(|(k, t, _)| *k == c && t.is_none_or(|t| t == tab))
    {
        run_console_cmd(wm, cmd);
        return true;
    }
    if tab == DirectorTab::Queue {
        return false;
    }
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') => false,
        KeyCode::Up if tab == DirectorTab::Rules => {
            run_console_cmd(wm, ConsoleCmd::RulePrev);
            true
        }
        KeyCode::Down if tab == DirectorTab::Rules => {
            run_console_cmd(wm, ConsoleCmd::RuleNext);
            true
        }
        _ => true,
    }
}

/// Tab-strip clicks, Rules row clicks and wheel. Off the Queue tab every mouse event is consumed.
pub fn handle_learning_console_mouse(wm: &mut WindowManager, mouse: MouseEvent, outer: Rect) -> Option<AppAction> {
    if mouse.kind == MouseEventKind::Down(MouseButton::Left)
        && let Some(tab) = tab_at(outer, mouse.column, mouse.row)
    {
        run_console_cmd(wm, ConsoleCmd::Tab(tab));
        return Some(AppAction::Handled);
    }
    let tab = wm.director().learning().tab;
    if tab == DirectorTab::Queue {
        return None;
    }
    if tab == DirectorTab::Rules {
        match mouse.kind {
            MouseEventKind::ScrollUp => run_console_cmd(wm, ConsoleCmd::RulePrev),
            MouseEventKind::ScrollDown => run_console_cmd(wm, ConsoleCmd::RuleNext),
            MouseEventKind::Down(MouseButton::Left) => {
                if let Some(idx) = rule_index_at(wm, tab_body_rect(outer), mouse.row) {
                    wm.director_mut().learning_mut().rules_selected = idx;
                }
            }
            _ => {}
        }
    }
    Some(AppAction::Handled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wm::director::BlockerKind;

    fn key(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
    }

    fn wm_with_candidate() -> WindowManager {
        let mut wm = WindowManager::new_headless(30, 120);
        wm.director_apply(DirectorOp::Open).unwrap();
        let snap = crate::wm::director::BlockerSnapshot {
            origin: "local".into(),
            session: "main".into(),
            pane_id: 1,
            pane_key: "k".into(),
            coords: "c".into(),
            tool_id: Some("grok-build".into()),
            binding_kind: "pinned".into(),
            state: "blocked".into(),
            blocker_kind: BlockerKind::YesNo,
            password_locked: false,
            read_only: false,
            prompt_tail: vec!["Allow lint? [y/N]".into()],
            prompt_hash: 1,
            parsed_choices: Vec::new(),
            blocked_since_ms: 1,
            snoozed_until_ms: None,
            advice: Vec::new(),
        };
        for _ in 0..3 {
            wm.director_mut().record_decision(&snap, None, "choice:1", Some(true), "human:console", 5);
        }
        wm
    }

    #[test]
    fn tab_keys_switch_tabs_and_swallow_queue_keys_off_queue() {
        let mut wm = wm_with_candidate();
        assert!(handle_learning_console_key(&mut wm, key('R')));
        assert_eq!(wm.director().learning().tab, DirectorTab::Rules);
        // a queue key must not reach the hidden queue
        assert!(handle_learning_console_key(&mut wm, key('y')));
        assert!(handle_learning_console_key(&mut wm, key('H')));
        assert_eq!(wm.director().learning().tab, DirectorTab::History);
        assert!(handle_learning_console_key(&mut wm, key('f')));
        assert!(wm.director().learning().history_auto_only);
        assert!(!handle_learning_console_key(&mut wm, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
        assert!(handle_learning_console_key(&mut wm, key('Q')));
        assert!(!handle_learning_console_key(&mut wm, key('y')), "queue tab leaves y to the queue handler");
    }

    #[test]
    fn reserved_advisor_keys_are_not_bound() {
        for (c, _, _) in CONSOLE_KEYS {
            assert!(!matches!(c, 'a' | 'A' | 'g'), "{c} is reserved for the advisor");
        }
    }

    #[test]
    fn approve_reject_and_pause_toggle_from_the_console() {
        let mut wm = wm_with_candidate();
        handle_learning_console_key(&mut wm, key('R'));
        assert_eq!(wm.director().candidate_rules().len(), 1);
        assert!(handle_learning_console_key(&mut wm, key('p')));
        assert!(wm.director().candidate_rules().is_empty());
        assert_eq!(wm.director().all_rules().iter().filter(|r| r.approved).count(), 1);
        assert!(handle_learning_console_key(&mut wm, key('x')));
        assert!(wm.director().all_rules().is_empty());

        assert!(handle_learning_console_key(&mut wm, KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)));
        assert!(wm.director().is_auto_paused());
        assert!(handle_learning_console_key(&mut wm, key('P')));
        assert!(!wm.director().is_auto_paused());
    }

    #[test]
    fn mouse_clicks_switch_tabs() {
        let mut wm = wm_with_candidate();
        let outer = Rect::new(0, 0, 120, 30);
        let cells = crate::ui::director_views::tab_cells(outer);
        let (_, x, _) = cells[1];
        let click = MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: x + 1, row: 0, modifiers: KeyModifiers::NONE };
        assert_eq!(handle_learning_console_mouse(&mut wm, click, outer), Some(AppAction::Handled));
        assert_eq!(wm.director().learning().tab, DirectorTab::Rules);
        let row = MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: 5, row: 2, modifiers: KeyModifiers::NONE };
        assert_eq!(handle_learning_console_mouse(&mut wm, row, outer), Some(AppAction::Handled));
        assert_eq!(wm.director().learning().rules_selected, 0);
    }
}
