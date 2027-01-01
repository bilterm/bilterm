//! Popup prompt editor (`:compose`, `Ctrl+X End`, `Ctrl+Alt+Space`): a floating editor over the
//! panes for long prompts typed to AI coding agents.
//!
//! - One draft, autosaved privately (`prompt/draft.md` next to the sessions directory); it survives
//!   hide and restart.
//! - `send` pastes the draft into the pane the popup was opened from (one bracketed paste, no
//!   `Enter`); `submit` also presses `Enter`. Multi-line text is never written to a pane that has
//!   not enabled bracketed paste.
//! - Sent prompts are kept newest-last in `prompt/history.jsonl` (`0600`) for reuse.
//!
//! The popup is `Modal::PromptPopup`; the text itself is an ordinary scratchpad [`EditorState`].

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use super::{Modal, WindowManager};
use crate::api::JsonValue;
use crate::editor::{EditorState, io};
use crate::pane::CompositePane;
use crate::pty::line_discipline::InputRoutingMode;

/// Sent prompts kept in the history.
pub const MAX_HISTORY: usize = 100;
/// Largest prompt that can be sent (and recorded).
pub const MAX_PROMPT_BYTES: usize = 256 * 1024;
/// Oldest history entries are dropped to keep the file readable by [`io::load`].
const MAX_HISTORY_BYTES: usize = 2 * 1024 * 1024;

pub const PROMPT_USAGE: &str =
    "Usage: :compose [toggle|open|hide|send|submit|history|recall <n>|forget <n>|clear-history]";

/// The `:compose` operation (`Action::PromptPopup`). History numbers are 1-based, newest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptPopupOp {
    Toggle,
    Open,
    Hide,
    /// Paste the draft into the target pane without pressing `Enter`.
    Send,
    /// Paste and press `Enter`.
    Submit,
    /// Open the popup on the list of sent prompts.
    History,
    Recall(usize),
    Forget(usize),
    ClearHistory,
}

impl PromptPopupOp {
    /// Canonical `:compose` form; parsing it yields `self` again.
    pub fn colon_form(&self) -> String {
        match self {
            Self::Toggle => ":compose".into(),
            Self::Open => ":compose open".into(),
            Self::Hide => ":compose hide".into(),
            Self::Send => ":compose send".into(),
            Self::Submit => ":compose submit".into(),
            Self::History => ":compose history".into(),
            Self::Recall(n) => format!(":compose recall {n}"),
            Self::Forget(n) => format!(":compose forget {n}"),
            Self::ClearHistory => ":compose clear-history".into(),
        }
    }

    /// Parses `:compose ...`; `None` when `head` is not ours.
    pub fn parse(head: &str, parts: &[&str]) -> Option<Result<Self, String>> {
        if head != "compose" {
            return None;
        }
        let number = |s: &str| s.parse::<usize>().ok().filter(|n| *n > 0);
        let op = match parts.get(1..).unwrap_or_default() {
            [] | ["toggle"] => Some(Self::Toggle),
            ["open"] => Some(Self::Open),
            ["hide" | "close"] => Some(Self::Hide),
            ["send"] => Some(Self::Send),
            ["submit"] => Some(Self::Submit),
            ["history"] => Some(Self::History),
            ["recall", n] => number(n).map(Self::Recall),
            ["forget", n] => number(n).map(Self::Forget),
            ["clear-history"] => Some(Self::ClearHistory),
            _ => None,
        };
        Some(op.ok_or_else(|| PROMPT_USAGE.to_string()))
    }

    /// Ops that read the private history or write into a pane: refused for API callers by default.
    pub fn is_sensitive(&self) -> bool {
        !matches!(self, Self::Toggle | Self::Open | Self::Hide)
    }
}

/// The pane the popup was opened from; never re-resolved to another pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PromptTarget {
    /// `pane_key` (id plus spawn generation, so a reused id is not mistaken for the old pane).
    Pane(String),
    /// Quick terminal, by spawn generation.
    Quick(u64),
}

/// The open history list: entries newest first.
pub struct PromptHistoryView {
    pub entries: Vec<String>,
    pub selected: usize,
}

/// State of the popup. Visibility is `Modal::PromptPopup`.
#[derive(Default)]
pub(crate) struct PromptPopup {
    /// Loaded on first use. `RefCell` because painting scrolls the editor's view.
    editor: Option<RefCell<EditorState>>,
    target: Option<PromptTarget>,
    history: Option<PromptHistoryView>,
}

impl Drop for PromptPopup {
    /// Last line of defence for the draft on any exit path.
    fn drop(&mut self) {
        if let Some(ed) = self.editor.as_mut().map(RefCell::get_mut)
            && ed.autosave_pending()
        {
            let _ = ed.autosave();
        }
    }
}

/// Prompt text as it goes to a pane: LF line ends, no control characters, no trailing newline
/// (a trailing newline would press `Enter` in a pane without bracketed paste).
fn wire_text(draft: &str) -> String {
    let text: String = draft
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|c| matches!(c, '\n' | '\t') || !c.is_control())
        .collect();
    text.trim_end_matches('\n').to_string()
}

/// Puts `text` into `pane`. `submit` also presses `Enter`. Returns what happened, for the status
/// line. Nothing is written when the pane cannot take the text safely.
fn deliver(pane: &mut CompositePane, text: &str, submit: bool) -> Result<&'static str, String> {
    pane.refresh_line_discipline();
    let ld = *pane.line_discipline();
    if pane.editor().is_some() || pane.browser_canvas().is_some() {
        return Err("that window does not take terminal input".into());
    }
    if pane.has_exited() {
        return Err("that pane's program has exited".into());
    }
    if pane.is_read_only() {
        return Err("that pane is locked read-only (:lock off)".into());
    }
    if pane.is_active_canvas_password_prompt() || (ld.canonical_mode && !ld.echo_enabled) {
        return Err("that pane is asking for a password".into());
    }
    let routing = pane.effective_routing_mode();
    if !submit && routing == InputRoutingMode::CommandPrompt {
        // Bilterm's floating prompt: nothing reaches the program until the user presses Enter.
        pane.prompt_mut().insert_str(text);
        return Ok("placed in the pane's command prompt");
    }
    if pane.vt().is_bracketed_paste() {
        let mut bytes = Vec::with_capacity(text.len() + 13);
        bytes.extend_from_slice(b"\x1b[200~");
        bytes.extend_from_slice(text.as_bytes());
        bytes.extend_from_slice(b"\x1b[201~");
        if submit {
            bytes.push(b'\r');
        }
        pane.vt_mut().reset_scrollback();
        pane.write_to_pty(&bytes).map_err(|e| e.to_string())?;
    } else if text.contains('\n') {
        return Err("that pane has no bracketed paste: multi-line text would run line by line".into());
    } else if submit && routing == InputRoutingMode::CommandPrompt {
        pane.submit_command(text).map_err(|e| e.to_string())?;
    } else {
        let mut bytes = text.as_bytes().to_vec();
        if submit {
            bytes.push(b'\r');
        }
        pane.vt_mut().reset_scrollback();
        pane.write_to_pty(&bytes).map_err(|e| e.to_string())?;
    }
    Ok(if submit { "submitted" } else { "pasted (not submitted: press Enter)" })
}

/// Sent prompts, oldest first. A missing file is an empty history; an unreadable one is an error
/// so that it is never overwritten.
fn load_history(file: &Path) -> Result<Vec<String>, String> {
    let Some(loaded) = io::load(file)? else { return Ok(Vec::new()) };
    Ok(loaded
        .text
        .lines()
        .filter_map(|l| JsonValue::parse(l)?.get("text")?.as_str().map(str::to_string))
        .collect())
}

fn save_history(file: &Path, entries: &[String]) -> Result<(), String> {
    let mut lines: Vec<String> = Vec::new();
    let mut total = 0;
    for e in entries.iter().rev().take(MAX_HISTORY) {
        let line = JsonValue::obj([("text", JsonValue::String(e.clone()))]).to_json_string();
        total += line.len() + 1;
        if total > MAX_HISTORY_BYTES && !lines.is_empty() {
            break;
        }
        lines.push(line);
    }
    lines.reverse();
    let mut out = lines.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    if let Some(dir) = file.parent() {
        io::ensure_scratch_dir(dir).map_err(|e| e.to_string())?;
    }
    crate::secure_fs::write_private_file(file, out.as_bytes()).map_err(|e| e.to_string())
}

impl WindowManager {
    pub fn is_prompt_popup_visible(&self) -> bool {
        matches!(self.modal, Modal::PromptPopup)
    }

    /// The popup's draft editor, once loaded.
    pub fn prompt_popup_editor(&self) -> Option<&RefCell<EditorState>> {
        self.prompt_popup.editor.as_ref()
    }

    pub fn prompt_popup_editor_mut(&mut self) -> Option<&mut EditorState> {
        self.prompt_popup.editor.as_mut().map(RefCell::get_mut)
    }

    /// Draft text ("" before the popup is first used).
    pub fn prompt_popup_text(&self) -> String {
        self.prompt_popup.editor.as_ref().map_or_else(String::new, |e| e.borrow().buf.text())
    }

    pub fn prompt_popup_history(&self) -> Option<&PromptHistoryView> {
        self.prompt_popup.history.as_ref()
    }

    pub(crate) fn prompt_popup_history_mut(&mut self) -> &mut Option<PromptHistoryView> {
        &mut self.prompt_popup.history
    }

    /// `#<id> <title>` of the send target, or `None` when it is gone.
    pub fn prompt_popup_target_label(&self) -> Option<String> {
        match self.prompt_popup.target.as_ref()? {
            PromptTarget::Pane(key) => {
                let id = self.resolve_pane_key(key).ok()?;
                Some(format!("#{id} {}", self.pane(id)?.title()))
            }
            PromptTarget::Quick(generation) => (self.quick_terminal.pane.spawn_generation() == *generation).then(|| "quick terminal".to_string()),
        }
    }

    fn prompt_dir(&self) -> Result<PathBuf, String> {
        let sessions = self.resolve_session_dir().map_err(|e| e.to_string())?;
        Ok(sessions.parent().map_or_else(|| sessions.join("prompt"), |p| p.join("prompt")))
    }

    fn current_prompt_target(&self) -> Option<PromptTarget> {
        if self.quick_terminal.visible {
            Some(PromptTarget::Quick(self.quick_terminal.pane.spawn_generation()))
        } else {
            self.pane_key(self.active_pane_id()).map(PromptTarget::Pane)
        }
    }

    /// Loads the draft, or re-reads it when another bilterm changed it and nothing is unsaved here.
    fn load_prompt_draft(&mut self) -> Result<(), String> {
        let file = io::scratch_file(&self.prompt_dir()?, "draft")?;
        if let Some(ed) = self.prompt_popup.editor.as_mut().map(RefCell::get_mut) {
            let on_disk = io::load(&file)?.map(|l| l.text).unwrap_or_default();
            if ed.autosave_pending() || on_disk.trim_end_matches('\n') == ed.buf.text().trim_end_matches('\n') {
                return Ok(());
            }
        }
        // An unreadable draft must not be replaced by an empty buffer.
        io::load(&file)?;
        let mut ed = EditorState::open_scratch("prompt", file);
        ed.embedded = true;
        ed.cwd = self.active_pane().resolve_cwd();
        ed.goto_line(ed.buf.line_count());
        ed.buf.cursor = ed.buf.end_pos();
        self.prompt_popup.editor = Some(RefCell::new(ed));
        let marked = self.draft_mark_file().is_ok_and(|f| f.exists());
        self.draft_loaded(marked);
        Ok(())
    }

    /// Exists while the saved draft has text of an API caller, so that a restart keeps the mark.
    fn draft_mark_file(&self) -> Result<PathBuf, String> {
        Ok(self.prompt_dir()?.join("draft-typed-over-api"))
    }

    pub(crate) fn save_draft_mark(&mut self, on: bool) {
        let saved = self.draft_mark_file().and_then(|file| match on {
            true => {
                if let Some(dir) = file.parent() {
                    io::ensure_scratch_dir(dir).map_err(|e| e.to_string())?;
                }
                crate::secure_fs::write_private_file(&file, b"").map_err(|e| e.to_string())
            }
            false => match std::fs::remove_file(&file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                _ => Ok(()),
            },
        });
        if let Err(e) = saved {
            tracing::warn!(error = %e, "prompt draft: API mark not saved");
        }
    }

    pub(crate) fn prompt_draft_version(&self) -> Option<(u64, u64)> {
        self.prompt_popup.editor.as_ref().map(|e| e.borrow().buf.version())
    }

    fn open_prompt_popup(&mut self) -> Result<(), String> {
        if self.is_prompt_popup_visible() {
            return Ok(());
        }
        self.load_prompt_draft()?;
        self.prompt_popup.target = self.current_prompt_target();
        self.prompt_popup.history = None;
        if let Some(ed) = self.prompt_popup_editor_mut() {
            ed.message = None;
        }
        self.release_keyboard();
        self.modal = Modal::PromptPopup;
        Ok(())
    }

    /// Writes the draft if it changed; failures are shown in the editor's status line.
    pub(crate) fn flush_prompt_draft(&mut self) {
        if let Some(ed) = self.prompt_popup_editor_mut()
            && ed.autosave_pending()
            && let Err(e) = ed.autosave()
        {
            ed.message = Some(format!("draft not saved: {e}"));
        }
    }

    /// Periodic debounced draft autosave; `true` when the screen should be repainted.
    pub(crate) fn prompt_popup_tick(&mut self) -> bool {
        match self.prompt_popup_editor_mut() {
            Some(ed) if ed.autosave_due() => match ed.autosave() {
                Ok(()) => false,
                Err(e) => {
                    ed.message = Some(format!("draft not saved: {e}"));
                    true
                }
            },
            _ => false,
        }
    }

    fn hide_prompt_popup(&mut self) {
        self.flush_prompt_draft();
        self.settle_api_typed();
        self.prompt_popup.history = None;
        if self.is_prompt_popup_visible() {
            self.close_modal();
        }
    }

    fn history_file(&self) -> Result<PathBuf, String> {
        Ok(self.prompt_dir()?.join("history.jsonl"))
    }

    /// Sent prompts, newest first.
    fn sent_prompts(&self) -> Result<Vec<String>, String> {
        let mut all = load_history(&self.history_file()?)?;
        all.reverse();
        Ok(all)
    }

    fn send_prompt(&mut self, submit: bool) -> Result<String, String> {
        let visible = self.is_prompt_popup_visible();
        self.load_prompt_draft()?;
        let target = if visible { self.prompt_popup.target.clone() } else { self.current_prompt_target() };
        let draft = self.prompt_popup_text();
        let text = wire_text(&draft);
        if text.trim().is_empty() {
            return Err("nothing to send: the draft is empty".into());
        }
        if text.len() > MAX_PROMPT_BYTES {
            return Err(format!("draft is {} bytes; at most {MAX_PROMPT_BYTES} can be sent", text.len()));
        }
        let gone = "the pane this was opened from is closed or in another session; draft kept (Esc, then reopen over the target pane)";
        let (what, place) = match target.ok_or(gone)? {
            PromptTarget::Pane(key) => {
                let id = self.resolve_pane_key(&key).map_err(|_| gone)?;
                let pane = self.pane_mut(id).ok_or(gone)?;
                (deliver(pane, &text, submit)?, format!("pane #{id}"))
            }
            PromptTarget::Quick(generation) => {
                if self.quick_terminal.pane.spawn_generation() != generation {
                    return Err(gone.into());
                }
                if self.is_api_origin() && !self.config.api.allow_quick_terminal_write {
                    return Err(crate::wm::wm_accessors::QUICK_WRITE_DISABLED.into());
                }
                self.quick_terminal.visible = true;
                (deliver(&mut self.quick_terminal.pane, &text, submit)?, "the quick terminal".into())
            }
        };
        let done = format!("prompt {what}: {place}");
        // Record before clearing: if the history cannot be written the draft stays.
        let recorded = self.history_file().and_then(|file| {
            let mut all = load_history(&file)?;
            all.retain(|e| e != &draft);
            all.push(draft.clone());
            save_history(&file, &all)
        });
        let message = match recorded {
            Ok(()) => {
                if let Some(ed) = self.prompt_popup_editor_mut() {
                    ed.buf.select_all();
                    ed.buf.insert("");
                }
                done
            }
            Err(e) => format!("{done}; history not saved ({e}), draft kept"),
        };
        self.hide_prompt_popup();
        Ok(message)
    }

    fn recall_prompt(&mut self, n: usize) -> Result<String, String> {
        let entry = self.sent_prompts()?.into_iter().nth(n.wrapping_sub(1)).ok_or_else(|| format!("no history entry {n}"))?;
        self.open_prompt_popup()?;
        self.prompt_popup.history = None;
        if let Some(ed) = self.prompt_popup_editor_mut() {
            let replaced = !ed.buf.text().is_empty();
            ed.buf.select_all();
            ed.buf.insert(&entry);
            let note = if replaced { "recalled (Ctrl+Z restores your draft)" } else { "recalled" };
            ed.message = Some(note.into());
        }
        Ok(format!("recalled prompt {n}"))
    }

    fn forget_prompt(&mut self, n: usize) -> Result<String, String> {
        let file = self.history_file()?;
        let mut all = load_history(&file)?;
        let index = all.len().checked_sub(n).filter(|_| n > 0).ok_or_else(|| format!("no history entry {n}"))?;
        all.remove(index);
        save_history(&file, &all)?;
        if let Some(view) = self.prompt_popup.history.as_mut() {
            all.reverse();
            view.selected = view.selected.min(all.len().saturating_sub(1));
            view.entries = all;
        }
        Ok(format!("forgot prompt {n}"))
    }

    /// Executes `Action::PromptPopup`. Outcomes go to the status bar (and the popup while open).
    pub fn apply_prompt_popup_op(&mut self, op: PromptPopupOp) {
        if matches!(op, PromptPopupOp::Send | PromptPopupOp::Submit) && !self.is_api_origin() {
            // Loading also finds out whether a saved draft is an API caller's.
            let _ = self.load_prompt_draft();
            if self.draft_is_api_typed() {
                return self.run_api_typed(true, |wm| wm.apply_prompt_popup_op(op));
            }
        }
        if op.is_sensitive() && self.is_api_origin() && !self.config.api.allow_config_write {
            return self.prompt_popup_failed(
                "prompt send and history over the API are disabled; set [api] allow_config_write = true in config.toml".into(),
            );
        }
        let visible = self.is_prompt_popup_visible();
        let result = match op {
            PromptPopupOp::Toggle if visible => {
                self.hide_prompt_popup();
                Ok(None)
            }
            PromptPopupOp::Toggle | PromptPopupOp::Open => self.open_prompt_popup().map(|()| None),
            PromptPopupOp::Hide => {
                self.hide_prompt_popup();
                Ok(None)
            }
            PromptPopupOp::Send => self.send_prompt(false).map(Some),
            PromptPopupOp::Submit => self.send_prompt(true).map(Some),
            PromptPopupOp::History => self.open_prompt_popup().and_then(|()| {
                let entries = self.sent_prompts()?;
                self.prompt_popup.history = Some(PromptHistoryView { entries, selected: 0 });
                Ok(None)
            }),
            PromptPopupOp::Recall(n) => self.recall_prompt(n).map(Some),
            PromptPopupOp::Forget(n) => self.forget_prompt(n).map(Some),
            PromptPopupOp::ClearHistory => self.history_file().and_then(|f| save_history(&f, &[])).map(|()| {
                if let Some(view) = self.prompt_popup.history.as_mut() {
                    view.entries.clear();
                    view.selected = 0;
                }
                Some("prompt history cleared".to_string())
            }),
        };
        match result {
            Ok(Some(message)) => self.active_pane_mut().set_status_message(Some(message)),
            Ok(None) => {}
            Err(e) => self.prompt_popup_failed(e),
        }
    }

    fn prompt_popup_failed(&mut self, message: String) {
        let message = format!("prompt: {message}");
        self.record_automation_error(message.clone());
        if self.is_prompt_popup_visible()
            && let Some(ed) = self.prompt_popup_editor_mut()
        {
            ed.message = Some(message.clone());
        }
        self.active_pane_mut().set_status_message(Some(message));
    }
}

#[cfg(test)]
#[path = "prompt_popup_tests.rs"]
mod tests;
