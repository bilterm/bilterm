//! Private `0600` persistence for runtime-registered `ToolDescriptor` entries.

use std::path::{Path, PathBuf};

use super::types::ToolDescriptor;
use crate::secure_fs::{private_dir_in, write_private_file};

pub fn runtime_tools_path(state_dir: &Path) -> Result<PathBuf, String> {
    let dir = private_dir_in(state_dir, "tools")
        .map_err(|e| format!("failed to ensure private tools dir: {e}"))?;
    Ok(dir.join("runtime.json"))
}

pub fn load_runtime_tools(state_dir: &Path) -> Result<Vec<ToolDescriptor>, String> {
    let path = state_dir.join("tools").join("runtime.json");
    let raw = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    serde_json::from_str(&raw).map_err(|e| format!("invalid {}: {e}", path.display()))
}

pub fn save_runtime_tools(state_dir: &Path, tools: &[ToolDescriptor]) -> Result<(), String> {
    let path = runtime_tools_path(state_dir)?;
    let bytes = serde_json::to_vec_pretty(tools)
        .map_err(|e| format!("failed to serialize runtime tools: {e}"))?;
    write_private_file(&path, &bytes)
        .map_err(|e| format!("failed to write {}: {e}", path.display()))
}
