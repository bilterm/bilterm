//! `hosts.*` RPC methods (SOS phase 1). Each lowers to `Action::Hosts` and runs through
//! `WindowManager::apply`; `hosts.call` params are parsed and re-serialised, never spliced.

use super::json::JsonValue;
use super::rpc::AutomationControlPlane;
use crate::action::Action;
use crate::hosts::HostsOp;

fn s<'a>(p: &'a JsonValue, k: &str) -> Result<&'a str, String> {
    p.get(k).and_then(JsonValue::as_str).ok_or_else(|| format!("missing '{k}' parameter"))
}

impl AutomationControlPlane {
    pub(super) fn rpc_hosts(&mut self, method: &str, p: &JsonValue) -> Result<JsonValue, String> {
        let op = match method {
            "hosts.list" => HostsOp::List,
            "hosts.connect" => HostsOp::Connect { target: s(p, "target")?.to_string(), as_name: p.get("name").and_then(JsonValue::as_str).map(str::to_string) },
            "hosts.disconnect" => HostsOp::Disconnect(s(p, "name")?.to_string()),
            "hosts.reconnect" => HostsOp::Reconnect(s(p, "name")?.to_string()),
            _ => HostsOp::Call {
                name: s(p, "name")?.to_string(),
                method: s(p, "method")?.to_string(),
                params: p.get("params").map_or_else(|| "{}".to_string(), JsonValue::to_json_string),
            },
        };
        self.apply_with_data(Action::Hosts(op))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wm::WindowManager;

    #[test]
    fn mutating_hosts_verbs_need_allow_config_write_for_api_callers_only() {
        let mut plane = AutomationControlPlane::new(WindowManager::new_headless(80, 24), ratatui::layout::Rect::new(0, 0, 80, 24));
        let mut rpc = |method: &str, params: &str| plane.handle_jsonrpc_line_with_peer(&format!("{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"{method}\",\"params\":{params}}}"), None);
        for (method, params) in [
            ("hosts.connect", r#"{"target":"box"}"#),
            ("hosts.disconnect", r#"{"name":"box"}"#),
            ("hosts.reconnect", r#"{"name":"box"}"#),
            ("hosts.call", r#"{"name":"box","method":"a.b"}"#),
            ("wm.command", r#"{"command":":hosts connect box"}"#),
            ("wm.command", r#"{"command":":hosts call box a.b"}"#),
        ] {
            let out = rpc(method, params);
            assert!(out.contains("allow_config_write"), "{method} {params}: {out}");
        }
        for (method, params) in [("hosts.list", "{}"), ("wm.command", r#"{"command":":hosts list"}"#)] {
            let out = rpc(method, params);
            assert!(!out.contains("\"error\""), "{out}");
        }

        // The nested path (API-typed keys) is gated too; the local operator never is.
        let op = HostsOp::Disconnect("box".into());
        let wm = &mut plane.wm;
        wm.set_api_origin(true);
        wm.apply(Action::Hosts(op.clone())).unwrap();
        assert!(wm.active_pane_mut().status_message().is_some_and(|m| m.contains("allow_config_write")));
        wm.set_api_origin(false);
        wm.apply(Action::Hosts(op.clone())).unwrap();
        assert!(wm.active_pane_mut().status_message().is_some_and(|m| m.contains("no link")));
        wm.config_mut().api.allow_config_write = true;
        assert!(wm.config_write_denied(&Action::Hosts(op)).is_none());
    }
}
