//! `SemKey`: a Soundex-inspired phonetic key, one per token, compared as a set.
//!
//! Differences from Soundex: not truncated (so `cargo` and `cargowatch` stay distinct), digraph
//! rewrites run first, digits are kept, the first letter is kept after rewriting, vowels and
//! `h w y` collapse, and adjacent repeated codes collapse.

fn class(c: char) -> Option<char> {
    Some(match c {
        'b' | 'f' | 'p' | 'v' => '1',
        'c' | 'g' | 'j' | 'k' | 'q' | 's' | 'x' | 'z' => '2',
        'd' | 't' => '3',
        'l' => '4',
        'm' | 'n' => '5',
        'r' => '6',
        _ => return None,
    })
}

fn rewrite(token: &str) -> String {
    let mut s = if token.bytes().any(|b| b.is_ascii_uppercase()) || !token.is_ascii() {
        token.to_lowercase()
    } else {
        token.to_string()
    };
    // Initial digraphs.
    for (from, to) in [("kn", "n"), ("wr", "r"), ("ps", "s"), ("wh", "w")] {
        if let Some(rest) = s.strip_prefix(from) {
            s = format!("{to}{rest}");
            break;
        }
    }
    let initial_gh = s.starts_with("gh");
    for (from, to) in [
        ("sch", "sk"),
        ("tion", "shn"),
        ("sion", "shn"),
        ("ch", "j"),
        ("ph", "f"),
        ("ck", "k"),
    ] {
        if s.contains(from) {
            s = s.replace(from, to);
        }
    }
    if initial_gh {
        s = format!("g{}", s.replacen("gh", "", 1).replace("gh", ""));
    } else if s.contains("gh") {
        s = s.replace("gh", "");
    }
    // `x` -> ks, `q` -> k, `c` hard (k) or soft (s) by the next letter.
    if !s.contains(['x', 'q', 'c']) {
        return s;
    }
    let cs: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(cs.len() + 2);
    for (i, &c) in cs.iter().enumerate() {
        match c {
            'x' => out.push_str("ks"),
            'q' => out.push('k'),
            'c' => out.push(if matches!(cs.get(i + 1), Some('e' | 'i' | 'y')) {
                's'
            } else {
                'k'
            }),
            _ => out.push(c),
        }
    }
    out
}

/// Phonetic key of one token (expected lowercase alphanumeric; anything else is kept verbatim).
pub fn sem_key(token: &str) -> String {
    let s = rewrite(token);
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut key = String::new();
    key.push(first);
    let mut last = class(first);
    for c in chars {
        let code = match class(c) {
            Some(d) => Some(d),
            None if matches!(c, 'a' | 'e' | 'i' | 'o' | 'u' | 'h' | 'w' | 'y') => None,
            None => Some(c),
        };
        if let Some(d) = code {
            if last != Some(d) {
                key.push(d);
            }
            last = Some(d);
        } else {
            // Vowels separate repeats of the same code only when the code differs after them;
            // collapsing across vowels is intended (spec: collapses vowels, then repeats).
        }
    }
    key
}
