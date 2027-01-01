//! The API mark of a pane prompt: text an API caller typed runs with API rights until the prompt is
//! emptied. The mark comes back with that text from the history, the yank ring and undo.

use std::collections::HashSet;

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

    /// `text` replaced everything (history recall or explicit `set_text`).
    pub(super) fn mark_replaced(&mut self, text: &str) {
        self.api_typed = !self.input.is_empty() && (is_typing() || self.api_texts.contains(text));
    }

    /// `text` was inserted, optionally from an API-authored clipboard/yank entry.
    pub(super) fn mark_inserted_with_author(&mut self, api_typed: bool) {
        if !self.input.is_empty() && api_typed {
            self.api_typed = true;
        }
    }

    /// Whether `text` is currently marked as API-authored in history.
    pub(crate) fn is_known_api_history(&self, text: &str) -> bool {
        self.api_texts.contains(text)
    }

    /// Marks `text` as an API-authored history entry.
    pub(crate) fn note_api_history_text(&mut self, text: &str) {
        if text.trim().is_empty() {
            return;
        }
        if self.api_texts.len() >= PRUNE_AT {
            let kept: HashSet<&String> = self.history.iter().collect();
            self.api_texts.retain(|t| kept.contains(t));
        }
        self.api_texts.insert(text.to_string());
    }

    /// Whether `text` is currently marked as API-authored in the yank buffer/ring.
    pub(crate) fn is_yank_api(&self, text: &str) -> bool {
        (self.yank_buffer == text && self.yank_buffer_api) || self.api_yank_texts.contains(text)
    }

    /// Records the explicit author of a yank entry without consulting `is_typing()`.
    pub(super) fn set_yank_author(&mut self, text: &str, api_typed: bool) {
        if api_typed {
            if !text.trim().is_empty() {
                if self.api_yank_texts.len() >= PRUNE_AT {
                    let kept: HashSet<&String> = self.yank_history.iter().chain([&self.yank_buffer]).collect();
                    self.api_yank_texts.retain(|t| kept.contains(t));
                }
                self.api_yank_texts.insert(text.to_string());
            }
        } else {
            self.api_yank_texts.remove(text);
        }
    }

    /// A command that a person typed and ran is theirs, whoever ran it before.
    pub(super) fn note_submitted(&mut self, text: &str) {
        if self.api_typed || is_typing() {
            self.note_api_history_text(text);
        } else {
            self.api_texts.remove(text);
        }
    }

    /// The history entries that are an API caller's, oldest first.
    pub(crate) fn api_history(&self) -> Vec<String> {
        self.history.iter().filter(|h| self.api_texts.contains(*h)).cloned().collect()
    }

    /// The yank ring entries that are an API caller's, newest first.
    pub(crate) fn api_yank_history(&self) -> Vec<String> {
        self.yank_history
            .iter()
            .filter(|y| self.api_yank_texts.contains(*y))
            .cloned()
            .collect()
    }

    /// Puts back saved marks, after the text and the history they belong to.
    pub(crate) fn restore_api_marks(&mut self, typed: bool, history: &[String]) {
        self.api_texts.extend(history.iter().cloned());
        self.api_typed = typed && !self.input.is_empty();
    }

    /// Restores commands loaded from `history.log` along with their saved author tags.
    pub(crate) fn restore_persisted_commands(&mut self, entries: Vec<(String, bool)>) {
        self.history = entries.iter().map(|(c, _)| c.clone()).collect();
        self.history_index = None;
        self.history_popup_selected = 0;
        for (cmd, api_typed) in entries {
            if api_typed {
                self.note_api_history_text(&cmd);
            } else {
                self.api_texts.remove(&cmd);
            }
        }
    }

    /// Restores clipboard/yank entries loaded from `clipboard.log` (newest first) with explicit authors.
    pub(crate) fn restore_persisted_yanks(&mut self, clips: Vec<(String, bool)>) {
        if clips.is_empty() {
            return;
        }
        if self.yank_buffer.is_empty() {
            self.yank_buffer = clips[0].0.clone();
            self.yank_buffer_api = clips[0].1;
        }
        for (item, api_typed) in clips.into_iter().rev() {
            self.push_yank_entry_with_author(&item, api_typed);
        }
    }

    /// Restores saved session yank ring (newest first) with explicit authors (never consulting `is_typing()`).
    pub(crate) fn restore_yank_history(&mut self, yanks: &[String], api_yanks: &[String]) {
        let api_set: HashSet<&str> = api_yanks.iter().map(String::as_str).collect();
        for item in yanks.iter().rev() {
            self.push_yank_entry_with_author(item, api_set.contains(item.as_str()));
        }
    }
}
