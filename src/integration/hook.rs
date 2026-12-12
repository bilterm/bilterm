//! `bilterm integration hook <agent>`: what the installed hook script runs. Reads the agent's hook
//! JSON on stdin, takes the conversation id and nothing else, and reports it to the bilterm that
//! owns the pane. Silent, bounded in time and size, and never an error for the agent.

use std::io::Read;
use std::time::Duration;

use crate::api::JsonValue;
use crate::wm::agent_ident::valid_id;

/// Largest hook payload read.
const STDIN_CAP: u64 = 1024 * 1024;
const STDIN_WAIT: Duration = Duration::from_secs(1);
const SEND_WAIT: Duration = Duration::from_secs(1);

/// The conversation id in `payload`, if this event should be reported. `env` looks up the hook
/// process environment.
pub fn session_id(agent: &str, payload: &str, env: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(payload).ok()?;
    let text = |k: &str| v.get(k).and_then(serde_json::Value::as_str).map(str::to_string);
    let event = text("hook_event_name").or_else(|| text("hookEventName"));
    let id = match agent {
        // A subagent's events carry `agent_id`; its id is not the pane's conversation.
        "claude" if v.get("agent_id").is_none() && event.as_deref() != Some("SubagentStop") => text("session_id"),
        "codex" if event.as_deref().is_none_or(|e| e == "SessionStart") => {
            // A thread started from within another codex thread inherits the outer id.
            text("session_id").filter(|id| env("CODEX_THREAD_ID").is_none_or(|outer| outer == *id))
        }
        "grok" => env("GROK_SESSION_ID").or_else(|| text("session_id")).or_else(|| text("sessionId")),
        "agy" => text("conversationId"),
        _ => None,
    }?;
    valid_id(&id).then_some(id)
}

/// Reports from the current process environment; does nothing outside bilterm. Never falls back
/// to another instance's socket.
pub async fn run(agent: &str) {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
    let (Some(socket), Some(pane)) = (env("BILTERM_SOCKET"), env("BILTERM_PANE_ID").and_then(|p| p.trim().parse::<i64>().ok())) else {
        return;
    };
    let (tx, rx) = std::sync::mpsc::channel();
    // A detached thread: an agent that never closes stdin must not keep the process alive.
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = std::io::stdin().take(STDIN_CAP).read_to_end(&mut buf);
        let _ = tx.send(String::from_utf8_lossy(&buf).into_owned());
    });
    let Ok(payload) = rx.recv_timeout(STDIN_WAIT) else { return };
    let Some(id) = session_id(agent, &payload, &env) else { return };
    let params = JsonValue::obj([
        ("pane", JsonValue::Number(pane)),
        ("agent", JsonValue::String(agent.to_string())),
        ("id", JsonValue::String(id)),
        ("pid", JsonValue::Number(i64::from(std::process::id()))),
    ]);
    let _ = tokio::time::timeout(SEND_WAIT, crate::api::send_rpc_request(&socket, "agent.session.report", params)).await;
}
