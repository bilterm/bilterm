//! Remote path opening (`LINK-05`): `OriginKind::Ssh` spawns a new ssh pane to the same target
//! running the POSIX single-quoted editor/pager command; `OriginKind::TmuxLink` opens a new window
//! on the live linked `tmux -CC` session. No local filesystem check or local opener is ever used.

use std::collections::BTreeMap;

use super::{Opened, program_lookup, refuse_control, shown};
use crate::error::{BiltermError, Result as BiltermResult};
use crate::links::OpenHow;
use crate::links::editor::{
    remote_editor_command, remote_pager_command, resolve_pager, resolve_remote_editor,
};
use crate::pane::{CompositePane, PaneId, PromptMode};
use crate::pty::PtyConfig;
use crate::remote::{
    FleetNodeKind, RemoteHostProfile, redact_ssh_args, ssh_destination_from_args, validate_destination,
};
use crate::tmux::inventory as inv;
use crate::tmux::link::LinkState;
use crate::wm::WindowManager;
use crate::wm::pane_origin::OriginKind;
use crate::wm::split_tree::SplitDirection;

/// Cap for `new-window ...` sent over a remote `tmux -CC` PTY (`MAX_CANON` safety).
const MAX_REMOTE_TMUX_CMD_BYTES: usize = 1000;

impl WindowManager {
    /// Recovers the validated [`RemoteHostProfile`] for an SSH-origin pane, or an error if the
    /// target metadata is missing or invalid. Never guesses a host.
    pub(crate) fn ssh_target_for_pane(&self, pane_id: PaneId) -> Result<RemoteHostProfile, String> {
        let pane = self.panes.get(&pane_id).ok_or_else(|| "cannot recover SSH target: pane not found".to_string())?;
        let mut profile = self.find_ssh_profile(pane_id, pane);
        let profile = profile.take().ok_or_else(|| {
            "cannot recover SSH target for this pane; use copy or insert".to_string()
        })?;
        validate_destination(&profile.destination).map_err(|_| {
            "cannot recover a valid SSH target for this pane; use copy or insert".to_string()
        })?;
        Ok(profile)
    }

    fn find_ssh_profile(&self, pane_id: PaneId, pane: &CompositePane) -> Option<RemoteHostProfile> {
        // 1. Prefer the exact FleetNode registered by `spawn_ssh_pane`.
        for (node_name, node) in &self.fleet.nodes {
            if let FleetNodeKind::SshPane { pane_id: id, destination } = &node.kind
                && *id == pane_id
            {
                let suffix = format!("-#{pane_id}");
                let mut prof = node_name
                    .strip_suffix(&suffix)
                    .and_then(|name| {
                        self.fleet.profiles.get(name).or_else(|| self.config.remotes.get(name))
                    })
                    .filter(|p| p.destination == *destination)
                    .cloned()
                    .or_else(|| self.profile_by_destination(destination))
                    .unwrap_or_else(|| RemoteHostProfile::new(destination.clone(), destination.clone()));
                if prof.port.is_none()
                    && let Some((_, port)) = ssh_destination_from_args(pane.shell_args())
                {
                    prof.port = port;
                }
                return Some(prof);
            }
        }
        // 2. Fall back to `pane.remote_target()` when it looks like a plain SSH destination.
        let target = pane.remote_target()?.trim();
        if target.is_empty() || target.contains('/') {
            return None;
        }
        let mut prof = self
            .profile_by_destination(target)
            .unwrap_or_else(|| RemoteHostProfile::new(target, target));
        if prof.port.is_none()
            && let Some((_, port)) = ssh_destination_from_args(pane.shell_args())
        {
            prof.port = port;
        }
        Some(prof)
    }

    fn profile_by_destination(&self, dest: &str) -> Option<RemoteHostProfile> {
        self.fleet
            .profiles
            .values()
            .chain(self.config.remotes.values())
            .find(|p| p.destination == dest)
            .cloned()
    }

    /// Slot index of the live (`Connected`) `tmux -CC` link owning `pane_id`, if any.
    pub(crate) fn tmux_link_live_slot_for_pane(&self, pane_id: PaneId) -> Option<usize> {
        let idx = self.slot_of_pane(pane_id)?;
        let live = self.link_views().iter().any(|v| {
            v.index == idx && matches!(v.link.machine.state(), LinkState::Connected { .. })
        });
        live.then_some(idx)
    }

    /// Whether remote editor/pager panes can be opened for `pane_id`.
    pub(crate) fn can_open_remote_pane(&self, pane_id: PaneId) -> bool {
        match self.pane_origin(pane_id).kind {
            OriginKind::Ssh => self.ssh_target_for_pane(pane_id).is_ok(),
            OriginKind::TmuxLink => self.tmux_link_live_slot_for_pane(pane_id).is_some(),
            _ => false,
        }
    }

    /// Dim explanatory note shown at the top of the link menu for a remote pane.
    pub(crate) fn remote_path_note(&self, pane_id: PaneId) -> String {
        let origin = self.pane_origin(pane_id);
        let host = origin.host.as_deref().unwrap_or("?");
        match origin.kind {
            OriginKind::Ssh if self.ssh_target_for_pane(pane_id).is_ok() => {
                format!("Remote SSH ({host}) (not checked)")
            }
            OriginKind::Ssh => "Remote SSH (target unavailable): copy or insert only".to_string(),
            OriginKind::TmuxLink if self.tmux_link_live_slot_for_pane(pane_id).is_some() => {
                format!("Remote tmux ({host}) (not checked)")
            }
            OriginKind::TmuxLink => {
                "Remote tmux link (disconnected): copy or insert only".to_string()
            }
            _ => "Remote pane: copy or insert only".to_string(),
        }
    }

    /// Entry point for picking a remote Editor/Pager row from the link menu. Never falls through
    /// to local filesystem inspection or local openers.
    pub(crate) fn open_remote_path_from(
        &mut self,
        pane_id: PaneId,
        path: &str,
        line: Option<u32>,
        col: Option<u32>,
        how: OpenHow,
    ) -> bool {
        let result = refuse_control(path).and_then(|()| {
            if self.api_path_blind() {
                return Err("opening paths over the API needs [api] allow_config_write = true".to_string());
            }
            self.run_remote_open_path(pane_id, path, line, col, how)
        });
        self.report_open_path(result, path)
    }

    /// Runs `how` on a remote path seen in `pane_id`. Never touches local FS or local openers.
    pub(super) fn run_remote_open_path(
        &mut self,
        pane_id: PaneId,
        path: &str,
        line: Option<u32>,
        col: Option<u32>,
        how: OpenHow,
    ) -> Result<Opened, String> {
        match how {
            OpenHow::Copy => return self.copy_path(pane_id, path),
            OpenHow::Insert => {
                let quoted = super::insert::shell_quote(path, super::insert::Shell::Remote)?;
                return self.insert_into_pane(pane_id, &quoted, path);
            }
            OpenHow::Default | OpenHow::Editor | OpenHow::Pager => {}
            _ => {
                return Err(format!(
                    "path is on a remote host, '{}' is not allowed: {}",
                    how.as_str(),
                    shown(path)
                ));
            }
        }
        let origin = self.pane_origin(pane_id);
        match origin.kind {
            OriginKind::Ssh => {
                let profile = self.ssh_target_for_pane(pane_id)?;
                let remote_cmd = self.build_remote_open_command(path, line, col, how)?;
                self.spawn_ssh_command_pane(pane_id, &profile, &remote_cmd, path)
            }
            OriginKind::TmuxLink => {
                let idx = self.tmux_link_live_slot_for_pane(pane_id).ok_or_else(|| {
                    "remote tmux link is not connected; use copy or insert".to_string()
                })?;
                let remote_cmd = self.build_remote_open_command(path, line, col, how)?;
                self.open_in_remote_tmux_window(idx, &remote_cmd, path)
            }
            _ => Err(format!(
                "path is on a remote host, only copy and insert work: {}",
                shown(path)
            )),
        }
    }

    fn build_remote_open_command(
        &self,
        path: &str,
        line: Option<u32>,
        col: Option<u32>,
        how: OpenHow,
    ) -> Result<String, String> {
        let env = |name| std::env::var(name).ok();
        match how {
            OpenHow::Default | OpenHow::Editor => {
                let argv = resolve_remote_editor(
                    &self.config().links.editor,
                    env("VISUAL").as_deref(),
                    env("EDITOR").as_deref(),
                );
                remote_editor_command(&argv, path, line, col)
            }
            OpenHow::Pager => {
                let argv = resolve_pager(&self.config().links.pager, env("PAGER").as_deref());
                remote_pager_command(&argv, path, line)
            }
            _ => Err("unsupported remote open verb".to_string()),
        }
    }

    fn spawn_ssh_command_pane(
        &mut self,
        pane_id: PaneId,
        profile: &RemoteHostProfile,
        remote_cmd: &str,
        path: &str,
    ) -> Result<Opened, String> {
        let control_dir = if !self.model_only_panes() {
            crate::secure_fs::private_runtime_dir()
                .map_err(|e| {
                    tracing::warn!(error = %e, "private runtime dir unavailable; ssh ControlMaster disabled")
                })
                .ok()
        } else {
            None
        };
        let args = profile
            .build_ssh_command_args(control_dir.as_deref(), remote_cmd)
            .map_err(|e| e.to_string())?;
        let mut full_argv = Vec::with_capacity(args.len() + 1);
        full_argv.push("ssh".to_string());
        full_argv.extend(redact_ssh_args(&args));

        let new_id = self
            .split_ssh_command_pane(pane_id, profile, args)
            .map_err(|e| format!("cannot start ssh: {e}"))?;
        let dest = profile.destination.clone();
        self.fleet
            .register_ssh_pane(format!("{}-#{new_id}", profile.name), new_id, dest.clone(), profile.tags.clone());
        Ok(Opened {
            argv: full_argv,
            ..Opened::new(format!("opened {} on {dest} (not checked)", shown(path)), path)
        })
    }

    fn split_ssh_command_pane(
        &mut self,
        pane_id: PaneId,
        profile: &RemoteHostProfile,
        args: Vec<String>,
    ) -> BiltermResult<PaneId> {
        let program = if !self.model_only_panes() {
            let found = program_lookup::find_program("ssh", std::env::var_os("PATH").as_deref())
                .map_err(BiltermError::Config)?;
            found
                .into_os_string()
                .into_string()
                .map_err(|_| BiltermError::Config("ssh path is not valid UTF-8".to_string()))?
        } else {
            "ssh".to_string()
        };
        let (focused, zoomed) = (self.active_pane_id(), self.zoomed_pane);
        self.focus_and_raise(pane_id);
        let id = self.split_focused_with(SplitDirection::Vertical, None, true)?;
        let dest = profile.destination.clone();
        if !self.model_only_panes() {
            let (rows, cols) = self.panes.get(&id).map(|p| p.vt().size()).unwrap_or(self.default_size);
            let pty_cfg = PtyConfig {
                program,
                args,
                rows,
                cols,
                cwd: None,
                env: BTreeMap::new(),
            };
            let mut live = match CompositePane::spawn(id, pty_cfg) {
                Ok(pane) => pane,
                Err(e) => {
                    self.remove_pane(id);
                    self.focus_and_raise(focused);
                    self.zoomed_pane = zoomed;
                    return Err(e);
                }
            };
            Self::attach_history(&mut live, &self.config.history_settings());
            live.set_scroll_mode_from_config(self.config.scroll_mode);
            live.font_options_mut().scale_pct = Some(100);
            self.panes.insert(id, live);
            self.reflow_default_viewport();
        }
        if let Some(pane) = self.panes.get_mut(&id) {
            pane.set_title(format!("SSH:{dest} [#{id}]"));
            pane.set_remote_target(Some(dest.clone()));
            pane.set_prompt_mode(PromptMode::RegularTerminal);
            pane.set_status_message(Some(format!("Remote pane #{id} -> {dest}")));
        }
        Ok(id)
    }

    fn open_in_remote_tmux_window(
        &mut self,
        slot_idx: usize,
        remote_cmd: &str,
        path: &str,
    ) -> Result<Opened, String> {
        let cmd = inv::new_window_with_command(None, None, remote_cmd)?;
        if cmd.len() > MAX_REMOTE_TMUX_CMD_BYTES {
            return Err(format!(
                "remote tmux command exceeds {MAX_REMOTE_TMUX_CMD_BYTES} bytes ({}); use copy instead",
                cmd.len()
            ));
        }
        let dest = self
            .link_views()
            .into_iter()
            .find(|v| v.index == slot_idx)
            .and_then(|v| v.badge())
            .unwrap_or_default();
        self.with_slot(slot_idx, |wm| {
            wm.tmux_link.aux.notes.insert("focus_new".to_string(), "1".to_string());
            wm.send_remote_cmd(cmd.clone());
        });
        Ok(Opened {
            argv: vec!["tmux".to_string(), cmd],
            ..Opened::new(format!("opened {} on tmux {dest} (not checked)", shown(path)), path)
        })
    }
}
