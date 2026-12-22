//! Hand-rolled property tests (no extra crates): fixed-seed xorshift, so failures reproduce.

use super::*;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

const WORDS: &[&str] = &[
    "cargo", "build", "claude", "bilterm", "vim", "test", "ls", "rm", "watch", "logs", "docs",
    "web", "home", "bill", "make", "tail", "ci", "server", "bash", "codex",
];
const ODD: &[&str] = &[
    "é",
    "ß",
    "😀",
    "👨‍👩‍👧",
    "\u{0}",
    "\u{301}",
    "漢字",
    "א",
    "-",
    "_",
    " ",
    "\n",
    "A",
    "9",
];

fn word(r: &mut Rng) -> String {
    WORDS[r.below(WORDS.len())].to_string()
}

fn random_facts(r: &mut Rng, id: u64) -> Facts {
    Facts {
        id,
        alias: if r.below(4) == 0 {
            word(r)
        } else {
            String::new()
        },
        tags: (0..r.below(2)).map(|_| word(r)).collect(),
        title: word(r),
        session: word(r),
        cwd: (0..r.below(4)).map(|_| word(r)).collect(),
        argv: (0..r.below(4)).map(|_| word(r)).collect(),
        agent: if r.below(3) == 0 {
            word(r)
        } else {
            String::new()
        },
        ..Facts::default()
    }
}

fn random_text(r: &mut Rng, max_len: usize) -> String {
    (0..r.below(max_len + 1))
        .map(|_| match r.below(3) {
            0 => ODD[r.below(ODD.len())].to_string(),
            1 => word(r),
            _ => char::from_u32(r.below(0x3000) as u32)
                .unwrap_or('x')
                .to_string(),
        })
        .collect::<Vec<_>>()
        .join(if r.below(2) == 0 { " " } else { "" })
}

#[test]
fn deterministic_across_repeated_runs() {
    let mut r = Rng(0x9E37_79B9_7F4A_7C15);
    let c = Concepts::builtin();
    for _ in 0..200 {
        let facts: Vec<Facts> = (0..r.below(12) as u64)
            .map(|i| random_facts(&mut r, i))
            .collect();
        let q = format!("{} {}", word(&mut r), word(&mut r));
        let a = resolve(&facts, &q, &c);
        assert_eq!(a, resolve(&facts, &q, &c));
        assert_eq!(a, resolve(&facts.clone(), &q.clone(), &Concepts::builtin()));
    }
}

#[test]
fn word_order_independent() {
    let mut r = Rng(42);
    let c = Concepts::builtin();
    for _ in 0..200 {
        let facts: Vec<Facts> = (0..1 + r.below(10) as u64)
            .map(|i| random_facts(&mut r, i))
            .collect();
        let ws: Vec<String> = (0..1 + r.below(4)).map(|_| word(&mut r)).collect();
        let mut rev = ws.clone();
        rev.reverse();
        let mut rot = ws.clone();
        rot.rotate_left(1);
        let base = resolve(&facts, &ws.join(" "), &c);
        assert_eq!(base, resolve(&facts, &rev.join(" "), &c));
        assert_eq!(base, resolve(&facts, &rot.join(" "), &c));
    }
}

#[test]
fn fact_order_independent() {
    let mut r = Rng(7);
    let c = Concepts::builtin();
    for _ in 0..100 {
        let facts: Vec<Facts> = (0..2 + r.below(10) as u64)
            .map(|i| random_facts(&mut r, i))
            .collect();
        let mut rev = facts.clone();
        rev.reverse();
        let q = format!("{} {}", word(&mut r), word(&mut r));
        assert_eq!(resolve(&facts, &q, &c), resolve(&rev, &q, &c));
    }
}

#[test]
fn never_panics_on_arbitrary_utf8() {
    let mut r = Rng(0xDEAD_BEEF);
    let c = Concepts::builtin();
    let mut facts: Vec<Facts> = (0..6).map(|i| random_facts(&mut r, i)).collect();
    facts.push(Facts {
        id: 99,
        alias: random_text(&mut r, 50),
        title: random_text(&mut r, 50),
        argv: vec![random_text(&mut r, 50), "😀".repeat(3000)],
        ..Facts::default()
    });
    let fixed = [
        "",
        " ",
        "😀",
        "👨‍👩‍👧",
        "\u{0}",
        "é".repeat(5000).as_str().to_owned().leak(),
        "a".repeat(10_000).leak(),
    ];
    for q in fixed {
        let _ = resolve(&facts, q, &c);
        let _ = resolve(&[], q, &c);
    }
    for _ in 0..500 {
        let q = random_text(&mut r, 40);
        let _ = resolve(&facts, &q, &c);
        let _ = resolve(&facts, &q, &Concepts::empty());
        let hostile = vec![Facts {
            id: 1,
            title: q.clone(),
            alias: q.clone(),
            cwd: vec![q.clone()],
            ..Facts::default()
        }];
        let _ = resolve(&hostile, &q, &c);
    }
}

#[test]
fn ten_kilobyte_query_is_bounded() {
    let q = "claude ".repeat(1500);
    assert!(q.len() > 10_000);
    let facts = vec![Facts {
        id: 1,
        agent: "claude".into(),
        ..Facts::default()
    }];
    let Outcome::Unique(h) = resolve(&facts, &q, &Concepts::builtin()) else {
        panic!()
    };
    assert_eq!((h.id, h.why.len() <= 2), (1, true));
}

#[test]
fn hit_invariants_hold() {
    let mut r = Rng(1234);
    let c = Concepts::builtin();
    for _ in 0..100 {
        let facts: Vec<Facts> = (0..r.below(20) as u64)
            .map(|i| random_facts(&mut r, i))
            .collect();
        let q = format!(
            "{} {} {}",
            word(&mut r),
            word(&mut r),
            random_text(&mut r, 3)
        );
        let hits = rank(&facts, &q, &c);
        assert!(hits.len() <= MAX_RESULTS);
        for w in hits.windows(2) {
            assert!(w[0].score > w[1].score || (w[0].score == w[1].score && w[0].id < w[1].id));
        }
        for h in &hits {
            assert!(h.coverage_pct <= 100 && !h.why.is_empty());
        }
    }
}
