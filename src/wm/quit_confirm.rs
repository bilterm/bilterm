//! "Are you sure?" before a user gesture quits or detaches (`confirm_quit`, default on).
//!
//! Only input that comes from a user is held: the UI entry points mark it with
//! [`WindowManager::set_user_gesture`]. RPC, `ctl`, playbooks, signals and system shutdown never
//! set the mark, so they are never blocked on a dialog.

use super::{Modal, WindowManager};

/// What the user asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuitIntent {
    /// `:quit`, `Ctrl+Q`, `Cmd+Q`, closing the window.
    Quit,
    /// `:quit --end`: every terminal is ended too.
    QuitEnd,
    /// `:detach`.
    Detach,
}

/// State of the open confirmation dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuitConfirm {
    pub intent: QuitIntent,
    /// Highlighted button; the dialog opens on "No".
    pub yes: bool,
}

/// Per-workspace UI policy that is not configuration.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct UiPolicy {
    /// The input being handled comes from a user.
    gesture: bool,
    /// The configured start-up defaults apply (an interactive UI or host, not a headless model).
    pub(super) startup_defaults: bool,
}

impl WindowManager {
    /// Marks the input being handled as a user gesture; returns the previous mark.
    pub fn set_user_gesture(&mut self, on: bool) -> bool {
        std::mem::replace(&mut self.ui_policy.gesture, on)
    }

    /// The open quit confirmation, if any.
    pub fn quit_confirm(&self) -> Option<QuitConfirm> {
        match self.modal {
            Modal::QuitConfirm(state) => Some(state),
            _ => None,
        }
    }

    /// Returns `true` when the gesture must wait: the dialog is now open (or already was, so a
    /// repeated gesture does nothing). `false` means carry on.
    pub fn hold_for_quit_confirm(&mut self, intent: QuitIntent) -> bool {
        if !self.ui_policy.gesture || self.is_api_origin() || !self.config.confirm_quit {
            return false;
        }
        if self.quit_confirm().is_none() {
            self.modal = Modal::QuitConfirm(QuitConfirm { intent, yes: false });
        }
        true
    }

    /// Moves the highlight between "No" and "Yes".
    pub fn toggle_quit_confirm_choice(&mut self) {
        if let Modal::QuitConfirm(state) = &mut self.modal {
            state.yes = !state.yes;
        }
    }

    /// Closes the dialog. Returns `true` when this client should now exit.
    pub fn answer_quit_confirm(&mut self, yes: bool) -> bool {
        let Some(state) = self.quit_confirm() else { return false };
        self.modal = Modal::None;
        if !yes {
            return false;
        }
        match state.intent {
            QuitIntent::Detach => self.detach_client(),
            QuitIntent::QuitEnd => {
                self.maybe_autosave_layout();
                self.end_sessions_on_exit();
                true
            }
            QuitIntent::Quit => {
                self.maybe_autosave_layout();
                // The Exit Guard's own question has just been answered; its other policies
                // (respawn, detach) still apply.
                if self.config.exit_protection != crate::pane::ExitProtectionPolicy::Guard
                    && self.intercept_prompt_exit_if_needed("exit")
                {
                    self.is_client_detached()
                } else {
                    true
                }
            }
        }
    }

    /// Title and body of the dialog for `intent`.
    pub fn quit_confirm_text(&self, intent: QuitIntent) -> (&'static str, [&'static str; 2]) {
        // Only Unix hands live terminals to a background host when the UI goes away.
        let kept = cfg!(unix) && self.keeps_sessions_on_exit();
        match intent {
            QuitIntent::QuitEnd => ("END BILTERM?", ["Every terminal and program will be TERMINATED.", "Nothing keeps running."]),
            _ if self.host_ptys => ("DETACH?", ["This window disconnects from the session host.", "Everything keeps running."]),
            QuitIntent::Detach if kept => ("DETACH?", ["The layout is saved and this UI closes.", "Terminals keep running in the background."]),
            QuitIntent::Detach => ("DETACH?", ["The layout is saved and this UI closes.", "Running programs will be closed."]),
            QuitIntent::Quit if kept => ("QUIT BILTERM?", ["This UI closes.", "Terminals keep running in the background."]),
            QuitIntent::Quit => ("QUIT BILTERM?", ["This UI closes and every terminal is CLOSED.", "Running programs will be stopped."]),
        }
    }
}
