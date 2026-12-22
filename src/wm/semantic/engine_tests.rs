use super::*;

fn f(id: u64, agent: &str, cwd: &[&str], argv: &[&str]) -> Facts {
    Facts {
        id,
        agent: agent.into(),
        cwd: cwd.iter().map(|s| s.to_string()).collect(),
        argv: argv.iter().map(|s| s.to_string()).collect(),
        ..Facts::default()
    }
}

fn c() -> Concepts {
    Concepts::builtin()
}

fn unique(o: Outcome) -> Hit {
    match o {
        Outcome::Unique(h) => h,
        other => panic!("expected Unique, got {other:?}"),
    }
}

fn ambiguous_ids(o: Outcome) -> Vec<u64> {
    match o {
        Outcome::Ambiguous(v) => v.iter().map(|h| h.id).collect(),
        other => panic!("expected Ambiguous, got {other:?}"),
    }
}

fn corpus() -> Vec<Facts> {
    vec![
        f(1, "claude", &["home", "bill", "bilterm"], &["claude"]),
        f(3, "", &["home", "bill", "web"], &["vim", "index.html"]),
        f(4, "", &["var", "log"], &["tail", "-f", "syslog"]),
        f(5, "", &["home", "bill", "tools"], &["rm", "-rf", "cache"]),
        f(6, "", &["home", "bill", "docs"], &["ls", "-la"]),
    ]
}

#[test]
fn golden_claud_finds_claude_via_concept_table() {
    let h = unique(resolve(&corpus(), "claud", &c()));
    assert_eq!(h.id, 1);
    assert_eq!(h.tier, Tier::StemSynonym);
    assert_eq!(h.why, ["synonym claud~claude"]);
}

#[test]
fn golden_claud_finds_claude_via_phonetics_without_table() {
    let h = unique(resolve(&corpus(), "claud", &Concepts::empty()));
    assert_eq!(h.id, 1);
    assert_eq!(h.tier, Tier::Phonetic);
    assert_eq!(h.why, ["phonetic claud~claude"]);
}

#[test]
fn golden_biltrem_finds_bilterm() {
    let h = unique(resolve(&corpus(), "biltrem", &c()));
    assert_eq!(h.id, 1);
    assert_eq!(h.tier, Tier::Phonetic);
    assert_eq!(h.why, ["phonetic biltrem~bilterm"]);
}

#[test]
fn golden_edit_distance_tier_when_phonetics_differ() {
    // `bilterm` vs `bilterk`: one substitution, different phonetic key.
    let facts = vec![f(9, "", &["bilterk"], &[])];
    let h = unique(resolve(&facts, "bilterm", &c()));
    assert_eq!(h.tier, Tier::Edit);
    assert_eq!(h.why, ["edit bilterm~bilterk"]);
}

#[test]
fn golden_subsequence_is_last_resort() {
    let facts = vec![f(9, "", &[], &["bilterm"])];
    // a lone subsequence guess is below the Unique floor
    let Outcome::Ambiguous(v) = resolve(&facts, "bltm", &c()) else {
        panic!("expected Ambiguous");
    };
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].tier, Tier::Subsequence);
    assert_eq!(v[0].why, ["subsequence bltm~bilterm"]);
}

#[test]
fn golden_the_build_pane_finds_cargo_or_make() {
    let cargo = vec![f(1, "", &[], &["cargo", "check"]), f(2, "", &[], &["vim"])];
    let h = unique(resolve(&cargo, "the build pane", &c()));
    assert_eq!((h.id, h.tier), (1, Tier::StemSynonym));
    assert_eq!(h.why, ["synonym build~cargo"]);
    let make = vec![f(7, "", &[], &["make", "-j8"]), f(2, "", &[], &["vim"])];
    assert_eq!(unique(resolve(&make, "the build pane", &c())).id, 7);
}

#[test]
fn golden_stemmed_query_matches_exact_token() {
    let facts = vec![f(1, "", &[], &["cargo", "build"])];
    let h = unique(resolve(&facts, "builds", &c()));
    assert_eq!(h.tier, Tier::StemSynonym);
    assert_eq!(h.why, ["stem builds~build"]);
}

#[test]
fn golden_ls_and_rm_do_not_match_each_other() {
    let facts = vec![f(5, "", &[], &["rm", "-rf"]), f(6, "", &[], &["ls", "-la"])];
    assert_eq!(unique(resolve(&facts, "ls", &c())).id, 6);
    assert_eq!(unique(resolve(&facts, "rm", &c())).id, 5);
    assert_eq!(
        resolve(&[f(5, "", &[], &["rm"])], "ls", &c()),
        Outcome::None
    );
    assert_eq!(
        resolve(&[f(6, "", &[], &["ls"])], "rm", &c()),
        Outcome::None
    );
}

#[test]
fn golden_cargo_and_cargo_watch_are_distinct() {
    let facts = vec![
        f(1, "", &[], &["cargo", "run"]),
        f(2, "", &[], &["cargo-watch", "-x", "check"]),
    ];
    assert_ne!(sem_keys("cargo"), sem_keys("cargo-watch"));
    // The full name selects the watcher: it covers both query tokens, the plain pane only one.
    assert_eq!(unique(resolve(&facts, "cargo-watch", &c())).id, 2);
    // Plain `cargo` matches both exactly, so it is honestly ambiguous rather than guessing.
    assert_eq!(ambiguous_ids(resolve(&facts, "cargo", &c())), [1, 2]);
}

fn sem_keys(s: &str) -> Vec<String> {
    super::normalize::split_tokens(s)
        .iter()
        .map(|t| super::phonetic::sem_key(t))
        .collect()
}

#[test]
fn alias_beats_everything() {
    let mut a = f(1, "", &[], &["vim"]);
    a.alias = "build".into();
    let b = f(2, "", &[], &["cargo", "build"]);
    let h = unique(resolve(&[a, b], "build", &c()));
    assert_eq!((h.id, h.tier), (1, Tier::Alias));
    assert_eq!(h.why, ["alias build"]);
}

#[test]
fn tags_count_as_alias() {
    let mut a = f(1, "", &[], &[]);
    a.tags = vec!["deploy".into()];
    assert_eq!(unique(resolve(&[a], "deploy", &c())).tier, Tier::Alias);
}

#[test]
fn multi_token_coverage_picks_the_right_pane() {
    let facts = vec![
        f(1, "claude", &["home", "web"], &[]),
        f(2, "claude", &["home", "bilterm"], &[]),
    ];
    let h = unique(resolve(&facts, "claude bilterm", &c()));
    assert_eq!((h.id, h.coverage_pct), (2, 100));
}

#[test]
fn no_match_and_empty_queries_are_none() {
    assert_eq!(resolve(&corpus(), "zzzqqq", &c()), Outcome::None);
    assert_eq!(resolve(&corpus(), "", &c()), Outcome::None);
    assert_eq!(resolve(&corpus(), "the pane", &c()), Outcome::None);
    assert_eq!(resolve(&[], "claude", &c()), Outcome::None);
}

#[test]
fn margin_equal_candidates_are_ambiguous_and_ordered_by_id() {
    let facts = vec![
        f(9, "", &[], &["vim"]),
        f(2, "", &[], &["vim"]),
        f(5, "", &[], &["vim"]),
    ];
    assert_eq!(ambiguous_ids(resolve(&facts, "vim", &c())), [2, 5, 9]);
}

#[test]
fn margin_one_tier_step_is_unique() {
    let facts = vec![f(1, "", &[], &["vim"]), f(2, "", &[], &["nvim"])];
    // `vim` is exact on 1; on 2 it is only a synonym (editor group): one tier apart.
    let h = unique(resolve(&facts, "vim", &c()));
    assert_eq!(h.id, 1);
}

#[test]
fn margin_boundary_is_exactly_25_points() {
    // Four query tokens: each extra covered token adds 25 coverage points.
    let one = f(1, "", &[], &["alpha"]);
    let two = f(2, "", &[], &["alpha", "bravo"]);
    let q = "alpha bravo charlie delta";
    let h = unique(resolve(&[one.clone(), two.clone()], q, &c()));
    assert_eq!((h.id, h.score), (2, 550));
    // Same coverage gap but second also within margin when it matches as many tokens.
    let three = f(3, "", &[], &["alpha", "bravo"]);
    assert_eq!(ambiguous_ids(resolve(&[two, three], q, &c())), [2, 3]);
}

#[test]
fn ambiguous_list_is_capped() {
    let facts: Vec<Facts> = (0..200).map(|i| f(i, "", &[], &["vim"])).collect();
    let ids = ambiguous_ids(resolve(&facts, "vim", &c()));
    assert_eq!(ids.len(), MAX_RESULTS);
    assert_eq!(ids[0], 0);
}

#[test]
fn target_cap_keeps_lowest_ids() {
    let mut facts: Vec<Facts> = (0..MAX_TARGETS as u64 + 44)
        .map(|i| f(i, "", &[], &["other"]))
        .collect();
    facts.push(f(MAX_TARGETS as u64 + 100, "", &[], &["needle"]));
    assert_eq!(resolve(&facts, "needle", &c()), Outcome::None);
    facts[10] = f(10, "", &[], &["needle"]);
    assert_eq!(unique(resolve(&facts, "needle", &c())).id, 10);
}

#[test]
fn user_concepts_extend_resolution() {
    let facts = vec![f(1, "", &[], &["terraform"])];
    assert_eq!(resolve(&facts, "infra", &c()), Outcome::None);
    let u = Concepts::with_user("infra~terraform~tofu").unwrap();
    assert_eq!(unique(resolve(&facts, "infra", &u)).id, 1);
}

#[test]
fn why_is_populated_for_every_hit() {
    for h in rank(&corpus(), "claude bilterm vim", &c()) {
        assert!(!h.why.is_empty());
        assert!(h.coverage_pct > 0 && h.score >= h.tier as u32 * 100);
    }
}

#[test]
fn margin_just_below_25_points_is_ambiguous() {
    // Five query tokens: one extra covered token is 20 points, under the margin.
    let one = f(1, "", &[], &["alpha"]);
    let two = f(2, "", &[], &["alpha", "bravo"]);
    let q = "alpha bravo charlie delta echo";
    assert_eq!(ambiguous_ids(resolve(&[one, two], q, &c())), [2, 1]);
}

#[test]
fn unique_needs_tier_and_coverage_floor() {
    // low coverage: 1 of 4 tokens at Exact is below 50%
    let facts = vec![f(1, "", &["alpha"], &[])];
    let o = resolve(&facts, "alpha beta gamma delta", &c());
    assert_eq!(ambiguous_ids(o), [1]);
    // 2 of 4 clears the floor
    let facts = vec![f(1, "", &["alpha", "beta"], &[])];
    assert_eq!(
        unique(resolve(&facts, "alpha beta gamma delta", &c())).id,
        1
    );
    // no hit stays None
    assert_eq!(resolve(&facts, "zzzzqx", &c()), Outcome::None);
}

#[test]
fn three_letter_tokens_do_not_collide_phonetically() {
    let facts = vec![f(1, "", &[], &["got"])];
    let hits = rank(&facts, "git", &c());
    assert!(hits.iter().all(|h| h.tier != Tier::Phonetic), "{hits:?}");
}
