//! Session arms of the `:colon` command executor. Called only by `execute_wm_colon_command`,
//! which records the command and which `WindowManager::apply` has already gated.

use crate::colon_command::ColonCommand;
use crate::wm::WindowManager;

/// Runs one session command; `true` when the application should quit.
pub(super) fn execute_session_command(wm: &mut WindowManager, cmd: ColonCommand) -> bool {
    match cmd {
        ColonCommand::SessionSave(name) => {
            match wm.save_and_activate_session((!name.trim().is_empty()).then_some(name.as_str())) {
                Ok((saved_name, path)) => {
                    wm.active_pane_mut().set_status_message(
                        Some(format!("Saved session '{saved_name}' to {}", path.display())),
                    );
                }
                Err(err) => {
                    wm.active_pane_mut()
                        .set_status_message(Some(format!("Session save error: {err}")));
                }
            }
            false
        }
        ColonCommand::SessionRestore(name) => {
            let target = if name.trim().is_empty() {
                wm.config().history_session.clone()
            } else {
                name
            };
            match wm.restore_session_keeping_programs(&target) {
                Ok(count) => {
                    let note = wm.take_restore_note().map(|n| format!(" — {n}")).unwrap_or_default();
                    wm.active_pane_mut().set_status_message(
                        Some(format!("Restored session '{target}' ({count} pane(s)){note}")),
                    );
                }
                Err(err) => {
                    wm.active_pane_mut()
                        .set_status_message(Some(format!("Session restore error: {err}")));
                }
            }
            false
        }
        ColonCommand::SessionCycle { forward, all } => wm.cycle_session(forward, all),
        ColonCommand::SessionList => {
            wm.open_session_list();
            false
        }
        ColonCommand::SessionListOp(op) => {
            wm.apply_session_list_op(op);
            false
        }
        ColonCommand::SessionOnEmpty(p) => {
            wm.set_session_on_empty_command(p);
            false
        }
        ColonCommand::SessionEnd { ref name, delete } => wm.end_session_command(name.as_deref(), delete),
        ColonCommand::SessionTreeCommand(ref subcmd) => {
            wm.execute_session_tree_command(subcmd);
            false
        }
        ColonCommand::SessionMap(op) => {
            if let Some(msg) = wm.apply_session_map_op(&op) {
                wm.active_pane_mut().set_status_message(Some(msg));
            }
            false
        }
        ColonCommand::SessionFind(op) => wm.session_find_apply(op),
        ColonCommand::SessionManage(op) => super::execute_window::execute_session_manage(wm, op),
        // The caller routes only the commands above here.
        _ => false,
    }
}
