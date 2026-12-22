//! `"on": "NAME"|"@tag"` forwarding and host-prefixed selectors (SOS phase 3).
//!
//! Both are resolved once, at the top of `dispatch_method`, and lowered to
//! `Action::Hosts(HostsOp::Call)` so they share the `hosts.call` path and its write gate.

use std::collections::BTreeMap;

use super::json::JsonValue;
use super::rpc::AutomationControlPlane;
use super::selector::is_reserved_word;
use crate::action::Action;
use crate::hosts::{parse_host_selector, CallTarget, HostPart, HostsOp};

/// Methods that name a pane or agent through `selector` / `pane_id` / `coord`, so a host prefix in
/// that string forwards the call. Others never look at it.
pub const HOST_SELECTOR_METHODS: &[&str] = &[
    "agent.approve",
    "agent.guide",
    "agent.hud",
    "agent.interrupt",
    "agent.last_turn",
    "agent.prompt",
    "agent.replay",
    "agent.wait",
    "coords.format",
    "coords.resolve",
    "pane.focus",
    "pane.mail_ack",
    "pane.mail_state",
    "pane.read",
    "pane.send",
    "pane.send_keys",
    "pane.split",
    "pane.zoom",
    "remote.status",
    "sem.alias",
];

/// A call to run elsewhere: a link name or `@tag`, and the params to send there.
struct Forward {
    target: String,
    params: BTreeMap<String, JsonValue>,
}

impl AutomationControlPlane {
    /// True when the call does not (only) run here, so a serve loop must not park it locally.
    pub(super) fn forwards(&self, method: &str, params: &JsonValue) -> bool {
        !matches!(self.plan_forward(method, params), Ok(None))
    }

    /// Runs the call on the other host(s) when it asks for that; `None` means run it here.
    pub(super) fn dispatch_forward(&mut self, method: &str, params: &JsonValue) -> Option<Result<JsonValue, String>> {
        match self.plan_forward(method, params) {
            Ok(None) => None,
            Ok(Some(f)) => Some(self.forward(method, f)),
            Err(e) => Some(Err(e)),
        }
    }

    fn plan_forward(&self, method: &str, params: &JsonValue) -> Result<Option<Forward>, String> {
        let JsonValue::Object(map) = params else { return Ok(None) };
        match map.get("on") {
            None | Some(JsonValue::Null) => self.plan_selector(method, map),
            // `window.float` has its own boolean `on`.
            Some(JsonValue::Bool(_)) if method == "window.float" => Ok(None),
            Some(JsonValue::String(target)) => {
                if method.starts_with("hosts.") {
                    return Err(format!("{method} cannot be forwarded with 'on' (no host nesting)"));
                }
                if let CallTarget::Host(name) = CallTarget::parse(target)?
                    && self.wm.host_links().get(&name).is_none()
                {
                    return Err(format!("no host link named {name} (see :hosts list)"));
                }
                let mut params = map.clone();
                params.remove("on");
                Ok(Some(Forward { target: target.clone(), params }))
            }
            Some(_) => Err("'on' must be a host link name or \"@tag\" string".to_string()),
        }
    }

    /// The host part of `raw`, or `None` when the whole string is a local selector. Links win over
    /// local spellings; `@x` is a tag only when a link carries it and `x` is not a state word, so
    /// `@claude` and `@idle` keep their local meaning.
    fn host_prefix(&self, raw: &str) -> Result<Option<(String, Option<String>)>, String> {
        let links = self.wm.host_links();
        let is_host = |n: &str| links.get(n).is_some();
        let head = raw.split(':').next().unwrap_or(raw).trim();
        let hit = match head.strip_prefix('@') {
            Some(tag) => !is_reserved_word(tag) && links.resolve_target(&CallTarget::Tag(tag.to_string()), &self.wm.config().remotes).is_ok(),
            None => is_host(head),
        };
        if !hit {
            return Ok(None);
        }
        let parsed = parse_host_selector(raw, is_host)?;
        Ok(match parsed.host {
            HostPart::Local => None,
            HostPart::Name(name) => Some((name, parsed.local)),
            HostPart::Tag(tag) => Some((format!("@{tag}"), parsed.local)),
        })
    }

    fn plan_selector(&self, method: &str, map: &BTreeMap<String, JsonValue>) -> Result<Option<Forward>, String> {
        if self.wm.host_links().is_empty() || !HOST_SELECTOR_METHODS.contains(&method) || map.contains_key("pane_key") {
            return Ok(None);
        }
        // The same precedence as the local resolvers: `coord`, or `selector` before `pane_id`.
        let keys: &[&str] = match method {
            "coords.resolve" => &["coord"],
            "coords.format" => &["pane_id"],
            _ => &["selector", "pane_id"],
        };
        let Some((key, raw)) = keys.iter().find_map(|k| map.get(*k).and_then(JsonValue::as_str).map(|v| (*k, v))) else {
            return Ok(None);
        };
        let Some((target, rest)) = self.host_prefix(raw)? else { return Ok(None) };
        if method == "pane.send_keys" && !map.contains_key("bytes") && !map.contains_key("hex") {
            return Err("a host selector on pane.send_keys needs 'bytes' or 'hex' ('keys' goes to the active pane: use 'on')".to_string());
        }
        let mut params = map.clone();
        params.remove(key);
        if key != "coord" {
            params.remove("pane_id");
        }
        if let Some(rest) = rest {
            // A string `pane_id` is only read locally when it is an `@phrase`, so send a number or
            // a selector.
            let (key, value) = match rest.parse::<usize>() {
                Ok(n) if key == "pane_id" => ("pane_id", JsonValue::Number(n as i64)),
                _ if key == "pane_id" && method != "coords.format" => ("selector", JsonValue::String(rest)),
                _ => (key, JsonValue::String(rest)),
            };
            params.insert(key.to_string(), value);
        }
        Ok(Some(Forward { target, params }))
    }

    fn forward(&mut self, method: &str, mut f: Forward) -> Result<JsonValue, String> {
        // `from_pane` names a pane of this host; on another host it would mean a different pane.
        f.params.remove("from_pane");
        let tag = f.target.starts_with('@');
        let op = HostsOp::Call {
            name: f.target,
            method: method.to_string(),
            params: JsonValue::Object(f.params).to_json_string(),
            async_call: false,
        };
        let data = self.apply_with_data(Action::Hosts(op))?;
        // One host: the remote result unchanged. A tag: `{"results": [...]}`.
        if tag {
            Ok(data)
        } else {
            data.get("result").cloned().ok_or_else(|| "host call returned no result".to_string())
        }
    }
}

#[cfg(test)]
#[path = "rpc_on_tests.rs"]
mod tests;
