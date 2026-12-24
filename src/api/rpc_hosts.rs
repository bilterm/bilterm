//! `hosts.*` RPC methods (SOS phase 1). Each lowers to `Action::Hosts` and runs through
//! `WindowManager::apply`; `hosts.call` params are parsed and re-serialised, never spliced.
//! `hosts.call` `name` may be `@tag`; `async: true` returns a ticket for `hosts.result`.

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
            "hosts.result" => HostsOp::Result(s(p, "ticket")?.to_string()),
            _ => HostsOp::Call {
                name: s(p, "name")?.to_string(),
                method: s(p, "method")?.to_string(),
                params: p.get("params").map_or_else(|| "{}".to_string(), JsonValue::to_json_string),
                async_call: match p.get("async") {
                    None | Some(JsonValue::Null) => false,
                    Some(v) => v.as_bool().ok_or_else(|| "'async' must be a boolean".to_string())?,
                },
            },
        };
        self.apply_with_data(Action::Hosts(op))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wm::WindowManager;

    fn rpc(plane: &mut AutomationControlPlane, method: &str, params: &str) -> JsonValue {
        let line = format!("{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"{method}\",\"params\":{params}}}");
        JsonValue::parse(&plane.handle_jsonrpc_line_with_peer(&line, None)).unwrap()
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn call_shapes_single_tag_and_async() {
        let dir = tempfile::tempdir().unwrap();
        let fake = crate::hosts::test_support::fake_remote(dir.path());
        let mut wm = WindowManager::new_headless(80, 24);
        wm.config_mut().api.allow_config_write = true;
        for name in ["a", "b"] {
            wm.host_links_mut().connect_with_template(name, &fake, crate::hosts::LinkConfig::default()).unwrap();
            let mut profile = crate::remote::RemoteHostProfile::new(name, name);
            profile.tags = vec!["gpu".into()];
            wm.config_mut().remotes.insert(name.into(), profile);
        }
        for _ in 0..200 {
            if wm.host_links().snapshots().iter().all(|s| s.state == "up") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        let mut plane = AutomationControlPlane::new(wm, ratatui::layout::Rect::new(0, 0, 80, 24));
        let result = |v: JsonValue| v.get("result").map(JsonValue::to_json_string).unwrap_or_else(|| panic!("{}", v.to_json_string()));

        let one = rpc(&mut plane, "hosts.call", r#"{"name":"a","method":"workspace.status"}"#);
        assert_eq!(result(one), r#"{"host":"a","method":"workspace.status","result":{"panes":3}}"#);

        let tag = rpc(&mut plane, "hosts.call", r#"{"name":"@gpu","method":"workspace.status","async":false}"#);
        assert_eq!(result(tag), r#"{"results":[{"host":"a","ok":true,"result":{"panes":3}},{"host":"b","ok":true,"result":{"panes":3}}]}"#);
        let boom = rpc(&mut plane, "hosts.call", r#"{"name":"@gpu","method":"x.boom"}"#);
        assert!(result(boom).starts_with(r#"{"results":[{"error":"bad boom","host":"a","ok":false}"#), "all failing is still a result");

        for bad in [r#"{"name":"@none","method":"a.b"}"#, r#"{"name":"@gpu","method":"bad method!"}"#, r#"{"name":"a","method":"a.b","async":"yes"}"#, r#"{"name":"nope","method":"a.b","async":true}"#] {
            assert!(rpc(&mut plane, "hosts.call", bad).get("error").is_some(), "{bad}");
        }

        let sent = rpc(&mut plane, "hosts.call", r#"{"name":"@gpu","method":"x.slow","async":true}"#);
        let sent = sent.get("result").unwrap();
        assert_eq!(sent.get("hosts").map(JsonValue::to_json_string).as_deref(), Some(r#"["a","b"]"#));
        let ticket = sent.get("ticket").and_then(JsonValue::as_str).unwrap().to_string();
        let poll = format!("{{\"ticket\":\"{ticket}\"}}");
        // Polling is a read: it works with the write gate shut.
        plane.wm.config_mut().api.allow_config_write = false;
        let pending = rpc(&mut plane, "hosts.result", &poll);
        assert_eq!(result(pending), format!("{{\"hosts\":[\"a\",\"b\"],\"state\":\"pending\",\"ticket\":\"{ticket}\"}}"));
        for _ in 0..200 {
            let v = result(rpc(&mut plane, "hosts.result", &poll));
            if v.contains(r#""state":"done""#) {
                assert!(v.starts_with(r#"{"results":[{"host":"a","ok":true"#), "{v}");
                let colon = rpc(&mut plane, "wm.command", &format!("{{\"command\":\":hosts result {ticket}\"}}"));
                assert!(colon.get("error").is_none(), "{}", colon.to_json_string());
                let unknown = rpc(&mut plane, "hosts.result", r#"{"ticket":"00"}"#);
                assert!(unknown.to_json_string().contains("unknown or expired ticket"));
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        panic!("async call never finished");
    }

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
            ("hosts.call", r#"{"name":"@gpu","method":"a.b","async":true}"#),
            ("wm.command", r#"{"command":":hosts call --async box a.b"}"#),
        ] {
            let out = rpc(method, params);
            assert!(out.contains("allow_config_write"), "{method} {params}: {out}");
        }
        for (method, params) in [("hosts.list", "{}"), ("wm.command", r#"{"command":":hosts list"}"#)] {
            let out = rpc(method, params);
            assert!(!out.contains("\"error\""), "{out}");
        }
        // Reads are never refused by the gate (this ticket is just unknown).
        let out = rpc("hosts.result", r#"{"ticket":"00"}"#);
        assert!(out.contains("unknown or expired") && !out.contains("allow_config_write"), "{out}");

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
