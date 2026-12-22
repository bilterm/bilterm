//! Fuzzy ranking for `:find` (Phase 50.1-04, FND-R02).
//!
//! Same matcher as the command palette (`WindowManager::filtered_palette_items`):
//! nucleo `Pattern::parse` (ignore-case, smart normalisation) over the row haystack,
//! guarded by `catch_unwind`, with the palette's substring (100) / subsequence (10) fallback.
//! Rows sort by origin group first (Live, SavedSession, HistoryLog; D-U3 / P-05), then score
//! descending, then `order` descending, then `id` ascending.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};

use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

use super::types::{FIND_QUERY_CAP, FIND_RESULTS_CAP, FindRow};
use crate::wm::semantic::Concepts;
use crate::wm::semantic::concepts_file;
use crate::wm::semantic::distance::{max_edits, near};
use crate::wm::semantic::normalize::{split_tokens, stem, truncate_bytes};
use crate::wm::semantic::phonetic::sem_key;

/// Byte cap on haystack text inspected by the semantic fallback (bounds pathological inputs).
const MAX_SEMANTIC_HAY_BYTES: usize = 1024;
/// Token cap on haystack tokens inspected by the semantic fallback.
const MAX_SEMANTIC_TOKENS: usize = 128;
/// Token cap on query tokens inspected by the semantic fallback.
const MAX_SEMANTIC_QUERY_TOKENS: usize = 16;
/// Minimum query token length for phonetic fallback matching.
const MIN_PHONETIC_LEN: usize = 4;

type PreparedQueryToken = (String, String, String, usize, Vec<usize>);
type SemTokenCache = HashMap<String, (String, String, Vec<usize>)>;

/// A ranked, truncated candidate list.
#[derive(Clone, Debug)]
pub struct Ranked {
    pub rows: Vec<FindRow>,
    /// Matching rows before truncation.
    pub total: usize,
    pub truncated: bool,
}

/// Ranks `rows` against `query` and returns at most `limit.clamp(1, FIND_RESULTS_CAP)` of them.
///
/// Shares [`search_inner`] with [`search_filtered`] so structured `key:value` filters apply
/// everywhere while preserving exact fuzzy ranking parity with the command palette
/// (`tests/phase50_1_rank.rs::ranking_parity_with_palette`, no semantic fallback).
pub fn search(rows: Vec<FindRow>, query: &str, limit: usize) -> Ranked {
    search_inner(rows, query, limit, false)
}

/// Applies structured `key:value` filters, then ranks remaining free-form terms using fuzzy
/// matching with a semantic (stem/synonym/phonetic/edit-distance) fallback.
///
/// Populates `row.match_why` and preserves `(Origin::priority, Reverse(score), Reverse(order), id)`.
pub fn search_filtered(rows: Vec<FindRow>, query: &str, limit: usize) -> Ranked {
    search_inner(rows, query, limit, true)
}

fn search_inner(rows: Vec<FindRow>, query: &str, limit: usize, use_semantic: bool) -> Ranked {
    let q: String = query.trim().chars().take(FIND_QUERY_CAP).collect();
    let pq = super::filter::parse_query(&q);
    search_with_parsed(rows, &pq, limit, use_semantic)
}

/// Applies a pre-parsed [`super::filter::ParsedQuery`] (preserving structured filter values without
/// concatenating them into a single capped string) and ranks `pq.terms`.
pub fn search_with_parsed(
    rows: Vec<FindRow>,
    pq: &super::filter::ParsedQuery,
    limit: usize,
    use_semantic: bool,
) -> Ranked {
    let limit = limit.clamp(1, FIND_RESULTS_CAP);
    let terms_lc = pq.terms.trim().to_lowercase();
    let mut matcher = Matcher::new(Config::DEFAULT);
    let pattern = Pattern::parse(&terms_lc, CaseMatching::Ignore, Normalization::Smart);
    let mut buf = Vec::new();
    let mut concepts = None;
    let q_prepared: Option<Vec<PreparedQueryToken>> =
        use_semantic.then(|| {
            let table = concepts.get_or_insert_with(concepts_file::current);
            split_tokens(truncate_bytes(&terms_lc, FIND_QUERY_CAP))
                .into_iter()
                .take(MAX_SEMANTIC_QUERY_TOKENS)
                .map(|raw| {
                    let len = raw.chars().count();
                    let st = stem(&raw);
                    let key = if len >= MIN_PHONETIC_LEN { sem_key(&raw) } else { String::new() };
                    let groups = table.groups_of(&raw, &st);
                    (raw, st, key, len, groups)
                })
                .collect()
        });

    let mut scored: Vec<FindRow> = Vec::with_capacity(rows.len());
    let mut sem_cache: SemTokenCache = HashMap::new();
    for mut row in rows {
        row.matched.clear();
        let Some(filter_why) = super::filter::matches_filters(&row, pq) else {
            continue;
        };
        row.match_why = None;
        if terms_lc.is_empty() {
            row.score = 0;
            if !filter_why.is_empty() {
                row.match_why = Some(filter_why);
            }
        } else if let Some(score) = score_row(&pattern, &mut matcher, &mut buf, &row.haystack, &terms_lc) {
            row.score = score;
            if !filter_why.is_empty() {
                row.match_why = Some(filter_why);
            }
        } else if let Some(qp) = q_prepared.as_deref() {
            let table = concepts.get_or_insert_with(concepts_file::current);
            let Some((bonus, sem_why)) =
                semantic_bonus_prepared(&row.haystack, qp, table, &mut sem_cache)
            else {
                continue;
            };
            row.score = bonus;
            row.match_why = Some(if filter_why.is_empty() {
                sem_why
            } else {
                format!("{filter_why} {sem_why}")
            });
        } else {
            continue;
        }
        scored.push(row);
    }
    scored.sort_by(|a, b| {
        (a.source.origin.priority(), Reverse(a.score), Reverse(a.order), &a.id).cmp(&(
            b.source.origin.priority(),
            Reverse(b.score),
            Reverse(b.order),
            &b.id,
        ))
    });
    let total = scored.len();
    scored.truncate(limit);
    if !terms_lc.is_empty() {
        for row in &mut scored {
            row.matched = label_indices(&pattern, &mut matcher, row);
        }
    }
    Ranked { truncated: total > scored.len(), rows: scored, total }
}

/// Fallback semantic score using stem/synonym (400), phonetic (300), or edit distance (200).
pub fn semantic_bonus(haystack: &str, terms_lc: &str) -> Option<(u32, String)> {
    let table = concepts_file::current();
    let qp: Vec<PreparedQueryToken> =
        split_tokens(truncate_bytes(terms_lc, FIND_QUERY_CAP))
            .into_iter()
            .take(MAX_SEMANTIC_QUERY_TOKENS)
            .map(|raw| {
                let len = raw.chars().count();
                let st = stem(&raw);
                let key = if len >= MIN_PHONETIC_LEN { sem_key(&raw) } else { String::new() };
                let groups = table.groups_of(&raw, &st);
                (raw, st, key, len, groups)
            })
            .collect();
    let mut sem_cache = HashMap::new();
    semantic_bonus_prepared(haystack, &qp, &table, &mut sem_cache)
}

fn semantic_bonus_prepared(
    haystack: &str,
    q_toks: &[PreparedQueryToken],
    concepts: &Concepts,
    sem_cache: &mut SemTokenCache,
) -> Option<(u32, String)> {
    if q_toks.is_empty() {
        return None;
    }
    let hay_toks: Vec<String> = split_tokens(truncate_bytes(haystack, MAX_SEMANTIC_HAY_BYTES))
        .into_iter()
        .take(MAX_SEMANTIC_TOKENS)
        .collect();
    if hay_toks.is_empty() {
        return None;
    }
    let mut best: Option<(u32, String)> = None;
    let offer = |best: &mut Option<(u32, String)>, score: u32, why: String| {
        let better = match best {
            None => true,
            Some((bs, bw)) => score > *bs || (score == *bs && why < *bw),
        };
        if better {
            *best = Some((score, why));
        }
    };
    let need_phonetic = q_toks.iter().any(|(_, _, key, _, _)| !key.is_empty());
    let need_concepts = q_toks.iter().any(|(_, _, _, _, g)| !g.is_empty());
    let mut matched_q = vec![false; q_toks.len()];
    for t_raw in &hay_toks {
        let t_len = if t_raw.is_ascii() { t_raw.len() } else { t_raw.chars().count() };
        let t_has_digit = t_raw.bytes().any(|b| b.is_ascii_digit());
        let (t_stem, t_key, t_groups) = if let Some(hit) = sem_cache.get(t_raw) {
            hit
        } else {
            let st = stem(t_raw);
            let key = if need_phonetic && !t_has_digit && t_len >= MIN_PHONETIC_LEN {
                sem_key(t_raw)
            } else {
                String::new()
            };
            let groups = if need_concepts {
                concepts.groups_of(t_raw, &st)
            } else {
                Vec::new()
            };
            sem_cache.entry(t_raw.clone()).or_insert((st, key, groups))
        };
        for (qi, (q, q_stem, q_key, q_len, q_groups)) in q_toks.iter().enumerate() {
            let q_has_digit = q.bytes().any(|b| b.is_ascii_digit());
            if t_stem == q_stem {
                matched_q[qi] = true;
                offer(&mut best, 400, format!("stem {q}~{t_raw}"));
            } else if !q_groups.is_empty() && t_groups.iter().any(|g| q_groups.contains(g)) {
                matched_q[qi] = true;
                offer(&mut best, 400, format!("synonym {q}~{t_raw}"));
            } else if !q_has_digit
                && !t_has_digit
                && !q_key.is_empty()
                && !t_key.is_empty()
                && t_key == q_key
            {
                matched_q[qi] = true;
                offer(&mut best, 300, format!("phonetic {q}~{t_raw}"));
            } else if !q_has_digit
                && !t_has_digit
                && q_len.abs_diff(t_len) <= max_edits((*q_len).min(t_len))
                && near(q, t_raw).is_some()
            {
                matched_q[qi] = true;
                offer(&mut best, 200, format!("edit {q}~{t_raw}"));
            }
        }
    }
    if matched_q.iter().all(|&m| m) {
        best
    } else {
        None
    }
}

fn score_row(
    pattern: &Pattern,
    matcher: &mut Matcher,
    buf: &mut Vec<char>,
    haystack: &str,
    q_lower: &str,
) -> Option<u32> {
    catch_unwind(AssertUnwindSafe(|| {
        buf.clear();
        pattern.score(Utf32Str::new(haystack, buf), matcher)
    }))
    .ok()
    .flatten()
    .or_else(|| fallback_score(haystack, q_lower))
    .map(|s| s.saturating_add(name_bonus(haystack, q_lower)))
}

/// Score bonus for matching the first word of `haystack` (the command name, e.g. `:broadcast`
/// in `:broadcast - ...`): exact 30000, prefix 20000, subsequence 10000, so a command named by the
/// query outranks fuzzy hits in longer commands or descriptions. Shared by the palette and `search`
/// so their orders stay identical.
pub fn name_bonus(haystack: &str, q_lower: &str) -> u32 {
    let name = haystack.split_whitespace().next().unwrap_or("").trim_start_matches(':').to_lowercase();
    let q = q_lower.trim_start_matches(':');
    if q.is_empty() || name.is_empty() {
        return 0;
    }
    if name == q {
        return 30_000;
    }
    if name.starts_with(q) {
        return 20_000;
    }
    let mut it = name.chars();
    if q.chars().all(|qc| it.any(|nc| nc == qc)) { 10_000 } else { 0 }
}

/// Palette fallback: substring scores 100, subsequence scores 10.
fn fallback_score(haystack: &str, needle_lower: &str) -> Option<u32> {
    if haystack.is_ascii() && needle_lower.is_ascii() {
        let h = haystack.as_bytes();
        let n = needle_lower.as_bytes();
        if n.is_empty()
            || h.windows(n.len())
                .any(|w| w.iter().zip(n).all(|(&hc, &nc)| hc.to_ascii_lowercase() == nc))
        {
            return Some(100);
        }
        let mut hi = h.iter();
        return n
            .iter()
            .all(|&nc| hi.any(|&hc| hc.to_ascii_lowercase() == nc))
            .then_some(10);
    }
    let hay_lower = haystack.to_lowercase();
    if hay_lower.contains(needle_lower) {
        return Some(100);
    }
    let mut hay_chars = hay_lower.chars();
    needle_lower.chars().all(|nc| hay_chars.any(|hc| hc == nc)).then_some(10)
}

/// Sorted, deduped char indices of the match that fall inside `label`.
fn label_indices(pattern: &Pattern, matcher: &mut Matcher, row: &FindRow) -> Vec<u32> {
    let label_chars = row.label.chars().count() as u32;
    let mut idx: Vec<u32> = catch_unwind(AssertUnwindSafe(|| {
        let mut buf = Vec::new();
        let mut out = Vec::new();
        pattern.indices(Utf32Str::new(&row.haystack, &mut buf), matcher, &mut out);
        out
    }))
    .unwrap_or_default();
    idx.retain(|&i| i < label_chars);
    idx.sort_unstable();
    idx.dedup();
    idx
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wm::agent_state::AgentState;
    use crate::wm::registry::types::{FindKind, Origin, PaneRow, ResultSource, RowData};

    fn make_row(id: &str, label: &str, hay: &str, origin: Origin) -> FindRow {
        let mut r = FindRow::empty(FindKind::Session);
        r.id = id.into();
        r.label = label.into();
        r.haystack = hay.into();
        r.source = ResultSource { origin, name: "s".into(), path: None };
        r
    }

    #[test]
    fn search_filtered_applies_prefixes_and_populates_match_why() {
        let mut a = make_row("a", "srv", "srv billing", Origin::Live);
        a.session = "auth-api".into();
        a.tool_id = Some("opencode".into());
        a.agent_state = Some(AgentState::Blocked);
        a.data = RowData::Pane(PaneRow {
            pane: 1,
            title: "srv".into(),
            cwd: Some("/srv/billing".into()),
            cwd_trusted: true,
            running_command: Some("cargo test".into()),
        });

        let mut b = make_row("b", "other", "other billing", Origin::Live);
        b.session = "other".into();
        b.tool_id = Some("claude".into());
        b.agent_state = Some(AgentState::Idle);

        let ranked = search_filtered(vec![a, b], "tool:opencode state:blocked", 10);
        assert_eq!(ranked.rows.len(), 1);
        assert_eq!(ranked.rows[0].id, "a");
        assert_eq!(ranked.rows[0].score, 0);
        let why = ranked.rows[0].match_why.as_deref().unwrap_or("");
        assert!(why.contains("tool=opencode"));
        assert!(why.contains("state=blocked"));
    }

    #[test]
    fn search_filtered_uses_semantic_bonus_and_keeps_origin_priority() {
        let log_exact = make_row("log", "compile", "compile service", Origin::HistoryLog);
        let live_syn = make_row("live", "build", "build service", Origin::Live);
        let miss = make_row("miss", "zzz", "zzz unrelated", Origin::Live);

        // "compile" is a synonym of "build" in built-in concepts.
        let ranked = search_filtered(vec![log_exact, live_syn, miss], "compile", 10);
        let ids: Vec<&str> = ranked.rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["live", "log"]);
        assert!(ranked.rows[0].score >= 400);
        assert!(ranked.rows[0].match_why.as_deref().unwrap_or("").contains("synonym"));
    }

    #[test]
    fn semantic_fallback_requires_all_query_tokens_and_skips_digit_edit_distance() {
        let exact = make_row("199", "echo b199", "echo b199", Origin::Live);
        let other = make_row("136", "echo b136", "echo b136", Origin::Live);
        let near_num = make_row("198", "echo b198", "echo b198", Origin::Live);
        let ranked = search_filtered(vec![exact, other, near_num], "echo b199", 10);
        let ids: Vec<&str> = ranked.rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["199"]);
    }
}
