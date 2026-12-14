//! Executor for `Action::Hosts` (SOS phase 1): `:hosts list|connect|disconnect|reconnect|call`.

use crate::api::json::JsonValue;
use crate::hosts::{op::USAGE, validate_link_name, HostsOp, LinkConfig, Snapshot, MAX_CALL_WAIT};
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

pub fn execute_hosts(wm: &mut WindowManager, op: HostsOp) -> bool {
    // Also reached by API-typed keys (`pane.send_keys`), which skip `apply_automation`'s gate.
    if wm.is_api_origin()
        && let Some(err) = wm.config_write_denied(&crate::action::Action::Hosts(op.clone()))
    {
        return fail_false(wm, err);
    }
    match op {
        HostsOp::Connect { ref target, .. } if target.is_empty() => fail(wm, USAGE.into()),
        HostsOp::Disconnect(ref name) | HostsOp::Reconnect(ref name) | HostsOp::Call { ref name, .. } if name.is_empty() => fail(wm, USAGE.into()),
        HostsOp::List => list(wm),
        HostsOp::Connect { target, as_name } => {
            let (dest, opts) = resolve_profile(&target, &wm.config().remotes);
            let name = as_name.unwrap_or_else(|| target.clone());
            let r = validate_link_name(&name).and_then(|()| wm.host_links_mut().connect(&name, &dest, opts, LinkConfig::default()));
            match r {
                Ok(()) => {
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
        HostsOp::Call { name, method, params } => {
            let Some(link) = wm.host_links().get(&name) else { return fail_false(wm, format!("hosts: no link '{name}'")) };
            match link.call(&method, &params, MAX_CALL_WAIT) {
                Ok(v) => {
                    let data = JsonValue::obj([("host", JsonValue::String(name.clone())), ("method", JsonValue::String(method.clone())), ("result", v)]);
                    emit(wm, format!("hosts: {name} {method} ok"), data);
                }
                Err(e) => fail(wm, format!("hosts call {name} {method}: {e}")),
            }
        }
    }
    false
}

fn fail_false(wm: &mut WindowManager, msg: String) -> bool {
    fail(wm, msg);
    false
}
