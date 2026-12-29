//! The API mark of a pane prompt: text an API caller typed runs with API rights until the prompt is
//! emptied. The mark comes back with that text from the history, the yank ring and undo.

use super::api_write::is_typing;
use super::prompt_editor::FloatingPromptState;

/// Above this many, texts that nothing can bring back are dropped.
const PRUNE_AT: usize = 256;

impl FloatingPromptState {
    /// Whether an API caller typed any of the text here.
    pub fn is_api_typed(&self) -> bool {
        self.api_typed
    }

    /// Every edit passes here, before `input` is replaced by `new`.
    pub(super) fn mark_edit(&mut self, new: &str) {
        if new.is_empty() {
            self.api_typed = false;
        } else if is_typing() && new != self.input {
            self.api_typed = true;
        }
    }

    /// `text` replaced everything.
    pub(super) fn mark_replaced(&mut self, text: &str) {
        self.api_typed = !self.input.is_empty() && (is_typing() || self.api_texts.contains(text));
    }

    pub(super) fn mark_inserted(&mut self, text: &str) {
        self.api_typed |= self.api_texts.contains(text);
    }

    /// Remembers `text`, on its way out of the prompt, when it is an API caller's.
    pub(super) fn note_api_text(&mut self, text: &str) {
        if !(self.api_typed || is_typing()) || text.trim().is_empty() {
            return;
        }
        if self.api_texts.len() >= PRUNE_AT {
            let (history, yanks, buffer) = (&self.history, &self.yank_history, &self.yank_buffer);
            let kept: std::collections::HashSet<&String> = history.iter().chain(yanks).chain([buffer]).collect();
            self.api_texts.retain(|t| kept.contains(t));
        }
        self.api_texts.insert(text.to_string());
    }

    /// A command that a person typed and ran is theirs, whoever ran it before.
    pub(super) fn note_submitted(&mut self, text: &str) {
        if self.api_typed || is_typing() {
            self.note_api_text(text);
        } else {
            self.api_texts.remove(text);
        }
    }

    /// The history entries that are an API caller's, oldest first.
    pub(crate) fn api_history(&self) -> Vec<String> {
        self.history.iter().filter(|h| self.api_texts.contains(*h)).cloned().collect()
    }

    /// Puts back saved marks, after the text and the history they belong to.
    pub(crate) fn restore_api_marks(&mut self, typed: bool, history: &[String]) {
        self.api_texts.extend(history.iter().cloned());
        self.api_typed = typed && !self.input.is_empty();
    }
}
