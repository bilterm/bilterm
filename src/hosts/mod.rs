//! Swarm-of-swarms host links (SOS phase 1, `docs/plans/swarm-of-swarms.md`).
//!
//! A *host link* is a persistent, self-reconnecting control channel from this bilterm to another
//! machine's bilterm: `ssh -T DEST bilterm rpc-proxy` relays the remote host's line-delimited
//! JSON-RPC socket over the ssh channel. Links are unattended (`BatchMode=yes`: use keys or an
//! agent), keep the remote host alive with a heartbeat that also caches its `workspace.status`,
//! and survive network drops with exponential backoff. Dropping a link kills only our `ssh`;
//! the remote host and everything in it keeps running.
//!
//! Requests are served one at a time per link (the RPC socket is request/reply). Everything a
//! user can do here lowers to `Action::Hosts` and runs through `WindowManager::apply`.

mod link;
pub mod op;

use std::collections::BTreeMap;
use std::time::Duration;

pub use link::{HostLink, LinkConfig, Snapshot};
pub use op::HostsOp;

/// Longest a `hosts.call` waits for the remote reply (the control plane is single-threaded, so
/// this bounds how long one call can stall it; async fan-out is SOS phase 3).
pub const MAX_CALL_WAIT: Duration = Duration::from_secs(10);
/// Most links one bilterm keeps.
pub const MAX_LINKS: usize = 64;
/// Env var: argv template (`{dest}` token) replacing `ssh ... bilterm rpc-proxy` (tests, jump scripts).
pub const HOSTS_COMMAND_ENV: &str = "BILTERM_HOSTS_COMMAND";

/// All links of one bilterm, by name.
#[derive(Default)]
pub struct HostLinks {
    links: BTreeMap<String, HostLink>,
}

impl HostLinks {
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts (or replaces) the link `name`. Needs a tokio runtime.
    pub fn connect(&mut self, name: &str, dest: &str, opts: crate::thin::transport::RemoteOpts, cfg: LinkConfig) -> Result<(), String> {
        if !self.links.contains_key(name) && self.links.len() >= MAX_LINKS {
            return Err(format!("at most {MAX_LINKS} host links"));
        }
        let template = std::env::var(HOSTS_COMMAND_ENV).ok();
        let link = HostLink::start(name, dest, opts, template, cfg)?;
        self.links.insert(name.to_string(), link);
        Ok(())
    }

    /// Starts every `[hosts] autoconnect` entry that has no link yet. Returns one warning per entry that
    /// was skipped or failed; a bad entry never stops the others. Needs a tokio runtime.
    pub fn autoconnect(&mut self, cfg: &crate::config::hosts::HostsConfig, remotes: &BTreeMap<String, crate::remote::RemoteHostProfile>) -> Vec<String> {
        let (names, mut warnings) = cfg.plan();
        for name in names {
            if self.links.contains_key(name) {
                continue;
            }
            let (dest, opts) = crate::thin::transport::resolve_profile(name, remotes);
            if let Err(e) = self.connect(name, &dest, opts, LinkConfig::default()) {
                warnings.push(format!("{name}: {e}"));
            }
        }
        warnings
    }

    /// Stops and forgets `name`; `false` when there is no such link.
    pub fn disconnect(&mut self, name: &str) -> bool {
        self.links.remove(name).is_some()
    }

    pub fn get(&self, name: &str) -> Option<&HostLink> {
        self.links.get(name)
    }

    pub fn snapshots(&self) -> Vec<Snapshot> {
        self.links.values().map(HostLink::snapshot).collect()
    }

    /// Status-line summary `SOS up/total` (links `up` out of all links); `None` with no links.
    pub fn badge(&self) -> Option<String> {
        if self.links.is_empty() {
            return None;
        }
        let up = self.links.values().filter(|l| l.is_up()).count();
        Some(format!("SOS {up}/{}", self.links.len()))
    }

    pub fn len(&self) -> usize {
        self.links.len()
    }

    pub fn is_empty(&self) -> bool {
        self.links.is_empty()
    }
}

/// A link name is a bare word: letters, digits, `-`, `_`, `.`.
pub fn validate_link_name(name: &str) -> Result<(), String> {
    crate::remote_cli::validate_name(name)
}

/// A JSON-RPC method name: `[A-Za-z0-9_.]`, 1..=64 chars.
pub fn validate_method(m: &str) -> Result<(), String> {
    if m.is_empty() || m.len() > 64 || !m.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.') {
        return Err(format!("invalid RPC method {m:?}"));
    }
    Ok(())
}

/// Most remote panes one host row lists in the drawer.
pub const MAX_DRAWER_PANES: usize = 32;

/// One pane of a linked host, from its cached `workspace.status`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemotePane {
    pub id: i64,
    pub title: String,
    /// Agent or foreground-program label (`claude`, `vim`), empty when none.
    pub label: String,
    pub active: bool,
}

/// Panes listed in a remote `workspace.status` (first [`MAX_DRAWER_PANES`]); unreadable input gives none.
pub fn remote_panes(status_json: &str) -> Vec<RemotePane> {
    use crate::api::json::JsonValue;
    let Some(v) = JsonValue::parse(status_json) else { return Vec::new() };
    let active = v.get("active_pane_id").and_then(JsonValue::as_i64);
    let Some(JsonValue::Array(panes)) = v.get("panes") else { return Vec::new() };
    panes
        .iter()
        .filter_map(|p| {
            let id = p.get("id").and_then(JsonValue::as_i64)?;
            let text = |k: &str| p.get(k).and_then(JsonValue::as_str).unwrap_or_default().to_string();
            let label = p.get("activity").and_then(|a| a.get("label")).and_then(JsonValue::as_str).map(str::to_string).unwrap_or_else(|| text("agent_name"));
            Some(RemotePane { id, title: text("title"), label, active: active == Some(id) })
        })
        .take(MAX_DRAWER_PANES)
        .collect()
}

#[cfg(test)]
mod drawer_tests {
    use super::*;

    #[test]
    fn remote_panes_reads_the_cached_status() {
        let j = r#"{"active_pane_id":2,"panes":[{"id":1,"title":"zsh","agent_name":null},{"id":2,"title":"work","agent_name":"claude-2"}]}"#;
        let p = remote_panes(j);
        assert_eq!(p.len(), 2);
        assert_eq!((p[0].id, p[0].title.as_str(), p[0].active), (1, "zsh", false));
        assert_eq!((p[1].label.as_str(), p[1].active), ("claude-2", true));
    }

    #[test]
    fn remote_panes_tolerates_junk_and_caps() {
        assert!(remote_panes("not json").is_empty());
        assert!(remote_panes("{}").is_empty());
        let many = format!("{{\"panes\":[{}]}}", (0..100).map(|i| format!("{{\"id\":{i}}}")).collect::<Vec<_>>().join(","));
        assert_eq!(remote_panes(&many).len(), MAX_DRAWER_PANES);
    }
}
