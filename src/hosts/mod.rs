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
