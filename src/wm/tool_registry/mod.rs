//! Central `ToolRegistry`: built-in presets, `[agents.*]`/`[tools.*]` config merge,
//! runtime CRUD with validated linear-time `PatternMatcher` rules, and hybrid per-pane binding.

pub mod matcher;
pub mod op;
pub mod persist;
pub mod presets;
pub mod types;

use std::collections::BTreeMap;
use std::path::Path;

pub use matcher::PatternMatcher;
pub use types::{
    ApprovalRule, BlockerKind, MAX_APPROVAL_RULES, MAX_CHOICES_PER_RULE, MAX_PATTERN_CHARS,
    PaneToolBinding, PromptChoiceTemplate, RiskClass, ToolDescriptor, ToolKind,
};

use crate::config::agents::AgentsSection;
use crate::config::tools::{ApprovalRuleConfig, ToolConfigEntry, ToolsSection};
use crate::pane::PaneId;
use crate::secure_fs::validate_safe_name;

#[derive(Clone, Debug)]
pub struct ToolRegistry {
    descriptors: BTreeMap<String, ToolDescriptor>,
    /// Built-in + config layer preserved so `unregister_runtime` restores shadowed tools.
    base_descriptors: BTreeMap<String, ToolDescriptor>,
    /// Match precedence order (`grok-build` before `grok`, then sorted ids).
    match_order: Vec<String>,
    runtime_ids: Vec<String>,
    compiled: BTreeMap<String, Vec<(ApprovalRule, PatternMatcher)>>,
    base_compiled: BTreeMap<String, Vec<(ApprovalRule, PatternMatcher)>>,
    default_compiled: Vec<(ApprovalRule, PatternMatcher)>,
    bindings: BTreeMap<(String, PaneId), PaneToolBinding>,
}

impl Default for ToolRegistry {
    fn default() -> Self {
        Self::new_with_builtins()
    }
}

impl ToolRegistry {
    pub fn new_with_builtins() -> Self {
        let mut reg = Self {
            descriptors: BTreeMap::new(),
            base_descriptors: BTreeMap::new(),
            match_order: Vec::new(),
            runtime_ids: Vec::new(),
            compiled: BTreeMap::new(),
            base_compiled: BTreeMap::new(),
            default_compiled: presets::default_approval_rules()
                .into_iter()
                .filter_map(|r| PatternMatcher::compile(&r.line_pattern).ok().map(|m| (r, m)))
                .collect(),
            bindings: BTreeMap::new(),
        };
        for desc in presets::builtin_tools() {
            let id = desc.id.clone();
            if let Ok(rules) = compile_rules(&desc.approval_rules) {
                reg.base_compiled.insert(id.clone(), rules.clone());
                reg.compiled.insert(id.clone(), rules);
                reg.match_order.push(id.clone());
                reg.base_descriptors.insert(id.clone(), desc.clone());
                reg.descriptors.insert(id, desc);
            }
        }
        reg
    }

    pub fn merge_config(&mut self, agents: &AgentsSection, tools: &ToolsSection) -> Vec<String> {
        let mut errs = Vec::new();
        for (name, raw) in &agents.profiles {
            if let Err(e) = validate_safe_name(name) {
                errs.push(format!("[agents.{name}] invalid id: {e}"));
                continue;
            }
            let p = raw.sanitized();
            let entry = self.base_descriptors.entry(name.clone()).or_insert_with(|| ToolDescriptor {
                id: name.clone(),
                label: name.clone(),
                kind: ToolKind::Agent,
                match_argv: vec![name.to_lowercase()],
                match_titles: vec![name.to_lowercase()],
                match_env: vec![format!("BILTERM_TOOL={name}")],
                working_patterns: vec![],
                blocked_patterns: vec![],
                error_patterns: vec![],
                approval_rules: presets::default_approval_rules(),
                supports_osc133: false,
                supports_resume: false,
            });
            if let Some(l) = p.label {
                entry.label = l;
            }
            if !p.matches.is_empty() {
                entry.match_argv = p.matches;
            }
            if !p.working.is_empty() {
                entry.working_patterns = p.working;
            }
            if !p.blocked.is_empty() {
                entry.blocked_patterns = p.blocked;
            }
            if let Ok(rules) = compile_rules(&entry.approval_rules) {
                self.base_compiled.insert(name.clone(), rules.clone());
                if !self.runtime_ids.contains(name) {
                    self.compiled.insert(name.clone(), rules);
                }
            }
            if !self.runtime_ids.contains(name) {
                self.descriptors.insert(name.clone(), entry.clone());
                if !self.match_order.contains(name) {
                    self.match_order.push(name.clone());
                }
            }
        }
        for (name, cfg) in &tools.0 {
            if let Err(e) = validate_safe_name(name) {
                errs.push(format!("[tools.{name}] invalid id: {e}"));
                continue;
            }
            match apply_tool_config(self.base_descriptors.get(name).cloned(), name, cfg) {
                Ok((desc, rules)) => {
                    self.base_compiled.insert(name.clone(), rules.clone());
                    self.base_descriptors.insert(name.clone(), desc.clone());
                    if !self.runtime_ids.contains(name) {
                        self.compiled.insert(name.clone(), rules);
                        if !self.match_order.contains(name) {
                            self.match_order.insert(0, name.clone());
                        }
                        self.descriptors.insert(name.clone(), desc);
                    }
                }
                Err(e) => errs.push(format!("[tools.{name}] {e}")),
            }
        }
        errs
    }

    pub fn register_runtime(&mut self, desc: ToolDescriptor) -> Result<(), String> {
        validate_safe_name(&desc.id).map_err(|e| format!("tool_id invalid: {e}"))?;
        let rules = compile_rules(&desc.approval_rules)?;
        let id = desc.id.clone();
        self.compiled.insert(id.clone(), rules);
        self.descriptors.insert(id.clone(), desc);
        if !self.match_order.contains(&id) {
            self.match_order.insert(0, id.clone());
        }
        if !self.runtime_ids.contains(&id) {
            self.runtime_ids.push(id);
        }
        Ok(())
    }

    pub fn unregister_runtime(&mut self, id: &str) -> Result<bool, String> {
        validate_safe_name(id).map_err(|e| format!("tool_id invalid: {e}"))?;
        let Some(pos) = self.runtime_ids.iter().position(|x| x == id) else {
            return Ok(false);
        };
        self.runtime_ids.remove(pos);
        if let (Some(base_desc), Some(base_rules)) = (
            self.base_descriptors.get(id).cloned(),
            self.base_compiled.get(id).cloned(),
        ) {
            self.descriptors.insert(id.to_string(), base_desc);
            self.compiled.insert(id.to_string(), base_rules);
        } else {
            self.descriptors.remove(id);
            self.compiled.remove(id);
            self.match_order.retain(|x| x != id);
            self.bindings.retain(|_, b| b.tool_id() != id);
        }
        Ok(true)
    }

    pub fn get(&self, id: &str) -> Option<&ToolDescriptor> {
        self.descriptors.get(id)
    }

    pub fn list(&self) -> Vec<&ToolDescriptor> {
        self.descriptors.values().collect()
    }

    pub fn runtime_count(&self) -> usize {
        self.runtime_ids.len()
    }

    pub fn compiled_rules(&self, id: &str) -> &[(ApprovalRule, PatternMatcher)] {
        self.compiled
            .get(id)
            .map(Vec::as_slice)
            .unwrap_or(self.default_compiled.as_slice())
    }

    pub fn default_rules(&self) -> &[(ApprovalRule, PatternMatcher)] {
        self.default_compiled.as_slice()
    }

    pub fn bind_pinned(
        &mut self,
        pane_id: PaneId,
        tool_id: &str,
        registered_by: String,
        meta: BTreeMap<String, String>,
    ) -> Result<(), String> {
        self.bind_pinned_in("", pane_id, tool_id, registered_by, meta)
    }

    pub fn bind_pinned_in(
        &mut self,
        session: &str,
        pane_id: PaneId,
        tool_id: &str,
        registered_by: String,
        meta: BTreeMap<String, String>,
    ) -> Result<(), String> {
        validate_safe_name(tool_id).map_err(|e| format!("tool_id invalid: {e}"))?;
        if !self.descriptors.contains_key(tool_id) {
            return Err(format!("unknown tool '{tool_id}'"));
        }
        self.bindings.insert(
            (session.to_string(), pane_id),
            PaneToolBinding::Pinned {
                tool_id: tool_id.to_string(),
                registered_by,
                meta,
            },
        );
        Ok(())
    }

    pub fn unbind(&mut self, pane_id: PaneId) -> bool {
        self.unbind_in("", pane_id)
    }

    pub fn unbind_in(&mut self, session: &str, pane_id: PaneId) -> bool {
        self.bindings.remove(&(session.to_string(), pane_id)).is_some()
    }

    pub fn binding(&self, pane_id: PaneId) -> Option<&PaneToolBinding> {
        self.binding_in("", pane_id)
    }

    pub fn binding_in(&self, session: &str, pane_id: PaneId) -> Option<&PaneToolBinding> {
        self.bindings.get(&(session.to_string(), pane_id))
    }

    pub fn remove_pane(&mut self, pane_id: PaneId) {
        self.remove_pane_in("", pane_id);
    }

    pub fn remove_pane_in(&mut self, session: &str, pane_id: PaneId) {
        self.bindings.remove(&(session.to_string(), pane_id));
    }

    /// Updates `PaneToolBinding::Auto` unless `pane_id` already has a `Pinned` binding.
    pub fn detect_and_update_auto(
        &mut self,
        pane_id: PaneId,
        argv: Option<&str>,
        title: &str,
        env_tool: Option<&str>,
    ) -> Option<String> {
        self.detect_and_update_auto_in("", pane_id, argv, title, env_tool)
    }

    /// Session-scoped variant preventing cross-session `PaneId` collisions.
    pub fn detect_and_update_auto_in(
        &mut self,
        session: &str,
        pane_id: PaneId,
        argv: Option<&str>,
        title: &str,
        env_tool: Option<&str>,
    ) -> Option<String> {
        let key = (session.to_string(), pane_id);
        if let Some(b @ PaneToolBinding::Pinned { .. }) = self.bindings.get(&key) {
            return Some(b.tool_id().to_string());
        }
        if let Some(env_id) = env_tool.map(str::trim).filter(|s| !s.is_empty())
            && self.descriptors.contains_key(env_id)
        {
            self.bindings.insert(key, PaneToolBinding::Auto { tool_id: env_id.to_string() });
            return Some(env_id.to_string());
        }
        let argv_l = argv.unwrap_or("").to_lowercase();
        let title_l = title.to_lowercase();
        let matched = self.match_order.iter().find(|id| {
            let Some(d) = self.descriptors.get(*id) else { return false };
            d.match_argv.iter().any(|p| !p.is_empty() && argv_l.contains(&p.to_lowercase()))
                || d.match_titles.iter().any(|p| !p.is_empty() && title_l.contains(&p.to_lowercase()))
        });
        if let Some(id) = matched.cloned() {
            self.bindings.insert(key, PaneToolBinding::Auto { tool_id: id.clone() });
            Some(id)
        } else {
            self.bindings.remove(&key);
            None
        }
    }

    pub fn load_runtime_from(&mut self, state_dir: &Path) -> Result<usize, String> {
        let items = persist::load_runtime_tools(state_dir)?;
        let count = items.len();
        for desc in items {
            self.register_runtime(desc)?;
        }
        Ok(count)
    }

    pub fn save_runtime_to(&self, state_dir: &Path) -> Result<(), String> {
        let items: Vec<ToolDescriptor> = self
            .runtime_ids
            .iter()
            .filter_map(|id| self.descriptors.get(id).cloned())
            .collect();
        persist::save_runtime_tools(state_dir, &items)
    }
}

fn compile_rules(rules: &[ApprovalRule]) -> Result<Vec<(ApprovalRule, PatternMatcher)>, String> {
    if rules.len() > MAX_APPROVAL_RULES {
        return Err(format!("approval_rules exceeds {MAX_APPROVAL_RULES} entries"));
    }
    let mut out = Vec::with_capacity(rules.len());
    for (idx, rule) in rules.iter().enumerate() {
        if rule.choices.len() > MAX_CHOICES_PER_RULE {
            return Err(format!("approval_rules[{idx}].choices exceeds {MAX_CHOICES_PER_RULE}"));
        }
        let m = PatternMatcher::compile(&rule.line_pattern)
            .map_err(|e| format!("approval_rules[{idx}].line_pattern: {e}"))?;
        out.push((rule.clone(), m));
    }
    Ok(out)
}

fn apply_tool_config(
    base: Option<ToolDescriptor>,
    name: &str,
    cfg: &ToolConfigEntry,
) -> Result<(ToolDescriptor, Vec<(ApprovalRule, PatternMatcher)>), String> {
    let mut d = base.unwrap_or_else(|| ToolDescriptor {
        id: name.to_string(),
        label: name.to_string(),
        kind: ToolKind::Custom,
        match_argv: vec![name.to_lowercase()],
        match_titles: vec![],
        match_env: vec![format!("BILTERM_TOOL={name}")],
        working_patterns: vec![],
        blocked_patterns: vec![],
        error_patterns: vec![],
        approval_rules: presets::default_approval_rules(),
        supports_osc133: false,
        supports_resume: false,
    });
    if let Some(l) = cfg.label.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        d.label = l.to_string();
    }
    if let Some(k) = cfg.kind.as_deref() {
        d.kind = ToolKind::parse(k).ok_or_else(|| format!("unknown kind '{k}'"))?;
    }
    if !cfg.match_argv.is_empty() {
        d.match_argv = cfg.match_argv.clone();
    }
    if !cfg.match_titles.is_empty() {
        d.match_titles = cfg.match_titles.clone();
    }
    if !cfg.match_env.is_empty() {
        d.match_env = cfg.match_env.clone();
    }
    if !cfg.working_patterns.is_empty() {
        d.working_patterns = cfg.working_patterns.clone();
    }
    if !cfg.blocked_patterns.is_empty() {
        d.blocked_patterns = cfg.blocked_patterns.clone();
    }
    if !cfg.error_patterns.is_empty() {
        d.error_patterns = cfg.error_patterns.clone();
    }
    if !cfg.approval_rules.is_empty() {
        d.approval_rules = cfg.approval_rules.iter().map(rule_from_config).collect();
    }
    if let Some(v) = cfg.supports_osc133 {
        d.supports_osc133 = v;
    }
    if let Some(v) = cfg.supports_resume {
        d.supports_resume = v;
    }
    let compiled = compile_rules(&d.approval_rules)?;
    Ok((d, compiled))
}

fn rule_from_config(c: &ApprovalRuleConfig) -> ApprovalRule {
    ApprovalRule {
        id: c.id.clone(),
        blocker_kind: c
            .blocker_kind
            .as_deref()
            .map(BlockerKind::parse)
            .unwrap_or(BlockerKind::ToolApproval),
        line_pattern: c.line_pattern.clone(),
        choices: c
            .choices
            .iter()
            .map(|ch| PromptChoiceTemplate {
                key: ch.key.clone(),
                label: ch.label.clone(),
                risk: ch.risk.as_deref().map(RiskClass::parse).unwrap_or_default(),
            })
            .collect(),
        allow_free_text: c.allow_free_text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::agents::{AgentProfile, AgentsSection};
    use crate::config::tools::{ToolConfigEntry, ToolsSection};

    #[test]
    fn builtins_include_all_15_agents_plus_grok_build() {
        let reg = ToolRegistry::new_with_builtins();
        for id in [
            "claude", "codex", "gemini", "agy", "cursor-agent", "grok", "grok-build",
            "pi", "opencode", "aider", "goose", "amp", "qwen", "crush", "copilot", "ollama",
        ] {
            assert!(reg.get(id).is_some(), "missing built-in tool {id}");
        }
        assert!(reg.list().len() >= 16);
    }

    #[test]
    fn pattern_matcher_supports_all_forms_and_rejects_bad_patterns() {
        assert!(PatternMatcher::compile("contains:allow tool").unwrap().is_match("please allow tool x"));
        assert!(PatternMatcher::compile("prefix:[sudo]").unwrap().is_match("[sudo] password for u:"));
        assert!(PatternMatcher::compile("suffix:password:").unwrap().is_match("enter password:"));
        assert!(PatternMatcher::compile("choice:1.").unwrap().is_match("❯ 1. yes"));
        assert!(PatternMatcher::compile("wild:allow*session*").unwrap().is_match("allow mcp for session now"));
        assert!(!PatternMatcher::compile("wild:allow*session*").unwrap().is_match("deny once"));
        assert!(PatternMatcher::compile("").is_err());
        assert!(PatternMatcher::compile(&"a".repeat(MAX_PATTERN_CHARS + 1)).is_err());
        assert!(PatternMatcher::compile("wild:a*b*c*d*e*f").is_err());
        assert!(PatternMatcher::compile("badkind:foo").is_err());
    }

    #[test]
    fn register_validates_id_and_rule_patterns_and_persists_0600() {
        let dir = tempfile::tempdir().unwrap();
        let mut reg = ToolRegistry::new_with_builtins();

        let mut bad_id = sample_tool("../escape", "prefix:ok");
        assert!(reg.register_runtime(bad_id.clone()).is_err());
        bad_id.id = "custom-cli".to_string();
        bad_id.approval_rules[0].line_pattern = "wild:a*b*c*d*e*f".to_string();
        let err = reg.register_runtime(bad_id).unwrap_err();
        assert!(err.contains("approval_rules"), "{err}");

        let ok = sample_tool("custom-cli", "contains:approve deploy");
        reg.register_runtime(ok).unwrap();
        reg.save_runtime_to(dir.path()).unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let file = dir.path().join("tools").join("runtime.json");
            let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "runtime.json must be 0600");
        }

        let mut reloaded = ToolRegistry::new_with_builtins();
        assert_eq!(reloaded.load_runtime_from(dir.path()).unwrap(), 1);
        assert!(reloaded.get("custom-cli").is_some());
    }

    #[test]
    fn config_precedence_and_pinned_binding_beat_heuristics() {
        let mut reg = ToolRegistry::new_with_builtins();
        let mut agents = AgentsSection::default();
        agents.insert("mybot".into(), AgentProfile {
            matches: vec!["mybot".into()],
            blocked: vec!["waiting approval".into()],
            ..Default::default()
        });
        let mut tools = ToolsSection::default();
        tools.0.insert("mybot".into(), ToolConfigEntry {
            label: Some("MyBot Pro".into()),
            blocked_patterns: vec!["needs confirm".into()],
            ..Default::default()
        });
        let errs = reg.merge_config(&agents, &tools);
        assert!(errs.is_empty(), "{errs:?}");
        let d = reg.get("mybot").unwrap();
        assert_eq!(d.label, "MyBot Pro");
        assert!(d.blocked_patterns.contains(&"needs confirm".into()));

        assert_eq!(
            reg.detect_and_update_auto(1, Some("grok-build --watch"), "term", None).as_deref(),
            Some("grok-build")
        );
        reg.bind_pinned(1, "pi", "dispatch".into(), BTreeMap::new()).unwrap();
        assert_eq!(
            reg.detect_and_update_auto(1, Some("grok-build --watch"), "grok-build", Some("claude")).as_deref(),
            Some("pi"),
            "pinned binding must beat heuristics and env"
        );
        assert!(reg.unbind(1));
        assert_eq!(
            reg.detect_and_update_auto(1, Some("grok-build --watch"), "term", None).as_deref(),
            Some("grok-build")
        );
    }

    #[test]
    fn wildcard_anchors_start_and_end_segments() {
        assert!(PatternMatcher::compile("wild:foo*bar").unwrap().is_match("foo x bar"));
        assert!(!PatternMatcher::compile("wild:foo*bar").unwrap().is_match("foo x bar baz"));
        assert!(PatternMatcher::compile("wild:foo*bar*").unwrap().is_match("foo x bar baz"));
        assert!(PatternMatcher::compile("wild:exact").unwrap().is_match("exact"));
        assert!(!PatternMatcher::compile("wild:exact").unwrap().is_match("exact extra"));
        assert!(!PatternMatcher::compile("wild:ab*ba").unwrap().is_match("aba"));
    }

    #[test]
    fn unregister_runtime_restores_shadowed_builtin_and_config_tool() {
        let mut reg = ToolRegistry::new_with_builtins();
        let orig_claude = reg.get("claude").unwrap().clone();
        reg.bind_pinned(7, "claude", "test".into(), BTreeMap::new()).unwrap();

        let mut override_claude = sample_tool("claude", "contains:override");
        override_claude.label = "Runtime Claude".into();
        reg.register_runtime(override_claude).unwrap();
        assert_eq!(reg.get("claude").unwrap().label, "Runtime Claude");

        assert!(reg.unregister_runtime("claude").unwrap());
        assert_eq!(reg.get("claude").unwrap(), &orig_claude);
        assert_eq!(reg.binding(7).map(PaneToolBinding::tool_id), Some("claude"));

        // Also verify restoring a config-defined tool after runtime override, and full removal of runtime-only tool.
        let mut tools = ToolsSection::default();
        tools.0.insert("cfgtool".into(), ToolConfigEntry {
            label: Some("Cfg Label".into()),
            ..Default::default()
        });
        assert!(reg.merge_config(&AgentsSection::default(), &tools).is_empty());
        let mut override_cfg = sample_tool("cfgtool", "contains:override");
        override_cfg.label = "Runtime Cfg".into();
        reg.register_runtime(override_cfg).unwrap();
        assert_eq!(reg.get("cfgtool").unwrap().label, "Runtime Cfg");
        assert!(reg.unregister_runtime("cfgtool").unwrap());
        assert_eq!(reg.get("cfgtool").unwrap().label, "Cfg Label");

        reg.register_runtime(sample_tool("ephemeral", "contains:tmp")).unwrap();
        reg.bind_pinned(8, "ephemeral", "test".into(), BTreeMap::new()).unwrap();
        assert!(reg.unregister_runtime("ephemeral").unwrap());
        assert!(reg.get("ephemeral").is_none());
        assert!(reg.binding(8).is_none());
    }

    #[test]
    fn bindings_are_isolated_across_sessions_with_same_pane_id() {
        let mut reg = ToolRegistry::new_with_builtins();
        reg.bind_pinned_in("session-a", 1, "pi", "dispatch".into(), BTreeMap::new()).unwrap();
        assert_eq!(
            reg.detect_and_update_auto_in("session-b", 1, Some("grok-build --watch"), "term", None).as_deref(),
            Some("grok-build")
        );
        assert_eq!(reg.binding_in("session-a", 1).map(PaneToolBinding::tool_id), Some("pi"));
        assert_eq!(reg.binding_in("session-a", 1).map(PaneToolBinding::kind_str), Some("pinned"));
        assert_eq!(reg.binding_in("session-b", 1).map(PaneToolBinding::tool_id), Some("grok-build"));
        assert_eq!(reg.binding_in("session-b", 1).map(PaneToolBinding::kind_str), Some("auto"));
        assert!(reg.binding_in("default", 1).is_none());

        assert!(reg.unbind_in("session-a", 1));
        assert!(reg.binding_in("session-a", 1).is_none());
        assert_eq!(reg.binding_in("session-b", 1).map(PaneToolBinding::tool_id), Some("grok-build"));

        reg.bind_pinned_in("session-a", 1, "claude", "test".into(), BTreeMap::new()).unwrap();
        reg.remove_pane_in("session-b", 1);
        assert!(reg.binding_in("session-b", 1).is_none());
        assert_eq!(reg.binding_in("session-a", 1).map(PaneToolBinding::tool_id), Some("claude"));
    }

    fn sample_tool(id: &str, pat: &str) -> ToolDescriptor {
        ToolDescriptor {
            id: id.into(),
            label: id.into(),
            kind: ToolKind::Custom,
            match_argv: vec![id.into()],
            match_titles: vec![],
            match_env: vec![],
            working_patterns: vec!["running".into()],
            blocked_patterns: vec!["approve".into()],
            error_patterns: vec!["error:".into()],
            approval_rules: vec![ApprovalRule {
                id: "r1".into(),
                blocker_kind: BlockerKind::ToolApproval,
                line_pattern: pat.into(),
                choices: vec![PromptChoiceTemplate {
                    key: "1".into(),
                    label: "Allow once".into(),
                    risk: RiskClass::SafeRead,
                }],
                allow_free_text: false,
            }],
            supports_osc133: false,
            supports_resume: false,
        }
    }
}
