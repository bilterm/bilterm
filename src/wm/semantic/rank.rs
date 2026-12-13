//! Tiered ranking and the ambiguity policy.
//!
//! Per query token the strongest tier wins: alias > exact token > stem/synonym > phonetic >
//! edit distance > nucleo subsequence. A target's `score = best_tier * 100 + coverage_pct`; hits
//! sort by score descending, then pane id ascending (final stable tie-break).

use super::concepts::Concepts;
use super::distance::near;
use super::normalize::{query_tokens, split_tokens, stem, truncate_bytes};
use super::phonetic::sem_key;
use super::{Facts, Hit, MARGIN, MAX_RESULTS, MAX_TARGETS, Outcome, Tier};
use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

const MAX_TARGET_TOKENS: usize = 128;
const MAX_FIELD_BYTES: usize = 1024;
const MIN_FUZZY_LEN: usize = 3;
const MIN_PHONETIC_LEN: usize = 4;

struct TTok {
    raw: String,
    stem: String,
    key: String,
    alias: bool,
}

fn push_tokens(out: &mut Vec<TTok>, text: &str, alias: bool) {
    for raw in split_tokens(truncate_bytes(text, MAX_FIELD_BYTES)) {
        if out.len() >= MAX_TARGET_TOKENS {
            return;
        }
        out.push(TTok {
            stem: stem(&raw),
            key: sem_key(&raw),
            raw,
            alias,
        });
    }
}

fn target_tokens(f: &Facts) -> Vec<TTok> {
    let mut v = Vec::new();
    push_tokens(&mut v, &f.alias, true);
    for t in &f.tags {
        push_tokens(&mut v, t, true);
    }
    push_tokens(&mut v, &f.agent, false);
    push_tokens(&mut v, &f.title, false);
    push_tokens(&mut v, &f.session, false);
    for s in f.cwd.iter().chain(&f.argv) {
        push_tokens(&mut v, s, false);
    }
    v
}

struct Q {
    raw: String,
    stem: String,
    key: String,
    len: usize,
    pat: Pattern,
}

struct Fuzzy {
    matcher: Matcher,
    buf: Vec<char>,
}

/// Best (tier, why) for one query token against a target's tokens.
fn best_match(q: &Q, ts: &[TTok], c: &Concepts, fz: &mut Fuzzy) -> Option<(Tier, String)> {
    let mut best: Option<(Tier, String)> = None;
    let top = std::cell::Cell::new(Tier::Subsequence);
    let mut offer = |tier: Tier, why: String| {
        top.set(top.get().max(tier));
        let better = match &best {
            None => true,
            Some((bt, bw)) => tier > *bt || (tier == *bt && why < *bw),
        };
        if better {
            best = Some((tier, why));
        }
    };
    for t in ts {
        if t.alias && (t.raw == q.raw || t.stem == q.stem) {
            offer(Tier::Alias, format!("alias {}", q.raw));
        } else if t.raw == q.raw {
            offer(Tier::Exact, format!("exact {}", q.raw));
        } else if t.stem == q.stem {
            offer(Tier::StemSynonym, format!("stem {}~{}", q.raw, t.raw));
        } else if c.related((&q.raw, &q.stem), (&t.raw, &t.stem)) {
            offer(Tier::StemSynonym, format!("synonym {}~{}", q.raw, t.raw));
        } else if q.len >= MIN_PHONETIC_LEN && !q.key.is_empty() && t.key == q.key {
            offer(Tier::Phonetic, format!("phonetic {}~{}", q.raw, t.raw));
        } else if top.get() > Tier::Edit {
            // a stronger tier already won for this token; skip the costly fuzzy tiers
        } else if near(&q.raw, &t.raw).is_some() {
            offer(Tier::Edit, format!("edit {}~{}", q.raw, t.raw));
        } else if q.len >= MIN_FUZZY_LEN && t.raw.chars().count() > q.len {
            let hay = Utf32Str::new(&t.raw, &mut fz.buf);
            if q.pat.score(hay, &mut fz.matcher).is_some() {
                offer(
                    Tier::Subsequence,
                    format!("subsequence {}~{}", q.raw, t.raw),
                );
            }
        }
    }
    best
}

/// All matching targets, best first, at most [`MAX_RESULTS`]. Order of `facts` does not matter.
pub fn rank(facts: &[Facts], query: &str, concepts: &Concepts) -> Vec<Hit> {
    let qs: Vec<Q> = query_tokens(query)
        .into_iter()
        .map(|raw| Q {
            stem: stem(&raw),
            key: sem_key(&raw),
            len: raw.chars().count(),
            pat: Pattern::parse(&raw, CaseMatching::Ignore, Normalization::Smart),
            raw,
        })
        .collect();
    if qs.is_empty() {
        return Vec::new();
    }
    let mut targets: Vec<&Facts> = facts.iter().collect();
    targets.sort_by_key(|f| f.id);
    targets.dedup_by_key(|f| f.id);
    targets.truncate(MAX_TARGETS);

    let mut fz = Fuzzy {
        matcher: Matcher::new(Config::DEFAULT),
        buf: Vec::new(),
    };
    let mut hits = Vec::new();
    for f in targets {
        let ts = target_tokens(f);
        let mut tier: Option<Tier> = None;
        let mut why = Vec::new();
        let mut matched = 0u32;
        for q in &qs {
            if let Some((t, w)) = best_match(q, &ts, concepts, &mut fz) {
                matched += 1;
                tier = tier.max(Some(t));
                why.push(w);
            }
        }
        let Some(tier) = tier else { continue };
        let coverage_pct = matched * 100 / qs.len() as u32;
        hits.push(Hit {
            id: f.id,
            score: tier as u32 * 100 + coverage_pct,
            tier,
            coverage_pct,
            why,
        });
    }
    hits.sort_by(|a, b| b.score.cmp(&a.score).then(a.id.cmp(&b.id)));
    hits.truncate(MAX_RESULTS);
    hits
}

/// A hit confident enough to be `Unique`: a real match (edit distance or better), not a lone
/// subsequence guess, covering at least half of the query tokens.
fn confident(h: &Hit) -> bool {
    h.tier >= Tier::Edit && h.coverage_pct >= 50
}

/// Resolves `query` against `facts`. `Unique` when the top hit is confident and either alone or
/// leads the runner-up by at least [`MARGIN`] score points; otherwise `Ambiguous` with every hit
/// within the margin (a lone weak hit is `Ambiguous` with one candidate). `None` for no hit.
pub fn resolve(facts: &[Facts], query: &str, concepts: &Concepts) -> Outcome {
    let mut hits = rank(facts, query, concepts);
    if hits.is_empty() {
        return Outcome::None;
    }
    let top = hits[0].score;
    let clear = hits.len() == 1 || top - hits[1].score >= MARGIN;
    if clear && confident(&hits[0]) {
        return Outcome::Unique(hits.remove(0));
    }
    hits.retain(|h| top - h.score < MARGIN);
    Outcome::Ambiguous(hits)
}
