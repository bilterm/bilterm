//! `[tools.<name>]` TOML configuration schema (Spec 1).

use std::collections::BTreeMap;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChoiceTemplateConfig {
    pub key: String,
    pub label: String,
    pub risk: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ApprovalRuleConfig {
    pub id: String,
    pub blocker_kind: Option<String>,
    pub line_pattern: String,
    pub choices: Vec<ChoiceTemplateConfig>,
    pub allow_free_text: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolConfigEntry {
    pub label: Option<String>,
    pub kind: Option<String>,
    pub match_argv: Vec<String>,
    pub match_titles: Vec<String>,
    pub match_env: Vec<String>,
    pub working_patterns: Vec<String>,
    pub blocked_patterns: Vec<String>,
    pub error_patterns: Vec<String>,
    pub approval_rules: Vec<ApprovalRuleConfig>,
    pub supports_osc133: Option<bool>,
    pub supports_resume: Option<bool>,
}

/// The `[tools]` table (`[tools.<name>]`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ToolsSection(pub BTreeMap<String, ToolConfigEntry>);

impl ToolsSection {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::ops::Deref for ToolsSection {
    type Target = BTreeMap<String, ToolConfigEntry>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for ToolsSection {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}
