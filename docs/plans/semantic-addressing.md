# Semantic addressing (`@name`)

Status: S1 (engine), S2 (surfaces) and S3 (aliases, user concepts file, `@phrase` targets via `resolve_target`) implemented on `feat/semantic-s3`; S4+ not started. Branch `docs/semantic-addressing`.

## Problem

Bilterm can address a pane three ways today, and none of them takes a *meaning*:

| Today | Good at | Weak at |
|---|---|---|
| Hierarchical coordinates (`d0:w1:main:y2`, `coords.resolve`) | exact, positional | you must know where it is |
| Session find (`:find --cwd D --cmd C`, `PaneFacts`) | OS facts | exact flags, no typo or synonym tolerance |
| Registry find (`:find agent\|session\|history`, nucleo) | subsequence match on names | no phonetics, no synonyms, no explanation |

Goal: say what you mean ("the build pane", "claud in bilterm", "tests", spoken or mistyped) and get a
**deterministic, explainable** target. An LLM may enrich the result but is never required.

## Syntax

`@<phrase>` is a semantic address. `@build`, `@claude bilterm`, `@agent:claude`, `@test/ci`.
Anything not starting with `@` keeps its current meaning (coordinates, ids, names).
Qualifiers `kind:` (pane, session, window, agent), `cwd:`, `cmd:` narrow before ranking.

## Deterministic resolution (tiers, strongest first)

Same facts + same query => same ranked list, byte for byte. No clock, RNG or network.

1. **Facts per target**: user alias and tags, title, session name, cwd path segments, argv[0] and
   argv words (secret-looking command lines are never read: reuse `pane::redact::classify`), agent
   kind (`wm/agent_ident`), parked or running command. Screen text is never used.
2. **Normalise**: NFKC, lowercase, split on non-alphanumerics and camelCase and snake_case, drop a
   small stopword list ("the", "pane", "window", "my"), light suffix stemming (deterministic, in-tree,
   no dependency).
3. **Concept table** (static, reviewed, versioned): `build~compile~make~cargo`, `test~verify~check~ci`,
   `editor~vim~nvim~hx~emacs`, `shell~bash~zsh~fish`, `log~tail~journal`, agent names and common
   mishearings (`claud`, `cloud code`, `cursor agent`). A user file may extend it (secure_fs).
4. **Phonetic key** (Soundex-inspired, more robust). Soundex keeps 4 characters, keys the first letter
   and ignores digits and word order. Ours, `SemKey`, per token:
   - keeps the first letter and all digits; maps consonants to classes; collapses vowels and
     `h w y`; collapses repeats;
   - rewrites digraphs first (`ph>f`, `ck>k`, `kn>n`, `wr>r`, `gh`, `sch`, `tion`, `x>ks`, `c` hard
     or soft by next vowel, initial `ps`, `wh`, `ee/ea`);
   - **not truncated**: long names stay distinct, so `cargo` and `cargo-watch` do not collide;
   - one key per token, compared as a set, so word order does not matter.
5. **Edit distance**: Damerau-Levenshtein, bounded by token length (1 for 4-7 chars, 2 for 8+; 0 for
   shorter), so `bilterm`/`biltrem` match and `ls`/`rm` do not.
6. **Subsequence**: the existing `nucleo-matcher`, last resort, capped.

Score = highest tier hit, then token coverage, then recency of focus, then pane id (final stable
tie-break). Every hit carries `why`: `["alias", "synonym build~cargo", "phonetic claud~claude"]`.

**Ambiguity policy**: the result is `Unique`, `Ambiguous` (top two within a margin, or two targets in
one tier), or `None`. A command that acts (send text, close, kill) refuses `Ambiguous` and lists the
candidates; navigation (focus) may take the top hit and says so in the status line.

## LLM enrichment (optional, off by default)

`trait SemEnricher`; the default is `NullEnricher`. It runs only when the deterministic result is
`None` or `Ambiguous`, or when asked (`--enrich`). It can: expand the query into extra synonyms
(feeding tier 3 again, so the result stays deterministic given the expansion), or rerank the
*already-found* candidates. It can never invent a target, never overrides a tier 1-3 unique hit,
and its picks are labelled `llm` in `why`.

Privacy: it sends facts only (alias, title, cwd basename, command name), after the redaction already
used by session find; never screen text, env, or full paths unless `semantic.enrich_paths = true`.
Timeout 3 s, one call, cached by (query, fact-hash) in memory; provider and key come from the
existing config surface; no key => silently `Null` with `why` noting "enrichment unavailable". Egress
is covered by an allowlist test (`auditing-egress-and-telemetry`).

## Architecture

New module `src/wm/semantic/` (each file under ~800 lines):
`collect.rs` (facts from panes), `exec.rs`, `op.rs`, `normalize.rs`, `concepts.rs`, `phonetic.rs`, `distance.rs`, `rank.rs`,
`enrich.rs` (trait + Null), `mod.rs` (`SemOp`, `SemOutcome`). The engine is pure
(`fn resolve(&[Facts], &Query, &Concepts) -> Outcome`) so it is unit-testable with no WindowManager.

Surfaces (one vocabulary, UNI-R01): `Action::Semantic(SemOp)` through `WindowManager::apply`
(ARCH-R01); colon `:go @x`, `:sem resolve|explain @x`; CLI `bilterm sem resolve|explain`; RPC
`sem.resolve`; MCP `bilterm_sem_resolve`; palette entry; GUI parity test. Later stage: every
`--pane`/target argument accepts `@phrase` through one `resolve_target` seam.

Security: the user concept file and alias store go through `secure_fs` (0700/0600, atomic);
`validate_safe_name` for aliases; candidate lists and `why` strings go through `sanitize_display`;
caps on query length (256), tokens (16), targets examined (256), results (50).

## Stages

| Stage | Content | Tests |
|---|---|---|
| S1 | pure engine: normalise, concepts, phonetic key, distance, rank, `why` | golden corpus (insta), property tests: determinism, order-independence, no panic on any UTF-8 |
| S2 | facts from the WindowManager, `Action`, colon, CLI, RPC, MCP, palette, surface parity | uniformity tests like `phase51_uniformity` |
| S3 | aliases (`:alias`), user concepts file, persistence in layout, `@` accepted by target args | restore round trip |
| S4 | `SemEnricher` + one provider, cache, timeout, egress test | fake enricher: never overrides, labelled, off by default |
| S5 | USER_GUIDE, API.md, help catalog, CHANGELOG | doc-count tests |

## Decisions I made without asking (change any)

1. `@` as the sigil. 2. Acting commands refuse ambiguity; focus may proceed. 3. No new crate: phonetic,
distance and stemming are in-tree. 4. LLM off by default, facts-only, one call. 5. English concept
table first; the table format allows other languages later.

## Open questions

- Scoring (review #5): tier dominates coverage, so one exact token can beat a full phrase matched at a lower tier. Left as is for now; revisit with per-token tier weights.

- Which LLM provider should S4 use (the voice/STT config pattern exists in `src/stt/config.rs`)?
- Aliases (decided in S3): stored on the pane and saved in the session/layout file, so they are per session and travel with the window; there is no global alias store. Revisit if a cross-session alias is wanted.
- Should spoken input (STT) feed `@` directly? The phonetic key is built for it.
