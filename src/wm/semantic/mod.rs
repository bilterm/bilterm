//! Semantic addressing (`@phrase`): S1 engine plus S2 wiring (`collect`, `op`, `exec`), see `docs/plans/semantic-addressing.md`.
//!
//! Pure and deterministic: same facts + same query + same concept table => same outcome, byte for
//! byte. The engine modules have no clock, RNG, network or file IO and no WindowManager access;
//! only `collect` (facts from live panes) and `exec` (run an op) touch the WindowManager.
//!
//! Pipeline: [`normalize`] (tokens, stopwords, stems) -> [`concepts`] (synonym groups) ->
//! [`phonetic`] (`SemKey`) -> [`distance`] (bounded Damerau-Levenshtein) -> [`rank`] (tiers, why,
//! ambiguity policy).

pub mod alias;
pub mod collect;
pub mod concepts;
pub mod concepts_file;
pub mod distance;
pub mod exec;
pub mod normalize;
pub mod op;
pub mod phonetic;
pub mod rank;
pub mod target;

#[cfg(test)]
mod alias_tests;
#[cfg(test)]
mod engine_tests;
#[cfg(test)]
mod prop_tests;
#[cfg(test)]
mod unit_tests;

pub use concepts::{CONCEPTS_VERSION, ConceptError, Concepts};
pub use op::{SemFilter, SemOp, SemOptions};
pub use rank::{rank, resolve};

/// Maximum query length in bytes; longer input is truncated at a char boundary.
pub const MAX_QUERY_BYTES: usize = 256;
/// Maximum distinct query tokens examined.
pub const MAX_QUERY_TOKENS: usize = 16;
/// Maximum targets examined (lowest ids first, so the cut is deterministic).
pub const MAX_TARGETS: usize = 1024;
/// Maximum hits returned or listed as ambiguous candidates.
pub const MAX_RESULTS: usize = 50;
/// Ambiguity margin on [`Hit::score`]: the top hit is `Unique` only when it leads the runner-up by
/// at least this much. `score = tier * 100 + coverage_pct`, so one tier step always clears it,
/// while equal tier needs 25 points more token coverage (one more of four query tokens).
pub const MARGIN: u32 = 25;

/// Plain facts about one addressable target. All text is untrusted and is capped while tokenised.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    pub id: u64,
    /// User alias (strongest signal).
    pub alias: String,
    /// User tags (treated like the alias).
    pub tags: Vec<String>,
    pub title: String,
    pub session: String,
    /// Path segments of the working directory.
    pub cwd: Vec<String>,
    /// argv[0] and argument words (callers must already have dropped secret-looking command lines).
    pub argv: Vec<String>,
    /// Agent kind, for example `claude`.
    pub agent: String,
    /// Target origin: `"live"`, `"live-parked"`, or `"daemon:<name>"`.
    pub origin: String,
    /// Bound/detected tool id from `ToolRegistry` / `DirectorState`.
    pub tool_id: String,
    /// Director/tool state, for example `"blocked"` or `"errored"`.
    pub state: String,
    /// Blocker kind key when blocked, for example `"mcp_permission"`.
    pub blocker_kind: String,
    /// Daemon name when `origin` is `"daemon:<name>"`.
    pub daemon: String,
}

/// Match strength, weakest to strongest. The numeric value feeds [`Hit::score`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Subsequence = 1,
    Edit = 2,
    Phonetic = 3,
    StemSynonym = 4,
    Exact = 5,
    Alias = 6,
}

/// One ranked target with the reasons it matched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub id: u64,
    /// `tier * 100 + coverage_pct`.
    pub score: u32,
    /// Strongest tier reached by any query token.
    pub tier: Tier,
    /// Percent of query tokens that matched at any tier (0..=100).
    pub coverage_pct: u32,
    /// One entry per matched query token, for example `phonetic claud~claude`.
    pub why: Vec<String>,
}

/// Result of [`resolve`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// One clear, confident winner (tier >= Edit, coverage >= 50%; sole hit, or leads the
    /// runner-up by at least [`MARGIN`]).
    Unique(Hit),
    /// Hits within [`MARGIN`] of the top, best first (at most [`MAX_RESULTS`]), or a single weak
    /// hit that fails the confidence floor.
    /// Acting commands must refuse this and list the candidates.
    Ambiguous(Vec<Hit>),
    /// Nothing matched (or the query had no meaningful tokens).
    None,
}
#[cfg(test)]
mod named_agent_tests;
