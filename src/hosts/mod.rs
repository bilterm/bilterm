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

mod calls;
#[cfg(test)]
mod calls_tests;
mod link;
pub mod op;
pub mod selector;
#[cfg(all(test, unix))]
pub(crate) mod test_support;

use std::collections::BTreeMap;
use std::time::Duration;

pub use calls::{CallStatus, CallTarget, HostResult};
pub use link::{HostLink, LinkConfig, Snapshot};
pub use op::HostsOp;
pub use selector::{parse_host_selector, HostPart, HostSelector};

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
    tickets: calls::TicketStore,
    /// Link name -> profile name, only where they differ (`connect .. as`).
    profiles: BTreeMap<String, String>,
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
        self.profiles.remove(name);
        self.links.insert(name.to_string(), link);
        Ok(())
    }

    /// A link whose transport is `template` (tests; avoids the process-wide env override).
    #[cfg(all(test, unix))]
    pub(crate) fn connect_with_template(&mut self, name: &str, template: &str, cfg: LinkConfig) -> Result<(), String> {
        let link = HostLink::start(name, name, crate::thin::transport::RemoteOpts::default(), Some(template.to_string()), cfg)?;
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
        self.profiles.remove(name);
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
/// Most remote sessions one host row lists in the drawer.
pub const MAX_DRAWER_SESSIONS: usize = 16;

/// One session of a linked host, from its cached `workspace.status`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteSession {
    pub name: String,
    pub active: bool,
}

/// Sessions listed in a remote `workspace.status` (first [`MAX_DRAWER_SESSIONS`]).
/// If the remote emits `session` without `sessions`, returns that one active session.
/// Older remotes that emit neither return an empty vector.
pub fn remote_sessions(status_json: &str) -> Vec<RemoteSession> {
    use crate::api::json::JsonValue;
    let Some(v) = JsonValue::parse(status_json) else { return Vec::new() };
    let active = v.get("session").and_then(JsonValue::as_str);
    let mut out = Vec::new();
    if let Some(JsonValue::Array(list)) = v.get("sessions") {
        for item in list {
            let Some(name) = item.as_str() else { continue };
            if !name.is_empty() && !out.iter().any(|s: &RemoteSession| s.name == name) {
                out.push(RemoteSession { name: name.to_string(), active: active == Some(name) });
            }
            if out.len() >= MAX_DRAWER_SESSIONS {
                break;
            }
        }
    }
    if let Some(act) = active
        && !act.is_empty()
        && !out.iter().any(|s| s.name == act)
    {
        if out.len() >= MAX_DRAWER_SESSIONS {
            out.pop();
        }
        out.insert(0, RemoteSession { name: act.to_string(), active: true });
    }
    out
}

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

    #[test]
    fn remote_sessions_reads_cached_status_and_handles_missing_and_caps() {
        let j = r#"{"session":"work","sessions":["main","work","logs"]}"#;
        let s = remote_sessions(j);
        assert_eq!(s.len(), 3);
        assert_eq!((s[0].name.as_str(), s[0].active), ("main", false));
        assert_eq!((s[1].name.as_str(), s[1].active), ("work", true));
        assert_eq!((s[2].name.as_str(), s[2].active), ("logs", false));

        // Remote emitting only `session` still yields that active session.
        let only_act = remote_sessions(r#"{"session":"solo"}"#);
        assert_eq!(only_act, vec![RemoteSession { name: "solo".into(), active: true }]);

        // Older remote emitting neither yields empty.
        assert!(remote_sessions(r#"{"panes":[{"id":1}]}"#).is_empty());
        assert!(remote_sessions("not json").is_empty());

        // Caps at MAX_DRAWER_SESSIONS while keeping active session present.
        let many = format!(
            "{{\"session\":\"s99\",\"sessions\":[{}]}}",
            (0..30).map(|i| format!("\"s{i}\"")).collect::<Vec<_>>().join(",")
        );
        let capped = remote_sessions(&many);
        assert_eq!(capped.len(), MAX_DRAWER_SESSIONS);
        assert!(capped.iter().any(|r| r.name == "s99" && r.active));
    }
}

/// `1m05s`-style duration for the links page.
fn short_duration(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs}s"),
        60..=3599 => format!("{}m{:02}s", secs / 60, secs % 60),
        _ => format!("{}h{:02}m", secs / 3600, secs % 3600 / 60),
    }
}

impl Snapshot {
    /// One `(key, value)` row for the F9 inspector's HOST LINKS section. The key fits 16 columns; remote
    /// text (names, errors) is stripped of control characters.
    pub fn inspector_row(&self) -> (String, String) {
        use crate::vt::sanitize_display;
        let name = sanitize_display(&self.name, 11);
        let dest = sanitize_display(&self.destination, 48);
        let panes = self.status_json.as_deref().map(|j| remote_panes(j).len());
        let value = match self.state {
            "up" => {
                let panes = panes.map_or(String::new(), |n| format!(" | {n} pane(s)"));
                let again = if self.connects > 1 { format!(" | reconnected x{}", self.connects - 1) } else { String::new() };
                format!("up {} | {dest}{panes}{again}", short_duration(self.up_secs))
            }
            "down" => {
                let why = self.last_error.as_deref().map(|e| format!(" | {}", sanitize_display(e, 80))).unwrap_or_default();
                format!("DOWN | {dest} | retry #{}{why}", self.attempts)
            }
            _ => format!("connecting | {dest} | attempt {}", self.attempts + 1),
        };
        (format!("LINK {name}"), value)
    }
}

impl HostLinks {
    /// Rows for the F9 inspector: a header row (`HOST LINKS  up/total`) then one row per link.
    pub fn inspector_rows(&self) -> Vec<(String, String)> {
        let snaps = self.snapshots();
        if snaps.is_empty() {
            return vec![("HOST LINKS".to_string(), "none (:hosts connect <name|dest>, or [hosts] autoconnect)".to_string())];
        }
        let up = snaps.iter().filter(|s| s.state == "up").count();
        let mut rows = vec![("HOST LINKS".to_string(), format!("{up}/{} up (:hosts list, :hosts reconnect <name>)", snaps.len()))];
        rows.extend(snaps.iter().map(Snapshot::inspector_row));
        rows
    }
}

#[cfg(test)]
mod inspector_tests {
    use super::*;

    fn snap(state: &'static str) -> Snapshot {
        Snapshot { name: "monster".into(), destination: "me@monster".into(), state, attempts: 0, last_error: None, status_json: None, up_secs: 0, connects: 0 }
    }

    #[test]
    fn rows_say_what_each_state_means() {
        let mut up = snap("up");
        up.up_secs = 125;
        up.connects = 3;
        up.status_json = Some(r#"{"panes":[{"id":1},{"id":2}]}"#.into());
        let (k, v) = up.inspector_row();
        assert_eq!(k, "LINK monster");
        assert_eq!(v, "up 2m05s | me@monster | 2 pane(s) | reconnected x2");

        let mut down = snap("down");
        down.attempts = 4;
        down.last_error = Some("ssh: Connection refused\x1b[2J".into());
        let (_, v) = down.inspector_row();
        assert!(v.starts_with("DOWN | me@monster | retry #4 | ssh: Connection refused"), "{v}");
        assert!(!v.contains('\x1b'), "{v:?}");

        assert_eq!(snap("connecting").inspector_row().1, "connecting | me@monster | attempt 1");
    }

    #[test]
    fn long_names_fit_the_key_column() {
        let mut s = snap("up");
        s.name = "a-very-long-host-name".into();
        assert!(s.inspector_row().0.chars().count() <= 16);
    }

    #[test]
    fn empty_links_still_explain_how_to_start() {
        let rows = HostLinks::new().inspector_rows();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].1.contains(":hosts connect"));
    }

    #[test]
    fn durations_read_short() {
        assert_eq!((short_duration(5), short_duration(65), short_duration(3720)), ("5s".into(), "1m05s".into(), "1h02m".into()));
    }
}
