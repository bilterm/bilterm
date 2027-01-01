//! [`WallOp`], the one operation behind `:wall`, the window, the key, RPC, MCP and the CLI.

use std::time::Instant;

use serde_json::json;

use super::{WallFocus, WallMessage, WallScope, WallSender, WindowOp, clean_text};
use crate::pane::PaneId;
use crate::wm::WindowManager;

pub const API_WALL_DISABLED: &str =
    "wall send, resend, cancel, retry, delete and clear over the API are disabled; set [api] allow_config_write = true in config.toml";
/// Messages returned by a history query unless it asks for another number.
pub const HISTORY_LIMIT: usize = 50;

/// A new message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WallSend {
    pub scope: WallScope,
    pub text: String,
    /// Name an API caller gives itself; ignored for a person.
    pub from: Option<String>,
    /// The sending pane; it is not sent its own message.
    pub from_pane: Option<PaneId>,
}

impl WallSend {
    pub fn new(scope: WallScope, text: &str) -> Self {
        Self { scope, text: text.to_string(), from: None, from_pane: None }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WallOp {
    Send(WallSend),
    History,
    Search(String),
    /// Stop what still waits in a message.
    Cancel(u64),
    /// Let cancelled or failed deliveries wait again.
    Retry(u64),
    /// Send the message again as a new one.
    Resend(u64),
    Delete(u64),
    Clear,
    Window(WindowOp),
}

impl WallOp {
    /// Needs the write gate when an API caller asks.
    pub fn mutates(&self) -> bool {
        match self {
            Self::History | Self::Search(_) => false,
            Self::Window(w) => w.mutates(),
            _ => true,
        }
    }

    pub fn colon_form(&self) -> String {
        match self {
            Self::Send(s) => {
                let flag = s.scope.flag();
                let gap = if flag.is_empty() { "" } else { " " };
                let stop = if s.text.starts_with("--") { "-- " } else { "" };
                format!(":wall send {flag}{gap}{stop}{}", s.text)
            }
            Self::History => ":wall history".into(),
            Self::Search(q) => format!(":wall search {q}"),
            Self::Cancel(n) => format!(":wall cancel {n}"),
            Self::Retry(n) => format!(":wall retry {n}"),
            Self::Resend(n) => format!(":wall resend {n}"),
            Self::Delete(n) => format!(":wall delete {n}"),
            Self::Clear => ":wall clear".into(),
            Self::Window(w) => w.colon_form(),
        }
    }
}

impl WindowManager {
    /// Newest first, at most `limit`, containing `query` (case-insensitive) in text or sender.
    pub fn wall_query(&mut self, query: &str, limit: usize) -> Vec<&WallMessage> {
        self.wall_load();
        let q = query.to_lowercase();
        self.wall_history()
            .iter()
            .rev()
            .filter(|m| q.is_empty() || m.text.to_lowercase().contains(&q) || m.sender.to_lowercase().contains(&q))
            .take(limit)
            .collect()
    }

    fn wall_sender(&self, send: &WallSend) -> WallSender {
        if !self.is_api_origin() {
            return WallSender { from_pane: send.from_pane, ..WallSender::operator() };
        }
        let name: String = clean_text(send.from.as_deref().unwrap_or("")).replace('\n', " ").chars().take(40).collect();
        let label = match (name.trim(), send.from_pane) {
            ("", Some(pane)) => format!("pane #{pane}"),
            ("", None) => "api".to_string(),
            (name, _) => format!("api:{name}"),
        };
        WallSender { label, from_api: true, from_pane: send.from_pane }
    }

    /// Runs one operation: the status line to show and the data an API caller gets back.
    fn wall_run(&mut self, op: WallOp, now: Instant) -> Result<(String, serde_json::Value), String> {
        let sent = |wm: &mut Self, id: u64| {
            let msg = wm.wall_history().iter().find(|m| m.id == id);
            let line = msg.map_or_else(String::new, |m| format!("Wall #{id} to {}: {}", m.scope.label(), m.summary()));
            (line, json!({ "id": id, "message": msg }))
        };
        Ok(match op {
            WallOp::Send(send) => {
                let sender = self.wall_sender(&send);
                let id = self.wall_send(send.scope, &send.text, sender, now)?;
                sent(self, id)
            }
            WallOp::Resend(id) => {
                self.wall_load();
                let old = self.wall_history().iter().find(|m| m.id == id).ok_or_else(|| format!("wall: no message #{id}"))?;
                let send = WallSend::new(old.scope, &old.text);
                let sender = self.wall_sender(&send);
                let new = self.wall_send(send.scope, &send.text, sender, now)?;
                sent(self, new)
            }
            WallOp::History | WallOp::Search(_) => {
                let query = if let WallOp::Search(q) = op { q } else { String::new() };
                let list = self.wall_query(&query, HISTORY_LIMIT);
                let line = match list.first() {
                    Some(m) => format!("Wall: {} message(s), newest #{}: {}", list.len(), m.id, m.summary()),
                    None => "Wall: no messages".to_string(),
                };
                let data = json!({ "messages": list });
                // A person asking sees the list; a caller only gets the data.
                if !self.is_api_origin() {
                    self.wall_window_apply(WindowOp::Open);
                    let w = self.wall_window_mut();
                    (w.search, w.focus, w.selected, w.scroll) = (query, WallFocus::List, 0, 0);
                }
                (line, data)
            }
            WallOp::Cancel(id) => {
                let n = self.wall_cancel(id)?;
                (format!("Wall #{id}: {n} waiting delivery(ies) cancelled"), json!({ "id": id, "cancelled": n }))
            }
            WallOp::Retry(id) => {
                let n = self.wall_retry(id, now)?;
                (format!("Wall #{id}: {n} delivery(ies) waiting again"), json!({ "id": id, "retried": n }))
            }
            WallOp::Delete(id) => {
                self.wall_delete(id)?;
                (format!("Wall #{id} deleted"), json!({ "id": id, "deleted": true }))
            }
            WallOp::Window(_) => return Err("wall: not a message operation".into()),
            WallOp::Clear => {
                let n = self.wall_clear();
                (format!("Wall history cleared ({n})"), json!({ "cleared": n }))
            }
        })
    }

    /// Executes `Action::Wall`; the outcome goes to the status line.
    pub fn wall_apply(&mut self, op: WallOp) -> Result<(), String> {
        if op.mutates() && self.is_api_origin() && !self.config.api.allow_config_write {
            return self.wall_report(Err(API_WALL_DISABLED.to_string()));
        }
        if let WallOp::Window(w) = op {
            self.wall_window_apply(w);
            return Ok(());
        }
        let outcome = self.wall_run(op, Instant::now());
        self.wall_report(outcome)
    }

    fn wall_report(&mut self, outcome: Result<(String, serde_json::Value), String>) -> Result<(), String> {
        let (line, result) = match outcome {
            Ok((line, data)) => {
                self.set_command_data(data.to_string());
                (line, Ok(()))
            }
            Err(e) => {
                self.record_automation_error(e.clone());
                (e.clone(), Err(e))
            }
        };
        self.active_pane_mut().set_status_message(Some(line));
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::Action;
    use crate::wm::wall::DeliveryState;

    fn api(wm: &mut WindowManager, op: WallOp) -> Result<(), String> {
        wm.apply_automation(Action::Wall(op), Some(std::path::Path::new("/nonexistent"))).map(|_| ())
    }

    #[test]
    fn without_the_write_gate_an_api_caller_cannot_send_resend_cancel_or_remove() {
        let mut wm = WindowManager::new_headless(24, 80);
        wm.apply(Action::Wall(WallOp::Send(WallSend::new(WallScope::Everyone, "hi")))).unwrap();
        let before = wm.wall_history().to_vec();
        let mutating = [
            WallOp::Send(WallSend::new(WallScope::Everyone, "x")),
            WallOp::Resend(1),
            WallOp::Cancel(1),
            WallOp::Retry(1),
            WallOp::Delete(1),
            WallOp::Clear,
        ];
        for op in &mutating {
            assert!(api(&mut wm, op.clone()).unwrap_err().contains("allow_config_write"), "{op:?}");
            // Keys injected over the API reach `apply` with only the origin set.
            wm.set_api_origin(true);
            wm.apply(Action::Wall(op.clone())).unwrap();
            wm.set_api_origin(false);
        }
        assert_eq!(wm.wall_history(), before.as_slice());
        assert!(api(&mut wm, WallOp::History).is_ok());

        wm.config_mut().api.allow_config_write = true;
        api(&mut wm, WallOp::Send(WallSend { from: Some("ci\x1b[2J".into()), ..WallSend::new(WallScope::Everyone, "x") })).unwrap();
        let last = wm.wall_history().last().unwrap();
        assert_eq!((last.sender.as_str(), last.from_api), ("api:ci", true));
        assert_eq!(last.deliveries[0].state, DeliveryState::Noticed);
    }

    #[test]
    fn a_person_is_the_operator_whatever_the_send_claims() {
        let mut wm = WindowManager::new_headless(24, 80);
        wm.apply(Action::Wall(WallOp::Send(WallSend { from: Some("someone".into()), ..WallSend::new(WallScope::Everyone, "hi") })))
            .unwrap();
        assert_eq!(wm.wall_history()[0].sender, "operator");
        assert_eq!(wm.wall_query("HI", 10).len(), 1);
        assert_eq!(wm.wall_query("nope", 10).len(), 0);
    }
}
