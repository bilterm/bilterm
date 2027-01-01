//! `Action::OpenPath` (`:open-path`, the link menu): open, copy or insert a path seen in a pane.
//!
//! Order, which every verb relies on: refuse control characters, then decide whether the pane is
//! remote (only `Copy`/`Insert` on the raw text, never a look at the local file system), and only
//! then resolve, inspect and classify the local file. [`allowed_verbs`] is the one table that says
//! which verbs a class of file permits; no file reaches a program without passing it.

use std::path::{Path, PathBuf};

use crate::action::Action;
use crate::ext_browser::OpenerPlatform;
use crate::editor::buffer::Pos;
use crate::editor::{EditorOp, EditorState};
use crate::error::{BiltermError, Result as BiltermResult};
use crate::links::{OpenHow, is_hidden_char};
use crate::links::editor::{EditorChoice, batch_refusal, editor_argv, pager_argv, position_refusal, resolve_editor, resolve_pager};
use crate::links::path::ResolveError;
use crate::links::safety::{EntryKind, FileClass, classify_with, current_pathext};
use crate::pane::{CompositePane, PaneId, PromptMode};
use crate::pty::PtyConfig;
use crate::wm::WindowManager;
use crate::wm::split_tree::SplitDirection;
use crate::wm::url_open::{UrlOpenRequest, UrlOpenTarget};

/// Longest path shown in a status or error message.
const MESSAGE_PATH_CAP: usize = 200;

#[path = "open_path_insert.rs"]
mod insert;
#[path = "program_lookup.rs"]
mod program_lookup;
use insert::{Shell, shell_quote};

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

/// Refuses a path whose text could be read, or shown, as something else than it is.
pub(crate) fn refuse_control(path: &str) -> Result<(), String> {
    if path.chars().any(char::is_control) {
        return Err("path contains control characters".to_string());
    }
    // Zero-width and bidirectional format characters: not `is_control`, but never visible.
    if path.chars().any(is_hidden_char) {
        return Err("path contains invisible or direction-changing characters".to_string());
    }
    Ok(())
}

fn shown(path: &str) -> String {
    crate::vt::sanitize_display(path, MESSAGE_PATH_CAP)
}

/// The verbs a file of `class` permits, in menu order. The first one is what
/// [`OpenHow::Default`] means, unless it is `Copy` (then nothing opens the file).
pub(crate) fn allowed_verbs(class: &FileClass) -> &'static [OpenHow] {
    use OpenHow::{App, Copy, Editor, Insert, NewPaneHere, Pager, Reveal};
    match class {
        FileClass::Dir => &[NewPaneHere, Insert, Reveal, Copy],
        FileClass::Text => &[Editor, Pager, App, Reveal, Copy, Insert],
        FileClass::Binary => &[Pager, App, Reveal, Copy, Insert],
        FileClass::Launchable { text: true, .. } => &[Editor, Pager, Copy, Insert],
        FileClass::Launchable { .. } | FileClass::Special => &[Copy, Insert],
    }
}

/// Names the rule that keeps `how` away from a file of `class`.
fn refusal(how: OpenHow, class: &FileClass, path: &str) -> String {
    let why = match class {
        FileClass::Launchable { rule, .. } => format!("a launchable file ({rule})"),
        FileClass::Special => "a special file (device, fifo or socket)".to_string(),
        FileClass::Dir if how == OpenHow::App => "a directory, use reveal".to_string(),
        FileClass::Dir => "a directory".to_string(),
        FileClass::Binary => "a binary file".to_string(),
        FileClass::Text => "a text file".to_string(),
    };
    format!("'{}' is not allowed for {why}: {}", how.as_str(), shown(path))
}

/// The PTY of an editor or pager pane: `argv` is run as it is, never through a shell.
fn program_pane_config(argv: Vec<String>, cwd: PathBuf, rows: u16, cols: u16) -> PtyConfig {
    let mut argv = argv.into_iter();
    let program = argv.next().unwrap_or_default();
    PtyConfig { program, args: argv.collect(), cwd: Some(cwd), rows, cols, ..PtyConfig::default() }
}

/// The system opener call for the classified `path`: open it, or with `reveal` show it in the file
/// manager (on Linux, which cannot select a file, that opens its directory).
fn path_command(platform: OpenerPlatform, path: &Path, reveal: bool) -> (String, Vec<String>) {
    let text = |p: &Path| p.to_string_lossy().into_owned();
    let (program, args) = match (platform, reveal) {
        (OpenerPlatform::Linux, false) => ("xdg-open", vec![text(path)]),
        (OpenerPlatform::Linux, true) => ("xdg-open", vec![text(path.parent().unwrap_or(path))]),
        (OpenerPlatform::MacOs, false) => ("open", vec![text(path)]),
        (OpenerPlatform::MacOs, true) => ("open", vec!["-R".to_string(), text(path)]),
        (OpenerPlatform::Windows, false) => ("explorer", vec![text(path)]),
        (OpenerPlatform::Windows, true) => ("explorer", vec![format!("/select,{}", text(path))]),
    };
    (program.to_string(), args)
}

/// Whether the opener reads `path` as one file name. `explorer` splits at `,` and `=`, so it could
/// open another file than the one that was classified.
pub(crate) fn opener_can_take(platform: OpenerPlatform, path: &str) -> bool {
    platform != OpenerPlatform::Windows || !path.contains([',', '='])
}

/// Inspects and classifies `path` now, and returns its canonical form when `how` is allowed on it.
fn checked(path: &Path, how: OpenHow) -> Result<PathBuf, String> {
    let name = path.to_string_lossy();
    let (target, meta) = crate::links::safety::inspect(path).map_err(|e| format!("cannot inspect {}: {e}", shown(&name)))?;
    let class = classify_with(&target, &meta, OpenerPlatform::current(), &current_pathext());
    if !allowed_verbs(&class).contains(&how) {
        return Err(refusal(how, &class, &target.to_string_lossy()));
    }
    Ok(target)
}

/// The home directory `~/` stands for.
pub(crate) fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from)
}

/// What one verb did.
struct Opened {
    message: String,
    /// The path it applied to.
    path: String,
    /// The program started in a new pane, if any.
    argv: Vec<String>,
}

impl Opened {
    fn new(message: String, path: &str) -> Self {
        Self { message, path: path.to_string(), argv: Vec::new() }
    }
}

impl WindowManager {
    /// `execute_wm` entry point for `Action::OpenPath`. Never quits.
    pub(crate) fn execute_open_path_action(&mut self, action: &Action) -> bool {
        match action {
            Action::OpenPath { path, line, col, how } => self.execute_open_path(path, *line, *col, *how),
            _ => false,
        }
    }

    /// The one pane `:open-path` and `:link-menu` read paths from: the pane with the keyboard. An
    /// API caller who may not write to the quick terminal gets the workspace pane instead.
    pub(crate) fn link_source_pane_id(&self) -> PaneId {
        let barred = self.is_api_origin() && !self.config().api.allow_quick_terminal_write;
        if self.quick_terminal.visible && !barred { 0 } else { self.active_pane_id() }
    }

    /// Runs `how` on `path` as seen in the source pane. Never quits.
    pub fn execute_open_path(&mut self, path: &str, line: Option<u32>, col: Option<u32>, how: OpenHow) -> bool {
        self.open_path_from(self.link_source_pane_id(), path, line, col, how)
    }

    /// Runs `how` on `path` as seen in `pane_id` (its origin and working directory apply).
    pub(crate) fn open_path_from(&mut self, pane_id: PaneId, path: &str, line: Option<u32>, col: Option<u32>, how: OpenHow) -> bool {
        let result = self.run_open_path(pane_id, path, line, col, how);
        self.report_open_path(result, path)
    }

    fn report_open_path(&mut self, result: Result<Opened, String>, path: &str) -> bool {
        let (ok, msg, used, argv) = match result {
            Ok(o) => (true, format!("Open path: {}", o.message), o.path, o.argv),
            Err(e) => (false, format!("Open path: {e}"), path.to_string(), Vec::new()),
        };
        if !ok {
            self.record_automation_error(msg.clone());
        }
        let json = |s: &str| crate::api::JsonValue::String(s.to_string()).to_json_string();
        let argv = match argv.is_empty() {
            true => String::new(),
            false => format!(",\"argv\":[{}]", argv.iter().map(|a| json(a)).collect::<Vec<_>>().join(",")),
        };
        self.set_command_data(format!("{{\"ok\":{ok},\"message\":{},\"path\":{}{argv}}}", json(&msg), json(&used)));
        self.active_pane_mut().set_status_message(Some(msg));
        false
    }

    /// Resolves `path` as seen in local pane `pane_id`, then inspects and classifies it. The
    /// returned path is canonical and absolute: use it, not `path`, from here on.
    pub(crate) fn inspect_pane_path(&self, pane_id: PaneId, path: &str) -> Result<(PathBuf, EntryKind, FileClass), String> {
        let cwd = self.source_pane(pane_id).ok_or("the pane is gone")?.known_cwd();
        let full = crate::links::path::resolve(path, cwd.as_deref(), home_dir().as_deref()).map_err(|e| match e {
            ResolveError::NoCwd => format!("the pane's working directory is unknown, give an absolute path: {}", shown(path)),
            ResolveError::NotFound => format!("no such file or directory: {}", shown(path)),
            ResolveError::NotResponding => crate::fs_guard::not_responding(Path::new(&shown(path))),
        })?;
        let (full, meta) = crate::links::safety::inspect(&full).map_err(|e| format!("cannot inspect {}: {e}", shown(path)))?;
        let class = classify_with(&full, &meta, OpenerPlatform::current(), &current_pathext());
        Ok((full, meta.kind, class))
    }

    fn run_open_path(&mut self, pane_id: PaneId, path: &str, line: Option<u32>, col: Option<u32>, how: OpenHow) -> Result<Opened, String> {
        refuse_control(path)?;
        if path.is_empty() {
            return Err("no path given".to_string());
        }
        // `0` is the quick terminal, which floats over the active pane.
        let remote = self.pane_origin(pane_id).is_remote()
            || (pane_id == 0 || pane_id == self.active_pane_id()) && self.link_source_is_remote();
        // Neither is a path looked up for an API caller who may not learn about host files.
        if remote || self.api_path_blind() {
            return match how {
                OpenHow::Copy => self.copy_path(pane_id, path),
                OpenHow::Insert => self.insert_into_pane(pane_id, &shell_quote(path, Shell::Remote)?, path),
                _ if remote => Err(format!("path is on a remote host, only copy and insert work: {}", shown(path))),
                _ => Err("opening paths over the API needs [api] allow_config_write = true".to_string()),
            };
        }
        let (full_path, kind, class) = self.inspect_pane_path(pane_id, path)?;
        let full = full_path.to_str().ok_or("path is not valid UTF-8")?;
        // The resolved name is what gets typed or passed on, and it may differ from what was asked.
        refuse_control(full)?;
        let verbs = allowed_verbs(&class);
        let verb = match how {
            OpenHow::Default => verbs.first().copied().filter(|v| *v != OpenHow::Copy).ok_or_else(|| refusal(how, &class, full))?,
            other if verbs.contains(&other) => other,
            other => return Err(refusal(other, &class, full)),
        };
        // New panes go beside a workspace pane; only typing goes to the quick terminal.
        let beside = if pane_id == 0 { self.active_pane_id() } else { pane_id };
        match verb {
            OpenHow::Copy => self.copy_path(pane_id, full),
            OpenHow::Insert => {
                let text = match kind {
                    EntryKind::Dir => format!("cd {} ", shell_quote(full, Shell::local())?),
                    _ => shell_quote(full, Shell::local())?,
                };
                self.insert_into_pane(pane_id, &text, full)
            }
            OpenHow::Editor => self.open_in_editor(beside, &full_path, full, line, col),
            OpenHow::Pager => {
                let argv = resolve_pager(&self.config().links.pager, std::env::var("PAGER").ok().as_deref());
                // `full` is canonical and absolute, so it cannot be read as an option
                // (`pager_argv` adds no `--`).
                let argv = pager_argv(&argv, full, line);
                self.open_in_program(beside, argv, &full_path, full)
            }
            OpenHow::NewPaneHere => {
                self.focus_and_raise(beside);
                self.split_focused_in(SplitDirection::Vertical, Some(full_path.clone())).map_err(|e| e.to_string())?;
                Ok(Opened::new(format!("new pane in {}", shown(full)), full))
            }
            OpenHow::App | OpenHow::Reveal => self.open_outside(&full_path, verb),
            // Resolved to a real verb above.
            OpenHow::Default => Err(refusal(verb, &class, full)),
        }
    }

    /// An API caller without the write gate: paths are only text to it.
    pub(crate) fn api_path_blind(&self) -> bool {
        self.is_api_origin() && !self.config().api.allow_config_write
    }

    /// Gives a file to the system opener (`App`) or shows it in the file manager (`Reveal`). The
    /// file is classified again here, at launch time.
    fn open_outside(&mut self, path: &Path, how: OpenHow) -> Result<Opened, String> {
        // Before every route: the client, the test seam and the real launch.
        if std::env::var_os("BILTERM_NO_BROWSER").is_some() {
            return Err("BILTERM_NO_BROWSER is set".to_string());
        }
        let target = checked(path, how)?;
        let reveal = how == OpenHow::Reveal;
        let full = target.to_str().ok_or("path is not valid UTF-8")?;
        if let UrlOpenTarget::Client { local_files, .. } = &self.url_open.target {
            if !local_files {
                return Err("only a local client may open files".to_string());
            }
            // The client is given the directory to show, which is checked like any target.
            let open = match reveal {
                true => checked(target.parent().unwrap_or(&target), how)?,
                false => target.clone(),
            };
            let url = crate::links::fileurl::gate_file_url(&crate::links::fileurl::file_url_for(&open))?;
            let message = self.dispatch_url_open(UrlOpenRequest { url, browser: None })?;
            return Ok(Opened::new(message, full));
        }
        let platform = OpenerPlatform::current();
        if !opener_can_take(platform, full) {
            return Err(format!("the file manager would misread ',' or '=' in this path: {}", shown(full)));
        }
        if reveal && platform == OpenerPlatform::Linux {
            checked(target.parent().unwrap_or(&target), how)?;
        }
        let (program, args) = path_command(platform, &target, reveal);
        let verb = if reveal { "revealed" } else { "opened" };
        let done = Opened::new(format!("{verb} {}", shown(full)), full);
        if let Some(launch) = self.url_open.launcher.as_mut() {
            launch(&program, &args)?;
        } else if self.is_headless() {
            return Ok(Opened::new(format!("would have {verb} {} (headless)", shown(full)), full));
        } else {
            crate::ext_browser::spawn_detached(&program, &args).map_err(|e| format!("could not launch {program}: {e}"))?;
        }
        Ok(done)
    }

    /// `full` must be the canonical absolute path from [`Self::inspect_pane_path`].
    fn open_in_editor(&mut self, pane_id: PaneId, full_path: &Path, full: &str, line: Option<u32>, col: Option<u32>) -> Result<Opened, String> {
        let env = |name| std::env::var(name).ok();
        match resolve_editor(&self.config().links.editor, env("VISUAL").as_deref(), env("EDITOR").as_deref()) {
            EditorChoice::External(argv) => {
                if let Some(why) = position_refusal(&argv, full) {
                    return Err(format!("{why}: {}", shown(full)));
                }
                // `full` is canonical and absolute, so it cannot be read as an option
                // (`editor_argv` adds no `--`).
                let argv = editor_argv(&argv, full, line, col);
                self.open_in_program(pane_id, argv, full_path, full)
            }
            EditorChoice::Builtin => {
                self.focus_and_raise(pane_id);
                // The same workspace confinement as `editor.open` over the API.
                if self.is_api_origin()
                    && let Some(denied) = self.editor_path_denied(None, &EditorOp::Open { path: Some(full.to_string()) })
                {
                    return Err(denied);
                }
                let mut ed = EditorState::open_file(full_path)?;
                if let Some(line) = line {
                    ed.goto_line(line as usize);
                    let col = col.map_or(0, |c| c.saturating_sub(1) as usize);
                    ed.buf.cursor = ed.buf.clamp(Pos { line: ed.buf.cursor.line, col });
                }
                self.spawn_editor_pane(ed).map_err(|e| e.to_string())?;
                Ok(Opened::new(format!("editing {}", shown(full)), full))
            }
        }
    }

    /// Runs `argv` in a new pane beside `pane_id`, in the directory of the file.
    fn open_in_program(&mut self, pane_id: PaneId, argv: Vec<String>, full_path: &Path, full: &str) -> Result<Opened, String> {
        let cwd = full_path.parent().unwrap_or(full_path).to_path_buf();
        self.spawn_program_pane(pane_id, argv.clone(), cwd, full).map_err(|e| format!("cannot start {}: {e}", shown(&argv[0])))?;
        Ok(Opened { argv, ..Opened::new(format!("opened {}", shown(full)), full) })
    }

    /// A pane whose program is `argv`; it closes like any other pane when the program exits.
    /// Model-only managers create the pane without a PTY. `file` is the opened file, as in `argv`.
    fn spawn_program_pane(&mut self, pane_id: PaneId, argv: Vec<String>, cwd: PathBuf, file: &str) -> BiltermResult<PaneId> {
        if argv.is_empty() {
            return Err(BiltermError::Config("no program to run".to_string()));
        }
        // What is started for real is looked up first, so that a failure changes nothing.
        let mut run = argv;
        if !self.model_only_panes() {
            let found = program_lookup::find_program(&run[0], std::env::var_os("PATH").as_deref()).map_err(BiltermError::Config)?;
            run[0] = found.into_os_string().into_string().map_err(|_| BiltermError::Config("program path is not valid UTF-8".to_string()))?;
        }
        // Checked on the program that would really run: a bare name may resolve to a `.cmd`.
        if let Some(why) = batch_refusal(&run, file) {
            return Err(BiltermError::Config(why));
        }
        let (focused, zoomed) = (self.active_pane_id(), self.zoomed_pane);
        self.focus_and_raise(pane_id);
        // `no_pty`: no spare shell is started only to be replaced.
        let id = self.split_focused_with(SplitDirection::Vertical, Some(cwd.clone()), true)?;
        if !self.model_only_panes() {
            let (rows, cols) = self.panes.get(&id).map(|p| p.vt().size()).unwrap_or(self.default_size);
            let mut live = match CompositePane::spawn(id, program_pane_config(run, cwd, rows, cols)) {
                Ok(pane) => pane,
                Err(e) => {
                    self.remove_pane(id);
                    self.focus_and_raise(focused);
                    self.zoomed_pane = zoomed;
                    return Err(e);
                }
            };
            Self::attach_history(&mut live, &self.config.history_settings());
            live.set_scroll_mode_from_config(self.config.scroll_mode);
            live.font_options_mut().scale_pct = Some(100);
            self.panes.insert(id, live);
            self.reflow_default_viewport();
        }
        if let Some(pane) = self.panes.get_mut(&id) {
            pane.set_prompt_mode(PromptMode::RegularTerminal);
        }
        Ok(id)
    }

    /// The pane a path was seen in; `0` is the quick terminal.
    pub(crate) fn source_pane(&self, id: PaneId) -> Option<&CompositePane> {
        if id == 0 { Some(&self.quick_terminal.pane) } else { self.pane(id) }
    }

    pub(crate) fn source_pane_mut(&mut self, id: PaneId) -> Option<&mut CompositePane> {
        if id == 0 { Some(&mut self.quick_terminal.pane) } else { self.pane_mut(id) }
    }

    fn copy_path(&mut self, pane_id: PaneId, path: &str) -> Result<Opened, String> {
        self.source_pane_mut(pane_id).ok_or("the pane is gone")?.record_yank(path);
        self.sync_clipboard_records();
        Ok(Opened::new(format!("copied {}", shown(path)), path))
    }
}

#[cfg(test)]
#[path = "open_path_tests.rs"]
mod tests;
