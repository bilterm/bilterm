//! `Action::OpenPath` (`:open-path`, the link menu): open, copy or insert a path seen in a pane.
//!
//! Order, which every verb relies on: refuse control characters, then decide whether the pane is
//! remote (only `Copy`/`Insert` on the raw text, never a look at the local file system), and only
//! then resolve, inspect and classify the local file.

use std::path::Path;

use crate::action::Action;
use crate::ext_browser::OpenerPlatform;
use crate::links::OpenHow;
use crate::links::path::ResolveError;
use crate::links::safety::{EntryKind, classify_with, current_pathext};
use crate::pane::{PaneId, PromptMode};
use crate::wm::WindowManager;

/// Longest path shown in a status or error message.
const MESSAGE_PATH_CAP: usize = 200;

/// The `:open-path` text for an action. The verb is always written, so a path that ends in a verb
/// word still parses back.
pub(crate) fn colon_form(path: &str, line: Option<u32>, col: Option<u32>, how: OpenHow) -> String {
    let edge = |c: char| c.is_whitespace() || c == '"' || c == '\'';
    let quote = if path.starts_with(edge) || path.ends_with(edge) { "\"" } else { "" };
    let position = match (line, col) {
        (Some(l), Some(c)) => format!(":{l}:{c}"),
        (Some(l), None) => format!(":{l}"),
        (None, _) => String::new(),
    };
    format!(":open-path {quote}{path}{position}{quote} {}", how.as_str())
}

/// POSIX single quoting for anything outside `[A-Za-z0-9/._~-]`; a leading `~/` stays expandable.
fn shell_quote(path: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._~-".contains(c);
    if path.chars().all(plain) {
        return path.to_string();
    }
    let (home, rest) = match path.strip_prefix("~/") {
        Some(rest) => ("~/", rest),
        None => ("", path),
    };
    format!("{home}'{}'", rest.replace('\'', r"'\''"))
}

fn refuse_control(path: &str) -> Result<(), String> {
    if path.chars().any(char::is_control) {
        return Err("path contains control characters".to_string());
    }
    Ok(())
}

fn shown(path: &str) -> String {
    crate::vt::sanitize_display(path, MESSAGE_PATH_CAP)
}

impl WindowManager {
    /// `execute_wm` entry point for `Action::OpenPath`. Never quits.
    pub(crate) fn execute_open_path_action(&mut self, action: &Action) -> bool {
        match action {
            Action::OpenPath { path, line, col, how } => self.execute_open_path(path, *line, *col, *how),
            _ => false,
        }
    }

    /// Runs `how` on `path` as seen in the active pane. Never quits.
    pub fn execute_open_path(&mut self, path: &str, line: Option<u32>, col: Option<u32>, how: OpenHow) -> bool {
        self.open_path_from(self.active_pane_id(), path, line, col, how)
    }

    /// Runs `how` on `path` as seen in `pane_id` (its origin and working directory apply).
    pub(crate) fn open_path_from(&mut self, pane_id: PaneId, path: &str, _line: Option<u32>, _col: Option<u32>, how: OpenHow) -> bool {
        let (ok, msg, used) = match self.run_open_path(pane_id, path, how) {
            Ok((msg, used)) => (true, format!("Open path: {msg}"), used),
            Err(e) => (false, format!("Open path: {e}"), path.to_string()),
        };
        if !ok {
            self.record_automation_error(msg.clone());
        }
        let json = |s: &str| crate::api::JsonValue::String(s.to_string()).to_json_string();
        self.set_command_data(format!("{{\"ok\":{ok},\"message\":{},\"path\":{}}}", json(&msg), json(&used)));
        self.active_pane_mut().set_status_message(Some(msg));
        false
    }

    /// Returns the status text and the path it applied to.
    fn run_open_path(&mut self, pane_id: PaneId, path: &str, how: OpenHow) -> Result<(String, String), String> {
        refuse_control(path)?;
        if path.is_empty() {
            return Err("no path given".to_string());
        }
        let remote = self.pane_origin(pane_id).is_remote() || pane_id == self.active_pane_id() && self.link_source_is_remote();
        if remote {
            return match how {
                OpenHow::Copy => self.copy_path(pane_id, path),
                OpenHow::Insert => self.insert_into_pane(pane_id, &shell_quote(path), path),
                _ => Err(format!("path is on a remote host, only copy and insert work: {}", shown(path))),
            };
        }
        let cwd = self.pane(pane_id).ok_or("the pane is gone")?.known_cwd();
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
        let full = crate::links::path::resolve(path, cwd.as_deref(), home.as_deref().map(Path::new)).map_err(|e| match e {
            ResolveError::NoCwd => format!("the pane's working directory is unknown, give an absolute path: {}", shown(path)),
            ResolveError::NotFound => format!("no such file or directory: {}", shown(path)),
        })?;
        let (full, meta) = crate::links::safety::inspect(&full).map_err(|e| format!("cannot inspect {}: {e}", shown(path)))?;
        let class = classify_with(&full, &meta, OpenerPlatform::current(), &current_pathext());
        let full = full.to_str().ok_or("path is not valid UTF-8")?;
        // The resolved name is what gets typed or passed on, and it may differ from what was asked.
        refuse_control(full)?;
        match how {
            OpenHow::Copy => self.copy_path(pane_id, full),
            OpenHow::Insert => {
                let text = match meta.kind {
                    EntryKind::Dir => format!("cd {} ", shell_quote(full)),
                    _ => shell_quote(full),
                };
                self.insert_into_pane(pane_id, &text, full)
            }
            other => Err(format!("'{}' is not available yet ({class:?}): {}", other.as_str(), shown(full))),
        }
    }

    fn copy_path(&mut self, pane_id: PaneId, path: &str) -> Result<(String, String), String> {
        self.pane_mut(pane_id).ok_or("the pane is gone")?.record_yank(path);
        self.sync_clipboard_records();
        Ok((format!("copied {}", shown(path)), path.to_string()))
    }

    /// Types `text` at the pane's prompt, or into its program; never submits it.
    fn insert_into_pane(&mut self, pane_id: PaneId, text: &str, path: &str) -> Result<(String, String), String> {
        let pane = self.pane_mut(pane_id).ok_or("the pane is gone")?;
        if pane.is_read_only() {
            return Err("the pane is read only".to_string());
        }
        if pane.is_injection_password_locked() {
            return Err("the pane is at a password prompt".to_string());
        }
        if pane.prompt_mode() == PromptMode::RegularTerminal || pane.vt().is_alternate_screen() {
            pane.write_input(text.as_bytes()).map_err(|e| e.to_string())?;
        } else {
            pane.prompt_mut().insert_str(text);
        }
        Ok((format!("inserted {}", shown(path)), path.to_string()))
    }
}

#[cfg(test)]
#[path = "open_path_tests.rs"]
mod tests;
