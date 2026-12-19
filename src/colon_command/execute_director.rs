//! Colon executor bridges for `Action::ToolRegistry` and `Action::Director`.

use crate::wm::WindowManager;
use crate::wm::director::op::DirectorOp;
use crate::wm::tool_registry::op::ToolRegistryOp;

pub fn execute_tool_registry(wm: &mut WindowManager, op: ToolRegistryOp) {
    match wm.tool_registry_apply(op) {
        Ok(data) => wm.active_pane_mut().set_status_message(Some(data)),
        Err(err) => {
            wm.record_automation_error(err.clone());
            wm.active_pane_mut().set_status_message(Some(err));
        }
    }
}

pub fn execute_director(wm: &mut WindowManager, op: DirectorOp) {
    match wm.director_apply(op) {
        Ok(data) => wm.active_pane_mut().set_status_message(Some(data)),
        Err(err) => {
            wm.record_automation_error(err.clone());
            wm.active_pane_mut().set_status_message(Some(err));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colon_command::{execute_wm_colon_command, parse_colon_command};

    #[test]
    fn execute_bridges_set_status_and_record_errors() {
        let mut wm = WindowManager::new_headless(24, 80);

        let cmd = parse_colon_command(":tool status").unwrap().unwrap();
        assert!(!execute_wm_colon_command(&mut wm, cmd));
        assert!(wm.active_pane().status_message().unwrap_or("").contains("total"));

        let bad_bind = parse_colon_command(":tool bind missing-tool").unwrap().unwrap();
        assert!(!execute_wm_colon_command(&mut wm, bad_bind));
        assert!(wm.active_pane().status_message().unwrap_or("").contains("unknown tool"));

        let open_dir = parse_colon_command(":unblock").unwrap().unwrap();
        assert!(!execute_wm_colon_command(&mut wm, open_dir));
        assert!(wm.is_director_console_visible());

        let bad_inspect = parse_colon_command(":director inspect local:main:999").unwrap().unwrap();
        assert!(!execute_wm_colon_command(&mut wm, bad_inspect));
        assert!(wm.active_pane().status_message().unwrap_or("").contains("snapshot not found"));
    }
}
