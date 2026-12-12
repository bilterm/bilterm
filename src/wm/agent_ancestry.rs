//! Whether an `agent.session.report` comes from the pane's own foreground agent (R5).
//!
//! A headless agent spawned by the pane's agent (`claude -p` from its shell tool) inherits
//! `BILTERM_PANE_ID` and runs the same hook; its conversation must not replace the pane's.
//! The reporter's parent chain is walked up to the pane's shell: the job below the shell has to
//! be the terminal's foreground group, and no second agent may sit between that job and the hook.
//! A plain agent-behind-agent wrapper (an npm shim) is allowed unless the inner one is headless.

use crate::wm::agent_registry::by_program;
use crate::wm::fg_probe::names_from;

/// Longest parent chain followed.
const MAX_DEPTH: usize = 64;
/// Arguments that make an agent invocation one-shot.
const HEADLESS: &[&str] = &["-p", "--print", "--headless", "--non-interactive", "--output-format", "exec"];

/// What is read about one process of the chain.
#[derive(Clone, Debug, Default)]
pub struct ProcRow {
    pub ppid: u32,
    pub pgrp: u32,
    pub comm: String,
    pub args: Vec<String>,
}

impl ProcRow {
    fn is_agent(&self) -> bool {
        names_from(&self.comm, &self.args).iter().any(|n| by_program(n).is_some())
    }

    fn is_headless(&self) -> bool {
        self.args.iter().skip(1).any(|a| HEADLESS.contains(&a.split('=').next().unwrap_or(a)))
    }
}

/// Checks the chain from `reporter` to the pane's `shell` against the foreground group `fg_pgrp`.
pub fn from_foreground(reporter: u32, shell: u32, fg_pgrp: u32, look: impl Fn(u32) -> Option<ProcRow>) -> Result<(), &'static str> {
    // Innermost first, ending with the shell.
    let mut chain: Vec<ProcRow> = Vec::new();
    let mut pid = reporter;
    loop {
        let row = look(pid).ok_or("the reporting process cannot be inspected")?;
        let ppid = row.ppid;
        chain.push(row);
        if pid == shell {
            break;
        }
        if ppid <= 1 || chain.len() >= MAX_DEPTH {
            return Err("the report does not come from a process of this pane");
        }
        pid = ppid;
    }
    // The job is the shell's child on the chain, or the shell itself when the pane's program
    // was started without one.
    let job = chain.len().saturating_sub(2);
    // A program started without a shell is the root of the chain: then its own group counts.
    let root = &chain[chain.len() - 1];
    if chain[job].pgrp != fg_pgrp && !(root.is_agent() && root.pgrp == fg_pgrp) {
        return Err("the report does not come from the pane's foreground program");
    }
    let agents: Vec<usize> = (0..chain.len()).filter(|&i| chain[i].is_agent()).collect();
    if let (Some(&inner), Some(&outer)) = (agents.first(), agents.last())
        && inner != outer
        && (chain[inner].is_headless() || (inner..outer).any(|i| !chain[i].is_agent()))
    {
        return Err("the report comes from an agent started by this pane's agent");
    }
    Ok(())
}

/// Reads `pid` from the system; `None` when it is gone or the platform has no probe.
#[cfg(target_os = "linux")]
pub fn read_proc(pid: u32) -> Option<ProcRow> {
    use std::io::Read;
    let mut stat = String::new();
    std::fs::File::open(format!("/proc/{pid}/stat")).ok()?.take(4096).read_to_string(&mut stat).ok()?;
    // After the last `)`: state, ppid, pgrp.
    let mut rest = stat.get(stat.rfind(')')? + 1..)?.split_whitespace().skip(1);
    let ppid = rest.next()?.parse().ok()?;
    let pgrp = rest.next()?.parse().ok()?;
    let (comm, args) = crate::wm::fg_probe::comm_and_args(pid)?;
    Some(ProcRow { ppid, pgrp, comm, args })
}

#[cfg(target_os = "macos")]
pub fn read_proc(pid: u32) -> Option<ProcRow> {
    let raw = libc::c_int::try_from(pid).ok()?;
    // SAFETY: an all-zero `proc_bsdinfo` is a valid plain-data value.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: the pointer and size describe `info`; libproc writes at most `size` bytes.
    let n = unsafe { libc::proc_pidinfo(raw, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    if n != size {
        return None;
    }
    let (comm, args) = crate::wm::fg_probe::comm_and_args(pid)?;
    Some(ProcRow { ppid: info.pbi_ppid, pgrp: info.pbi_pgid, comm, args })
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn read_proc(_pid: u32) -> Option<ProcRow> {
    None
}

#[cfg(test)]
#[path = "agent_ancestry_tests.rs"]
mod tests;
