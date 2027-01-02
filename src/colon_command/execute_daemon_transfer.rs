//! Executor for `:daemon transfer` and `:daemon restart --live` (lowered from
//! `Action::Daemon(SessionTransfer | RestartLive)`; unix only, other platforms report so).

use std::path::Path;

use crate::action::DaemonSupervisorOp;
use crate::api::json::JsonValue;
use crate::wm::WindowManager;

fn fail(wm: &mut WindowManager, what: &str, err: &str) {
    let res = JsonValue::obj([("status", JsonValue::String("error".into())), ("error", JsonValue::String(err.to_string()))]);
    wm.set_command_data(res.to_json_string());
    wm.active_pane_mut().set_status_message(Some(format!("{what} failed: {err}")));
}

fn strings(v: &[String]) -> JsonValue {
    JsonValue::Array(v.iter().cloned().map(JsonValue::String).collect())
}

/// Adds what became of this host's auto-unblock pause to a transfer's result and status line.
#[cfg(unix)]
fn note_pause(kept: Option<bool>, fields: &mut Vec<(&'static str, JsonValue)>, done: &mut String) {
    let Some(kept) = kept else { return };
    fields.push(("director_paused", JsonValue::Bool(kept)));
    if !kept {
        let warning = crate::daemon::transfer::PAUSE_NOT_CONFIRMED;
        fields.push(("warning", JsonValue::String(warning.to_string())));
        done.push_str(". ");
        done.push_str(warning);
    }
}

#[cfg(unix)]
pub(super) fn execute_transfer_op(wm: &mut WindowManager, runtime_dir: &Path, op: &DaemonSupervisorOp) {
    use crate::daemon::transfer::{self, SocketKind, TransferOpts};
    match op {
        DaemonSupervisorOp::SessionTransfer { sessions, all, to, takeover, retire } => {
            let res = (|| -> Result<transfer::TransferReport, String> {
                if !wm.is_host() {
                    return Err("this workspace is not a session host (--headless --host-ptys)".into());
                }
                crate::secure_fs::validate_safe_name(to)?;
                if !*takeover && wm.host_name() == Some(to.as_str()) {
                    return Err("cannot transfer sessions to the host they already live on".into());
                }
                let names = if *all {
                    wm.live_session_names()
                } else if sessions.is_empty() {
                    vec![wm.live_session_names()[0].clone()]
                } else {
                    sessions.clone()
                };
                let kind = if *takeover { SocketKind::Takeover } else { SocketKind::Accept };
                let target = transfer::socket_path_in(runtime_dir, to, kind)?;
                transfer::transfer_sessions(wm, &names, &target, *retire, TransferOpts::default())
            })();
            match res {
                Ok(r) => {
                    if *retire {
                        wm.request_retire();
                    }
                    let mut fields = vec![
                        ("status", JsonValue::String("transferred".into())),
                        ("to", JsonValue::String(to.clone())),
                        ("sessions", strings(&r.sessions)),
                        ("panes", JsonValue::Number(r.panes as i64)),
                        ("pids", JsonValue::Array(r.pids.iter().map(|p| JsonValue::Number(i64::from(*p))).collect())),
                    ];
                    let mut done = format!("Transferred {} session(s), {} window(s) to '{to}'", r.sessions.len(), r.panes);
                    note_pause(r.pause_kept, &mut fields, &mut done);
                    wm.set_command_data(JsonValue::obj(fields).to_json_string());
                    wm.active_pane_mut().set_status_message(Some(done));
                }
                Err(e) => fail(wm, "Session transfer", &e),
            }
        }
        DaemonSupervisorOp::RestartLive { name } => {
            let target = name.clone().or_else(|| wm.host_name().map(str::to_string)).unwrap_or_else(|| "default".to_string());
            match crate::daemon::restart_live::restart_live(Some(&mut *wm), runtime_dir, &target) {
                Ok(r) => {
                    let mut fields = vec![
                        ("status", JsonValue::String(if r.new_is_serving { "restarted" } else { "handed_over" }.into())),
                        ("name", JsonValue::String(r.name.clone())),
                        ("old_pid", JsonValue::Number(i64::from(r.old_pid))),
                        ("new_pid", JsonValue::Number(i64::from(r.new_pid))),
                        ("sessions", strings(&r.sessions)),
                        ("panes", JsonValue::Number(r.panes as i64)),
                        ("pids", JsonValue::Array(r.pids.iter().map(|p| JsonValue::Number(i64::from(*p))).collect())),
                    ];
                    let mut done = format!("Daemon '{}' restarted live: PID {} -> {}, {} window(s) kept", r.name, r.old_pid, r.new_pid, r.panes);
                    note_pause(r.pause_kept, &mut fields, &mut done);
                    wm.set_command_data(JsonValue::obj(fields).to_json_string());
                    wm.active_pane_mut().set_status_message(Some(done));
                }
                Err(e) => fail(wm, "Live restart", &e),
            }
        }
        DaemonSupervisorOp::MigrateSessions { source, sessions, keep_source } => {
            let target = source
                .clone()
                .or_else(|| wm.host_name().map(str::to_string))
                .unwrap_or_else(|| crate::thin::ensure::HOST_NAME.to_string());
            let subset = (!sessions.is_empty()).then_some(sessions.as_slice());
            match crate::daemon::restart_live::migrate_sessions_to_per_session_hosts(
                Some(&mut *wm),
                runtime_dir,
                &target,
                subset,
                !*keep_source,
            ) {
                Ok(r) => {
                    let migrated_json = JsonValue::Array(
                        r.migrated
                            .iter()
                            .map(|m| {
                                let mut row = vec![
                                    ("session", JsonValue::String(m.session.clone())),
                                    ("host", JsonValue::String(m.host.clone())),
                                    ("generation", JsonValue::Number(m.generation as i64)),
                                    ("pid", JsonValue::Number(i64::from(m.pid))),
                                    ("panes", JsonValue::Number(m.panes as i64)),
                                    (
                                        "pids",
                                        JsonValue::Array(m.pids.iter().map(|p| JsonValue::Number(i64::from(*p))).collect()),
                                    ),
                                ];
                                if let Some(kept) = m.pause_kept {
                                    row.push(("director_paused", JsonValue::Bool(kept)));
                                }
                                JsonValue::obj(row)
                            })
                            .collect(),
                    );
                    let failed_json = JsonValue::Array(
                        r.failed
                            .iter()
                            .map(|f| {
                                let mut row = vec![
                                    ("session", JsonValue::String(f.session.clone())),
                                    ("error", JsonValue::String(f.error.clone())),
                                    ("post_commit", JsonValue::Bool(f.post_commit)),
                                ];
                                if let Some(ref h) = f.target_host {
                                    row.push(("target_host", JsonValue::String(h.clone())));
                                }
                                if let Some(p) = f.target_pid {
                                    row.push(("target_pid", JsonValue::Number(i64::from(p))));
                                }
                                JsonValue::obj(row)
                            })
                            .collect(),
                    );
                    let status = if r.failed.is_empty() {
                        "migrated"
                    } else if r.migrated.is_empty() {
                        "error"
                    } else {
                        "partial"
                    };
                    let mut fields = vec![
                        ("status", JsonValue::String(status.into())),
                        ("source", JsonValue::String(r.source.clone())),
                        ("migrated", migrated_json),
                        ("skipped", strings(&r.skipped)),
                        ("failed", failed_json),
                        ("source_retired", JsonValue::Bool(r.source_retired)),
                    ];
                    let msg = if r.failed.is_empty() {
                        format!(
                            "Migrated {} session(s) from '{}' to per-session hosts{}",
                            r.migrated.len(),
                            r.source,
                            if r.source_retired { " (source retired)" } else { "" }
                        )
                    } else {
                        let any_post_commit = r.failed.iter().any(|f| f.post_commit);
                        let errs = r
                            .failed
                            .iter()
                            .map(|f| format!("{}: {}", f.session, f.error))
                            .collect::<Vec<_>>()
                            .join("; ");
                        fields.push(("error", JsonValue::String(errs.clone())));
                        let note = if any_post_commit {
                            "see details for moved/intact sessions"
                        } else {
                            "kept intact on source"
                        };
                        format!(
                            "Session migration from '{}': {} migrated, {} failed ({note}): {errs}",
                            r.source,
                            r.migrated.len(),
                            r.failed.len()
                        )
                    };
                    wm.set_command_data(JsonValue::obj(fields).to_json_string());
                    wm.active_pane_mut().set_status_message(Some(msg));
                }
                Err(e) => fail(wm, "Session migration", &e),
            }
        }
        _ => {}
    }
}

#[cfg(not(unix))]
pub(super) fn execute_transfer_op(wm: &mut WindowManager, _runtime_dir: &Path, _op: &DaemonSupervisorOp) {
    fail(wm, "Session transfer", "live session transfer is unix only (ConPTY handles cannot be passed between processes)");
}
