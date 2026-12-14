//! Executor for `Action::Semantic`: resolve a phrase over live facts, then report or focus.
//! Output for API callers goes through `set_command_data` (same envelope as session find).

use super::normalize::query_tokens;
use super::op::SemOp;
use super::{CONCEPTS_VERSION, Facts, Hit, Outcome, Tier, resolve};
use crate::api::JsonValue;
use crate::vt::sanitize_display;
use crate::wm::WindowManager;
use crate::wm::coordinates::CoordDisplayStyle;

fn tier_name(t: Tier) -> &'static str {
    match t {
        Tier::Subsequence => "subsequence",
        Tier::Edit => "edit",
        Tier::Phonetic => "phonetic",
        Tier::StemSynonym => "stem_synonym",
        Tier::Exact => "exact",
        Tier::Alias => "alias",
    }
}

fn s(v: &str) -> JsonValue {
    JsonValue::String(sanitize_display(v, 160))
}

fn strs(v: &[String]) -> JsonValue {
    JsonValue::Array(v.iter().map(|x| s(x)).collect())
}

/// Stable label of an outcome: `unique`, `ambiguous` or `none`.
pub fn outcome_name(o: &Outcome) -> &'static str {
    match o {
        Outcome::Unique(_) => "unique",
        Outcome::Ambiguous(_) => "ambiguous",
        Outcome::None => "none",
    }
}

/// Hits best first (one for `Unique`).
pub fn outcome_hits(o: &Outcome) -> Vec<&Hit> {
    match o {
        Outcome::Unique(h) => vec![h],
        Outcome::Ambiguous(v) => v.iter().collect(),
        Outcome::None => Vec::new(),
    }
}

/// Top 3 candidates as `#id title` for the status line.
fn candidates_label(o: &Outcome, facts: &[Facts]) -> String {
    outcome_hits(o)
        .iter()
        .take(3)
        .map(|h| {
            let t = facts
                .iter()
                .find(|f| f.id == h.id)
                .map_or("", |f| f.title.as_str());
            format!("#{} {}", h.id, sanitize_display(t, 24))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

impl WindowManager {
    fn sem_row(&self, rank: usize, h: &Hit, facts: &[Facts], explain: bool) -> JsonValue {
        let f = facts.iter().find(|f| f.id == h.id);
        let coord = usize::try_from(h.id)
            .ok()
            .and_then(|id| self.coord_of(id))
            .and_then(|c| c.format(CoordDisplayStyle::Compact));
        let mut row = vec![
            ("rank", JsonValue::Number(rank as i64)),
            ("pane", JsonValue::Number(h.id as i64)),
            ("title", s(f.map_or("", |f| f.title.as_str()))),
            ("session", s(f.map_or("", |f| f.session.as_str()))),
            ("coord", coord.map_or(JsonValue::Null, |c| s(&c))),
            ("score", JsonValue::Number(i64::from(h.score))),
            ("tier", JsonValue::String(tier_name(h.tier).to_string())),
            ("coverage_pct", JsonValue::Number(i64::from(h.coverage_pct))),
            ("why", strs(&h.why)),
        ];
        if let (true, Some(f)) = (explain, f) {
            row.push((
                "facts",
                JsonValue::obj([
                    ("agent", s(&f.agent)),
                    ("cwd", strs(&f.cwd[f.cwd.len().saturating_sub(2)..])),
                    ("argv0", s(f.argv.first().map_or("", String::as_str))),
                    ("alias", s(&f.alias)),
                ]),
            ));
        }
        JsonValue::obj(row)
    }

    /// Envelope shared by every surface: `{"phrase","outcome","total","rows",...}`.
    fn sem_json(&self, mode: &str, phrase: &str, facts: &[Facts], o: &Outcome) -> JsonValue {
        let explain = mode == "explain";
        let rows: Vec<JsonValue> = outcome_hits(o)
            .iter()
            .enumerate()
            .map(|(i, h)| self.sem_row(i + 1, h, facts, explain))
            .collect();
        let mut e = vec![
            ("mode", JsonValue::String(mode.to_string())),
            ("phrase", s(phrase)),
            ("outcome", JsonValue::String(outcome_name(o).to_string())),
            ("total", JsonValue::Number(rows.len() as i64)),
            ("rows", JsonValue::Array(rows)),
        ];
        if explain {
            e.push(("tokens", strs(&query_tokens(phrase))));
            e.push((
                "concepts_version",
                JsonValue::Number(i64::from(CONCEPTS_VERSION)),
            ));
        }
        JsonValue::obj(e)
    }

    /// Executes one semantic-addressing op; never quits.
    pub fn semantic_apply(&mut self, op: SemOp) -> bool {
        let op = match op {
            SemOp::Alias { name, pane } => return self.alias_apply(name, pane),
            other => other,
        };
        let (mode, phrase) = match &op {
            SemOp::Resolve(p) => ("resolve", p.as_str()),
            SemOp::Explain(p) => ("explain", p.as_str()),
            SemOp::Go(p) => ("go", p.as_str()),
            SemOp::Alias { .. } => return false,
        };
        let facts = self.semantic_facts();
        let concepts = super::concepts_file::current();
        let outcome = resolve(&facts, phrase, &concepts);
        let mut json = self.sem_json(mode, phrase, &facts, &outcome);
        let top = outcome_hits(&outcome)
            .first()
            .map(|h| (h.id as usize, h.score));
        let n = outcome_hits(&outcome).len();
        let cands = candidates_label(&outcome, &facts);
        let msg = match (&op, &outcome, top) {
            (SemOp::Go(_), Outcome::None, _) | (SemOp::Go(_), _, None) => {
                json = JsonValue::obj([("error", s(&format!("no match for @{phrase}")))]);
                format!("Go: no match for @{}", sanitize_display(phrase, 60))
            }
            (SemOp::Go(_), o, Some((id, _))) => {
                if self.focus_and_raise(id) {
                    if let JsonValue::Object(m) = &mut json {
                        m.insert("focused".to_string(), JsonValue::Number(id as i64));
                    }
                    match o {
                        Outcome::Ambiguous(_) => {
                            format!("Go: ambiguous ({n}), chose #{id}; {cands}")
                        }
                        _ => format!("Go: focused #{id}"),
                    }
                } else {
                    json =
                        JsonValue::obj([("error", s(&format!("pane #{id} could not be focused")))]);
                    format!("Go: pane #{id} could not be focused")
                }
            }
            (_, Outcome::None, _) => format!("Sem: no match for @{}", sanitize_display(phrase, 60)),
            (_, o, _) => format!("Sem: {} ({n} hit(s)): {cands}", outcome_name(o)),
        };
        self.set_command_data(json.to_json_string());
        self.active_pane_mut().set_status_message(Some(msg));
        false
    }
}
