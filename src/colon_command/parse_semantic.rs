//! Parser for `:sem resolve|explain|go <phrase>` and `:go <phrase>` (semantic addressing, S2).
//! The phrase is everything after the verb, so `:go @claude bilterm` keeps both words.

use super::ColonCommand;
use crate::action::Action;
use crate::wm::semantic::SemOp;

const USAGE: &str = "Usage: :sem resolve|explain|go @phrase  |  :go @phrase";

/// `Some` for `:sem ...` and `:go ...`; `None` for every other head.
pub(super) fn parse_semantic_colon_command(
    head: &str,
    parts: &[&str],
) -> Option<Result<ColonCommand, String>> {
    let (mode, words) = match head {
        "go" => ("go", &parts[1..]),
        "sem" => match parts.get(1) {
            Some(m @ (&"resolve" | &"explain" | &"go")) => (*m, &parts[2..]),
            _ => return Some(Err(USAGE.to_string())),
        },
        _ => return None,
    };
    Some(
        SemOp::new(mode, &words.join(" "))
            .map(Action::Semantic)
            .map_err(|e| format!("{e}. {USAGE}")),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colon_command::parse_colon_command;

    #[test]
    fn parses_all_verbs_and_round_trips() {
        for (txt, op) in [
            (":sem resolve @build", SemOp::Resolve("build".into())),
            (
                ":sem explain @claude bilterm",
                SemOp::Explain("claude bilterm".into()),
            ),
            (":go @tests", SemOp::Go("tests".into())),
            (":sem go tests", SemOp::Go("tests".into())),
        ] {
            let a = parse_colon_command(txt).unwrap().unwrap();
            assert_eq!(a, Action::Semantic(op));
            assert_eq!(
                parse_colon_command(&a.colon_form_or_summary())
                    .unwrap()
                    .unwrap(),
                a
            );
        }
    }

    #[test]
    fn rejects_missing_verb_or_phrase() {
        for txt in [
            ":sem",
            ":sem bogus @x",
            ":sem resolve",
            ":sem resolve @",
            ":go",
            ":go @ ",
        ] {
            assert!(parse_colon_command(txt).unwrap().is_err(), "{txt}");
        }
    }
}
