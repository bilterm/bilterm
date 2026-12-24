//! Async host calls and `@tag` fan-out (SOS phase 3). Partial failure is a result, not an error.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::api::json::JsonValue;
use crate::remote::RemoteHostProfile;

use super::link::Caller;
use super::{validate_link_name, validate_method, HostLinks};

/// Longest tag name in a `@tag` target.
const MAX_TAG: usize = 64;
/// Most tickets kept at once (pending and finished).
pub(super) const MAX_TICKETS: usize = 256;
/// Most host threads across all pending tickets.
pub(super) const MAX_PENDING_HOST_CALLS: usize = 512;
/// How long a finished ticket stays readable.
pub(super) const TICKET_TTL: Duration = Duration::from_secs(600);

/// What a call is aimed at: one link, or every link whose profile carries a tag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallTarget {
    Host(String),
    Tag(String),
}

impl CallTarget {
    /// `@tag` is a tag (`[A-Za-z0-9_.-]+`), anything else a link name.
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.strip_prefix('@') {
            Some(t) if !t.is_empty() && t.len() <= MAX_TAG && t.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')) => Ok(Self::Tag(t.to_string())),
            Some(t) => Err(format!("invalid tag {t:?} (letters, digits, '_', '.', '-')")),
            None => validate_link_name(raw).map(|()| Self::Host(raw.to_string())),
        }
    }
}

/// One host's outcome: `result` when `ok`, otherwise `error`.
#[derive(Clone, Debug, PartialEq)]
pub struct HostResult {
    pub host: String,
    pub ok: bool,
    pub result: Option<JsonValue>,
    pub error: Option<String>,
}

impl HostResult {
    /// `{"host", "ok", "result" | "error"}`.
    pub fn to_json(&self) -> JsonValue {
        let outcome = if self.ok {
            ("result", self.result.clone().unwrap_or(JsonValue::Null))
        } else {
            ("error", JsonValue::String(self.error.clone().unwrap_or_default()))
        };
        JsonValue::obj([("host", JsonValue::String(self.host.clone())), ("ok", JsonValue::Bool(self.ok)), outcome])
    }

    fn new(host: String, outcome: Result<JsonValue, String>) -> Self {
        match outcome {
            Ok(v) => Self { host, ok: true, result: Some(v), error: None },
            Err(e) => Self { host, ok: false, result: None, error: Some(e) },
        }
    }
}

/// State of a submitted call.
#[derive(Clone, Debug, PartialEq)]
pub enum CallStatus {
    Pending { started_ms_ago: u64, hosts: Vec<String> },
    Done(Vec<HostResult>),
}

type Slot = Arc<Mutex<Option<(Instant, Vec<HostResult>)>>>;

struct Ticket {
    started: Instant,
    hosts: Vec<String>,
    done: Slot,
}

impl Ticket {
    fn finished_at(&self) -> Option<Instant> {
        self.done.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|(at, _)| *at)
    }
}

/// Bounded ticket table of one [`HostLinks`].
#[derive(Default)]
pub(super) struct TicketStore {
    tickets: BTreeMap<String, Ticket>,
}

impl TicketStore {
    fn expire(&mut self, now: Instant) {
        self.tickets.retain(|_, t| t.finished_at().is_none_or(|at| now.saturating_duration_since(at) < TICKET_TTL));
    }

    /// Adds a pending ticket and returns the slot its worker fills. A full table drops the oldest
    /// finished ticket; a table full of pending ones refuses.
    pub(super) fn insert(&mut self, id: String, hosts: Vec<String>, now: Instant) -> Result<Slot, String> {
        self.expire(now);
        let pending: usize = self.tickets.values().filter(|t| t.finished_at().is_none()).map(|t| t.hosts.len()).sum();
        if pending + hosts.len() > MAX_PENDING_HOST_CALLS {
            return Err("too many host calls in flight".to_string());
        }
        if self.tickets.len() >= MAX_TICKETS {
            let oldest = self.tickets.iter().filter_map(|(id, t)| t.finished_at().map(|at| (at, id))).min().map(|(_, id)| id.clone());
            let Some(oldest) = oldest else { return Err(format!("{MAX_TICKETS} host calls are already pending; try again shortly")) };
            self.tickets.remove(&oldest);
        }
        let done = Slot::default();
        self.tickets.insert(id, Ticket { started: now, hosts, done: done.clone() });
        Ok(done)
    }

    pub(super) fn status(&mut self, id: &str, now: Instant) -> Option<CallStatus> {
        self.expire(now);
        let t = self.tickets.get(id)?;
        Some(match &*t.done.lock().unwrap_or_else(|e| e.into_inner()) {
            Some((_, results)) => CallStatus::Done(results.clone()),
            None => CallStatus::Pending { started_ms_ago: now.saturating_duration_since(t.started).as_millis() as u64, hosts: t.hosts.clone() },
        })
    }
}

/// One thread per host; a host without a link, or without a thread, gets a failed result.
fn run_all(calls: &[(String, Option<Caller>)], method: &str, params_json: &str, wait: Duration) -> Vec<HostResult> {
    std::thread::scope(|scope| {
        let running: Vec<_> = calls
            .iter()
            .map(|(host, caller)| {
                let spawned = match caller {
                    Some(c) => std::thread::Builder::new()
                        .spawn_scoped(scope, move || c.call(method, params_json, wait))
                        .map_err(|e| format!("cannot start call: {e}")),
                    None => Err(format!("no link '{host}'")),
                };
                (host, spawned)
            })
            .collect();
        running
            .into_iter()
            .map(|(host, spawned)| {
                let outcome = spawned.and_then(|h| h.join().unwrap_or_else(|_| Err("call failed unexpectedly".to_string())));
                HostResult::new(host.clone(), outcome)
            })
            .collect()
    })
}

impl HostLinks {
    /// Tag: every link whose `[remotes.NAME]` profile has the tag (sorted; case ignored, like the
    /// fleet's `@tag`). Host: that link, if it exists.
    pub fn resolve_target(&self, t: &CallTarget, remotes: &BTreeMap<String, RemoteHostProfile>) -> Result<Vec<String>, String> {
        match t {
            CallTarget::Host(name) if self.links.contains_key(name) => Ok(vec![name.clone()]),
            CallTarget::Host(name) => Err(format!("no link '{name}'")),
            CallTarget::Tag(tag) => {
                let hosts: Vec<String> = self
                    .links
                    .keys()
                    .filter(|n| remotes.get(self.profile_of(n)).is_some_and(|p| p.tags.iter().any(|x| x.eq_ignore_ascii_case(tag))))
                    .cloned()
                    .collect();
                if hosts.is_empty() {
                    return Err(format!("no host links tagged @{tag}"));
                }
                Ok(hosts)
            }
        }
    }

    /// The `[remotes.NAME]` entry link `name` was made from (its own name unless `connect .. as`).
    fn profile_of<'a>(&'a self, name: &'a str) -> &'a str {
        self.profiles.get(name).map_or(name, String::as_str)
    }

    /// Records that link `name` was created from the profile `profile`, so tags follow it.
    pub fn set_profile(&mut self, name: &str, profile: &str) {
        if self.links.contains_key(name) && name != profile {
            self.profiles.insert(name.to_string(), profile.to_string());
        }
    }

    fn callers(&self, hosts: &[String]) -> Vec<(String, Option<Caller>)> {
        hosts.iter().map(|h| (h.clone(), self.links.get(h).map(super::HostLink::caller))).collect()
    }

    /// Calls `method` on every host concurrently. Never fails as a whole, and waits at most
    /// `wait` (capped at [`super::MAX_CALL_WAIT`]).
    pub fn fan_out(&self, hosts: &[String], method: &str, params_json: &str, wait: Duration) -> Vec<HostResult> {
        run_all(&self.callers(hosts), method, params_json, wait)
    }

    /// Starts [`Self::fan_out`] in the background and returns a ticket for [`Self::result`].
    pub fn submit(&mut self, hosts: Vec<String>, method: &str, params_json: &str, wait: Duration) -> Result<String, String> {
        validate_method(method)?;
        if JsonValue::parse(params_json.trim()).is_none() {
            return Err("params are not valid JSON".to_string());
        }
        let mut ticket = crate::secure_fs::random_token_hex().map_err(|e| format!("cannot create a ticket: {e}"))?;
        ticket.truncate(32);
        let calls = self.callers(&hosts);
        let done = self.tickets.insert(ticket.clone(), hosts, Instant::now())?;
        let (method, params) = (method.to_string(), params_json.to_string());
        let spawned = std::thread::Builder::new().name("hosts-call".into()).spawn(move || {
            let results = run_all(&calls, &method, &params, wait);
            *done.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), results));
        });
        if let Err(e) = spawned {
            self.tickets.tickets.remove(&ticket);
            return Err(format!("cannot start call: {e}"));
        }
        Ok(ticket)
    }

    /// `None` for an unknown or expired ticket. Reading does not consume it.
    pub fn result(&mut self, ticket: &str) -> Option<CallStatus> {
        self.tickets.status(ticket, Instant::now())
    }
}
