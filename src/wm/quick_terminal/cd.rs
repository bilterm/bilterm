//! Shell-aware directory validation, idle checks, quoting, and execution for `:quake cd` (`QT2`).

use std::path::{Path, PathBuf};

use crate::pane::CompositePane;
use crate::pty::PtyConfig;
use crate::pty::line_discipline::Osc133Phase;
use crate::wm::WindowManager;
use crate::wm::quick_terminal::QuickTerminal;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShellKind {
    Posix,
    PowerShell,
    Cmd,
}

fn shell_kind(shell_program: &str) -> ShellKind {
    let base = shell_program
        .trim()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    match base.as_str() {
        "pwsh" | "pwsh.exe" | "powershell" | "powershell.exe" => ShellKind::PowerShell,
        "cmd" | "cmd.exe" => ShellKind::Cmd,
        _ => ShellKind::Posix,
    }
}

/// Validates that `raw` is a safe local directory path without control characters.
pub fn validate_local_dir(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("missing directory path".to_string());
    }
    if trimmed.chars().any(char::is_control) {
        return Err("path contains control characters or newlines".to_string());
    }
    let path = PathBuf::from(trimmed);
    match crate::fs_guard::metadata(&path) {
        crate::fs_guard::Answer::Ready(m) if m.is_dir() => Ok(path),
        crate::fs_guard::Answer::Ready(_) => Err(format!("not a directory: {trimmed}")),
        crate::fs_guard::Answer::Failed(_) => Err(format!("directory does not exist: {trimmed}")),
        crate::fs_guard::Answer::Unresponsive => Err(crate::fs_guard::not_responding(&path)),
    }
}

/// Quotes a `cd` command line for `shell_program` (`QT2` 3.4).
pub fn format_cd_command(shell_program: &str, path: &Path) -> Result<String, String> {
    let raw = path.to_string_lossy();
    if raw.is_empty() {
        return Err("empty directory path".to_string());
    }
    if raw.chars().any(char::is_control) {
        return Err("path contains control characters or newlines".to_string());
    }
    match shell_kind(shell_program) {
        ShellKind::Posix => {
            let escaped = raw.replace('\'', "'\\''");
            Ok(format!("cd -- '{escaped}'"))
        }
        ShellKind::PowerShell => {
            let escaped = raw.replace('\'', "''");
            Ok(format!("Set-Location -LiteralPath '{escaped}'"))
        }
        ShellKind::Cmd => {
            if raw.contains('"') || raw.contains('%') {
                return Err("cmd.exe path contains unsupported '\"' or '%' character".to_string());
            }
            Ok(format!("cd /d \"{raw}\""))
        }
    }
}

/// Returns `Err("quick terminal busy")` unless `pane` is safe and idle at a shell prompt (`QT2` 3.4).
pub fn quick_terminal_idle_check(pane: &CompositePane) -> Result<(), String> {
    if pane.vt().is_alternate_screen()
        || pane.is_password_prompt()
        || pane.is_injection_password_locked()
        || !pane.prompt().text().is_empty()
    {
        return Err("quick terminal busy".to_string());
    }
    if pane.vt().shell_reports_osc133() {
        let idle_phase = matches!(
            pane.vt().osc133_phase(),
            Some(
                Osc133Phase::PromptStart
                    | Osc133Phase::CommandStart
                    | Osc133Phase::CommandFinished(_)
            )
        );
        if !idle_phase {
            return Err("quick terminal busy".to_string());
        }
    } else if pane.has_foreground_subcommand() {
        return Err("quick terminal busy".to_string());
    }
    Ok(())
}

impl WindowManager {
    /// Changes the quick terminal's directory (sending a single quoted command, or respawning with `--new`).
    pub(crate) fn quick_cd(&mut self, raw_path: &str, new_shell: bool) -> Result<String, String> {
        if raw_path.chars().any(char::is_control) {
            return Err("path contains control characters or newlines".to_string());
        }
        if let Some((host, _)) = raw_path.split_once(':')
            && !host.is_empty()
            && cfg!(not(windows))
            && !crate::fs_guard::may_exist(Path::new(raw_path))
        {
            return Err("remote directory cannot be targeted by quick terminal".to_string());
        }
        let dir = validate_local_dir(raw_path)?;

        if new_shell {
            return self.quick_respawn_in(&dir);
        }

        // First check idle condition even before any lazy spawn.
        quick_terminal_idle_check(&self.quick_terminal.pane)?;
        self.quick_terminal.confirm_respawn = None;

        if !self.quick_terminal.spawned {
            self.quick_terminal.spawn_cwd = Some(dir.clone());
            self.quick_terminal.pane.set_tracked_cwd(Some(dir.clone()));
            if !self.model_only_panes() {
                self.quick_show();
                return Ok(format!("quick terminal started in {}", dir.display()));
            }
        }

        let shell = self.quick_terminal.pane.shell_program().to_string();
        let cmd = format_cd_command(&shell, &dir)?;
        self.quick_terminal
            .pane
            .submit_command(&cmd)
            .map_err(|e| e.to_string())?;
        self.quick_terminal.pane.set_tracked_cwd(Some(dir.clone()));
        self.quick_terminal.spawn_cwd = Some(dir.clone());
        self.quick_show();
        Ok(format!("quick terminal cd -> {}", dir.display()))
    }

    fn quick_respawn_in(&mut self, dir: &Path) -> Result<String, String> {
        let needs_confirm = self.quick_terminal.spawned
            && (self.quick_terminal.pane.has_foreground_subcommand()
                || self.quick_terminal.pane.vt().is_alternate_screen()
                || self.quick_terminal.pane.is_password_prompt());
        if needs_confirm
            && self.quick_terminal.confirm_respawn.as_deref() != Some(dir)
        {
            self.quick_terminal.confirm_respawn = Some(dir.to_path_buf());
            return Err(
                "quick terminal has foreground job: run --new again to confirm respawn".to_string(),
            );
        }
        self.quick_terminal.confirm_respawn = None;
        let old = &self.quick_terminal;
        let height_pct = old.height_pct;
        let preset = old.preset;
        let float_rect = old.float_rect;
        let (rows, cols) = self.default_size;

        let mut next = if self.model_only_panes() {
            let mut qt = QuickTerminal::new_headless(rows, cols);
            qt.pane.set_tracked_cwd(Some(dir.to_path_buf()));
            qt
        } else {
            let cfg = PtyConfig {
                rows: rows + 1,
                cols,
                cwd: Some(dir.to_path_buf()),
                ..Default::default()
            };
            QuickTerminal::spawn(cfg).map_err(|e| e.to_string())?
        };
        next.visible = true;
        next.height_pct = height_pct;
        next.preset = preset;
        next.float_rect = float_rect;
        next.spawn_cwd = Some(dir.to_path_buf());
        self.quick_terminal = next;
        self.configure_quick_terminal();
        self.reflow_default_viewport();
        Ok(format!("quick terminal respawned in {}", dir.display()))
    }
}
