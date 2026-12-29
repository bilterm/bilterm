//! The pane checks on bytes an API caller causes. Every byte bound for a pane goes through
//! `CompositePane::write_to_pty`, which asks here while an API request is being handled.
//!
//! The state is per thread, like the request itself: the window manager turns it on and off
//! (`sync_api_write_gate`), and a method with `allow_echo_lock` waives the password-prompt check
//! for its target pane.

use std::cell::RefCell;

use super::{CompositePane, PaneId};

#[derive(Default)]
struct Gate {
    active: bool,
    /// Text put in a prompt now is an API caller's.
    typing: bool,
    deny_unlock: bool,
    /// Pane whose password prompt the caller acknowledged.
    echo_waived: Option<PaneId>,
    refusals: u64,
    last: String,
    /// The refusal the current action has not reported yet.
    pending: Option<String>,
}

thread_local! {
    static GATE: RefCell<Gate> = RefCell::new(Gate::default());
}

pub(crate) fn set_api_gate(on: bool, allow_config_write: bool) {
    GATE.with_borrow_mut(|g| {
        g.active = on;
        g.deny_unlock = on && !allow_config_write;
        if !on {
            g.pending = None;
        }
    });
}

pub(crate) fn set_typing(on: bool) {
    GATE.with_borrow_mut(|g| g.typing = on);
}

pub(crate) fn is_typing() -> bool {
    GATE.with_borrow(|g| g.typing)
}

/// Restores the previous waiver when dropped.
pub(crate) struct EchoWaiver(Option<PaneId>);

impl Drop for EchoWaiver {
    fn drop(&mut self) {
        GATE.with_borrow_mut(|g| g.echo_waived = self.0);
    }
}

/// With `allow`, lets the request type into `pane` at a password prompt. Never opens a read-only
/// pane or a browser window.
pub(crate) fn waive_echo_lock(pane: PaneId, allow: bool) -> EchoWaiver {
    GATE.with_borrow_mut(|g| {
        let previous = g.echo_waived;
        if allow {
            g.echo_waived = Some(pane);
        }
        EchoWaiver(previous)
    })
}

/// How many writes have been refused on this thread.
pub(crate) fn refusals() -> u64 {
    GATE.with_borrow(|g| g.refusals)
}

pub(crate) fn last_refusal() -> String {
    GATE.with_borrow(|g| g.last.clone())
}

pub(crate) fn take_pending() -> Option<String> {
    GATE.with_borrow_mut(|g| g.pending.take())
}

impl CompositePane {
    /// Read-only, browser window, and the `!ECHO LOCK` password prompt (waived by `allow_echo`).
    /// `Ok` says the text is to be redacted.
    pub(crate) fn injection_check(&self, allow_echo: bool) -> Result<bool, String> {
        let id = self.id();
        if self.is_read_only() {
            return Err(format!("pane #{id} is locked read-only (PROT)"));
        }
        if self.is_browser_window() {
            return Err(format!("pane #{id} is a browser window, not a terminal"));
        }
        let redact = self.is_injection_password_locked();
        if redact && !allow_echo {
            return Err(format!("pane #{id} is in !ECHO LOCK password prompt; set allow_echo_lock=true to override"));
        }
        Ok(redact)
    }

    /// `Err`, with nothing recorded, when an API request may not type into this pane.
    pub(crate) fn api_may_write(&self) -> Result<(), String> {
        let (active, waived) = GATE.with_borrow(|g| (g.active, g.echo_waived == Some(self.id())));
        if !active {
            return Ok(());
        }
        self.injection_check(waived).map(|_| ())
    }

    /// Check the transition here so bulk actions and pointer gestures obey the same rule.
    pub(crate) fn api_unlock_denied(&self) -> bool {
        self.is_read_only() && GATE.with_borrow(|g| g.deny_unlock) && self.api_write_gate().is_err()
    }

    /// Read-only, asked where a key is dropped before any write, so that an API caller is told.
    pub(crate) fn keys_locked(&self) -> bool {
        if self.is_read_only() {
            let _ = self.api_write_gate();
        }
        self.is_read_only()
    }

    /// [`Self::api_may_write`] at the point of a write: a refusal is kept to be reported.
    pub(crate) fn api_write_gate(&self) -> Result<(), String> {
        let checked = self.api_may_write();
        if let Err(why) = &checked {
            GATE.with_borrow_mut(|g| {
                g.refusals += 1;
                g.last.clone_from(why);
                g.pending = Some(why.clone());
            });
        }
        checked
    }
}
