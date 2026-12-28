//! Live host upgrade from the thin client (thin-client plan PR 12): when this client attaches to
//! a local host of an older (or just different) build, it offers to replace the host with one
//! running THIS binary via `daemon restart --live` (stage / commit / rollback hand-over; every
//! shell keeps its PID; attached clients reconnect).
//!
//! Nothing happens without an explicit yes: the prompt in the skew notice (`y` then `Enter`
//! upgrades; `Esc`, any other key or the notice timing out keeps the host as is, and that other
//! key goes to the shell as usual) or `bilterm --upgrade-host` on the command line. Two keys,
//! because someone typing blind into the shell (`yarn ...`) must not upgrade by accident. A newer host is never touched from an older client, and a remote or `--socket` host is
//! never offered (the binary that would run is this machine's). A failed hand-over rolls back:
//! the old host keeps serving with every pane, and the client says so.

use std::path::{Path, PathBuf};

use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};

use super::skew::{assess, Skew};
use crate::daemon::restart_live::RestartReport;

/// `bilterm --upgrade-host`: accept the upgrade without asking (implies the thin client).
pub const UPGRADE_FLAG: &str = super::UPGRADE_HOST_FLAG;

/// Whether this client may offer to upgrade a host of `host` version: it is older or a different
/// build. A newer host is left alone (the client is the one to update).
pub fn upgradeable(client: &str, host: &str) -> bool {
    matches!(assess(client, host), Skew::HostOlder | Skew::Different)
}

/// The skew notice with the question in it. Same facts and options as
/// [`super::skew::skew_notice`], plus the keys.
pub fn prompt_notice(client: &str, host: &str, name: &str) -> String {
    let relation = if assess(client, host) == Skew::HostOlder { "older" } else { "a different build" };
    format!(
        "host is {relation} (host v{host}, this client v{client}); it was left running. Upgrade it live to this client's build now? Every shell keeps running. [y then Enter] upgrade  [any other key] keep going (later: `bilterm daemon restart --live {name}`). `bilterm daemon stop {name}` ends it and every terminal."
    )
}

pub fn armed_notice(name: &str) -> String {
    format!("press Enter to upgrade host '{name}' live now (every shell keeps running); any other key cancels")
}

pub fn started_notice(name: &str) -> String {
    format!("upgrading host '{name}' live to v{}; every shell keeps running...", crate::version_info::VERSION)
}

/// The client is attached again, to a host of this build, while the hand-over finishes.
pub fn reattached_notice(name: &str) -> String {
    format!("host '{name}' upgraded live to v{}; every shell kept running", crate::version_info::VERSION)
}

pub fn done_notice(r: &RestartReport) -> String {
    format!(
        "host '{}' upgraded live to v{}: pid {} -> {}, {} terminal(s) kept their shells",
        r.name,
        crate::version_info::VERSION,
        r.old_pid,
        r.new_pid,
        r.panes
    )
}

pub fn failed_notice(name: &str, why: &str) -> String {
    format!("host upgrade failed and was rolled back; host '{name}' keeps running with every terminal: {why}")
}

pub fn declined_notice(name: &str) -> String {
    format!("host left as it is; `bilterm daemon restart --live {name}` upgrades it later")
}

/// Where the prompt is: shown, or `y` pressed and waiting for `Enter`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prompt {
    Asking,
    Armed,
}

/// What an input event does to the prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// `y`: wait for `Enter` (the `y` is held back).
    Arm,
    /// `Enter` after `y`: upgrade.
    Accept,
    /// No upgrade; `forward`: the event (after a held `y`) goes to the host as usual.
    Decline { forward: bool },
    /// Swallowed (a key release).
    Wait,
    /// Not an answer (mouse, resize, focus): handled as usual, the prompt stays.
    PassThrough,
}

fn plain(m: KeyModifiers) -> bool {
    m.difference(KeyModifiers::SHIFT).is_empty()
}

pub fn step(state: Prompt, ev: &Event) -> Step {
    match ev {
        Event::Key(k) if k.kind == KeyEventKind::Release => Step::Wait,
        Event::Key(k) if k.code == KeyCode::Esc => Step::Decline { forward: false },
        Event::Key(k) if state == Prompt::Asking && plain(k.modifiers) && matches!(k.code, KeyCode::Char('y' | 'Y')) => Step::Arm,
        Event::Key(k) if state == Prompt::Armed && k.modifiers.is_empty() && k.code == KeyCode::Enter => Step::Accept,
        Event::Key(_) | Event::Paste(_) => Step::Decline { forward: true },
        _ => Step::PassThrough,
    }
}

pub type Result = std::result::Result<RestartReport, String>;

/// A hand-over running off the event loop.
pub type Pending = tokio::sync::oneshot::Receiver<Result>;

/// Starts the live restart of host `name` in `runtime_dir` with this binary.
pub fn start(runtime_dir: PathBuf, name: String) -> Pending {
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::task::spawn_blocking(move || {
        let _ = tx.send(run_blocking(&runtime_dir, &name));
    });
    rx
}

/// Resolves when the pending hand-over (if any) finished.
pub async fn done(p: &mut Option<Pending>) -> Result {
    match p.as_mut() {
        Some(rx) => rx.await.unwrap_or_else(|_| Err("the upgrade task ended without a result".into())),
        None => std::future::pending().await,
    }
}

/// The hand-over itself, under the host's ensure lock so no launcher starts a competing host in
/// the moment between the old host leaving and the new one taking the lock.
pub fn run_blocking(runtime_dir: &Path, name: &str) -> Result {
    super::ensure::with_ensure_lock(runtime_dir, name, || crate::daemon::restart_live::restart_live(None, runtime_dir, name)).map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyEvent, KeyEventState};

    fn key(code: KeyCode, m: KeyModifiers) -> Event {
        Event::Key(KeyEvent { code, modifiers: m, kind: KeyEventKind::Press, state: KeyEventState::NONE })
    }

    #[test]
    fn only_an_older_or_different_host_is_offered() {
        assert!(upgradeable("3.6.0", "3.5.2"));
        assert!(upgradeable("3.6.0-2-gabc", "3.6.0"), "same numbers, different build");
        assert!(upgradeable("3.6.0", "weird"));
        assert!(!upgradeable("3.6.0", "3.6.0"), "same build: nothing to do");
        assert!(!upgradeable("3.6.0", "3.7.0"), "a newer host is never downgraded");
    }

    #[test]
    fn the_prompt_keeps_the_skew_facts_and_names_the_keys() {
        let p = prompt_notice("3.6.0", "0.0.1", "main");
        for needle in ["host is older", "host v0.0.1", "this client v3.6.0", "left running", "[y then Enter] upgrade", "[any other key]", "daemon restart --live main", "daemon stop main"] {
            assert!(p.contains(needle), "{needle} in {p}");
        }
        assert!(prompt_notice("3.6.0-1-gx", "3.6.0", "main").contains("a different build"));
    }

    #[test]
    fn only_y_then_enter_accepts_and_other_keys_decline_and_go_through() {
        use Prompt::{Armed, Asking};
        let none = KeyModifiers::NONE;
        assert_eq!(step(Asking, &key(KeyCode::Char('y'), none)), Step::Arm);
        assert_eq!(step(Asking, &key(KeyCode::Char('Y'), KeyModifiers::SHIFT)), Step::Arm);
        assert_eq!(step(Armed, &key(KeyCode::Enter, none)), Step::Accept);
        assert_eq!(step(Asking, &key(KeyCode::Enter, none)), Step::Decline { forward: true }, "Enter alone is not a yes");
        assert_eq!(step(Armed, &key(KeyCode::Char('a'), none)), Step::Decline { forward: true }, "`ya...` typed blind is not a yes");
        assert_eq!(step(Asking, &key(KeyCode::Char('n'), none)), Step::Decline { forward: true });
        assert_eq!(step(Asking, &key(KeyCode::Esc, none)), Step::Decline { forward: false });
        assert_eq!(step(Armed, &key(KeyCode::Esc, none)), Step::Decline { forward: false });
        assert_eq!(step(Asking, &key(KeyCode::Char('y'), KeyModifiers::CONTROL)), Step::Decline { forward: true }, "Ctrl+Y is not a yes");
        assert_eq!(step(Armed, &key(KeyCode::Enter, KeyModifiers::ALT)), Step::Decline { forward: true });
        assert_eq!(step(Asking, &Event::Paste("y".into())), Step::Decline { forward: true }, "a pasted y is not an answer");
        assert_eq!(step(Asking, &Event::Resize(80, 24)), Step::PassThrough);
        assert_eq!(step(Armed, &Event::FocusLost), Step::PassThrough);
    }

    #[test]
    fn notices_say_what_happened() {
        let r = RestartReport { name: "main".into(), old_pid: 10, new_pid: 20, sessions: vec!["default".into()], panes: 3, pids: vec![1, 2, 3], new_is_serving: true, pause_kept: None };
        let d = done_notice(&r);
        assert!(d.contains("pid 10 -> 20") && d.contains("3 terminal(s)") && d.contains(crate::version_info::VERSION), "{d}");
        let f = failed_notice("main", "receiver failed to adopt");
        assert!(f.contains("rolled back") && f.contains("keeps running") && f.contains("receiver failed"), "{f}");
    }
}
