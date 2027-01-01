//! `wall.send`, `wall.history` and `wall.cancel`: the same `Action::Wall` as `:wall`, always run as
//! an API-origin caller, so sending, re-sending and cancelling need `[api] allow_config_write`.

use crate::action::Action;
use crate::api::json::JsonValue;
use crate::api::rpc::AutomationControlPlane;
use crate::wm::wall::op::HISTORY_LIMIT;
use crate::wm::wall::{MAX_HISTORY, WallOp, WallScope, WallSend};

fn parsed(text: &str) -> Result<JsonValue, String> {
    JsonValue::parse(text).ok_or_else(|| "internal error: wall JSON did not parse".to_string())
}

fn id_param(params: &JsonValue, key: &str) -> Option<u64> {
    params.get(key).and_then(JsonValue::as_usize).map(|n| n as u64)
}

impl AutomationControlPlane {
    fn wall_apply_api(&mut self, op: WallOp) -> Result<JsonValue, String> {
        let prev = self.wm.is_api_origin();
        self.wm.set_api_origin(true);
        let r = self.wm.apply_automation(Action::Wall(op), None);
        self.wm.set_api_origin(prev);
        r?;
        parsed(&self.wm.take_command_data().ok_or_else(|| "internal error: no wall result".to_string())?)
    }

    /// `{text, scope?, from?, from_pane?}` or `{resend: id}`.
    pub(super) fn rpc_wall_send(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        if let Some(id) = id_param(params, "resend") {
            return self.wall_apply_api(WallOp::Resend(id));
        }
        let str_of = |k: &str| params.get(k).and_then(JsonValue::as_str);
        let text = str_of("text").ok_or_else(|| "missing 'text' parameter".to_string())?;
        let scope = match str_of("scope") {
            Some(s) => WallScope::parse(s).ok_or_else(|| format!("unknown scope '{s}': everyone, agents, terminals or session"))?,
            None => WallScope::Everyone,
        };
        self.wall_apply_api(WallOp::Send(WallSend {
            scope,
            text: text.to_string(),
            from: str_of("from").map(str::to_string),
            from_pane: params.get("from_pane").and_then(JsonValue::as_usize),
        }))
    }

    /// `{query?, limit?}`: messages newest first, with the state of every pane.
    pub(super) fn rpc_wall_history(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        let query = params.get("query").and_then(JsonValue::as_str).unwrap_or("");
        let limit = params.get("limit").and_then(JsonValue::as_usize).unwrap_or(HISTORY_LIMIT).clamp(1, MAX_HISTORY);
        let list = self.wm.wall_query(query, limit);
        let text = serde_json::json!({ "messages": list }).to_string();
        parsed(&text)
    }

    pub(super) fn rpc_wall_cancel(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        let id = id_param(params, "id").ok_or_else(|| "missing 'id' parameter".to_string())?;
        self.wall_apply_api(WallOp::Cancel(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plane() -> AutomationControlPlane {
        AutomationControlPlane::new_headless(24, 80)
    }

    fn call(p: &mut AutomationControlPlane, method: &str, params: &str) -> Result<JsonValue, String> {
        p.dispatch_method(method, &JsonValue::parse(params).unwrap())
    }

    #[test]
    fn writing_needs_the_gate_on_every_route_and_reading_does_not() {
        let mut p = plane();
        p.wm.apply(Action::Wall(WallOp::Send(WallSend::new(WallScope::Everyone, "mine")))).unwrap();
        let before = p.wm.wall_history().to_vec();
        for (method, params) in [
            ("wall.send", r#"{"text":"x"}"#),
            ("wall.send", r#"{"resend":1}"#),
            ("wall.cancel", r#"{"id":1}"#),
            ("wm.command", r#"{"command":"wall x"}"#),
            ("wm.command", r#"{"command":":wall send x"}"#),
            ("wm.command", r#"{"command":"wall resend 1"}"#),
            ("wm.command", r#"{"command":"wall cancel 1"}"#),
            ("wm.command", r#"{"command":"wall clear"}"#),
        ] {
            let err = call(&mut p, method, params).unwrap_err();
            assert!(err.contains("allow_config_write"), "{method} {params}: {err}");
        }
        assert_eq!(p.wm.wall_history(), before.as_slice());
        assert!(call(&mut p, "wall.history", "{}").unwrap().to_json_string().contains("mine"));

        p.wm.config_mut().api.allow_config_write = true;
        let sent = call(&mut p, "wall.send", r#"{"text":"from ci","scope":"terminals","from":"ci"}"#).unwrap();
        assert!(sent.to_json_string().contains("api:ci"), "{}", sent.to_json_string());
        assert!(call(&mut p, "wall.send", r#"{"text":"x","scope":"nobody"}"#).is_err());
    }
}
