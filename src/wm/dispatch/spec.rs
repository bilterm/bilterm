//! Versioned (`v1`) dispatch job and batch specification parser and validator.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Deserializer, Serialize};

use crate::remote::validate_destination;
use crate::secure_fs::validate_safe_name;

/// Current supported `dispatch` job specification schema version.
pub const DISPATCH_SPEC_VERSION: u32 = 1;

/// Maximum number of jobs permitted in a single `dispatch` batch.
pub const MAX_DISPATCH_BATCH_JOBS: usize = 64;

const RESERVED_ENV_KEYS: &[&str] = &[
    "BILTERM_SOCKET",
    "BILTERM_PANE_ID",
    "BILTERM_PANE_KEY",
    "BILTERM_TOKEN_FILE",
];

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: Deserializer<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// Kind of dispatched job.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DispatchKind {
    /// Shell or build command pane tracked via `OSC 133;D` or child PTY exit.
    #[default]
    Build,
    /// AI agent pane tracked via agent lifecycle state transitions or child PTY exit.
    Agent,
}

/// Target window placement for a dispatched pane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DispatchPlacement {
    /// Split horizontally inside the target session.
    SplitH,
    /// Split vertically inside the target session.
    #[default]
    SplitV,
    /// Place inside a tabbed workspace layout.
    Tab,
    /// Place in the per-session floating window layer.
    Float,
    /// Minimize immediately into the session tray while continuing execution.
    Minimized,
}

/// Git worktree provisioning target for a local dispatched job.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorktreeTarget {
    /// Safe worktree slug validated via `validate_safe_name`.
    pub slug: String,
    /// Optional git branch name to create or check out.
    pub branch: Option<String>,
}

/// Completion callbacks executed when a dispatched job finishes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OnDoneSpec {
    /// Loopback-only HTTP URL (`http://127.0.0.1:<port>/...` or `http://[::1]:<port>/...`).
    pub webhook: Option<String>,
    /// Shell hook command; refused unless `[api] allow_dispatch_hooks = true`.
    pub hook: Option<String>,
}

/// Specification for a single dispatched build or agent pane.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DispatchJobSpec {
    /// Unique job identifier validated via `validate_safe_name`.
    pub job_id: String,
    /// Job kind (`build` or `agent`).
    pub kind: DispatchKind,
    /// Optional target session name (defaults to active session).
    pub session: Option<String>,
    /// Placement strategy inside the target session.
    pub placement: DispatchPlacement,
    /// Working directory for the spawned pane.
    pub cwd: Option<String>,
    /// Optional initial window title.
    pub title: Option<String>,
    /// Optional command to submit for `build` jobs.
    pub command: Option<String>,
    /// Optional agent profile name for `agent` jobs.
    pub agent: Option<String>,
    /// Optional initial prompt for `agent` jobs.
    pub prompt: Option<String>,
    /// Extra environment variables injected into the spawned pane.
    #[serde(deserialize_with = "deserialize_null_default")]
    pub env: BTreeMap<String, String>,
    /// Optional local git worktree to create for this job.
    pub worktree: Option<WorktreeTarget>,
    /// Optional SSH destination or named remote profile.
    pub remote: Option<String>,
    /// Optional status filename under `<private_runtime_dir>/dispatch/`.
    pub status_file: Option<String>,
    /// Optional completion webhook/hook actions.
    pub on_done: Option<OnDoneSpec>,
    /// Whether to switch active focus to the dispatched pane/session.
    pub focus: bool,
}

impl DispatchJobSpec {
    /// Constructs a minimal `build` job spec with default placement and the given `job_id`.
    pub fn default_build(job_id: impl Into<String>) -> Self {
        Self {
            job_id: job_id.into(),
            kind: DispatchKind::Build,
            ..Self::default()
        }
    }

    /// Validates all security, naming, and structural invariants for a single job spec.
    pub fn validate(&self, allow_hooks: bool) -> Result<(), String> {
        validate_safe_name(&self.job_id)
            .map_err(|e| format!("invalid job_id {:?}: {e}", self.job_id))?;
        if let Some(ref s) = self.session {
            validate_safe_name(s).map_err(|e| format!("invalid session {s:?}: {e}"))?;
        }
        if let Some(ref agent) = self.agent {
            validate_safe_name(agent).map_err(|e| format!("invalid agent {agent:?}: {e}"))?;
        }
        validate_env_map(&self.env)?;

        if self.worktree.is_some() && self.remote.is_some() {
            return Err(format!(
                "job {:?} cannot combine local `worktree` with `remote`",
                self.job_id
            ));
        }

        if let Some(ref wt) = self.worktree {
            validate_safe_name(&wt.slug)
                .map_err(|e| format!("invalid worktree.slug {:?}: {e}", wt.slug))?;
            if let Some(ref branch) = wt.branch
                && (branch.is_empty()
                    || branch.starts_with('-')
                    || branch.chars().any(char::is_control))
            {
                return Err(format!(
                    "invalid worktree.branch {:?} in job {:?}",
                    branch, self.job_id
                ));
            }
        }

        if let Some(ref remote) = self.remote {
            validate_destination(remote).map_err(|e| e.to_string())?;
        }

        if let Some(ref sf) = self.status_file {
            // Allow optional `.json` suffix while enforcing `validate_safe_name` on the stem.
            let stem = sf.strip_suffix(".json").unwrap_or(sf.as_str());
            validate_safe_name(stem)
                .map_err(|e| format!("invalid status_file {:?}: {e}", sf))?;
        }

        if let Some(ref on_done) = self.on_done {
            if let Some(ref webhook) = on_done.webhook {
                validate_loopback_webhook(webhook)?;
            }
            if let Some(ref hook) = on_done.hook {
                if !allow_hooks {
                    return Err(format!(
                        "job {:?} specifies on_done.hook, which is disabled unless [api] allow_dispatch_hooks = true",
                        self.job_id
                    ));
                }
                if hook.trim().is_empty() || hook.contains('\0') {
                    return Err(format!("invalid on_done.hook in job {:?}", self.job_id));
                }
            }
        }

        Ok(())
    }
}

/// Top-level `v1` dispatch batch specification (JSON or TOML).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DispatchBatchSpec {
    /// Schema version (must equal [`DISPATCH_SPEC_VERSION`]).
    pub version: u32,
    /// Optional batch correlation identifier validated via `validate_safe_name`.
    pub batch_id: Option<String>,
    /// Continue remaining jobs if an individual job fails to spawn.
    pub best_effort: bool,
    /// Jobs to dispatch.
    pub jobs: Vec<DispatchJobSpec>,
}

impl DispatchBatchSpec {
    /// Parses a `v1` dispatch batch spec from JSON (if trimmed input begins with `{`) or TOML.
    pub fn parse_str(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("dispatch spec is empty".to_string());
        }
        if trimmed.starts_with('{') {
            serde_json::from_str(trimmed).map_err(|e| format!("invalid dispatch JSON: {e}"))
        } else {
            toml::from_str(trimmed).map_err(|e| format!("invalid dispatch TOML: {e}"))
        }
    }

    /// Validates batch-level and per-job invariants before any session, worktree, or pane is created.
    pub fn validate(&self, allow_hooks: bool) -> Result<(), String> {
        if self.version != DISPATCH_SPEC_VERSION {
            return Err(format!(
                "unsupported dispatch spec version {} (expected {DISPATCH_SPEC_VERSION})",
                self.version
            ));
        }
        if self.jobs.is_empty() {
            return Err("dispatch batch must contain at least one job".to_string());
        }
        if self.jobs.len() > MAX_DISPATCH_BATCH_JOBS {
            return Err(format!(
                "dispatch batch contains {} jobs, exceeding limit of {MAX_DISPATCH_BATCH_JOBS}",
                self.jobs.len()
            ));
        }
        if let Some(ref batch_id) = self.batch_id {
            validate_safe_name(batch_id)
                .map_err(|e| format!("invalid batch_id {:?}: {e}", batch_id))?;
        }

        let mut seen_ids = HashSet::with_capacity(self.jobs.len());
        for job in &self.jobs {
            job.validate(allow_hooks)?;
            if !seen_ids.insert(job.job_id.as_str()) {
                return Err(format!("duplicate job_id {:?} in dispatch batch", job.job_id));
            }
        }
        Ok(())
    }
}

/// Validates that `url` targets an HTTP loopback endpoint (`127.0.0.1:<port>` or `[::1]:<port>`)
/// with no embedded credentials (`user:pass@`) and a nonzero `u16` port.
pub fn validate_loopback_webhook(url: &str) -> Result<(), String> {
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("webhook URL must not contain whitespace or control characters".to_string());
    }
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| "webhook URL must start with http://".to_string())?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() {
        return Err("webhook URL is missing host:port authority".to_string());
    }
    if authority.contains('@') {
        return Err("webhook URL must not include embedded credentials".to_string());
    }
    let port_str = authority
        .strip_prefix("127.0.0.1:")
        .or_else(|| authority.strip_prefix("[::1]:"))
        .ok_or_else(|| {
            format!("webhook host must be 127.0.0.1:<port> or [::1]:<port>, got {authority:?}")
        })?;
    let port: u16 = port_str
        .parse()
        .map_err(|_| format!("invalid webhook port {port_str:?}"))?;
    if port == 0 {
        return Err("webhook port must be greater than 0".to_string());
    }
    Ok(())
}

/// Validates per-pane environment variable names (`[A-Za-z_][A-Za-z0-9_]*`), rejects NUL bytes,
/// and blocks Bilterm-reserved control variables.
pub fn validate_env_map(env: &BTreeMap<String, String>) -> Result<(), String> {
    for (key, value) in env {
        let mut chars = key.chars();
        let valid_head = chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
        let valid_tail = chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !valid_head || !valid_tail {
            return Err(format!("invalid environment variable name {key:?}"));
        }
        if value.contains('\0') {
            return Err(format!("environment variable {key:?} contains NUL byte"));
        }
        if RESERVED_ENV_KEYS.contains(&key.as_str()) {
            return Err(format!(
                "environment variable {key:?} is reserved by Bilterm and cannot be overridden"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unsupported_version_and_unsafe_names() {
        let bad_ver = r#"{"version":2,"jobs":[{"job_id":"j1"}]}"#;
        assert!(DispatchBatchSpec::parse_str(bad_ver).and_then(|b| b.validate(false).map(|_| b)).is_err());

        for bad_id in ["../evil", "a/b", "a\\b", "", "bad\0id"] {
            let raw = serde_json::json!({
                "version": 1,
                "jobs": [{ "job_id": bad_id, "kind": "build" }]
            })
            .to_string();
            let err = DispatchBatchSpec::parse_str(&raw)
                .and_then(|b| b.validate(false))
                .unwrap_err();
            assert!(!err.is_empty(), "expected error for job_id {bad_id:?}");
        }
    }

    #[test]
    fn validates_loopback_webhook_env_and_hook_gate() {
        assert!(validate_loopback_webhook("http://127.0.0.1:9123/iwq/done").is_ok());
        assert!(validate_loopback_webhook("http://[::1]:9123/done").is_ok());
        assert!(validate_loopback_webhook("http://example.com:9123/done").is_err());
        assert!(validate_loopback_webhook("https://127.0.0.1:9123/done").is_err());
        assert!(validate_loopback_webhook("http://user:pass@127.0.0.1:9123/done").is_err());

        let with_hook = r#"{
            "version": 1,
            "jobs": [{
                "job_id": "b1",
                "kind": "build",
                "command": "cargo test -q",
                "on_done": { "hook": "echo ok" }
            }]
        }"#;
        let batch = DispatchBatchSpec::parse_str(with_hook).unwrap();
        assert!(batch.validate(false).is_err());
        assert!(batch.validate(true).is_ok());

        let reserved_env = r#"{
            "version": 1,
            "jobs": [{ "job_id": "b2", "env": { "BILTERM_SOCKET": "/tmp/evil" } }]
        }"#;
        let b2 = DispatchBatchSpec::parse_str(reserved_env).unwrap();
        assert!(b2.validate(false).is_err());
    }

    #[test]
    fn parses_toml_batch_and_rejects_duplicate_job_ids() {
        let toml_src = r#"
version = 1
batch_id = "iwq-01"
[[jobs]]
job_id = "j1"
kind = "agent"
agent = "claude"
prompt = "fix tests"
placement = "minimized"
[[jobs]]
job_id = "j1"
kind = "build"
"#;
        let batch = DispatchBatchSpec::parse_str(toml_src).unwrap();
        assert!(batch.validate(false).is_err());
    }

    #[test]
    fn validates_worktree_remote_conflict_status_file_and_reserved_env() {
        let conflict = r#"{
            "version": 1,
            "jobs": [{
                "job_id": "j1",
                "worktree": { "slug": "wt-1" },
                "remote": "prod-box"
            }]
        }"#;
        let b = DispatchBatchSpec::parse_str(conflict).unwrap();
        assert!(b.validate(false).is_err());

        let valid = r#"{
            "version": 1,
            "jobs": [{
                "job_id": "build-1",
                "status_file": "build-1.json",
                "env": { "RUST_LOG": "info" }
            }]
        }"#;
        let b_ok = DispatchBatchSpec::parse_str(valid).unwrap();
        assert!(b_ok.validate(false).is_ok());

        let bad_status = r#"{
            "version": 1,
            "jobs": [{
                "job_id": "build-1",
                "status_file": "../escape.json"
            }]
        }"#;
        assert!(DispatchBatchSpec::parse_str(bad_status).unwrap().validate(false).is_err());

        let mut env = BTreeMap::new();
        env.insert("BILTERM_TOKEN_FILE".to_string(), "/tmp/tok".to_string());
        assert!(validate_env_map(&env).is_err());

        env.clear();
        env.insert("1BAD".to_string(), "val".to_string());
        assert!(validate_env_map(&env).is_err());

        env.clear();
        env.insert("GOOD_VAR".to_string(), "bad\0val".to_string());
        assert!(validate_env_map(&env).is_err());
    }

    #[test]
    fn rejects_invalid_session_agent_and_leading_dash_branch() {
        let bad_session = DispatchJobSpec {
            session: Some("../escape".into()),
            ..DispatchJobSpec::default_build("s1")
        };
        assert!(bad_session.validate(false).is_err());

        let bad_agent = DispatchJobSpec {
            kind: DispatchKind::Agent,
            agent: Some("claude/../../evil".into()),
            ..DispatchJobSpec::default_build("a1")
        };
        assert!(bad_agent.validate(false).is_err());

        let bad_branch = DispatchJobSpec {
            worktree: Some(WorktreeTarget {
                slug: "wt-1".into(),
                branch: Some("--upload-pack=evil".into()),
            }),
            ..DispatchJobSpec::default_build("w1")
        };
        assert!(bad_branch.validate(false).is_err());
    }
}
