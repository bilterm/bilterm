//! Parser for `:restore status | now [pane] | all | pause | resume` (R1).

use super::ColonCommand;

pub const RESTORE_USAGE: &str = "Usage: :restore status | now [pane] | all | pause | resume";

/// Parses the arguments after `:restore`.
pub(super) fn parse(args: &[&str]) -> Result<ColonCommand, String> {
    match args {
        [] | ["status"] => Ok(ColonCommand::RestoreStatus),
        ["all"] => Ok(ColonCommand::RestoreAll),
        ["pause"] => Ok(ColonCommand::RestorePause),
        ["resume"] => Ok(ColonCommand::RestoreResume),
        ["now"] => Ok(ColonCommand::RestoreNow(None)),
        ["now", id] => {
            let n = id.trim_start_matches('#').parse::<usize>().map_err(|_| RESTORE_USAGE.to_string())?;
            Ok(ColonCommand::RestoreNow(Some(n)))
        }
        _ => Err(RESTORE_USAGE.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use crate::colon_command::{parse_colon_command, ColonCommand};

    #[test]
    fn parses_restore_verbs_and_round_trips() {
        let p = |s: &str| parse_colon_command(s);
        assert_eq!(p(":restore"), Some(Ok(ColonCommand::RestoreStatus)));
        assert_eq!(p(":restore now"), Some(Ok(ColonCommand::RestoreNow(None))));
        assert_eq!(p(":restore now #4"), Some(Ok(ColonCommand::RestoreNow(Some(4)))));
        assert_eq!(p(":restore all"), Some(Ok(ColonCommand::RestoreAll)));
        assert!(p(":restore now x").is_some_and(|r| r.is_err()));
        assert!(p(":restore bogus").is_some_and(|r| r.is_err()));
        for a in [
            ColonCommand::RestoreStatus,
            ColonCommand::RestoreAll,
            ColonCommand::RestorePause,
            ColonCommand::RestoreResume,
            ColonCommand::RestoreNow(None),
            ColonCommand::RestoreNow(Some(7)),
        ] {
            assert_eq!(p(&a.colon_form_or_summary()), Some(Ok(a)));
        }
    }
}
