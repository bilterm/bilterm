//! Text an API caller typed but did not submit. It runs with API rights whoever presses `Enter`,
//! until it is emptied, like a script that was edited over the API.
//!
//! A pane prompt keeps its own mark (`FloatingPromptState::is_api_typed`), set where its text
//! changes. The palette query, the `:commands` query, the `:compose` draft and the Director
//! Console's reply are compared before and after everything an API caller does, so a new way to
//! change them needs no code here.

use super::{Modal, WindowManager};

/// Added to a refusal, so that the person at the keyboard knows why theirs was refused.
const RIGHTS_NOTE: &str = "; this text was typed over the API, so it has API rights: empty it and type it yourself";

#[derive(Clone, Default, PartialEq, Eq)]
struct Held {
    /// Query and selected row: `Enter` runs either.
    palette: (String, usize),
    commands: (String, usize),
    /// Buffer version; `None` before the draft is first loaded.
    draft: Option<(u64, u64)>,
    reply: String,
}

#[derive(Default)]
pub(crate) struct ApiTyped {
    palette: bool,
    commands: bool,
    draft: bool,
    reply: bool,
    /// What the holders had when the API caller's turn began.
    before: Option<Held>,
}

impl WindowManager {
    /// `true` while an API caller acts. An attached terminal's actions have API rights too.
    pub(crate) fn api_is_typing(&self) -> bool {
        self.api_edits_script()
    }

    /// Called at every change of who is acting.
    pub(crate) fn sync_api_typing(&mut self) {
        let typing = self.api_is_typing();
        crate::pane::api_write::set_typing(typing);
        if typing && self.api_typed.before.is_none() {
            self.api_typed.before = Some(self.held_text());
        } else if !typing && let Some(before) = self.api_typed.before.take() {
            let now = self.held_text();
            self.api_typed.palette |= now.palette != before.palette;
            self.api_typed.commands |= now.commands != before.commands;
            self.api_typed.reply |= now.reply != before.reply;
            if now.draft != before.draft && !self.api_typed.draft {
                self.api_typed.draft = true;
                self.save_draft_mark(true);
            }
            self.settle_api_typed();
        }
    }

    fn held_text(&self) -> Held {
        let commands = self.command_window();
        Held {
            palette: self.palette_state().map(|(q, s)| (q.to_string(), s)).unwrap_or_default(),
            commands: (commands.query.clone(), commands.selected),
            draft: self.prompt_draft_version(),
            reply: self.director().console.reply_text.clone(),
        }
    }

    /// Forgets the mark of a holder that is empty now. Asked before each key and paste, so what is
    /// typed into an emptied holder is the person's own.
    pub(crate) fn settle_api_typed(&mut self) {
        let marks = &self.api_typed;
        if !(marks.palette || marks.commands || marks.reply || marks.draft) {
            return;
        }
        let now = self.held_text();
        let unused = (String::new(), 0);
        self.api_typed.palette &= now.palette != unused;
        self.api_typed.commands &= now.commands != unused;
        self.api_typed.reply &= !now.reply.is_empty();
        if self.api_typed.draft && now.draft.is_some() && self.prompt_popup_text().is_empty() {
            self.api_typed.draft = false;
            self.save_draft_mark(false);
        }
    }

    /// The draft was (re)loaded from disk: that is no edit, and its mark is the saved one.
    pub(crate) fn draft_loaded(&mut self, marked: bool) {
        self.api_typed.draft = marked;
        let version = self.prompt_draft_version();
        if let Some(before) = self.api_typed.before.as_mut() {
            before.draft = version;
        }
    }

    pub(crate) fn draft_is_api_typed(&self) -> bool {
        self.api_typed.draft
    }

    pub(crate) fn commands_query_is_api_typed(&self) -> bool {
        self.api_typed.commands
    }

    /// Whether `Enter` in the open modal would run text of an API caller.
    pub(crate) fn modal_text_is_api_typed(&self) -> bool {
        matches!(self.modal, Modal::Palette { .. }) && self.api_typed.palette
    }

    pub(crate) fn reply_is_api_typed(&self) -> bool {
        self.api_typed.reply
    }

    /// Turns the palette into the pinned `:commands` window, with its query and the query's mark.
    pub(crate) fn pin_palette(&mut self) {
        let query = self.palette_state().map(|(q, _)| q.to_string()).unwrap_or_default();
        self.close_modal();
        self.command_window.pinned = true;
        if !query.is_empty() {
            self.command_window.query = query;
            self.api_typed.commands = self.api_typed.palette;
        }
        self.open_command_window();
    }

    /// Runs `f`, as API origin when `marked`. A refusal is shown with the reason it applies.
    pub(crate) fn run_api_typed<T>(&mut self, marked: bool, f: impl FnOnce(&mut Self) -> T) -> T {
        if !marked || self.is_api_origin() {
            return f(self);
        }
        let earlier = self.automation_error.take();
        self.set_api_origin(true);
        let out = f(self);
        self.set_api_origin(false);
        if let Some(why) = std::mem::replace(&mut self.automation_error, earlier) {
            self.show_api_typed_refusal(&why);
        }
        out
    }

    pub(crate) fn show_api_typed_refusal(&mut self, why: &str) {
        let message = format!("{why}{RIGHTS_NOTE}");
        if self.is_prompt_popup_visible()
            && let Some(ed) = self.prompt_popup_editor_mut()
        {
            ed.message = Some(message.clone());
        }
        self.active_pane_mut().set_status_message(Some(message));
    }
}
