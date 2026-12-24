//! Thin TUI client (the default bare `bilterm` on Unix since PR 10; also `--thin`, config
//! `ui_mode = "thin"`; `docs/plans/thin-client-ui.md` PR 5): this process owns no terminals. It finds or starts the per-user supervised host `main`,
//! attaches to its composed `@screen`, paints the frames it receives and forwards input events.
//! Killing it (crash, SIGKILL, OOM, closed terminal) changes nothing on the host: relaunching
//! shows the same workspace with the same child PIDs.
//!
//! * [`ensure`]    start/find the host, race-safe
//! * [`translate`] crossterm events -> wire events, paced queue, paste chunking
//! * [`screen`]    client model of the composed frame and host notices
//! * [`blit`]      painting, title, bell and OSC 52 side effects
//! * [`session`]   the event loop and reconnect
//! * [`skew`]     host/client version-skew and host-restart notices (never acts on the host)
//! * [`surfaces`]  pixel sideband: host `Surfaces` painted as kitty graphics (opt-in), cells otherwise
//! * [`imgup`]     client-side image paste: local clipboard image uploaded to the host
//! * [`term`]      `ClientInfo`, allowlisted env, `oom_score_adj`
//! * [`transport`] `--remote [USER@]HOST` / `--socket PATH` parsing and the remote command template
//! * [`connect`]   opens links over the local socket, a named socket, or a spawned `ssh` relay
//! * [`upgrade`]   live upgrade of an older local host to this binary (`y` in the skew prompt, `--upgrade-host`)
//!
//! `:quit` / Ctrl-quit detach only (the client exits, the host and every terminal keep running,
//! nothing is signalled); `:quit --end` ends the host. `--in-process` / `ui_mode = "in-process"` keep the
//! old in-process UI (retained for two releases); Windows stays in-process (no attach transport yet).

pub mod blit;
#[cfg(unix)]
pub mod session_core;
pub mod gui_paint;
pub mod imgup;
pub mod relay;
pub mod screen;
pub mod skew;
pub mod surfaces;
pub mod term;
pub mod translate;
pub mod transport;

#[cfg(unix)]
pub mod connect;
#[cfg(unix)]
pub mod gui;
#[cfg(unix)]
pub mod ensure;
#[cfg(unix)]
pub mod session;
#[cfg(unix)]
pub mod upgrade;

/// `--upgrade-host` (see `upgrade::UPGRADE_FLAG`; a plain const so non-unix builds parse it too).
pub const UPGRADE_HOST_FLAG: &str = "--upgrade-host";

use std::path::PathBuf;

/// Which UI a launch wants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiChoice {
    InProcess,
    Thin,
}

fn has(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

fn config_arg(args: &[String]) -> Option<PathBuf> {
    let i = args.iter().position(|a| a == "-c" || a == "--config")?;
    args.get(i + 1).map(PathBuf::from)
}

/// What a bare launch gets when the config does not pin `ui_mode`: the thin client on Unix, the
/// in-process UI elsewhere (the attach socket is Unix-only; Windows named pipes are a later PR).
pub const DEFAULT_UI: UiChoice = if cfg!(unix) { UiChoice::Thin } else { UiChoice::InProcess };

/// Pure choice rule with this platform's [`DEFAULT_UI`]; see [`choose_with_default`].
pub fn choose(args: &[String], ui_mode: &str) -> UiChoice {
    choose_with_default(args, ui_mode, DEFAULT_UI)
}

/// `--remote`/`--socket` always mean the thin client (they mean nothing else), then `--in-process`
/// wins, then `--thin`. Any other argument (session subcommands/flags such as `new`, `-n`,
/// `--fresh`, `-s`) keeps the in-process UI. Only a bare launch (no arguments, or just
/// `-c/--config FILE` and/or `--tui`) reads `ui_mode`. `--tui` only says "not the GUI", so it
/// counts as bare: `bilterm --tui` and the TUI relaunch after a failed GUI start
/// (`launcher::fall_back_to_tui`, which runs `bilterm --tui ...`) get the same UI as `bilterm`: `"thin"` / `"in-process"` (case and surrounding blanks
/// ignored) pin the UI; empty, missing or unknown values fall back to `default` without a warning.
pub fn choose_with_default(args: &[String], ui_mode: &str, default: UiChoice) -> UiChoice {
    if transport::has_transport_flag(args) {
        return UiChoice::Thin;
    }
    if has(args, "--in-process") {
        return UiChoice::InProcess;
    }
    if has(args, "--thin") || has(args, UPGRADE_HOST_FLAG) {
        return UiChoice::Thin;
    }
    let bare = args.iter().enumerate().all(|(i, a)| matches!(a.as_str(), "-c" | "--config" | "--tui") || (i > 0 && matches!(args[i - 1].as_str(), "-c" | "--config")));
    if !bare {
        return UiChoice::InProcess;
    }
    let mode = ui_mode.trim();
    if mode.eq_ignore_ascii_case("thin") {
        UiChoice::Thin
    } else if mode.eq_ignore_ascii_case("in-process") {
        UiChoice::InProcess
    } else {
        default
    }
}

/// Switch selecting the thin GUI (`thin::gui::SWITCH`; a plain const so non-unix builds parse it too).
pub const THIN_GUI_SWITCH: &str = "--thin-gui";

/// Whether this platform has a thin GUI window (Linux/X11 and macOS; Windows waits for the
/// named-pipe transport).
pub const THIN_GUI_SUPPORTED: bool = cfg!(unix);

/// What a bare GUI launch gets when the config does not pin `gui_ui_mode`: the in-process GUI
/// everywhere. Flipping this to [`UiChoice::Thin`] on Unix is the later default flip of plan step
/// 11g (decision 6: only after an opt-in soak, with owner approval; `--in-process` kept two releases).
pub const DEFAULT_GUI_UI: UiChoice = UiChoice::InProcess;

/// Pure GUI choice rule with this platform's [`DEFAULT_GUI_UI`]; see [`choose_gui_with_default`].
pub fn choose_gui(args: &[String], gui_ui_mode: &str) -> UiChoice {
    choose_gui_with_default(args, gui_ui_mode, DEFAULT_GUI_UI)
}

/// Which GUI a GUI launch (`-G`/`--gui`, `--thin-gui`, `BILTERM_GUI=1`, a desktop launcher) gets.
/// `--in-process` wins (also over `--thin-gui`), then `--thin-gui`. Only a bare GUI launch (no
/// arguments, or just `-G`/`--gui` and/or `-c/--config FILE`) reads `gui_ui_mode`: `"thin"` /
/// `"in-process"` (case and surrounding blanks ignored) pin it; empty, missing or unknown values fall
/// back to `default` without a warning. Any other argument (session flags such as `-s`, `new`,
/// `--fresh`, also `--socket`/`--session`/`--window`/`--pane`, which the thin GUI takes only with an
/// explicit `--thin-gui`) keeps the in-process GUI.
pub fn choose_gui_with_default(args: &[String], gui_ui_mode: &str, default: UiChoice) -> UiChoice {
    if has(args, "--in-process") {
        return UiChoice::InProcess;
    }
    if has(args, THIN_GUI_SWITCH) {
        return UiChoice::Thin;
    }
    let bare = args.iter().enumerate().all(|(i, a)| matches!(a.as_str(), "-c" | "--config" | "-G" | "--gui") || (i > 0 && matches!(args[i - 1].as_str(), "-c" | "--config")));
    if !bare {
        return UiChoice::InProcess;
    }
    let mode = gui_ui_mode.trim();
    if mode.eq_ignore_ascii_case("thin") {
        UiChoice::Thin
    } else if mode.eq_ignore_ascii_case("in-process") {
        UiChoice::InProcess
    } else {
        default
    }
}

/// Whether this GUI launch should be the thin GUI (call only for a GUI launch). Never on a platform
/// without a thin GUI window.
pub fn gui_selected(args: &[String]) -> bool {
    if !THIN_GUI_SUPPORTED || has(args, "--in-process") {
        return false;
    }
    let mode = if has(args, THIN_GUI_SWITCH) { String::new() } else { load_config(args).map(|c| c.gui_ui_mode).unwrap_or_default() };
    choose_gui(args, &mode) == UiChoice::Thin
}

/// The user's config (`-c FILE` or the default path); `None` when absent or unreadable.
fn load_config(args: &[String]) -> Option<crate::config::BiltermConfig> {
    let path = config_arg(args).or_else(crate::config::BiltermConfig::default_path)?;
    crate::config::BiltermConfig::load(&path).ok().flatten()
}

/// `--remote NAME`: the ssh destination and settings. A config that exists but does not load is an
/// error: `NAME` may be a profile in it, which must not be handed to ssh as a host name.
#[cfg(unix)]
fn resolve_remote(args: &[String], name: &str) -> Result<(String, transport::RemoteOpts), String> {
    let remotes = match config_arg(args).or_else(crate::config::BiltermConfig::default_path) {
        Some(path) => crate::config::BiltermConfig::load(&path)?.map(|c| c.remotes).unwrap_or_default(),
        None => Default::default(),
    };
    let (dest, opts) = transport::resolve_profile(name, &remotes);
    transport::validate_dest(&dest).map_err(|e| format!("remote profile '{name}': {e}"))?;
    Ok((dest, opts))
}

/// Flags only the terminal thin client takes (`--thin`, `--upgrade-host`, `--remote`, `--socket`):
/// a launch carrying one is never a desktop launch that defaults to the GUI (the GUI ignores
/// them, so a script running `bilterm --remote host` with piped output got a window that never
/// exited).
pub fn wants_terminal_client(args: &[String]) -> bool {
    transport::has_transport_flag(args) || has(args, "--thin") || has(args, UPGRADE_HOST_FLAG)
}

/// A thin-client command line that can never run, as the message to print (exit
/// `EXIT_USAGE`): a malformed `--remote`/`--socket`, or `--upgrade-host` with either. Checked
/// before any GUI or terminal relaunch, so the mistake is reported where it was made.
pub fn usage_error(args: &[String]) -> Option<String> {
    match transport::parse(args) {
        Err(e) => Some(e),
        Ok(t) if t != transport::Transport::Local && has(args, UPGRADE_HOST_FLAG) => {
            Some(format!("{UPGRADE_HOST_FLAG} upgrades the local host only; on the other machine run `bilterm daemon restart --live main`"))
        }
        Ok(_) => {
            if wants_terminal_client(args) && selected(args) {
                transport::parse_scope_args(args).err()
            } else {
                None
            }
        }
    }
}

/// Whether this launch should be the thin client.
pub fn selected(args: &[String]) -> bool {
    if transport::has_transport_flag(args) {
        return true;
    }
    if has(args, "--in-process") {
        return false;
    }
    let mode = if has(args, "--thin") || has(args, UPGRADE_HOST_FLAG) { String::new() } else { load_config(args).map(|c| c.ui_mode).unwrap_or_default() };
    choose(args, &mode) == UiChoice::Thin
}

#[cfg(not(unix))]
pub async fn run(_args: &[String]) -> i32 {
    eprintln!("bilterm: the thin client is Unix-only for now (it needs the attach socket; named pipes are a later PR)");
    crate::attach::client::EXIT_IO
}

/// Parses `--ro` from thin-client arguments (`Role::Ro` when present, `Role::Rw` otherwise).
pub fn parse_role(args: &[String]) -> crate::attach::msg::Role {
    if has(args, "--ro") {
        crate::attach::msg::Role::Ro
    } else {
        crate::attach::msg::Role::Rw
    }
}

/// Entry point: returns the process exit code. Never starts an in-process UI: if the host cannot
/// be reached or is too old, it says so and exits non-zero rather than spawning competing shells.
#[cfg(unix)]
pub async fn run(args: &[String]) -> i32 {
    use std::io::IsTerminal;

    use crate::attach::client::link::ComposeOpts;
    use crate::attach::client::{EXIT_IO, EXIT_USAGE};

    if let Some(e) = usage_error(args) {
        eprintln!("bilterm: {e}");
        return EXIT_USAGE;
    }
    let Ok(mut transport) = transport::parse(args) else { return EXIT_USAGE };
    // `--remote NAME` may name a `[remotes.NAME]` profile: its destination, port, identity and binary.
    let mut remote_opts = transport::RemoteOpts::default();
    if let transport::Transport::Remote(name) = &transport {
        let (dest, o) = match resolve_remote(args, name) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("bilterm: {e}");
                return EXIT_USAGE;
            }
        };
        transport = transport::Transport::Remote(dest);
        remote_opts = o;
    }
    let scope_args = match transport::parse_scope_args(args) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("bilterm: {e}");
            return EXIT_USAGE;
        }
    };
    let auto_upgrade = has(args, UPGRADE_HOST_FLAG);
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        eprintln!("bilterm: --thin needs an interactive terminal");
        return EXIT_IO;
    }
    let mut extra_caps = term::sideband_caps();
    transport::add_local_caps(&mut extra_caps, &transport);
    let opts = ComposeOpts {
        client_name: "bilterm-thin".into(),
        info: term::client_info(),
        env: term::current_env(),
        extra_caps,
        scope: scope_args.scope,
        window: scope_args.window,
        read_only: parse_role(args) == crate::attach::msg::Role::Ro,
    };
    let (cols, rows) = crossterm::terminal::size().map_or((80, 24), |(c, r)| (c.max(1), r.max(1)));
    let kitty = load_config(args).map_or(crate::config::keys::KittyProtocol::Auto, |c| c.keys.kitty_protocol);
    let enter_tui = || crate::error::TerminalRestoreGuard::enter_host_tui_with(kitty).map_err(|e| eprintln!("bilterm: cannot enter raw mode: {e}"));
    // Raw mode, alternate screen, mouse, bracketed paste (+ kitty keys); restored on drop and by the panic hook.
    let (connector, link, guard) = match connect::Connector::for_transport(&transport, remote_opts) {
        // `--socket` / `--remote`: connect BEFORE raw mode, so `ssh` can ask for a passphrase or a
        // host-key confirmation on the terminal as usual. Nothing local is started or checked.
        Some(c) => {
            let link = connect_other(&c, cols, rows, &opts).await;
            term::raise_oom_score_adj();
            // A failed connect prints its error on the normal screen: no alternate-screen flash.
            let guard = match &link {
                Ok(_) => match enter_tui() {
                    Ok(g) => Some(g),
                    Err(()) => return EXIT_IO,
                },
                Err(_) => None,
            };
            (c, link, guard)
        }
        None => {
            let Some((c, mut link, guard)) = connect_local(cols, rows, &opts, enter_tui).await else { return EXIT_IO };
            if auto_upgrade && matches!(link, Err(crate::attach::client::link::LinkError::HostTooOld { .. })) {
                // Too old for the thin client at all: hand it over to this binary first, then attach.
                link = upgrade_too_old(&c, cols, rows, &opts).await;
            }
            (c, link, Some(guard))
        }
    };
    let outcome = match link {
        Ok(link) => {
            let image_limits = load_config(args).map_or_else(Default::default, |c| c.clipboard.images.settings().limits);
            let target = session::Target { connector, opts, image_limits, auto_upgrade };
            session::run(&target, link).await
        }
        Err(e) => first_failure(&connector, e).await,
    };
    drop(guard);
    if !outcome.message.is_empty() {
        eprintln!("bilterm: {}", outcome.message);
    }
    outcome.code
}

/// The outcome for a first connect that failed.
#[cfg(unix)]
async fn first_failure(connector: &connect::Connector, e: crate::attach::client::link::LinkError) -> session::Outcome {
    use crate::attach::client::link::LinkError;
    use crate::attach::client::{EXIT_IO, EXIT_REFUSED};
    match e {
        e @ LinkError::HostTooOld { .. } if connector.local_host().is_some() => session::Outcome {
            code: EXIT_REFUSED,
            message: format!(
                "{e} (or relaunch with `bilterm {UPGRADE_HOST_FLAG}`, which does it and attaches); a host older than 3.4 cannot hand over live and was left running: `bilterm daemon stop {}` ends it and every terminal",
                ensure::HOST_NAME
            ),
        },
        e @ (LinkError::HostTooOld { .. } | LinkError::Refused(_) | LinkError::Host(..) | LinkError::Handshake(_)) => {
            session::Outcome { code: EXIT_REFUSED, message: connector.explain(&e.to_string()).await }
        }
        e if connector.is_remote() => session::Outcome { code: EXIT_IO, message: format!("cannot attach to {}: {}", connector.label(), connector.explain(&e.to_string()).await) },
        e => session::Outcome { code: EXIT_IO, message: format!("cannot attach to the host: {e}") },
    }
}

/// Today's local path: find or start host `main`, enter raw mode, then attach (once more against a
/// fresh host when the one we found was ending). `None` after an error was already printed.
#[cfg(unix)]
async fn connect_local<G>(
    cols: u16,
    rows: u16,
    opts: &crate::attach::client::link::ComposeOpts,
    enter_tui: impl FnOnce() -> Result<G, ()>,
) -> Option<(connect::Connector, Result<connect::ThinLink, crate::attach::client::link::LinkError>, G)> {
    use crate::attach::client::link::LinkError;
    let runtime_dir = match crate::daemon::supervisor::resolve_runtime_dir() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("bilterm: runtime directory error: {e}");
            return None;
        }
    };
    let dir = runtime_dir.clone();
    let sock = match tokio::task::spawn_blocking(move || ensure::ensure_host(&dir)).await {
        Ok(Ok(p)) => p,
        Ok(Err(e)) => {
            eprintln!("bilterm: cannot start or reach the host '{}': {e}", ensure::HOST_NAME);
            return None;
        }
        Err(e) => {
            eprintln!("bilterm: host start task failed: {e}");
            return None;
        }
    };
    term::raise_oom_score_adj();
    let guard = enter_tui().ok()?;
    let mut connector = connect::Connector::local(runtime_dir.clone(), ensure::HOST_NAME.to_string(), sock);
    let mut link = connect_with_retry(&connector, cols, rows, opts).await;
    // The host we found can be ending at this very moment (`daemon stop main` raced our launch):
    // when it is gone, find or start a fresh one once instead of failing.
    if matches!(link, Err(LinkError::Io(_) | LinkError::Eof)) && !ensure::host_may_return(&runtime_dir, ensure::HOST_NAME) {
        let dir = runtime_dir.clone();
        if let Ok(Ok(fresh)) = tokio::task::spawn_blocking(move || ensure::ensure_host(&dir)).await {
            connector = connect::Connector::local(runtime_dir, ensure::HOST_NAME.to_string(), fresh);
            link = connect_with_retry(&connector, cols, rows, opts).await;
        }
    }
    Some((connector, link, guard))
}

/// `--upgrade-host` against a host too old for the thin client: live restart with this binary
/// (rolled back on failure, the old host keeps running), then attach to the new host. A failed
/// hand-over keeps the `HostTooOld` refusal with the reason appended.
#[cfg(unix)]
async fn upgrade_too_old(
    c: &connect::Connector,
    cols: u16,
    rows: u16,
    opts: &crate::attach::client::link::ComposeOpts,
) -> Result<connect::ThinLink, crate::attach::client::link::LinkError> {
    use crate::attach::client::link::LinkError;
    let Some((dir, name)) = c.local_host().map(|(d, n)| (d.to_path_buf(), n.to_string())) else {
        return c.connect(cols, rows, opts, true).await;
    };
    match upgrade::start(dir, name.clone()).await.unwrap_or_else(|_| Err("upgrade task failed".into())) {
        Ok(_) => connect_with_retry(c, cols, rows, opts).await,
        Err(e) => Err(LinkError::Refused(format!("host '{name}' is too old for the thin client and the live upgrade failed (it keeps running): {e}"))),
    }
}

/// `--socket`: retried briefly like the local socket; `--remote`: one spawn (a failing `ssh` says why).
#[cfg(unix)]
async fn connect_other(
    c: &connect::Connector,
    cols: u16,
    rows: u16,
    opts: &crate::attach::client::link::ComposeOpts,
) -> Result<connect::ThinLink, crate::attach::client::link::LinkError> {
    if c.is_remote() {
        c.connect(cols, rows, opts, true).await
    } else {
        connect_with_retry(c, cols, rows, opts).await
    }
}

/// The listener may not be accepting for a moment after the socket file appears.
#[cfg(unix)]
async fn connect_with_retry(
    c: &connect::Connector,
    cols: u16,
    rows: u16,
    opts: &crate::attach::client::link::ComposeOpts,
) -> Result<connect::ThinLink, crate::attach::client::link::LinkError> {
    use crate::attach::client::link::LinkError;
    let start = std::time::Instant::now();
    loop {
        match c.connect(cols, rows, opts, true).await {
            Err(LinkError::Io(_) | LinkError::Eof) if start.elapsed() < std::time::Duration::from_secs(5) => {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            other => return other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    use UiChoice::{InProcess, Thin};

    #[test]
    fn terminal_client_flags_and_impossible_thin_command_lines() {
        for a in [&["--thin"][..], &["--upgrade-host"], &["--remote", "h"], &["--socket=/s"]] {
            assert!(wants_terminal_client(&v(a)), "{a:?}");
        }
        assert!(!wants_terminal_client(&v(&["-G"])) && !wants_terminal_client(&v(&[])));
        assert!(usage_error(&v(&["--upgrade-host", "--remote", "nowhere.invalid"])).is_some_and(|e| e.contains("local host only")));
        assert!(usage_error(&v(&["--upgrade-host", "--socket", "/s"])).is_some());
        assert!(usage_error(&v(&["--remote"])).is_some(), "a flag without its value");
        assert_eq!(usage_error(&v(&["--upgrade-host"])), None);
        assert_eq!(usage_error(&v(&["--remote", "h"])), None);
        assert_eq!(usage_error(&v(&["-G"])), None);
    }

    #[test]
    fn bare_launch_defaults_to_the_platform_ui() {
        assert_eq!(DEFAULT_UI, if cfg!(unix) { Thin } else { InProcess });
        assert_eq!(choose(&v(&[]), ""), DEFAULT_UI);
        assert_eq!(choose(&v(&["-c", "x.toml"]), ""), DEFAULT_UI);
        for d in [Thin, InProcess] {
            assert_eq!(choose_with_default(&v(&[]), "", d), d);
            assert_eq!(choose_with_default(&v(&["--config", "x.toml"]), "  ", d), d);
        }
    }

    #[test]
    fn ui_mode_pins_the_bare_launch_and_unknown_falls_back_to_the_default() {
        for d in [Thin, InProcess] {
            assert_eq!(choose_with_default(&v(&[]), "in-process", d), InProcess);
            assert_eq!(choose_with_default(&v(&[]), " In-Process ", d), InProcess);
            assert_eq!(choose_with_default(&v(&[]), "thin", d), Thin);
            assert_eq!(choose_with_default(&v(&[]), " Thin ", d), Thin);
            assert_eq!(choose_with_default(&v(&["-c", "x.toml"]), "in-process", d), InProcess);
            assert_eq!(choose_with_default(&v(&["-c", "x.toml"]), "thin", d), Thin);
            assert_eq!(choose_with_default(&v(&[]), "bogus", d), d);
            assert_eq!(choose_with_default(&v(&[]), "inprocess", d), d);
        }
    }

    #[test]
    fn flags_beat_config_and_default() {
        for d in [Thin, InProcess] {
            assert_eq!(choose_with_default(&v(&["--thin"]), "in-process", d), Thin);
            assert_eq!(choose_with_default(&v(&["--in-process"]), "thin", d), InProcess);
            assert_eq!(choose_with_default(&v(&["--in-process"]), "", d), InProcess);
            assert_eq!(choose_with_default(&v(&["--thin", "--in-process"]), "thin", d), InProcess);
            assert_eq!(choose_with_default(&v(&["--thin", "new"]), "", d), Thin, "an explicit flag always wins");
            assert_eq!(choose_with_default(&v(&["-c", "x.toml", "--in-process"]), "", d), InProcess);
        }
    }

    #[test]
    fn session_flags_keep_the_in_process_ui() {
        for d in [Thin, InProcess] {
            for mode in ["", "thin", "bogus"] {
                for a in [&["new", "s"][..], &["-n"], &["--fresh"], &["-a"], &["attach"], &["-B"], &["-s", "x"], &["-c", "x.toml", "-n"], &["--tui", "new"], &["--tui", "-n"], &["-n", "--tui"], &["--tui", "-s", "x"], &["--tui", "--fresh"]] {
                    assert_eq!(choose_with_default(&v(a), mode, d), InProcess, "{a:?} {mode:?}");
                }
            }
        }
    }

    #[test]
    fn tui_alone_counts_as_a_bare_launch() {
        // `--tui` (also the TUI relaunch after a failed GUI start) only rules out the GUI.
        assert_eq!(choose(&v(&["--tui"]), ""), DEFAULT_UI);
        assert_eq!(choose(&v(&["--tui", "-c", "x.toml"]), ""), DEFAULT_UI);
        for d in [Thin, InProcess] {
            assert_eq!(choose_with_default(&v(&["--tui"]), "", d), d);
            assert_eq!(choose_with_default(&v(&["--tui", "-c", "x.toml"]), "bogus", d), d);
            assert_eq!(choose_with_default(&v(&["-c", "x.toml", "--tui"]), "", d), d);
            assert_eq!(choose_with_default(&v(&["--tui"]), "in-process", d), InProcess);
            assert_eq!(choose_with_default(&v(&["--tui", "-c", "x.toml"]), "thin", d), Thin);
            assert_eq!(choose_with_default(&v(&["--tui", "--in-process"]), "thin", d), InProcess);
            assert_eq!(choose_with_default(&v(&["--tui", "--thin"]), "in-process", d), Thin);
            // `--upgrade-host` is a thin-client flag like `--thin`; `--in-process` still wins.
            assert_eq!(choose_with_default(&v(&["--upgrade-host"]), "in-process", d), Thin);
            assert_eq!(choose_with_default(&v(&["--tui", "--upgrade-host"]), "in-process", d), Thin);
            assert_eq!(choose_with_default(&v(&["--upgrade-host", "--in-process"]), "thin", d), InProcess);
        }
        // The GUI-fail relaunch arguments: a bare GUI launch becomes a bare `--tui` launch.
        let relaunch = crate::launcher::tui_fallback_args(&v(&["--gui"]));
        assert_eq!(relaunch, ["--tui"]);
        assert_eq!(choose(&relaunch, ""), DEFAULT_UI);
        assert_eq!(choose(&crate::launcher::tui_fallback_args(&v(&["-G", "-c", "x.toml"])), ""), DEFAULT_UI);
        assert_eq!(choose(&crate::launcher::tui_fallback_args(&v(&["--gui", "-s", "ops"])), ""), InProcess);
    }

    #[test]
    fn remote_and_socket_select_the_thin_client_without_thin() {
        for a in [&["--remote", "h"][..], &["--socket", "/s"], &["--remote=h"], &["--in-process", "--socket", "/s"]] {
            assert_eq!(choose(&v(a), "in-process"), UiChoice::Thin, "{a:?}");
            assert!(selected(&v(a)), "{a:?}");
        }
        assert!(!selected(&v(&["--in-process"])));
    }

    #[test]
    fn ui_mode_defaults_to_empty_and_parses_from_toml() {
        assert_eq!(crate::config::BiltermConfig::default().ui_mode, "", "empty = the platform default");
        assert_eq!(crate::config::BiltermConfig::from_toml_str("auto_reattach = true\n").unwrap().ui_mode, "");
        let c = crate::config::BiltermConfig::from_toml_str("ui_mode = \"thin\"\n").unwrap();
        assert_eq!(c.ui_mode, "thin");
    }

    #[test]
    fn gui_ui_mode_defaults_to_empty_and_parses_from_toml() {
        assert_eq!(crate::config::BiltermConfig::default().gui_ui_mode, "", "empty = in-process until the soak");
        assert_eq!(crate::config::BiltermConfig::from_toml_str("ui_mode = \"thin\"\n").unwrap().gui_ui_mode, "", "ui_mode never picks the GUI");
        let c = crate::config::BiltermConfig::from_toml_str("gui_ui_mode = \"thin\"\n").unwrap();
        assert_eq!((c.gui_ui_mode.as_str(), c.ui_mode.as_str()), ("thin", ""), "gui_ui_mode never picks the TUI");
        let c = crate::config::BiltermConfig::from_toml_str("gui_ui_mode = \"in-process\"\n").unwrap();
        assert_eq!(c.gui_ui_mode, "in-process");
    }

    #[test]
    fn gui_default_stays_in_process_until_the_soak() {
        use UiChoice::*;
        assert_eq!(DEFAULT_GUI_UI, InProcess, "the default flip needs a soak and owner approval (plan 11g)");
        for a in [&[][..], &["-G"], &["--gui"], &["-G", "-c", "x.toml"], &["--config", "x.toml", "--gui"]] {
            assert_eq!(choose_gui(&v(a), ""), InProcess, "{a:?}");
            assert_eq!(choose_gui(&v(a), "bogus"), InProcess, "{a:?}");
            assert_eq!(choose_gui(&v(a), "thin-gui"), InProcess, "unknown value {a:?}");
        }
    }

    #[test]
    fn gui_ui_mode_pins_a_bare_gui_launch() {
        use UiChoice::*;
        for d in [Thin, InProcess] {
            for a in [&[][..], &["-G"], &["--gui"], &["-G", "-c", "x.toml"], &["-c", "x.toml"]] {
                assert_eq!(choose_gui_with_default(&v(a), "thin", d), Thin, "{a:?}");
                assert_eq!(choose_gui_with_default(&v(a), " Thin ", d), Thin, "{a:?}");
                assert_eq!(choose_gui_with_default(&v(a), "in-process", d), InProcess, "{a:?}");
                assert_eq!(choose_gui_with_default(&v(a), " IN-PROCESS ", d), InProcess, "{a:?}");
                assert_eq!(choose_gui_with_default(&v(a), "", d), d, "{a:?}");
            }
        }
    }

    #[test]
    fn gui_cli_flags_override_gui_ui_mode() {
        use UiChoice::*;
        for d in [Thin, InProcess] {
            for mode in ["", "thin", "in-process", "bogus"] {
                assert_eq!(choose_gui_with_default(&v(&["--thin-gui"]), mode, d), Thin, "{mode:?}");
                assert_eq!(choose_gui_with_default(&v(&["--thin-gui", "-c", "x.toml"]), mode, d), Thin, "{mode:?}");
                assert_eq!(choose_gui_with_default(&v(&["-G", "--in-process"]), mode, d), InProcess, "{mode:?}");
                assert_eq!(choose_gui_with_default(&v(&["--in-process"]), mode, d), InProcess, "{mode:?}");
                assert_eq!(choose_gui_with_default(&v(&["--thin-gui", "--in-process"]), mode, d), InProcess, "--in-process wins {mode:?}");
                assert_eq!(choose_gui_with_default(&v(&["--in-process", "--thin-gui"]), mode, d), InProcess, "--in-process wins {mode:?}");
            }
        }
    }

    #[test]
    fn gui_session_and_transport_flags_keep_the_in_process_gui() {
        use UiChoice::*;
        for d in [Thin, InProcess] {
            for a in [&["-G", "-s", "ops"][..], &["--gui", "new"], &["-G", "--fresh"], &["-G", "-n"], &["-G", "--remote", "h"], &["-G", "--socket", "/s"], &["-G", "--glass"]] {
                assert_eq!(choose_gui_with_default(&v(a), "thin", d), InProcess, "{a:?}");
            }
        }
    }

    #[test]
    fn gui_selected_honours_the_flags_without_a_config() {
        assert!(!gui_selected(&v(&["-G", "--in-process"])));
        assert!(!gui_selected(&v(&["--thin-gui", "--in-process"])));
        assert_eq!(gui_selected(&v(&["--thin-gui"])), THIN_GUI_SUPPORTED);
        assert_eq!(THIN_GUI_SUPPORTED, cfg!(unix), "Windows waits for the named-pipe transport");
    }

    #[test]
    fn gui_selected_reads_gui_ui_mode_from_the_config_file() {
        let dir = tempfile::tempdir().unwrap();
        let thin = dir.path().join("thin.toml");
        let inproc = dir.path().join("inproc.toml");
        std::fs::write(&thin, "gui_ui_mode = \"thin\"\n").unwrap();
        std::fs::write(&inproc, "gui_ui_mode = \"in-process\"\n").unwrap();
        let (t, i) = (thin.to_string_lossy().to_string(), inproc.to_string_lossy().to_string());
        assert_eq!(gui_selected(&v(&["-G", "-c", &t])), THIN_GUI_SUPPORTED);
        assert_eq!(gui_selected(&v(&["-c", &t])), THIN_GUI_SUPPORTED, "a desktop launch with only -c FILE");
        assert!(!gui_selected(&v(&["-G", "-c", &t, "--in-process"])));
        assert!(!gui_selected(&v(&["-G", "-c", &t, "-s", "ops"])));
        assert!(!gui_selected(&v(&["-G", "-c", &i])));
        assert_eq!(gui_selected(&v(&["--thin-gui", "-c", &i])), THIN_GUI_SUPPORTED, "--thin-gui beats the config");
        assert_eq!(selected(&v(&["-c", &t])), DEFAULT_UI == UiChoice::Thin, "gui_ui_mode leaves the TUI choice alone");
    }

    #[test]
    fn legacy_session_flag_keeps_in_process_while_thin_validates_scope() {
        for a in [&["-s", "ops"][..], &["--session", "ops"], &["--session", "../evil"]] {
            assert!(!wants_terminal_client(&v(a)), "{a:?}");
            assert!(!selected(&v(a)), "{a:?}");
            assert_eq!(usage_error(&v(a)), None, "{a:?}");
        }
        assert!(usage_error(&v(&["--thin", "--session", "ops", "--pane", "2"])).is_none());
        assert!(usage_error(&v(&["--thin", "--session", "../bad"])).is_some());
        assert!(usage_error(&v(&["--remote", "h", "--pane", "1", "--window", "w1:ops"])).is_some());
    }

    #[test]
    fn parse_role_maps_ro_flag_to_role_ro_and_defaults_to_rw() {
        use crate::attach::msg::Role;
        assert_eq!(parse_role(&v(&["--remote", "box"])), Role::Rw);
        assert_eq!(parse_role(&v(&["--remote", "box", "--session", "ops", "--ro"])), Role::Ro);
    }
}
