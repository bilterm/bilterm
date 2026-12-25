//! Typing a path into a pane (`:open-path ... insert`): the quoting rule and the write.

use super::{Opened, refuse_control, shown};
use crate::pane::{PaneId, PromptMode};
use crate::wm::WindowManager;

/// The shell that will read the inserted text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shell {
    Posix,
    Windows,
    /// Another machine: shell and OS are unknown.
    Remote,
}

impl Shell {
    pub(super) fn local() -> Self {
        if cfg!(windows) { Self::Windows } else { Self::Posix }
    }
}

const UNQUOTABLE: &str = "the path has characters that cannot be quoted safely for every shell, use copy instead";

/// `path` as one word for `shell`: as it is when no shell reads anything into it, quoted when the
/// quotes mean the same to every shell that could be there, else refused. A leading `~/` stays
/// outside the quotes so that it still expands.
pub(super) fn shell_quote(path: &str, shell: Shell) -> Result<String, String> {
    let windows = shell == Shell::Windows;
    let plain = |c: char| c.is_alphanumeric() || "/._~-".contains(c) || windows && "\\:".contains(c);
    if path.chars().all(plain) {
        return Ok(path.to_string());
    }
    let (home, rest) = match path.strip_prefix("~/") {
        Some(rest) => ("~/", rest),
        None => ("", path),
    };
    let listed = |c: char| plain(c) || " ,+@=:".contains(c);
    let (quote, safe) = match shell {
        // fish reads `\` inside single quotes, csh reads `!`, PowerShell reads curly quotes.
        Shell::Posix => ('\'', !rest.contains(['\'', '\\', '!', '\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}'])),
        Shell::Remote => ('\'', rest.chars().all(listed)),
        Shell::Windows => ('"', rest.chars().all(listed)),
    };
    if !safe {
        return Err(UNQUOTABLE.to_string());
    }
    Ok(format!("{home}{quote}{rest}{quote}"))
}

impl WindowManager {
    /// Types a remote pane's `path` into it, without looking at the local file system.
    pub(crate) fn insert_remote_path(&mut self, pane_id: PaneId, path: &str) -> bool {
        let result = refuse_control(path)
            .and_then(|()| shell_quote(path, Shell::Remote))
            .and_then(|text| self.insert_into_pane(pane_id, &text, path));
        self.report_open_path(result, path)
    }

    /// Types `text` at the pane's prompt, or into its shell; never submits it.
    pub(super) fn insert_into_pane(&mut self, pane_id: PaneId, text: &str, path: &str) -> Result<Opened, String> {
        // A person may have opened the menu there; an injected pick still needs that gate.
        if pane_id == 0 && self.is_api_origin() && !self.config().api.allow_quick_terminal_write {
            return Err("quick terminal writes over the API are disabled; set [api] allow_quick_terminal_write = true in config.toml".to_string());
        }
        let pane = self.source_pane_mut(pane_id).ok_or("the pane is gone")?;
        if pane.is_read_only() {
            return Err("the pane is read only".to_string());
        }
        if pane.is_injection_password_locked() {
            return Err("the pane is at a password prompt".to_string());
        }
        // Keystrokes into an editor or another full-screen program would be commands to it.
        if pane.vt().is_alternate_screen() {
            return Err("a full-screen program is running, use copy".to_string());
        }
        if pane.prompt_mode() == PromptMode::RegularTerminal {
            pane.write_input(text.as_bytes()).map_err(|e| e.to_string())?;
        } else {
            pane.prompt_mut().insert_str(text);
        }
        Ok(Opened::new(format!("inserted {}", shown(path)), path))
    }
}
