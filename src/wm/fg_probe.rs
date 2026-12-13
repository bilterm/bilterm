//! Foreground program of a local pane: names for agent detection, a display label, and the
//! foreground pid with its start time (agent session identification, `agent_ident`).
//!
//! The foreground process group is read with `tcgetpgrp` on the PTY master (Unix). Its name and
//! first arguments come from `/proc` on Linux and from libproc (`proc_name`) plus the
//! `KERN_PROCARGS2` sysctl on macOS. Windows has no probe: callers fall back to the running
//! command and the window title. Everything read from another process is untrusted: it is
//! bounds-checked, capped and sanitised before it leaves this module.

use crate::pane::CompositePane;
use crate::vt::sanitize_display;
use crate::wm::pane_names::head_word;

/// Longest process label.
pub const LABEL_CAP: usize = 24;
/// Arguments read from a process (names use argv0/argv1; agent id parsing scans flags).
const MAX_ARGS: usize = 16;
/// Longest single argument kept (anything longer is cut, never an allocation hazard).
const ARG_CAP: usize = 512;
/// Largest `/proc/<pid>/stat` read.
#[cfg(target_os = "linux")]
const STAT_CAP: usize = 4096;
/// Largest `KERN_PROCARGS2` buffer parsed (argv sits at the front; the environment follows).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const PROCARGS_CAP: usize = 256 * 1024;

/// Probe result for one pane.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Foreground {
    /// Program names for agent detection (comm, argv0, argv1); empty while the shell itself is
    /// in the foreground.
    pub names: Vec<String>,
    /// Display label of the foreground program, the shell's own name included; empty if unknown.
    pub process: String,
    /// Foreground process-group leader (the shell's own pid while the shell is in front).
    pub pid: Option<u32>,
    /// Start time of `pid` (Linux: `starttime` clock ticks since boot; macOS: microseconds since
    /// the epoch). Together with the pid it identifies a process even after pid reuse.
    pub start: Option<u64>,
    /// `true` while the pane's shell itself is in the foreground (no program running).
    pub shell: bool,
    /// First arguments of the foreground program, each capped; empty while the shell is in front.
    pub args: Vec<String>,
}

/// Interpreters whose script argument names the real program.
fn is_interpreter(comm: &str) -> bool {
    let c = comm.to_ascii_lowercase();
    matches!(c.as_str(), "node" | "nodejs" | "bun" | "deno" | "ruby" | "perl" | "tsx" | "ts-node")
        || c.starts_with("python")
}

/// Names for agent detection: `comm`, then basenames of the first two arguments.
pub fn names_from(comm: &str, args: &[String]) -> Vec<String> {
    let mut out = vec![comm.trim().to_string()];
    out.extend(args.iter().take(2).map(|a| head_word(a).to_string()));
    out.retain(|s| !s.is_empty());
    out
}

/// Display label: `comm`, or the script name when `comm` is an interpreter
/// (`node /usr/bin/vite` -> `vite`). Flags (`python -m x`) are skipped over.
pub fn process_label(comm: &str, args: &[String]) -> String {
    let comm = comm.trim();
    let mut label = comm.to_string();
    if is_interpreter(comm)
        && let Some(script) = args.get(1).map(|a| head_word(a)).filter(|a| !a.is_empty() && !a.starts_with('-'))
    {
        label = script.rsplit_once('.').filter(|(stem, _)| !stem.is_empty()).map_or(script, |(stem, _)| stem).to_string();
    }
    sanitize_display(&label, LABEL_CAP)
}

/// `arg` cut to [`ARG_CAP`] bytes on a char boundary.
fn cap_arg(arg: &str) -> String {
    let mut end = arg.len().min(ARG_CAP);
    while !arg.is_char_boundary(end) {
        end -= 1;
    }
    arg[..end].to_string()
}

/// `starttime` (field 22, clock ticks since boot) of a `/proc/<pid>/stat` line. The command name
/// in field 2 may contain spaces and parentheses, so fields are counted after the last `)`.
pub fn parse_stat_starttime(stat: &str) -> Option<u64> {
    let rest = stat.get(stat.rfind(')')? + 1..)?;
    // After `)`: state is field 3, so starttime (field 22) is the 20th token.
    rest.split_whitespace().nth(19)?.parse().ok()
}

/// Wall-clock start (Unix milliseconds) of a [`Foreground::start`] value.
#[cfg(target_os = "linux")]
pub fn start_unix_ms(start: u64) -> Option<u64> {
    let boot = crate::wm::restore_sys::cached_btime()?;
    // SAFETY: `sysconf` takes no pointers.
    let hz = u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) }).ok().filter(|h| *h > 0)?;
    Some(boot.saturating_mul(1000).saturating_add(start.saturating_mul(1000) / hz))
}

/// Wall-clock start (Unix milliseconds) of a [`Foreground::start`] value.
#[cfg(target_os = "macos")]
pub fn start_unix_ms(start: u64) -> Option<u64> {
    Some(start / 1000)
}

/// No process probe on this platform.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn start_unix_ms(_start: u64) -> Option<u64> {
    None
}

#[cfg(target_os = "linux")]
fn process_start(pid: u32) -> Option<u64> {
    use std::io::Read;
    let mut buf = String::new();
    std::fs::File::open(format!("/proc/{pid}/stat")).ok()?.take(STAT_CAP as u64).read_to_string(&mut buf).ok()?;
    parse_stat_starttime(&buf)
}

/// Start time of `pid` in microseconds since the epoch (`proc_pidinfo(PROC_PIDTBSDINFO)`).
#[cfg(target_os = "macos")]
fn process_start(pid: u32) -> Option<u64> {
    let pid = libc::c_int::try_from(pid).ok()?;
    // SAFETY: an all-zero `proc_bsdinfo` is a valid plain-data value.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: the pointer and size describe `info`; libproc writes at most `size` bytes.
    let n = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    (n == size).then(|| info.pbi_start_tvsec.saturating_mul(1_000_000).saturating_add(info.pbi_start_tvusec))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn process_start(_pid: u32) -> Option<u64> {
    None
}

/// argv of a `KERN_PROCARGS2` buffer: `i32 argc`, the exec path, NUL padding, then `argc`
/// NUL-terminated strings (the environment follows and is ignored). Returns at most
/// [`MAX_ARGS`] arguments; `None` for a truncated or empty buffer.
pub fn parse_procargs2(buf: &[u8]) -> Option<Vec<String>> {
    let buf = &buf[..buf.len().min(PROCARGS_CAP)];
    let argc = i32::from_ne_bytes(buf.get(..4)?.try_into().ok()?);
    let argc = usize::try_from(argc).ok().filter(|n| *n > 0)?.min(MAX_ARGS);
    let rest = &buf[4..];
    let path_end = rest.iter().position(|b| *b == 0)?;
    let mut cur = path_end;
    while rest.get(cur) == Some(&0) {
        cur += 1;
    }
    let mut out = Vec::new();
    while out.len() < argc && cur < rest.len() {
        let end = rest[cur..].iter().position(|b| *b == 0).map_or(rest.len(), |p| cur + p);
        out.push(cap_arg(&String::from_utf8_lossy(&rest[cur..end])));
        cur = end + 1;
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(target_os = "linux")]
pub(crate) fn comm_and_args(pid: u32) -> Option<(String, Vec<String>)> {
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    let raw = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    let args = raw.split(|b| *b == 0).take(MAX_ARGS).map(|a| cap_arg(&String::from_utf8_lossy(a))).collect();
    Some((comm.trim().to_string(), args))
}

#[cfg(target_os = "macos")]
pub(crate) fn comm_and_args(pid: u32) -> Option<(String, Vec<String>)> {
    let pid = libc::c_int::try_from(pid).ok()?;
    let mut name = [0u8; 256];
    // SAFETY: the pointer and length describe `name`; libproc writes at most that many bytes.
    let n = unsafe { libc::proc_name(pid, name.as_mut_ptr().cast(), name.len() as u32) };
    let n = usize::try_from(n).ok().filter(|n| *n > 0)?.min(name.len());
    let comm = String::from_utf8_lossy(&name[..n]).to_string();
    Some((comm, procargs(pid).unwrap_or_default()))
}

/// argv of `pid` through `sysctl(KERN_PROCARGS2)`.
#[cfg(target_os = "macos")]
fn procargs(pid: libc::c_int) -> Option<Vec<String>> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut size: libc::size_t = 0;
    // SAFETY: size query with a null buffer; `mib` and `size` are valid for the call.
    let rc = unsafe { libc::sysctl(mib.as_mut_ptr(), 3, std::ptr::null_mut(), &mut size, std::ptr::null_mut(), 0) };
    if rc != 0 || size == 0 {
        return None;
    }
    let mut buf = vec![0u8; size.min(PROCARGS_CAP)];
    let mut len: libc::size_t = buf.len();
    // SAFETY: `buf` is valid for `len` bytes; the kernel writes at most `len` and updates it.
    let rc = unsafe { libc::sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr().cast(), &mut len, std::ptr::null_mut(), 0) };
    if rc != 0 {
        return None;
    }
    buf.truncate(len.min(buf.len()));
    parse_procargs2(&buf)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn comm_and_args(_pid: u32) -> Option<(String, Vec<String>)> {
    None
}

/// Foreground program of a local pane. Empty on Windows and for panes without a local PTY.
pub fn probe_foreground(pane: &CompositePane) -> Foreground {
    #[cfg(unix)]
    {
        let Some(pg) = pane.pty_master_fd().and_then(crate::wm::session_find::probe::foreground_pgid) else {
            return Foreground::default();
        };
        let Some((comm, args)) = comm_and_args(pg) else { return Foreground::default() };
        let process = process_label(&comm, &args);
        let (pid, start) = (Some(pg), process_start(pg));
        if pane.child_pid() == Some(pg) {
            return Foreground { names: Vec::new(), process, pid, start, shell: true, args: Vec::new() };
        }
        Foreground { names: names_from(&comm, &args), process, pid, start, shell: false, args }
    }
    #[cfg(not(unix))]
    {
        let _ = pane;
        Foreground::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    fn procargs(argc: i32, path: &str, pad: usize, args: &[&str], env: &[&str]) -> Vec<u8> {
        let mut b = argc.to_ne_bytes().to_vec();
        b.extend(path.as_bytes());
        b.extend(std::iter::repeat_n(0u8, 1 + pad));
        for a in args.iter().chain(env) {
            b.extend(a.as_bytes());
            b.push(0);
        }
        b
    }

    #[test]
    fn names_and_labels() {
        let args = s(&["node", "/usr/lib/node_modules/@x/gemini", "--flag"]);
        assert_eq!(names_from("node", &args), s(&["node", "node", "gemini"]));
        assert_eq!(process_label("node", &args), "gemini");
        assert_eq!(process_label("node", &s(&["node", "/a/vite.js"])), "vite");
        assert_eq!(process_label("python3", &s(&["python3", "-m", "http.server"])), "python3");
        assert_eq!(process_label("bash", &s(&["-bash"])), "bash");
        assert_eq!(process_label("vim", &s(&["vim", "a.txt"])), "vim");
        assert!(!process_label("a\u{1b}[31mb", &[]).contains('\u{1b}'), "escape bytes are stripped");
    }

    #[test]
    fn procargs2_parsing_is_bounded() {
        let ok = procargs(2, "/usr/bin/node", 3, &["node", "/x/claude"], &["HOME=/h", "PATH=/bin"]);
        assert_eq!(parse_procargs2(&ok), Some(s(&["node", "/x/claude"])));
        // argc larger than the strings present: stops at the data, env is not consumed past argc.
        let few = procargs(9, "/bin/sh", 0, &["sh"], &[]);
        assert_eq!(parse_procargs2(&few), Some(s(&["sh"])));
        // argc capped.
        let list: Vec<String> = (0..40).map(|i| format!("a{i}")).collect();
        let refs: Vec<&str> = list.iter().map(String::as_str).collect();
        let many = procargs(100, "/bin/x", 0, &refs, &[]);
        assert_eq!(parse_procargs2(&many).unwrap().len(), MAX_ARGS);
        // A huge argument is cut.
        let big = "z".repeat(5000);
        assert_eq!(parse_procargs2(&procargs(1, "/bin/x", 0, &[big.as_str()], &[])).unwrap()[0].len(), ARG_CAP);
        // Garbage: short, negative argc, zero argc, no path terminator, only padding.
        assert_eq!(parse_procargs2(&[1, 0]), None);
        assert_eq!(parse_procargs2(&(-5i32).to_ne_bytes()), None);
        assert_eq!(parse_procargs2(&procargs(0, "/bin/x", 0, &[], &[])), None);
        let mut nopath = 1i32.to_ne_bytes().to_vec();
        nopath.extend(b"/bin/x");
        assert_eq!(parse_procargs2(&nopath), None);
        assert_eq!(parse_procargs2(&procargs(1, "/bin/x", 5, &[], &[])), None);
        assert_eq!(parse_procargs2(&[]), None);
    }

    #[test]
    fn stat_starttime_survives_hostile_comm() {
        let tail = "S 1 1 1 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 683873 1000 50 18446744073709551615";
        assert_eq!(parse_stat_starttime(&format!("42 (claude) {tail}")), Some(683_873));
        // A comm with spaces and `)` must not shift the fields.
        assert_eq!(parse_stat_starttime(&format!("42 (a b) c) {tail}")), Some(683_873));
        assert_eq!(parse_stat_starttime("42 (x) S 1 2"), None);
        assert_eq!(parse_stat_starttime("garbage"), None);
        assert_eq!(parse_stat_starttime(""), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn own_process_start_is_readable() {
        assert!(process_start(std::process::id()).is_some_and(|s| s > 0));
        assert_eq!(process_start(u32::MAX - 1), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn live_child_process_is_probed() {
        let mut child = std::process::Command::new("sleep").arg("30").spawn().expect("sleep");
        // Right after spawn the child may still be the forked test binary: wait for the exec.
        let mut got = None;
        for _ in 0..200 {
            got = comm_and_args(child.id());
            if got.as_ref().is_some_and(|(c, a)| c == "sleep" && a.first().is_some_and(|x| x == "sleep")) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let _ = child.kill();
        let _ = child.wait();
        let (comm, args) = got.expect("probe");
        assert_eq!(comm, "sleep");
        assert_eq!(args.first().map(String::as_str), Some("sleep"));
        assert_eq!(process_label(&comm, &args), "sleep");
    }
}
