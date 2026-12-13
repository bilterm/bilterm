//! `agent.events`: long-poll of agent state transitions (chat bridge CB0, plan section 4.2).
//!
//! `{since?, timeout_ms?, states?}` -> `{seq, instance, events: [...], gap?}`. `since` is the
//! `seq` of the last event the client has seen; omitted, the call waits for events after "now".
//! The serve loops park an unsatisfied call in `AgentWaiters` (as `agent.wait` does), so a
//! waiting client never blocks the loop; the synchronous dispatch path (MCP stdio, playbooks)
//! answers at once with whatever is there. `gap: true` means events were dropped (the reader
//! fell behind the 1024-event ring, or its cursor is from an earlier host process): resync from
//! `pane.list` / `agent.list`, then continue from the returned `seq`.

use std::time::{Duration, Instant};

use super::json::JsonValue;
use super::rpc::AutomationControlPlane;
use crate::wm::agent_events::AgentEvent;

/// Default long-poll when the request omits `timeout_ms`.
const DEFAULT_TIMEOUT_MS: u64 = 10_000;
/// Upper bound on any single long-poll.
const MAX_TIMEOUT_MS: u64 = 30_000;
const STATES: [&str; 5] = ["working", "blocked", "idle", "done", "errored"];

/// A resolved `agent.events` request.
pub(super) struct EventsSpec {
    since: u64,
    states: Option<Vec<String>>,
    pub(super) deadline: Instant,
}

fn opt_str(v: Option<&str>) -> JsonValue {
    v.map_or(JsonValue::Null, |s| JsonValue::String(s.to_string()))
}

fn event_json(e: &AgentEvent) -> JsonValue {
    JsonValue::obj([
        ("seq", JsonValue::Number(e.seq as i64)),
        ("at_ms", JsonValue::Number(e.at_ms as i64)),
        ("pane_id", JsonValue::Number(e.pane_id as i64)),
        ("pane_key", JsonValue::String(e.pane_key.clone())),
        ("coord", opt_str(e.coord.as_deref())),
        ("pane_ref", JsonValue::String(e.pane_ref.clone())),
        ("kind", opt_str(e.kind.as_deref())),
        ("name", JsonValue::String(e.name.clone())),
        ("project", opt_str(e.project.as_deref())),
        ("from", opt_str(e.from.map(|s| s.as_str()))),
        ("to", JsonValue::String(e.to.as_str().to_string())),
    ])
}

fn parse_states(params: &JsonValue) -> Result<Option<Vec<String>>, String> {
    let Some(v) = params.get("states") else { return Ok(None) };
    let items: Vec<String> = match v {
        JsonValue::Null => return Ok(None),
        JsonValue::String(s) => s.split(',').map(|x| x.trim().to_ascii_lowercase()).filter(|x| !x.is_empty()).collect(),
        JsonValue::Array(a) => a
            .iter()
            .map(|x| x.as_str().map(str::to_ascii_lowercase).ok_or_else(|| "'states' must be strings".to_string()))
            .collect::<Result<_, _>>()?,
        _ => return Err("'states' must be an array of state names".to_string()),
    };
    if let Some(bad) = items.iter().find(|s| !STATES.contains(&s.as_str())) {
        return Err(format!("unknown state '{bad}' (working, blocked, idle, done, errored)"));
    }
    Ok(Some(items))
}

impl AutomationControlPlane {
    pub(super) fn agent_events_spec(&self, params: &JsonValue) -> Result<EventsSpec, String> {
        let since = match params.get("since") {
            None | Some(JsonValue::Null) => self.wm.agent_events().head(),
            Some(v) => v
                .as_i64()
                .and_then(|n| u64::try_from(n).ok())
                .ok_or_else(|| "'since' must be a non-negative integer".to_string())?,
        };
        let timeout_ms = params
            .get("timeout_ms")
            .and_then(JsonValue::as_i64)
            .and_then(|n| u64::try_from(n).ok())
            .unwrap_or(DEFAULT_TIMEOUT_MS)
            .min(MAX_TIMEOUT_MS);
        Ok(EventsSpec { since, states: parse_states(params)?, deadline: Instant::now() + Duration::from_millis(timeout_ms) })
    }

    fn agent_events_response(&self, spec: &EventsSpec, events: Vec<JsonValue>, gap: bool) -> JsonValue {
        let mut out = vec![
            ("seq", JsonValue::Number(self.wm.agent_events().head() as i64)),
            ("instance", JsonValue::String(crate::wm::pane_key::host_instance_id().to_string())),
            ("since", JsonValue::Number(spec.since as i64)),
            ("events", JsonValue::Array(events)),
        ];
        if gap {
            out.push(("gap", JsonValue::Bool(true)));
        }
        JsonValue::obj(out)
    }

    /// The answer for `spec` when it has matching events or a gap; `None` means keep waiting.
    pub(super) fn agent_events_check(&self, spec: &EventsSpec) -> Option<JsonValue> {
        let (events, gap) = self.wm.agent_events().since(spec.since);
        let matching: Vec<JsonValue> = events
            .into_iter()
            .filter(|e| spec.states.as_ref().is_none_or(|s| s.iter().any(|x| x == e.to.as_str())))
            .map(event_json)
            .collect();
        (gap || !matching.is_empty()).then(|| self.agent_events_response(spec, matching, gap))
    }

    /// The empty answer once the deadline passed (its `seq` lets the client skip filtered events).
    pub(super) fn agent_events_timeout(&self, spec: &EventsSpec) -> JsonValue {
        self.agent_events_response(spec, Vec::new(), false)
    }

    /// Re-evaluates agent states so pending transitions (and debounced flips) reach the ring.
    pub(super) fn agent_events_refresh(&mut self) {
        self.wm.update_agent_states(Instant::now());
    }

    /// `agent.events` (synchronous form): refresh, then answer immediately.
    pub(super) fn rpc_agent_events(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        self.agent_events_refresh();
        let spec = self.agent_events_spec(params)?;
        Ok(self.agent_events_check(&spec).unwrap_or_else(|| self.agent_events_timeout(&spec)))
    }
}

#[cfg(test)]
mod tests {
    use super::super::agent_wait::AgentWaiters;
    use super::*;
    use crate::wm::agent_state::AgentState;

    fn plane() -> AutomationControlPlane {
        let mut cp = AutomationControlPlane::new_headless(24, 80);
        cp.wm.update_agent_states(Instant::now());
        cp
    }

    fn line(params: &str) -> String {
        format!(r#"{{"jsonrpc":"2.0","id":7,"method":"agent.events","params":{params}}}"#)
    }

    fn answer(rx: &mut tokio::sync::oneshot::Receiver<String>) -> Option<JsonValue> {
        rx.try_recv().ok().and_then(|s| JsonValue::parse(&s)).and_then(|v| v.get("result").cloned())
    }

    #[test]
    fn parked_waiter_wakes_on_event() {
        let mut cp = plane();
        let mut waiters = AgentWaiters::default();
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        waiters.handle(&mut cp, &line(r#"{"timeout_ms":30000,"states":["blocked"]}"#), tx, None);
        assert!(!waiters.is_empty(), "no event yet: the request is parked, the loop is free");
        assert!(answer(&mut rx).is_none());
        let id = cp.wm.active_pane_id();
        cp.wm.report_agent_state(id, Some(AgentState::Blocked));
        waiters.poll(&mut cp);
        let r = answer(&mut rx).expect("woken by the transition");
        let events = r.get("events").and_then(|e| e.as_array()).map(<[JsonValue]>::to_vec).unwrap_or_default();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].get("to").and_then(JsonValue::as_str), Some("blocked"));
        assert_eq!(events[0].get("pane_id").and_then(JsonValue::as_usize), Some(id));
        assert!(events[0].get("pane_key").and_then(JsonValue::as_str).is_some_and(|k| !k.is_empty()));
        assert!(waiters.is_empty());
    }

    #[test]
    fn parked_waiter_answers_on_timeout() {
        let mut cp = plane();
        let mut waiters = AgentWaiters::default();
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        waiters.handle(&mut cp, &line(r#"{"timeout_ms":0}"#), tx, None);
        waiters.poll(&mut cp);
        let r = answer(&mut rx).expect("deadline reached");
        assert_eq!(r.get("events").and_then(|e| e.as_array()).map(<[JsonValue]>::len), Some(0));
        assert!(r.get("gap").is_none());
        assert!(waiters.is_empty());
    }

    #[test]
    fn filtered_out_events_keep_the_waiter_parked() {
        let mut cp = plane();
        let mut waiters = AgentWaiters::default();
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        waiters.handle(&mut cp, &line(r#"{"timeout_ms":30000,"states":"errored"}"#), tx, None);
        let id = cp.wm.active_pane_id();
        cp.wm.report_agent_state(id, Some(AgentState::Done));
        waiters.poll(&mut cp);
        assert!(answer(&mut rx).is_none(), "done does not match states=errored");
        assert!(!waiters.is_empty());
    }

    #[test]
    fn bad_params_are_answered_not_parked() {
        let mut cp = plane();
        let mut waiters = AgentWaiters::default();
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        waiters.handle(&mut cp, &line(r#"{"states":["sleeping"]}"#), tx, None);
        assert!(waiters.is_empty());
        let raw = rx.try_recv().expect("answered at once");
        assert!(raw.contains("unknown state"), "{raw}");
    }
}
