//! Colon parser for `:dispatch` job orchestration commands (`UNI-R01`).

use crate::action::Action;
use crate::colon_command::ColonCommand;
use crate::wm::dispatch::{DispatchBatchSpec, DispatchJobSpec, DispatchOp};

pub const USAGE: &str =
    "Usage: :dispatch list | status <job_id> | cancel <job_id> [--signal] | spawn <json> | batch <json>";

/// Parses `:dispatch ...` subcommands into `Action::Dispatch(DispatchOp)`.
pub fn parse(args: &[&str], rest: &str) -> Result<ColonCommand, String> {
    let Some(&sub) = args.first() else {
        return Err(USAGE.to_string());
    };
    let tail = extract_subcommand_tail(rest);
    match sub {
        "list" | "ls" => {
            if args.len() != 1 {
                return Err(USAGE.to_string());
            }
            Ok(Action::Dispatch(DispatchOp::List))
        }
        "status" => {
            if args.len() != 2 || args[1].is_empty() {
                return Err("Usage: :dispatch status <job_id>".to_string());
            }
            Ok(Action::Dispatch(DispatchOp::Status {
                job_id: args[1].to_string(),
            }))
        }
        "cancel" => parse_cancel(&args[1..]),
        "spawn" => {
            if tail.is_empty() {
                return Err("Usage: :dispatch spawn <json>".to_string());
            }
            let spec: DispatchJobSpec =
                serde_json::from_str(tail).map_err(|e| format!("invalid dispatch spawn JSON: {e}"))?;
            Ok(Action::Dispatch(DispatchOp::Spawn(Box::new(spec))))
        }
        "batch" => {
            if tail.is_empty() {
                return Err("Usage: :dispatch batch <json>".to_string());
            }
            let batch = DispatchBatchSpec::parse_str(tail)?;
            Ok(Action::Dispatch(DispatchOp::Batch(batch)))
        }
        _ => Err(USAGE.to_string()),
    }
}

fn parse_cancel(rest: &[&str]) -> Result<ColonCommand, String> {
    let mut job_id: Option<&str> = None;
    let mut signal_only = false;
    for &arg in rest {
        match arg {
            "--signal" | "--signal-only" => signal_only = true,
            other if other.starts_with('-') => {
                return Err(format!("unknown flag '{other}'. Usage: :dispatch cancel <job_id> [--signal]"));
            }
            id if job_id.is_none() => job_id = Some(id),
            _ => return Err("Usage: :dispatch cancel <job_id> [--signal]".to_string()),
        }
    }
    let Some(job_id) = job_id else {
        return Err("Usage: :dispatch cancel <job_id> [--signal]".to_string());
    };
    Ok(Action::Dispatch(DispatchOp::Cancel {
        job_id: job_id.to_string(),
        signal_only,
    }))
}

fn extract_subcommand_tail(rest: &str) -> &str {
    let after_head = rest
        .trim_start()
        .strip_prefix("dispatch")
        .map(str::trim_start)
        .unwrap_or("");
    match after_head.split_once(char::is_whitespace) {
        Some((_, tail)) => tail.trim(),
        None => "",
    }
}

#[cfg(test)]
mod tests {
    use crate::action::Action;
    use crate::colon_command::parse_colon_command;
    use crate::wm::dispatch::{DispatchKind, DispatchOp};

    #[test]
    fn parses_dispatch_list_status_cancel_spawn_and_batch() {
        assert_eq!(
            parse_colon_command(":dispatch list"),
            Some(Ok(Action::Dispatch(DispatchOp::List)))
        );
        assert_eq!(
            parse_colon_command(":dispatch status build-1"),
            Some(Ok(Action::Dispatch(DispatchOp::Status {
                job_id: "build-1".to_string(),
            })))
        );
        assert_eq!(
            parse_colon_command(":dispatch cancel build-1"),
            Some(Ok(Action::Dispatch(DispatchOp::Cancel {
                job_id: "build-1".to_string(),
                signal_only: false,
            })))
        );
        assert_eq!(
            parse_colon_command(":dispatch cancel build-1 --signal"),
            Some(Ok(Action::Dispatch(DispatchOp::Cancel {
                job_id: "build-1".to_string(),
                signal_only: true,
            })))
        );
        assert_eq!(
            parse_colon_command(":dispatch cancel --signal build-1"),
            Some(Ok(Action::Dispatch(DispatchOp::Cancel {
                job_id: "build-1".to_string(),
                signal_only: true,
            })))
        );

        let spawned = parse_colon_command(
            r#":dispatch spawn {"job_id":"b1","kind":"build","command":"cargo test -q"}"#,
        )
        .expect("recognized :dispatch spawn")
        .expect("valid :dispatch spawn");
        match spawned {
            Action::Dispatch(DispatchOp::Spawn(spec)) => {
                assert_eq!(spec.job_id, "b1");
                assert_eq!(spec.kind, DispatchKind::Build);
                assert_eq!(spec.command.as_deref(), Some("cargo test -q"));
            }
            other => panic!("expected DispatchOp::Spawn, got {other:?}"),
        }

        let batched = parse_colon_command(
            r#":dispatch batch {"version":1,"jobs":[{"job_id":"b1","kind":"build"}]}"#,
        )
        .expect("recognized :dispatch batch")
        .expect("valid :dispatch batch");
        match batched {
            Action::Dispatch(DispatchOp::Batch(batch)) => {
                assert_eq!(batch.version, 1);
                assert_eq!(batch.jobs.len(), 1);
                assert_eq!(batch.jobs[0].job_id, "b1");
            }
            other => panic!("expected DispatchOp::Batch, got {other:?}"),
        }

        assert!(parse_colon_command(":dispatch").unwrap().is_err());
        assert!(parse_colon_command(":dispatch status").unwrap().is_err());
        assert!(parse_colon_command(":dispatch cancel").unwrap().is_err());
        assert!(parse_colon_command(":dispatch spawn {bad").unwrap().is_err());
        assert!(parse_colon_command(":dispatch batch {bad").unwrap().is_err());
        assert!(parse_colon_command(":dispatch nope").unwrap().is_err());
    }
}
