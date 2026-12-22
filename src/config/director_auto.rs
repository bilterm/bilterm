//! Decision-learning and auto-orchestration settings (Spec 4), flattened into `[director]`.
//!
//! All keys under `[director]` are non-API-writable (`WindowManager::config_write_denied`).

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

/// Default minimum confidence threshold (`0.90` = `9000` basis points).
pub const DEFAULT_AUTO_MIN_CONFIDENCE_BPS: u16 = 9000;
/// Default consecutive approvals with zero denials required to surface a candidate rule.
pub const DEFAULT_RULE_PROMOTE_MIN_HITS: usize = 3;

/// Auto-unblock policy mode (`[director] auto_approve`). Defaults to [`Self::Off`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoApproveMode {
    /// Suggest-Only. Never dispatches input automatically.
    #[default]
    Off,
    /// Only auto-unblocks items matching explicit user-authored `[director.allowlist]` entries.
    Allowlist,
    /// Auto-unblocks on explicit allowlist match OR human-approved `LearnedRule` + Spec 3 advice agreement.
    RuleMatch,
}

impl AutoApproveMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Allowlist => "allowlist",
            Self::RuleMatch => "rule_match",
        }
    }
}

/// Operator verdict persisted for a promoted/pinned rule (`[director.rules]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleDecision {
    Allow,
    Deny,
    #[default]
    Ask,
}

impl RuleDecision {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Deny => "deny",
            Self::Ask => "ask",
        }
    }

    pub fn parse_str(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "allow" => Ok(Self::Allow),
            "deny" => Ok(Self::Deny),
            "ask" => Ok(Self::Ask),
            other => Err(format!("invalid rule decision '{other}' (expected allow, deny, or ask)")),
        }
    }
}

/// Explicit user-authored allowlist entry (`[[director.allowlist]]`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AllowlistRule {
    pub id: String,
    pub tool: String,
    pub blocker_kind: String,
    pub command_prefix: String,
    pub cwd_prefix: Option<String>,
}

/// Operator-approved rule persisted in `[director.rules]`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PinnedRule {
    pub id: String,
    pub tool_id: String,
    pub blocker_kind: String,
    pub prompt_signature: String,
    pub cwd_prefix: Option<String>,
    pub action: String,
    pub decision: RuleDecision,
}

fn default_confidence_bps() -> u16 {
    DEFAULT_AUTO_MIN_CONFIDENCE_BPS
}

fn default_promote_min_hits() -> usize {
    DEFAULT_RULE_PROMOTE_MIN_HITS
}

fn serialize_confidence_bps<S: Serializer>(bps: &u16, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_f64(f64::from(*bps) / 10_000.0)
}

fn deserialize_confidence_bps<'de, D: Deserializer<'de>>(d: D) -> Result<u16, D::Error> {
    struct ConfidenceVisitor;
    impl de::Visitor<'_> for ConfidenceVisitor {
        type Value = u16;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a confidence float in 0.0..=1.0")
        }
        fn visit_f64<E: de::Error>(self, v: f64) -> Result<u16, E> {
            if !v.is_finite() || !(0.0..=1.0).contains(&v) {
                return Err(E::custom(format!("auto_min_confidence must be in 0.0..=1.0, got {v}")));
            }
            Ok((v * 10_000.0).round() as u16)
        }
        fn visit_i64<E: de::Error>(self, v: i64) -> Result<u16, E> {
            self.visit_f64(v as f64)
        }
        fn visit_u64<E: de::Error>(self, v: u64) -> Result<u16, E> {
            self.visit_f64(v as f64)
        }
    }
    d.deserialize_any(ConfidenceVisitor)
}

/// Spec 4 keys of the `[director]` section. Stored with integer basis points to satisfy `BiltermConfig: Eq`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DirectorAutoConfig {
    pub auto_approve: AutoApproveMode,
    #[serde(
        rename = "auto_min_confidence",
        default = "default_confidence_bps",
        serialize_with = "serialize_confidence_bps",
        deserialize_with = "deserialize_confidence_bps"
    )]
    pub auto_min_confidence_bps: u16,
    #[serde(default = "default_promote_min_hits")]
    pub rule_promote_min_hits: usize,
    pub auto_paused: bool,
    pub allowlist: Vec<AllowlistRule>,
    pub rules: Vec<PinnedRule>,
}

impl Default for DirectorAutoConfig {
    fn default() -> Self {
        Self {
            auto_approve: AutoApproveMode::Off,
            auto_min_confidence_bps: DEFAULT_AUTO_MIN_CONFIDENCE_BPS,
            rule_promote_min_hits: DEFAULT_RULE_PROMOTE_MIN_HITS,
            auto_paused: false,
            allowlist: Vec::new(),
            rules: Vec::new(),
        }
    }
}

impl DirectorAutoConfig {
    /// Returns `auto_min_confidence_bps` scaled to `0.0..=1.0`.
    pub fn auto_min_confidence(&self) -> f32 {
        f32::from(self.auto_min_confidence_bps) / 10_000.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_off_with_90_percent_confidence_and_3_hits() {
        let cfg = DirectorAutoConfig::default();
        assert_eq!(cfg.auto_approve, AutoApproveMode::Off);
        assert_eq!(cfg.auto_min_confidence_bps, 9000);
        assert!((cfg.auto_min_confidence() - 0.90).abs() < 1e-6);
        assert_eq!(cfg.rule_promote_min_hits, 3);
        assert!(!cfg.auto_paused);
        assert!(cfg.allowlist.is_empty());
        assert!(cfg.rules.is_empty());
    }

    #[test]
    fn roundtrips_toml_confidence_float_and_allowlist() {
        let raw = r#"
auto_approve = "allowlist"
auto_min_confidence = 0.85
rule_promote_min_hits = 5
auto_paused = true

[[allowlist]]
id = "allow-cargo-test"
tool = "grok-build"
blocker_kind = "YesNo"
command_prefix = "cargo test"
cwd_prefix = "/home/user/repo"

[[rules]]
id = "pin-1"
tool_id = "agy"
blocker_kind = "ToolApproval"
prompt_signature = "abcd1234:run cargo test"
action = "choice:1"
decision = "allow"
"#;
        let cfg: DirectorAutoConfig = toml::from_str(raw).unwrap();
        assert_eq!(cfg.auto_approve, AutoApproveMode::Allowlist);
        assert_eq!(cfg.auto_min_confidence_bps, 8500);
        assert_eq!(cfg.rule_promote_min_hits, 5);
        assert!(cfg.auto_paused);
        assert_eq!(cfg.allowlist.len(), 1);
        assert_eq!(cfg.rules.len(), 1);
        assert_eq!(cfg.rules[0].decision, RuleDecision::Allow);

        let back = toml::to_string(&cfg).unwrap();
        assert!(back.contains("auto_approve = \"allowlist\""), "{back}");
        let cfg2: DirectorAutoConfig = toml::from_str(&back).unwrap();
        assert_eq!(cfg, cfg2);
    }

    #[test]
    fn rejects_out_of_range_confidence() {
        let raw = "auto_min_confidence = 1.5\n";
        assert!(toml::from_str::<DirectorAutoConfig>(raw).is_err());
        let neg = "auto_min_confidence = -0.1\n";
        assert!(toml::from_str::<DirectorAutoConfig>(neg).is_err());
    }
}

#[cfg(test)]
mod flatten_tests {
    use crate::config::BiltermConfig;
    use crate::config::director_auto::AutoApproveMode;

    #[test]
    fn auto_keys_flatten_into_director_section_beside_spec1_keys() {
        let raw = "[director]\nauto_approve = \"allowlist\"\nauto_min_confidence = 0.85\nsweep_batch_sessions = 7\nsnooze_default_secs = 60\n\n[[director.allowlist]]\nid = \"a\"\ntool = \"t\"\n";
        let cfg = BiltermConfig::from_toml_str(raw).unwrap();
        assert_eq!(cfg.director.auto.auto_approve, AutoApproveMode::Allowlist);
        assert_eq!(cfg.director.auto.auto_min_confidence_bps, 8500);
        assert_eq!(cfg.director.auto.allowlist.len(), 1);
        assert_eq!(cfg.director.sweep_batch_sessions, 7);
        assert_eq!(cfg.director.snooze_default_secs, 60);
        assert!(cfg.director.enabled);
        let back = toml::to_string(&cfg.director).unwrap();
        assert!(back.contains("auto_min_confidence = 0.85"), "{back}");
    }
}
