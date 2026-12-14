//! Parser for `:sem resolve|explain|go <phrase>` and `:go <phrase>` (semantic addressing, S2).
//! The phrase is everything after the verb, so `:go @claude bilterm` keeps both words.

use super::ColonCommand;
use crate::action::Action;
use crate::wm::semantic::SemOp;

const USAGE: &str = "Usage: :sem resolve|explain|go @phrase  |  :go @phrase  |  :alias <name|clear>";

/// `Some` for `:sem ...` and `:go ...`; `None` for every other head.
pub(super) fn parse_semantic_colon_command(
    head: &str,
    parts: &[&str],
) -> Option<Result<ColonCommand, String>> {
    if head == "alias" {
        return Some(parse_alias(&parts[1..]));
    }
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

const ALIAS_USAGE: &str = "Usage: :alias <name>  |  :alias clear   (name: letters, digits, - and _, max 64)";

/// `:alias NAME|clear [--pane ID]`: alias of the active pane (or pane `ID`).
fn parse_alias(words: &[&str]) -> Result<ColonCommand, String> {
    let (name, pane) = match words {
        [n] => (*n, None),
        [n, "--pane", id] => (
            *n,
            Some(id.trim_start_matches('#').parse::<usize>().map_err(|_| ALIAS_USAGE.to_string())?),
        ),
        _ => return Err(ALIAS_USAGE.to_string()),
    };
    SemOp::alias(name, pane).map(Action::Semantic).map_err(|e| format!("{e}. {ALIAS_USAGE}"))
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
    fn alias_forms_round_trip_and_reject_bad_names() {
        for (txt, name, pane) in [
            (":alias build", Some("build"), None),
            (":alias clear", None, None),
            (":alias my_box-2 --pane 3", Some("my_box-2"), Some(3)),
        ] {
            let a = parse_colon_command(txt).unwrap().unwrap();
            let op = SemOp::Alias { name: name.map(str::to_string), pane };
            assert_eq!(a, Action::Semantic(op));
            assert_eq!(parse_colon_command(&a.colon_form_or_summary()).unwrap().unwrap(), a);
        }
        for txt in [":alias", ":alias a b", ":alias ../x", ":alias a.b", ":alias \u{1b}[31m", ":alias x --pane z", ":alias CON"] {
            assert!(parse_colon_command(txt).unwrap().is_err(), "{txt}");
        }
        let long = format!(":alias {}", "a".repeat(65));
        assert!(parse_colon_command(&long).unwrap().is_err());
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
