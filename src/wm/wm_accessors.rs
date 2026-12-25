//! `WindowManager` API-origin gate, shared-registry accessors and workspace-recording helpers
//! (moved out of `wm/mod.rs` to keep it under the ARCH-R04 line limit; no behaviour change).

use std::path::{Path, PathBuf};

use ratatui::buffer::Buffer;

use super::{agent_mail, context_bus, prompt_queue, swarm_surface, Modal, WindowManager};
use crate::action::{Action, AppearanceOp, KeysOp};
use crate::wm::agent_mail::AgentMailOp;
use crate::wm::clipboard_window::ClipboardWindowOp;
use crate::wm::director::LearningOp;

impl WindowManager {
    /// Marks subsequent actions as API-originated (used while `pane.send_keys` drives the prompt).
    pub fn set_api_origin(&mut self, on: bool) {
        self.api_origin = on;
    }

    /// Marks actions as coming from an attach client's `Act` (`attach.kick` refuses these).
    pub fn set_attach_origin(&mut self, on: bool) {
        self.attach_origin = on;
    }

    /// Test-only: starts (or restarts) recording every applied `Action`.
    #[cfg(test)]
    pub fn trace_actions(&mut self) {
        self.action_trace = Some(Vec::new());
    }

    /// Test-only: the `Action`s applied since [`Self::trace_actions`], as debug strings.
    #[cfg(test)]
    pub fn take_action_trace(&mut self) -> Vec<String> {
        self.action_trace.as_mut().map(std::mem::take).unwrap_or_default()
    }

    pub fn is_attach_origin(&self) -> bool {
        self.attach_origin
    }

    /// Stores the structured JSON payload of the last query command.
    pub fn set_command_data(&mut self, s: String) {
        self.command_data = Some(s);
    }

    /// Takes the structured JSON payload of the last query command, if any.
    pub fn take_command_data(&mut self) -> Option<String> {
        self.command_data.take()
    }

    /// Why the editor verb `op` must be refused for an API-originated caller. File verbs need
    /// `[api] allow_config_write`; the shared-artifact verbs (`editor.artifact`, `editor.broadcast`)
    /// need `[api] allow_artifact_write` or the broader `allow_config_write`.
    pub fn editor_write_denied(&self, op: &crate::editor::EditorOp) -> Option<String> {
        let api = &self.config.api;
        if op.touches_files() && !api.allow_config_write {
            return Some("editor file access over the API is disabled; set [api] allow_config_write = true in config.toml".to_string());
        }
        if op.shares_artifacts() && !api.allow_config_write && !api.allow_artifact_write {
            return Some("editor artifact and broadcast over the API are disabled; set [api] allow_artifact_write = true (or allow_config_write = true) in config.toml".to_string());
        }
        None
    }

    /// Why an API-originated editor verb must be refused because its host path leaves the editor's
    /// workspace root (the window's working directory). `None` when allowed or not path-bearing.
    pub fn editor_path_denied(&self, id: Option<crate::pane::PaneId>, op: &crate::editor::EditorOp) -> Option<String> {
        use crate::editor::EditorOp;
        use crate::editor::io;
        let check = |raw: Option<&str>, bound: Option<&std::path::Path>, cwd: &std::path::Path| -> Option<String> {
            let p = match (raw, bound) {
                (Some(r), _) => io::resolve_path(r, cwd).ok()?,
                (None, Some(b)) => b.to_path_buf(),
                _ => return None,
            };
            io::confine_to_root(&p, cwd).err()
        };
        let ed = id.and_then(|i| self.panes.get(&i)).and_then(|p| p.editor());
        match op {
            EditorOp::Open { path: Some(raw) } => check(Some(raw), None, &self.active_pane().resolve_cwd()),
            EditorOp::SaveAs { path, .. } => ed.and_then(|e| check(Some(path), None, &e.cwd)),
            EditorOp::Save { .. } | EditorOp::Menu(crate::editor::MenuOp::Do(crate::editor::MenuCmd::Save)) => {
                ed.and_then(|e| check(None, e.path.as_deref(), &e.cwd))
            }
            _ => None,
        }
    }

    /// Why `action` must be refused for an API-originated caller (config write gate, `[api]`).
    /// Returns `None` when the action is allowed. Local (non-API) callers are never gated.
    pub fn config_write_denied(&self, action: &Action) -> Option<String> {
        // Phase 63: key-profile switches and keyboard-mode changes are mutations too (`keys.profile`,
        // `keys.window_mode`, `menu.open` RPC and the same colon forms over `wm.command`).
        if matches!(action, Action::Keys(KeysOp::Profile(Some(_))) | Action::WindowMode(_) | Action::MenuOpen { .. }) {
            return (!self.config.api.allow_config_write)
                .then(|| "key and mode changes over the API are disabled; set [api] allow_config_write = true in config.toml".to_string());
        }
        // Editor verbs that read or write host files are mutations too (`editor.*` RPC, MCP, `wm.command`).
        if let Action::Editor(op) = action {
            return self.editor_write_denied(op);
        }
        // Sending the prompt draft writes into a pane, and its history is private.
        if let Action::PromptPopup(op) = action {
            return (op.is_sensitive() && !self.config.api.allow_config_write)
                .then(|| "prompt send and history over the API are disabled; set [api] allow_config_write = true in config.toml".to_string());
        }
        // Opening, dropping or driving a host link reaches another machine; only `list` and polling a ticket are reads.
        if let Action::Hosts(op) = action {
            return (!matches!(op, crate::hosts::HostsOp::List | crate::hosts::HostsOp::Result(_)) && !self.config.api.allow_config_write)
                .then(|| "host link changes and calls over the API are disabled; set [api] allow_config_write = true in config.toml".to_string());
        }
        // Changing the speech provider redirects where recorded audio is sent.
        if matches!(action, Action::Voice(crate::action::VoiceOp::SetProvider { .. })) {
            return (!self.config.api.allow_config_write)
                .then(|| "voice provider changes over the API are disabled; set [api] allow_config_write = true in config.toml".to_string());
        }
        // Host files at caller-given paths, pane and clipboard history on disk, and agent messaging.
        let guarded = match action {
            Action::AppearanceManage(AppearanceOp::Import(_) | AppearanceOp::Export(_)) => Some("appearance import and export"),
            Action::ClipboardWindow(ClipboardWindowOp::SetPersist(_)) => Some("clipboard history persistence changes"),
            Action::HistoryToggle(_) | Action::HistoryMaxFiles(_) => Some("command history persistence changes"),
            Action::AgentMail(AgentMailOp::Enable(Some(_))) => Some("agent messaging changes"),
            Action::HistorySave(Some(_)) => Some("history save to a path"),
            Action::PaneFontCommand(sub) if font_reads_source(sub) => Some("font loading from a path or URL"),
            Action::ThemeCommand(sub) if theme_reads_path(sub) => Some("theme import and browse from a path"),
            Action::WindowStyle(sub) if window_theme_reads_path(sub) => Some("theme import and browse from a path"),
            _ => None,
        };
        if let Some(what) = guarded {
            return (!self.config.api.allow_config_write)
                .then(|| format!("{what} over the API are disabled; set [api] allow_config_write = true in config.toml"));
        }
        // DOS lifecycle verbs that download, delete or overwrite images are mutations too.
        let dos_mutates = match action {
            Action::DosSetup { .. } | Action::DosRemove { .. } | Action::DosReset { .. } | Action::DosRestore { .. } => true,
            Action::DosSnapshot { args } => args.first().map(String::as_str) != Some("list"),
            _ => false,
        };
        if dos_mutates {
            return (!self.config.api.allow_config_write)
                .then(|| "DOS setup/remove/reset/snapshot/restore over the API are disabled; set [api] allow_config_write = true in config.toml".to_string());
        }
        // Launching saved commands over the API runs processes: same gate as other launches.
        if matches!(action, Action::RestoreNow(_) | Action::RestoreAll) {
            return (!self.config.api.allow_config_write)
                .then(|| "restore now/all over the API are disabled; set [api] allow_config_write = true in config.toml".to_string());
        }
        // Launching a host process (the system browser) is outside the workspace: gate it for API callers.
        if matches!(
            action,
            Action::WebOpenExternal { .. } | Action::OpenUrl { .. } | Action::UrlMenu(crate::wm::url_open::UrlMenuOp::Pick(_))
        ) {
            return (!self.config.api.allow_config_write)
                .then(|| "opening the system browser over the API is disabled; set [api] allow_config_write = true in config.toml".to_string());
        }
        // Reading the host clipboard image and pasting a file path into a pane is a host-side effect.
        if matches!(action, Action::ClipboardWindow(crate::wm::clipboard_window::ClipboardWindowOp::PasteImage)) {
            return (!self.config.api.allow_clipboard_image)
                .then(|| "image paste over the API is disabled; set [api] allow_clipboard_image = true in config.toml".to_string());
        }
        // Writing to the human's root-capable scratch shell (`quick.cd` / `:quake cd`) is gated off by default.
        if let Action::QuickTerminal(op) = action
            && op.is_pty_write()
        {
            return (!self.config.api.allow_quick_terminal_write).then(|| {
                "quick terminal writes over the API are disabled; set [api] allow_quick_terminal_write = true in config.toml".to_string()
            });
        }
        // Spec 4: only a human resumes auto-unblocking or reviews learned rules (pause stays open to all).
        if let Action::Director(crate::wm::director::op::DirectorOp::Learning(op)) = action
            && matches!(op, LearningOp::AutoResume | LearningOp::RuleApprove { .. } | LearningOp::RuleReject { .. })
        {
            return Some("director auto resume and rule approval/rejection cannot be done over the API".to_string());
        }
        let writes = matches!(action, Action::ConfigSet(..) | Action::ConfigSave | Action::AppearanceSave);
        if !writes {
            return None;
        }
        if let Action::ConfigSet(key, _) = action
            && (key.trim() == "api" || key.trim().starts_with("api."))
        {
            return Some("the [api] section cannot be changed over the API".to_string());
        }
        if let Action::ConfigSet(key, _) = action
            && (key.trim() == "director" || key.trim().starts_with("director."))
        {
            return Some("the [director] section cannot be changed over the API".to_string());
        }
        // Everything else is closed unless listed: API callers may only change how bilterm draws.
        if let Action::ConfigSet(key, _) = action
            && !crate::config::api_settable::is_api_settable(key.trim())
        {
            // The key is caller text: echo it short and without control characters.
            let key = crate::vt::sanitize_display(key.trim(), 80);
            return Some(format!("`{key}` cannot be changed over the API: only appearance settings can be set"));
        }
        if !self.config.api.allow_config_write {
            return Some("config writes over the API are disabled; set [api] allow_config_write = true in config.toml".to_string());
        }
        None
    }

    /// Executor-side gate: typed keys (`pane.send_keys`) skip the check in `apply_automation`.
    /// Returns `true`, having reported why, when an API-originated `action` must not run.
    pub(crate) fn refuse_api_write(&mut self, action: &Action) -> bool {
        if !self.is_api_origin() {
            return false;
        }
        let Some(err) = self.config_write_denied(action) else {
            return false;
        };
        self.record_automation_error(err.clone());
        self.active_pane_mut().set_status_message(Some(err));
        true
    }

    /// `true` while an API-originated action is executing.
    pub fn is_api_origin(&self) -> bool {
        self.api_origin
    }

    /// Directory the running automation action is confined to, if any.
    pub fn automation_confine_dir(&self) -> Option<&Path> {
        self.automation_confine_dir.as_deref()
    }

    /// Records the first error of the running automation action (surfaced by [`Self::apply_automation`]).
    pub fn record_automation_error(&mut self, err: String) {
        self.automation_error.get_or_insert(err);
    }

    /// Swarm / Mission Control HUD / replay engine state (UNI-R01, Phases 69/70).
    pub fn swarm_surface(&self) -> &swarm_surface::SwarmSurface {
        &self.swarm_surface
    }

    /// Mutable swarm / HUD / replay engine state.
    pub fn swarm_surface_mut(&mut self) -> &mut swarm_surface::SwarmSurface {
        &mut self.swarm_surface
    }

    /// Context bus handle (cheap clone shares the store).
    pub fn context_bus(&self) -> &context_bus::ContextBus {
        &self.context_bus
    }

    /// Context bus handle (interior-mutable; same store as [`Self::context_bus`]).
    pub fn context_bus_mut(&mut self) -> &mut context_bus::ContextBus {
        &mut self.context_bus
    }

    /// Per-pane prompt queues.
    pub fn prompt_queue(&self) -> &prompt_queue::PromptQueue {
        &self.prompt_queue
    }

    /// Mutable per-pane prompt queues.
    pub fn prompt_queue_mut(&mut self) -> &mut prompt_queue::PromptQueue {
        &mut self.prompt_queue
    }

    /// Agent-to-agent messaging registry (`AGT-01..03`, Phase 52).
    pub fn agent_mail(&self) -> &agent_mail::AgentMailRegistry {
        &self.agent_mail
    }

    /// Mutable agent-to-agent messaging registry (`AGT-01..03`, Phase 52).
    pub fn agent_mail_mut(&mut self) -> &mut agent_mail::AgentMailRegistry {
        &mut self.agent_mail
    }

    /// Sets whether agent messaging is permitted (`[agents.mail] enabled` / `:agent enable`).
    pub fn set_agent_messaging_enabled(&mut self, enabled: bool) {
        self.agent_mail.set_enabled(enabled);
        self.config.agents.mail.enabled = enabled;
    }

    /// Returns `true` if agent messaging is currently permitted.
    pub fn is_agent_messaging_enabled(&self) -> bool {
        self.agent_mail.is_enabled()
    }

    /// Returns `true` if whole-workspace `.cast` compositor frame recording is active.
    pub fn is_workspace_recording(&self) -> bool {
        self.workspace_recorder
            .lock()
            .map(|g| g.is_some())
            .unwrap_or(false)
    }

    /// Returns `true` if an active whole-workspace `.cast` recorder has captured at least one rendered frame.
    pub fn has_recorded_workspace_frames(&self) -> bool {
        self.workspace_recorder
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|r| r.frame_count() > 0))
            .unwrap_or(false)
    }

    /// Captures a rendered workspace `Buffer` frame into the active `WorkspaceRecorder` (`REC-02`).
    pub fn record_workspace_frame(&self, buf: &Buffer) {
        if let Ok(mut guard) = self.workspace_recorder.lock()
            && let Some(recorder) = guard.as_mut()
        {
            recorder.capture_buffer(buf);
        }
    }

    /// Stops whole-workspace `.cast` recording and writes the `.cast` file to disk (`REC-02`).
    pub fn stop_workspace_recording(&mut self) -> std::io::Result<Option<PathBuf>> {
        let recorder_opt = self
            .workspace_recorder
            .lock()
            .ok()
            .and_then(|mut g| g.take());
        match recorder_opt {
            Some(rec) => rec.stop().map(Some),
            None => Ok(None),
        }
    }

    pub fn is_help_visible(&self) -> bool { matches!(self.modal, Modal::Help { .. }) }

    pub fn help_scroll(&self) -> usize {
        match self.modal {
            Modal::Help { scroll } => scroll,
            _ => 0,
        }
    }

    pub fn is_inspector_visible(&self) -> bool {
        matches!(self.modal, Modal::Inspector { .. })
    }

    pub fn inspector_scroll(&self) -> usize {
        match self.modal {
            Modal::Inspector { scroll } => scroll,
            _ => 0,
        }
    }

    pub fn set_inspector_visible(&mut self, visible: bool) {
        if visible {
            self.modal = Modal::Inspector { scroll: 0 };
        } else if matches!(self.modal, Modal::Inspector { .. }) {
            self.modal = Modal::None;
        }
    }

    pub fn is_palette_visible(&self) -> bool {
        matches!(self.modal, Modal::Palette { .. })
    }

    pub fn palette_state(&self) -> Option<(&str, usize)> {
        match &self.modal {
            Modal::Palette { query, selected } => Some((query.as_str(), *selected)),
            _ => None,
        }
    }

    pub fn open_palette_with_query(&mut self, query: impl Into<String>) {
        self.modal = Modal::Palette {
            query: query.into(),
            selected: 0,
        };
    }

    pub fn menubar_open_category(&self) -> Option<usize> {
        match self.modal {
            Modal::Menubar { category, .. } => Some(category),
            _ => None,
        }
    }

    pub fn menubar_state(&self) -> Option<(usize, usize)> {
        match self.modal {
            Modal::Menubar { category, item } => Some((category, item)),
            _ => None,
        }
    }

    pub fn set_menubar_open_category(&mut self, category: Option<usize>) {
        match category {
            Some(cat) => {
                self.modal = Modal::Menubar {
                    category: cat,
                    item: 0,
                };
            }
            None => {
                if matches!(self.modal, Modal::Menubar { .. }) {
                    self.modal = Modal::None;
                }
            }
        }
    }
}

/// `:font [all|pane <id>] add|file|load <path|url>` and `scan|dir <dir>`.
fn font_reads_source(sub: &str) -> bool {
    let words: Vec<&str> = sub.split_whitespace().collect();
    let rest = match words.first().copied() {
        Some("all") => words.get(1..),
        Some("pane") => words.get(2..),
        _ => words.get(0..),
    };
    matches!(rest, Some(["add" | "file" | "load" | "scan" | "dir", _, ..]))
}

/// A theme argument that names a file rather than a theme. Lexical: nothing is expanded or touched.
fn is_path_like(arg: &str) -> bool {
    let arg = arg.trim().trim_matches('"').trim_matches('\'').to_ascii_lowercase();
    arg.contains(['/', '\\', '*', '~'])
        || arg.starts_with('.')
        || [".itermcolors", ".toml", ".yaml", ".yml"].iter().any(|ext| arg.ends_with(ext))
}

/// `:theme` forms that read a caller-given path. Theme names, pickers and `export` stay open.
fn theme_reads_path(sub: &str) -> bool {
    let words: Vec<&str> = sub.split_whitespace().collect();
    let Some((&first, rest)) = words.split_first() else {
        return false;
    };
    match first {
        "cursor" | "export" | "save" | "config" | "where" => false,
        "import" | "load" | "browse" | "files" | "dir" | "open" | "explorer" => !rest.is_empty(),
        "list" | "ls" | "itermcolors" | "iterm2colors" => {
            !rest.is_empty() && !matches!(rest, ["list" | "ls" | "itermcolors" | "iterm2colors"])
        }
        "global" | "all" => is_path_like(&rest.join(" ")),
        _ => is_path_like(sub),
    }
}

/// `:window theme ...`, under the same rule as [`theme_reads_path`].
fn window_theme_reads_path(sub: &str) -> bool {
    let words: Vec<&str> = sub.split_whitespace().collect();
    let Some((&("theme" | "themes"), rest)) = words.split_first() else {
        return false;
    };
    match rest.first().map(|w| w.to_ascii_lowercase()).as_deref() {
        None | Some("list" | "ls" | "menu" | "itermcolors" | "iterm2colors") => false,
        Some("browse" | "files" | "dir" | "open" | "explorer" | "import" | "load") => rest.len() > 1,
        Some(_) => is_path_like(&rest.join(" ")),
    }
}
