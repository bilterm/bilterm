use super::*;

/// `(pid, ppid, pgrp, command line)`; `comm` is the basename of the first word.
fn table(rows: &'static [(u32, u32, u32, &'static str)]) -> impl Fn(u32) -> Option<ProcRow> {
    move |pid| {
        let (_, ppid, pgrp, line) = rows.iter().find(|r| r.0 == pid)?;
        let args: Vec<String> = line.split(' ').map(str::to_string).collect();
        let comm = args[0].rsplit('/').next().unwrap_or("").to_string();
        Some(ProcRow { ppid: *ppid, pgrp: *pgrp, comm, args })
    }
}

#[test]
fn the_foreground_agent_may_report_a_nested_one_may_not() {
    // shell 10 -> claude 20 -> (tool shell 30 -> claude -p 40 -> hook sh 50 -> bilterm 60)
    let t = &[
        (10, 1, 10, "bash"),
        (20, 10, 20, "claude --model sonnet"),
        (21, 20, 20, "sh /x/bilterm-agent-state.sh"),
        (22, 21, 20, "bilterm integration hook claude"),
        (30, 20, 30, "bash -c claude"),
        (40, 30, 30, "claude -p summarize"),
        (50, 40, 30, "sh /x/bilterm-agent-state.sh"),
        // `bash -c` replaced itself: the headless agent hangs directly off the agent.
        (41, 20, 41, "claude -p hi"),
        (51, 41, 41, "sh hook"),
        // Interactive agent run from the agent's tool shell.
        (42, 30, 30, "claude"),
        (52, 42, 30, "sh hook"),
    ];
    assert_eq!(from_foreground(22, 10, 20, table(t)), Ok(()));
    for nested in [50, 51, 52] {
        assert!(from_foreground(nested, 10, 20, table(t)).unwrap_err().contains("started by"), "{nested}");
    }
}

#[test]
fn wrappers_headless_foreground_and_shell_less_panes_are_accepted() {
    let wrapper = &[(10, 1, 10, "zsh"), (20, 10, 20, "node /usr/bin/claude"), (21, 20, 20, "claude"), (22, 21, 20, "sh hook")];
    assert_eq!(from_foreground(22, 10, 20, table(wrapper)), Ok(()));
    // The user's own `claude -p` in the pane is the pane's foreground.
    let one_shot = &[(10, 1, 10, "zsh"), (20, 10, 20, "claude -p hi"), (22, 20, 20, "sh hook")];
    assert_eq!(from_foreground(22, 10, 20, table(one_shot)), Ok(()));
    // A pipeline: the group leader is `cat`, the agent is another member.
    let pipe = &[(10, 1, 10, "bash"), (21, 10, 20, "claude"), (22, 21, 20, "sh hook")];
    assert_eq!(from_foreground(22, 10, 20, table(pipe)), Ok(()));
    // The pane's program is the agent itself.
    let direct = &[(10, 1, 10, "claude"), (22, 10, 22, "sh hook")];
    assert_eq!(from_foreground(22, 10, 10, table(direct)), Ok(()));
}

#[test]
fn background_foreign_and_dead_reporters_are_refused() {
    let t = &[
        (10, 1, 10, "bash"),
        (20, 10, 20, "vim"),
        (30, 10, 30, "claude -p x"),
        (31, 30, 30, "sh hook"),
        (40, 1, 40, "tmux"),
        (41, 40, 41, "claude"),
    ];
    // A background job while `vim` or the shell itself is in front.
    assert!(from_foreground(31, 10, 20, table(t)).is_err());
    assert!(from_foreground(31, 10, 10, table(t)).is_err());
    // Not below this pane's shell at all, and a reporter that is already gone.
    assert!(from_foreground(41, 10, 20, table(t)).is_err());
    assert!(from_foreground(999, 10, 20, table(t)).is_err());
}

#[cfg(target_os = "linux")]
#[test]
fn own_process_row_is_readable() {
    let row = read_proc(std::process::id()).expect("self");
    // SAFETY: `getppid` and `getpgrp` take no arguments and cannot fail.
    let (ppid, pgrp) = unsafe { (libc::getppid(), libc::getpgrp()) };
    assert_eq!((row.ppid, row.pgrp), (ppid as u32, pgrp as u32));
}
