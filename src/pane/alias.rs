//! The user alias a pane carries (semantic addressing, `:alias`). Stored on the pane so it
//! survives layout save and restore, parking a session and moving a window between sessions.
//! Validation (`secure_fs::validate_safe_name`) happens in `crate::wm::semantic::alias`.

use super::CompositePane;

impl CompositePane {
    /// The alias set with `:alias`, if any.
    pub fn alias(&self) -> Option<&str> {
        self.alias.as_deref()
    }

    /// Records (or clears) the alias; the caller has already validated it.
    pub fn set_alias(&mut self, alias: Option<String>) {
        self.alias = alias;
    }
}
