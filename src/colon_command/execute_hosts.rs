//! Executor for `Action::Hosts` (SOS phase 1): `:hosts list|connect|disconnect|reconnect|call|result`.

use crate::api::json::JsonValue;
use crate::hosts::{op::USAGE, validate_link_name, validate_method, CallStatus, CallTarget, HostResult, HostsOp, LinkConfig, Snapshot, MAX_CALL_WAIT};
use crate::thin::transport::resolve_profile;
use crate::wm::WindowManager;

fn fail(wm: &mut WindowManager, msg: String) {
    wm.record_automation_error(msg.clone());
    wm.active_pane_mut().set_status_message(Some(msg));
}

fn emit(wm: &mut WindowManager, status: String, data: JsonValue) {
    wm.set_command_data(data.to_json_string());
    wm.active_pane_mut().set_status_message(Some(status));
}

fn snap_json(s: &Snapshot) -> JsonValue {
    let status = s.status_json.as_deref().and_then(JsonValue::parse).unwrap_or(JsonValue::Null);
    JsonValue::obj([
        ("name", JsonValue::String(s.name.clone())),
        ("destination", JsonValue::String(s.destination.clone())),
        ("state", JsonValue::String(s.state.to_string())),
        ("attempts", JsonValue::Number(i64::from(s.attempts))),
        ("connects", JsonValue::Number(s.connects as i64)),
        ("up_secs", JsonValue::Number(s.up_secs as i64)),
        ("last_error", s.last_error.clone().map_or(JsonValue::Null, JsonValue::String)),
        ("status", status),
    ])
}

fn list(wm: &mut WindowManager) {
    let snaps = wm.host_links().snapshots();
    let up = snaps.iter().filter(|s| s.state == "up").count();
    let status = if snaps.is_empty() { "hosts: no links (:hosts connect <name|dest>)".to_string() } else { format!("hosts: {up}/{} up - {}", snaps.len(), snaps.iter().map(|s| format!("{} {}", s.name, s.state)).collect::<Vec<_>>().join(", ")) };
    let data = JsonValue::obj([("hosts", JsonValue::Array(snaps.iter().map(snap_json).collect())), ("up", JsonValue::Number(up as i64))]);
    emit(wm, status, data);
}

fn strings(list: &[String]) -> JsonValue {
    JsonValue::Array(list.iter().cloned().map(JsonValue::String).collect())
}

/// `2/3 ok (name: why, ...)`; a partial failure is a status, not an automation error.
fn summary(results: &[HostResult]) -> String {
    let failed: Vec<String> = results.iter().filter(|r| !r.ok).map(|r| format!("{}: {}", r.host, crate::vt::sanitize_display(r.error.as_deref().unwrap_or_default(), 60))).collect();
    let ok = format!("{}/{} ok", results.len() - failed.len(), results.len());
    if failed.is_empty() { ok } else { format!("{ok} ({})", failed.join("; ")) }
}

fn results_json(results: &[HostResult]) -> JsonValue {
    JsonValue::Array(results.iter().map(HostResult::to_json).collect())
}

/// One host, waiting (the phase 1 shape).
fn call_one(wm: &mut WindowManager, name: String, method: String, params: &str) {
    let Some(link) = wm.host_links().get(&name) else { return fail(wm, format!("hosts: no link '{name}'")) };
    match link.call(&method, params, MAX_CALL_WAIT) {
        Ok(v) => {
            let status = format!("hosts: {name} {method} ok");
            let data = JsonValue::obj([("host", JsonValue::String(name)), ("method", JsonValue::String(method)), ("result", v)]);
            emit(wm, status, data);
        }
        Err(e) => fail(wm, format!("hosts call {name} {method}: {e}")),
    }
}

/// A tag, or any target asynchronously.
fn call_many(wm: &mut WindowManager, name: &str, method: &str, params: &str, async_call: bool) -> Result<(), String> {
    let target = CallTarget::parse(name)?;
    validate_method(method)?;
    if JsonValue::parse(params.trim()).is_none() {
        return Err("params are not valid JSON".to_string());
    }
    let hosts = wm.host_links().resolve_target(&target, &wm.config().remotes)?;
    if async_call {
        let ticket = wm.host_links_mut().submit(hosts.clone(), method, params, MAX_CALL_WAIT)?;
        let status = format!("hosts: {method} sent to {} host(s); :hosts result {ticket}", hosts.len());
        emit(wm, status, JsonValue::obj([("ticket", JsonValue::String(ticket)), ("hosts", strings(&hosts))]));
    } else {
        let results = wm.host_links().fan_out(&hosts, method, params, MAX_CALL_WAIT);
        let status = format!("hosts: {name} {method} {}", summary(&results));
        emit(wm, status, JsonValue::obj([("results", results_json(&results))]));
    }
    Ok(())
}

fn poll(wm: &mut WindowManager, ticket: String) {
    let Some(call) = wm.host_links_mut().result(&ticket) else { return fail(wm, "hosts: unknown or expired ticket".into()) };
    let id = ("ticket", JsonValue::String(ticket));
    let state = |s: &str| ("state", JsonValue::String(s.to_string()));
    match call {
        CallStatus::Pending { started_ms_ago, hosts } => {
            let status = format!("hosts: pending on {} host(s) for {started_ms_ago}ms", hosts.len());
            emit(wm, status, JsonValue::obj([id, state("pending"), ("hosts", strings(&hosts))]));
        }
        CallStatus::Done(results) => {
            let status = format!("hosts: done, {}", summary(&results));
            emit(wm, status, JsonValue::obj([id, state("done"), ("results", results_json(&results))]));
        }
    }
}

pub fn execute_hosts(wm: &mut WindowManager, op: HostsOp) -> bool {
    // Also reached by API-typed keys (`pane.send_keys`), which skip `apply_automation`'s gate.
    if wm.is_api_origin()
        && let Some(err) = wm.config_write_denied(&crate::action::Action::Hosts(op.clone()))
    {
        return fail_false(wm, err);
    }
    match op {
        HostsOp::Connect { ref target, .. } if target.is_empty() => fail(wm, USAGE.into()),
        HostsOp::Disconnect(ref name) | HostsOp::Reconnect(ref name) | HostsOp::Call { ref name, .. } | HostsOp::Result(ref name) if name.is_empty() => fail(wm, USAGE.into()),
        HostsOp::List => list(wm),
        HostsOp::Connect { target, as_name } => {
            let (dest, opts) = resolve_profile(&target, &wm.config().remotes);
            let name = as_name.unwrap_or_else(|| target.clone());
            let r = validate_link_name(&name).and_then(|()| wm.host_links_mut().connect(&name, &dest, opts, LinkConfig::default()));
            match r {
                Ok(()) => {
                    if wm.config().remotes.contains_key(&target) {
                        wm.host_links_mut().set_profile(&name, &target);
                    }
                    let data = JsonValue::obj([("name", JsonValue::String(name.clone())), ("destination", JsonValue::String(dest.clone()))]);
                    emit(wm, format!("hosts: connecting '{name}' to {dest} (unattended: ssh keys or agent)"), data);
                }
                Err(e) => fail(wm, format!("hosts connect: {e}")),
            }
        }
        HostsOp::Disconnect(name) => {
            if wm.host_links_mut().disconnect(&name) {
                emit(wm, format!("hosts: closed '{name}' (the remote host keeps running)"), JsonValue::obj([("closed", JsonValue::String(name))]));
            } else {
                fail(wm, format!("hosts: no link '{name}'"));
            }
        }
        HostsOp::Reconnect(name) => match wm.host_links().get(&name) {
            Some(l) => {
                l.reconnect();
                emit(wm, format!("hosts: reconnecting '{name}'"), JsonValue::obj([("reconnecting", JsonValue::String(name))]));
            }
            None => fail(wm, format!("hosts: no link '{name}'")),
        },
        HostsOp::Call { name, method, params, async_call } => {
            if async_call || name.starts_with('@') {
                if let Err(e) = call_many(wm, &name, &method, &params, async_call) {
                    fail(wm, format!("hosts call {name} {method}: {e}"));
                }
            } else {
                call_one(wm, name, method, &params);
            }
        }
        HostsOp::Result(ticket) => poll(wm, ticket),
    }
    false
}

fn fail_false(wm: &mut WindowManager, msg: String) -> bool {
    fail(wm, msg);
    false
}
