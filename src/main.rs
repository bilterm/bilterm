use std::path::{Path, PathBuf};

use bilterm::api::{
    default_socket_path, load_token_file, run_headless_server_with_http_and_heartbeat, run_mcp_stdio_server_with_plane,
    send_rpc_request_with_token, validate_listen_config, AutomationControlPlane,
    generate_http_token, validate_http_bind, write_http_token_file, HttpListen, ListenEndpoint, Playbook, DEFAULT_TCP_LISTEN,
};
use bilterm::app::App;
use bilterm::config::BiltermConfig;
use bilterm::error::TerminalRestoreGuard;
use bilterm::ui::renderer::{GuiFrameSurface, GuiWorkspaceRenderer, WorkspaceFrameRenderer};
use bilterm::wm::WindowManager;
use crossterm::terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;
use ratatui::Terminal;

fn has_switch(args: &[String], switches: &[&str]) -> bool {
    args.iter().any(|a| {
        switches.contains(&a.as_str())
            || switches
                .iter()
                .any(|sw| a.strip_prefix(sw).is_some_and(|r| r.starts_with('=')))
    })
}

fn switch_value<'a>(args: &'a [String], switches: &[&str]) -> Option<&'a str> {
    for (i, arg) in args.iter().enumerate() {
        if switches.contains(&arg.as_str()) {
            return args.get(i + 1).map(String::as_str);
        }
        for sw in switches {
            if let Some(rest) = arg.strip_prefix(sw)
                && let Some(val) = rest.strip_prefix('=')
            {
                return Some(val);
            }
        }
    }
    None
}

fn main() -> color_eyre::Result<()> {
    // `bilterm supervisor ...`: the tiny long-lived process that owns a daemon's `Child`
    // (restart policy, exit status). Internal; spawned by `daemon start`. It is dispatched
    // before the tokio runtime exists so it stays a single thread with no WindowManager.
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.first().map(String::as_str) == Some("supervisor") {
        std::process::exit(bilterm::daemon::supervise::run_cli(&argv[1..]));
    }
    // `bilterm attach-proxy`: stdio <-> attach-socket relay for remote thin clients (over ssh).
    // Before the runtime and any logging/TUI setup: its stdout must carry only socket bytes.
    if argv.first().map(String::as_str) == Some("attach-proxy") {
        std::process::exit(bilterm::attach::proxy::run_cli(&argv[1..]));
    }
    // `bilterm rpc-proxy`: stdio <-> JSON-RPC socket relay (swarm host links, over ssh).
    if argv.first().map(String::as_str) == Some("rpc-proxy") {
        std::process::exit(bilterm::attach::proxy::run_cli_rpc(&argv[1..]));
    }
    // `bilterm remote list|add|check`: manage and verify `--remote NAME` machines (blocking, no runtime).
    if let Some(rest) = bilterm::remote_cli::subcommand_args(&argv) {
        std::process::exit(bilterm::remote_cli::run_cli(&rest));
    }
    // `bilterm bridge init|check|run`: opt-in chat bridge (feature `chat-bridge`). Before the
    // runtime: the bridge is a plain RPC client and drives its own blocking socket calls.
    if argv.first().map(String::as_str) == Some("bridge") {
        #[cfg(feature = "chat-bridge")]
        std::process::exit(bilterm::bridge::cli::run(&argv[1..]));
        #[cfg(not(feature = "chat-bridge"))]
        {
            eprintln!("bilterm: built without the `chat-bridge` feature (rebuild with `cargo build --features chat-bridge`)");
            std::process::exit(2);
        }
    }
    tokio::runtime::Builder::new_multi_thread().enable_all().build()?.block_on(real_main())
}

async fn real_main() -> color_eyre::Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    // `bilterm say [--voice V] [--speed X] [--pitch HZ] [--wav FILE] TEXT`: offline retro formant speech.
    if args.first().map(String::as_str) == Some("say") {
        // `say --on HOST` goes through the running bilterm as `ctl speech.say`.
        match bilterm::cli::on_flag::say_as_ctl(&args[1..], &mut std::io::stdin().lock()) {
            Ok(Some(ctl)) => args = ctl,
            Ok(None) => std::process::exit(bilterm::speech::cli::run(&args[1..])),
            Err(msg) => {
                eprintln!("bilterm say: {msg}");
                std::process::exit(2);
            }
        }
    }
    // `bilterm agents-md [--install [PATH]]`: the embedded agent guide; needs no daemon.
    if args.first().map(String::as_str) == Some("agents-md") {
        let (text, code) = bilterm::agent_guide::run_cli(&args[1..]);
        if code == 0 {
            print!("{text}");
            return Ok(());
        }
        eprint!("{text}");
        std::process::exit(code);
    }

    // `bilterm integration install|uninstall|status [agent]`; `hook` is what an installed hook runs.
    if args.first().map(String::as_str) == Some("integration") {
        if args.get(1).map(String::as_str) == Some("hook") {
            // Never an error for the agent that runs it.
            if let Some(agent) = args.get(2) {
                bilterm::integration::hook::run(agent).await;
            }
            std::process::exit(0);
        }
        let (text, code) = match bilterm::integration::Dirs::from_env() {
            Ok(dirs) => bilterm::integration::run(&args[1..], &dirs),
            Err(e) => (e, 1),
        };
        println!("{text}");
        std::process::exit(code);
    }

    // `bilterm dos setup|remove|doctor|status|run|reset|snapshot|restore`: opt-in DOS mode (feature `dos`).
    if args.first().map(String::as_str) == Some("dos") {
        #[cfg(feature = "dos")]
        std::process::exit(bilterm::dos::cli::run(&args[1..]));
        #[cfg(not(feature = "dos"))]
        {
            eprintln!("bilterm: built without the `dos` feature (rebuild with `cargo build --features dos`)");
            std::process::exit(2);
        }
    }

    if has_switch(&args, &["-v", "-V", "--version"]) {
        println!("{}", bilterm::version_info::short());
        if has_switch(&args, &["--verbose"]) {
            print!("{}", bilterm::version_info::details_text());
        }
        return Ok(());
    }
    if has_switch(&args, &["-h", "--help"]) {
        println!(
            "Bilterm v{} — IBM 3270 x Borland Turbo Vision Composite Terminal Multiplexer\n\
             Usage:\n  \
               bilterm [OPTIONS]\n  \
               bilterm new [SESSION] / bilterm -n [SESSION]\n  \
               bilterm blank [SESSION] / bilterm -B\n  \
               bilterm attach [SESSION] / bilterm -a [SESSION]\n  \
               bilterm                           (Unix default: thin client of the per-user background host 'main'; :quit detaches, :quit --end ends it)\n  \
               bilterm --in-process              (the old in-process UI that owns its terminals; config: ui_mode = \"in-process\"; Windows default)\n  \
               bilterm --remote [USER@]HOST|NAME   (thin client of HOST's host 'main' over ssh; implies --thin; env BILTERM_REMOTE_COMMAND overrides the ssh command)\n  \
               bilterm remote list | add NAME DEST [--port N] [--identity F] [--bilterm-path P] | check NAME|DEST   (named machines for --remote NAME; check verifies ssh, bilterm and version)\n  \
               bilterm --socket PATH          (thin client of a forwarded attach socket; implies --thin; exclusive with --remote)\n  \
               bilterm --thin-gui             (opt-in preview: GUI window as a thin client of the per-user host 'main'; Linux/X11 and macOS; font zoom Ctrl+=/Ctrl+-/Ctrl+0 (macOS: Cmd+=/Cmd+-/Cmd+0) is local to the window; -G and desktop launches stay the in-process GUI unless config gui_ui_mode = \"thin\"; --in-process wins)\n  \
               bilterm attach-proxy [--host NAME] [--no-start]   (stdio relay to a host's attach socket for remote thin clients; used over ssh)\n  \
               bilterm attach <HOST|SOCKET> [--ro]   (TUI client of a session host started with --headless --host-ptys --attach; detach: Ctrl-] d)\n  \
               bilterm ls / bilterm sessions\n  \
               bilterm daemon list|start [NAME] [--restart never|on-crash]|stop [NAME] [--force]|status [NAME]   (manage named background daemons)\n  \
               bilterm dos <run|setup|doctor|status|remove|reset|snapshot|restore> ...   (opt-in FreeDOS pane & image lifecycle; requires feature `dos`)\n  \
               bilterm bridge <init|check|run> [--config PATH]   (opt-in Discord/Slack chat bridge; requires feature `chat-bridge`; CB1: run --mock only)\n  \
               bilterm run <PLAYBOOK.toml>\n  \
               bilterm ctl [-t|--token-file <PATH>] [--daemon-name <NAME>] [--on NAME|@tag] [ENDPOINT] <METHOD> [JSON_PARAMS]\n  \
               bilterm agent|pane|workspace|coords|find <SUBCOMMAND> ...   (live control; run `bilterm agent` for usage; agent/pane take --on NAME|@tag)\n  \
               bilterm say [--on NAME|@tag] [--voice robot|tron|votrax|sam|dectalk] [--speed X] [--pitch HZ] [--wav FILE] TEXT   (offline retro speech synthesizer; no daemon needed, except with --on)\n  \
               bilterm agents-md [--install [PATH]]   (print the control guide for AI agents, or add it to ./AGENTS.md; no daemon needed)\n  \
               bilterm plot [hires|line|bar|scatter|candlestick|heatmap] [CSV_VALUES] [-o <FILE.ppm|FILE.svg>] [-b <auto|kitty|sixel|iterm2|halfblock>]\n\
             Options:\n  \
               -n, --new-session [SESSION]      Start a fresh named (or auto-named) 1-pane session\n  \
               -B, --blank, --blank-session     Start a clean blank 1-pane session (no layout/history restore)\n  \
                   --thin / --in-process        Thin client of the per-user host 'main' (Unix default) / the in-process UI (Windows default; kept two releases). Config ui_mode = \"thin\"|\"in-process\"\n  \
                   --upgrade-host               Thin client: if the local host 'main' is older (or another build), upgrade it live to this binary without asking (daemon restart --live: every shell keeps its PID; rolled back on failure). Without it the skew notice asks: y upgrades, n/Esc keeps it
  \
                   --fresh                      Do not reattach to terminals kept running by the last quit; open a new workspace (config: auto_reattach = false)\n  \
               -a, --attach [SESSION]           Re-attach & restore saved/detached multi-pane window layout\n  \
               -G, --gui                        Launch standalone native desktop GUI window (no terminal required; the default when started from an app launcher or Win+R; in-process unless config gui_ui_mode = \"thin\" picks the thin GUI)\n  \
                   --tui                        Force the terminal UI (also BILTERM_GUI=0) even when started from a desktop launcher; alone it is a bare launch (thin client on Unix, per ui_mode / --in-process)\n  \
                   --snazzy                     Enable Snazzy rich process-icon glyphs mode\n  \
                   --glass, --gui-glass         Enable translucent frosted Glass + Snazzy visual style\n  \
                   --drawer-push                Set Slide-Out Drawer layout mode to Push-Out (reflows workspace)\n  \
                   --modern, --non-retro        Enable Modern Minimal UI mode (clean rounded chrome, obsidian palette)\n  \
                   --liquid-glass, --liquid     Enable Liquid Glass UI mode (refractive glass borders + ambient halo)\n  \
                   --tron                       Enable TRON UI mode (black canvas, neon cyan light-cycle borders, orange accent)\n  \
                   --raw-fkeys <bilterm|app|auto> Configure F1..F12 behavior in RAW PTY mode\n  \
               -F, --font, --gui-font <FAMILY>  Set font family or preset (cascadia, consolas, jetbrains, firacode, iosevka, plex, hack, ibm3270, vga, or custom name)\n  \
                   --font-size, --gui-font-size <PT> Set base font size in points (6..72, default 14)\n  \
                   --font-file, --gui-font-file <PATH.ttf> Load and activate a custom .ttf/.otf/.ttc font file\n  \
               -T, --theme <THEME>              Set color theme preset (borland, green, amber,mono, solarized, dracula, cyberpunk)\n  \
               -m, --mcp                        Run Model Context Protocol (MCP) JSON-RPC 2.0 server over stdio\n  \
               -d, --headless, --daemon         Run headless JSON-RPC 2.0 daemon (default: private Unix socket; TCP loopback via -l 127.0.0.1:PORT -t PATH)\n  \
                   --host-ptys                  With --headless: session host; the daemon owns real PTYs (default off; P1 of docs/plans/session-host-architecture.md)\n  \
                   --takeover                   With --headless --host-ptys (unix): start empty, receive every session from the running host of the same NAME (bilterm daemon restart --live), then take over its sockets\n  \
                   --attach                     With --headless --host-ptys: also serve the attach protocol on host-<NAME>.attach.sock (0600, same-uid; default off; P2 of docs/plans/session-host-p2-attach.md)\n  \
                   --name <NAME>                With --headless: daemon name (default: 'default'); each named daemon gets its own lock and socket (daemons/daemon-<NAME>.sock) so several run side by side\n  \
                   --daemon-name <NAME>         With ctl/agent/pane/workspace/coords/daemon: talk to the named daemon (or BILTERM_DAEMON); before or after the subcommand\n  \
               -l, --listen <ADDR>              Listen address (IP:PORT, localhost:PORT, or unix:PATH); TCP requires -t/--token-file\n  \
               --http <ADDR>                    With --headless: also serve loopback-only HTTP+SSE (POST /rpc, GET /events, GET /health); random bearer token written 0600 to the private runtime dir\n  \
               --web-dir <DIR>                  With --http: serve a built SPA (index.html fallback) from DIR, confined under DIR\n  \
               --cors-origin <ORIGIN>           With --http: allow exactly ORIGIN (scheme://host[:port]) cross-origin (e.g. a Vite dev server)\n  \
               -r, --allow-remote               Allow listening on non-loopback TCP addresses (requires -t/--token-file)\n  \
               -t, --token-file <PATH>          Path to 0600 file containing bearer token (or BILTERM_TOKEN_FILE)\n  \
               -S, --snapshot-dir <PATH>        Directory for confined workspace snapshots (default: XDG state dir)\n  \
               -p, --playbook <FILE.toml>       Execute a declarative TOML automation playbook and exit\n  \
               -g, --gui-dump <PATH.ppm>        Render initial workspace via GuiWorkspaceRenderer to a PPM framebuffer\n  \
               -s, --session <NAME>             Use named persistent command-history session (overrides history_session)\n  \
               -P, --profile <NAME>             Launch with layout profile (default, single, dual-v, dual-h, main-side, quad, cascade, or custom)\n  \
               -c, --config <FILE.toml>         Load configuration from custom TOML file path\n  \
               -C, --completions <bash|zsh|fish> Print shell completion script to stdout\n  \
               -M, --man                        Print roff manpage (bilterm.1) to stdout\n  \
                   --desktop-file               Print freedesktop.org .desktop launcher entry to stdout\n  \
               -v, -V, --version                Print version information\n  \
               -h, --help                       Print this help message",
            env!("BILTERM_VERSION")
        );
        return Ok(());
    }

    let token = if let Some(path_str) = switch_value(&args, &["-t", "--token-file"]) {
        Some(load_token_file(Path::new(path_str))?)
    } else if let Ok(env_path) = std::env::var("BILTERM_TOKEN_FILE") {
        Some(load_token_file(Path::new(&env_path))?)
    } else {
        None
    };

    if matches!(args.first().map(String::as_str), Some("ls" | "sessions")) {
        let wm = WindowManager::new_headless(24, 80);
        let daemons = bilterm::daemon::list_active_daemon_sessions();
        let saved = wm.list_sessions();
        println!("Active Background Daemons ({}):", daemons.len());
        if daemons.is_empty() {
            println!("  (none)");
        } else {
            for (name, sock) in &daemons {
                println!("  * {name} [LIVE DAEMON] ({})", sock.display());
            }
        }
        println!("Saved Workspace Sessions ({}):", saved.len());
        if saved.is_empty() {
            println!("  (none)");
        } else {
            for s in &saved {
                let status = if wm.has_detached_session(s) {
                    "[DETACHED]"
                } else {
                    "[SAVED]"
                };
                println!("  * {s} {status}");
            }
        }
        return Ok(());
    }
    // `bilterm --daemon-name X pane ...`: global client options may precede the subcommand; an
    // unsupported leading option must never silently launch the GUI/TUI.
    if let Err(msg) = bilterm::cli::leading_opts::normalize_leading_options(&mut args) {
        eprintln!("{msg}");
        std::process::exit(2);
    }
    // `bilterm attach <host|socket> [--ro]` / `attach-host`: TUI client of a session host's attach
    // socket (T-A7). Plain `bilterm attach [SESSION]` keeps its layout re-attach meaning below.
    if bilterm::attach::client::is_host_attach(&args)
        || (args.first().map(String::as_str) == Some("attach")
            && bilterm::daemon::supervisor::resolve_runtime_dir()
                .is_ok_and(|d| bilterm::attach::client::is_host_attach_in(&args, &d)))
    {
        std::process::exit(bilterm::attach::client::run_cli(&args[1..]).await);
    }
    // Client commands may target one named daemon (`--daemon-name NAME` / `BILTERM_DAEMON`).
    let is_client_cmd = args.first().is_some_and(|a| a == "ctl" || a == "daemon")
        || bilterm::cli::is_cli_command(args.first().map(String::as_str));
    let daemon_target = if is_client_cmd {
        let env_name = std::env::var(bilterm::cli::daemon_cmd::DAEMON_NAME_ENV).ok();
        match bilterm::cli::daemon_cmd::take_daemon_target(&mut args, env_name.as_deref()) {
            Ok(t) => t,
            Err(msg) => {
                eprintln!("bilterm: {msg}");
                std::process::exit(2);
            }
        }
    } else {
        None
    };
    // `Some(endpoint)` when a named daemon is targeted; exits when that daemon is not running.
    let target_endpoint = || -> Option<String> {
        let name = daemon_target.as_deref()?;
        let resolved = bilterm::daemon::supervisor::resolve_runtime_dir()
            .map_err(|e| format!("runtime directory error: {e}"))
            .and_then(|dir| bilterm::cli::daemon_cmd::resolve_daemon_endpoint(&dir, name));
        match resolved {
            Ok(ep) => Some(ep),
            Err(msg) => {
                eprintln!("bilterm: {msg}");
                std::process::exit(1);
            }
        }
    };
    // Where `bilterm daemon` keeps hosts (honors BILTERM_RUNTIME_DIR): `ctl`/agent/pane/... prefer a running `main` there.
    let daemon_runtime = || bilterm::daemon::supervisor::resolve_runtime_dir().ok();
    if args.first().map(String::as_str) == Some("daemon") {
        let cmd = match bilterm::cli::daemon_cmd::parse_daemon_args(&args[1..], daemon_target.as_deref()) {
            Ok(c) => c,
            Err(msg) => {
                eprintln!("{msg}");
                std::process::exit(2);
            }
        };
        let runtime_dir = bilterm::daemon::supervisor::resolve_runtime_dir()?;
        let (text, code) = bilterm::cli::daemon_cmd::run(&cmd, &runtime_dir);
        if code == 0 || text.starts_with("daemon ") || text.starts_with('{') {
            println!("{text}");
        } else {
            eprintln!("{text}");
        }
        std::process::exit(code);
    }
    if bilterm::cli::is_cli_command(args.first().map(String::as_str)) {
        if let Err(msg) = bilterm::cli::wall_cmd::with_stdin(&mut args, &mut std::io::stdin().lock()) {
            eprintln!("{msg}");
            std::process::exit(2);
        }
        let cli_env = bilterm::cli::CliEnv::from_process();
        if bilterm::cli::is_dispatch_watch(&args) {
            let runtime = bilterm::secure_fs::private_runtime_dir().ok();
            if target_endpoint().is_none()
                && let Some(msg) = bilterm::cli::stale_env_socket(&cli_env)
            {
                eprintln!("{msg}");
                std::process::exit(1);
            }
            let endpoint = target_endpoint()
                .or_else(|| bilterm::cli::resolve_endpoint_prefer_main(&cli_env, runtime.as_deref(), daemon_runtime().as_deref()))
                .or_else(|| default_socket_path().ok().map(|p| format!("unix:{}", p.display())))
                .unwrap_or_else(|| DEFAULT_TCP_LISTEN.to_string());
            let code = bilterm::cli::dispatch_watch::run_watch_async(
                &args[2..],
                &cli_env,
                &endpoint,
                token.as_deref(),
            )
            .await;
            std::process::exit(code);
        }
        let call = match bilterm::cli::parse(&args, &cli_env) {
            Ok(c) => c,
            Err(msg) => {
                eprintln!("{msg}");
                std::process::exit(2);
            }
        };
        let runtime = bilterm::secure_fs::private_runtime_dir().ok();
        if target_endpoint().is_none()
            && let Some(msg) = bilterm::cli::stale_env_socket(&cli_env)
        {
            eprintln!("{msg}");
            std::process::exit(1);
        }
        let endpoint = target_endpoint()
            .or_else(|| bilterm::cli::resolve_endpoint_prefer_main(&cli_env, runtime.as_deref(), daemon_runtime().as_deref()))
            .or_else(|| default_socket_path().ok().map(|p| format!("unix:{}", p.display())))
            .unwrap_or_else(|| DEFAULT_TCP_LISTEN.to_string());
        match bilterm::cli::run_call(&call, &endpoint, token.as_deref()).await {
            Ok(resp) => {
                println!("{resp}");
                return Ok(());
            }
            Err(e) => {
                eprintln!("bilterm: cannot reach a running bilterm instance at {endpoint}: {e}");
                std::process::exit(1);
            }
        }
    }
    if args.first().map(String::as_str) == Some("ctl") {
        let mut rest = args[1..].to_vec();
        let mut ctl_token_path = None;
        if let Some(pos) = rest
            .iter()
            .position(|a| a == "--token-file" || a == "-t")
            && pos + 1 < rest.len()
        {
            ctl_token_path = Some(rest[pos + 1].clone());
            rest.remove(pos + 1);
            rest.remove(pos);
        }
        let ctl_token = if let Some(p) = ctl_token_path {
            Some(load_token_file(Path::new(&p))?)
        } else if let Ok(env_path) = std::env::var("BILTERM_TOKEN_FILE") {
            Some(load_token_file(Path::new(&env_path))?)
        } else {
            None
        };

        let on = match bilterm::cli::on_flag::take_on(&mut rest) {
            Ok(on) => on,
            Err(msg) => {
                eprintln!("bilterm: {msg}");
                std::process::exit(2);
            }
        };
        let ctl_env = bilterm::cli::CliEnv::from_process();
        let ctl_runtime = bilterm::secure_fs::private_runtime_dir().ok();
        // An explicit endpoint as the first argument overrides the environment entirely.
        if target_endpoint().is_none()
            && !rest.first().is_some_and(|f| f.contains(':'))
            && let Some(msg) = bilterm::cli::stale_env_socket(&ctl_env)
        {
            eprintln!("{msg}");
            std::process::exit(1);
        }
        let default_ep = target_endpoint()
            .or_else(|| bilterm::cli::resolve_endpoint_prefer_main(&ctl_env, ctl_runtime.as_deref(), daemon_runtime().as_deref()))
            .or_else(|| default_socket_path().ok().map(|p| format!("unix:{}", p.display())))
            .unwrap_or_else(|| DEFAULT_TCP_LISTEN.to_string());

        let (endpoint, method, mut params) = bilterm::api::parse_ctl_args(&rest, &default_ep);
        if let Some(on) = on
            && let Err(msg) = bilterm::cli::on_flag::inject_on(&mut params, &on)
        {
            eprintln!("bilterm: {msg}");
            std::process::exit(2);
        }
        let resp = match send_rpc_request_with_token(&endpoint, &method, params.clone(), ctl_token.as_deref()).await {
            Ok(r) => r,
            // A named target is never auto-started or swapped for the default daemon.
            Err(_) if endpoint.starts_with("unix:") && daemon_target.is_none() => {
                use bilterm::daemon::supervisor::{ensure_started, DaemonStartResult};
                // Nothing answered: start the default daemon and, when no endpoint was given,
                // talk to the socket it actually listens on.
                let mut retry_ep = endpoint.clone();
                if let Ok(runtime_dir) = bilterm::secure_fs::private_runtime_dir()
                    && let Ok(DaemonStartResult::Started { socket_path, .. } | DaemonStartResult::AlreadyRunning { socket_path, .. }) =
                        ensure_started(&runtime_dir, "default")
                    && endpoint == default_ep
                {
                    retry_ep = format!("unix:{}", socket_path.display());
                }
                send_rpc_request_with_token(&retry_ep, &method, params, ctl_token.as_deref()).await?
            }
            Err(e) => return Err(e.into()),
        };
        println!("{resp}");
        return Ok(());
    }
    if args.first().map(String::as_str) == Some("plot") {
        use bilterm::pane::{CanvasRenderBackend, CompositePane};
        use bilterm::ui::pixel_canvas::PixelCanvasBuffer;

        let kind = args
            .get(1)
            .filter(|s| !s.starts_with('-'))
            .map(String::as_str)
            .unwrap_or("line");
        let csv = args
            .get(2)
            .filter(|s| !s.starts_with('-'))
            .map(String::as_str)
            .unwrap_or("12,28,19,45,38,64,52,84");
        let mut pane = CompositePane::new_headless(1, 24, 80);
        if kind == "hires" || kind == "demo" {
            let _ = pane.execute_canvas_command("hires");
        } else {
            let _ = pane.execute_canvas_command(&format!("plot {kind} {csv}"));
        }
        let cfg = BiltermConfig::default();
        if let Some(out_path) = switch_value(&args, &["-o", "--output"]) {
            let msg = pane
                .execute_canvas_command(&format!("export {out_path}"))
                .map_err(|e| color_eyre::eyre::eyre!(e))?;
            println!("{msg}");
            return Ok(());
        }
        let req_backend = switch_value(&args, &["-b", "--backend"])
            .and_then(CanvasRenderBackend::from_name)
            .unwrap_or(CanvasRenderBackend::Auto)
            .resolve_auto();
        let in_tmux = std::env::var("TMUX").is_ok_and(|v| !v.is_empty());
        let buf = PixelCanvasBuffer::render_pane_scene(&pane, &cfg, 60, 16, 4, 8);
        match req_backend {
            CanvasRenderBackend::Kitty => print!("{}", buf.encode_kitty_apc(60, 16, in_tmux)),
            CanvasRenderBackend::Sixel => print!("{}", buf.encode_sixel_dcs(in_tmux)),
            CanvasRenderBackend::ITerm2 => {
                print!("{}", buf.encode_iterm2_osc1337(60, 16, in_tmux))
            }
            _ => {
                print!("\x1b]1337;Canvas=plot {kind} {csv}\x07");
                println!(
                    "bilterm plot ({kind}, backend={req_backend:?}, {}x{} px)",
                    buf.width, buf.height
                );
            }
        }
        return Ok(());
    }
    if has_switch(&args, &["-m", "--mcp"]) {
        let mut plane = AutomationControlPlane::new_headless(24, 80);
        if let Some(sess_name) = switch_value(&args, &["-s", "--session"]) {
            let _ = plane.wm.restore_session(sess_name);
        }
        if let Some(snap_dir) = switch_value(&args, &["-S", "--snapshot-dir"]) {
            plane = plane.with_snapshot_dir(PathBuf::from(snap_dir));
        }
        run_mcp_stdio_server_with_plane(plane).await?;
        return Ok(());
    }
    let pb_arg = switch_value(&args, &["-p", "--playbook"]).or_else(|| {
        (args.first().map(String::as_str) == Some("run"))
            .then(|| args.get(1).map(String::as_str))
            .flatten()
    });
    if let Some(pb_path) = pb_arg {
        let raw_toml = std::fs::read_to_string(pb_path)?;
        let pb = Playbook::from_toml_str(&raw_toml)?;
        let mut plane = AutomationControlPlane::new_headless(24, 80);
        let report = plane
            .run_playbook(&pb)
            .map_err(|e| color_eyre::eyre::eyre!(e))?;
        println!(
            "{{\"playbook\":{:?},\"passed\":{},\"steps_completed\":{}}}",
            report.name, report.passed, report.steps_completed
        );
        return Ok(());
    }
    if has_switch(&args, &["--host-ptys"]) && !has_switch(&args, &["-d", "--headless", "--daemon"]) {
        return Err(bilterm::error::BiltermError::Config("--host-ptys requires --headless/--daemon".into()).into());
    }
    if has_switch(&args, &["--attach"]) && !has_switch(&args, &["--host-ptys"]) {
        return Err(bilterm::error::BiltermError::Config("--attach requires --host-ptys (with --headless)".into()).into());
    }
    let session_owner = bilterm::daemon::session_registry::parse_session_owner_cli(
        &args,
        has_switch(&args, &["-d", "--headless", "--daemon"]),
    )
    .map_err(bilterm::error::BiltermError::Config)?;
    if has_switch(&args, &["-d", "--headless", "--daemon"]) {
        let listen = switch_value(&args, &["-l", "--listen"]);
        let allow_remote = has_switch(&args, &["-r", "--allow-remote"]);
        let daemon_name = switch_value(&args, &["--name", "-s", "--session"]).unwrap_or("default");
        bilterm::secure_fs::validate_safe_name(daemon_name)
            .map_err(|e| bilterm::error::BiltermError::Config(format!("invalid daemon name '{daemon_name}': {e}")))?;
        let runtime_dir = bilterm::daemon::supervisor::resolve_runtime_dir()?;
        if has_switch(&args, &["--host-ptys"]) {
            // A session host's stderr is its log file (`<runtime>/logs/host-<name>.log`, owned by the
            // supervisor); `RUST_LOG` picks the verbosity.
            let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("bilterm=info"));
            let _ = tracing_subscriber::fmt().with_writer(std::io::stderr).with_ansi(false).with_env_filter(filter).try_init();
            eprintln!("bilterm: host '{daemon_name}' v{} starting (pid {})", env!("BILTERM_VERSION"), std::process::id());
        }
        // Without `-l`, `default` keeps the legacy socket and every other name gets its own.
        let default_unix =
            bilterm::daemon::process::default_listen_socket_in(&runtime_dir, daemon_name, default_socket_path().ok());
        let cfg = validate_listen_config(listen, allow_remote, token, default_unix)?;
        let sock_path = match &cfg.endpoint {
            ListenEndpoint::Unix(p) => p.clone(),
            _ => bilterm::daemon::process::session_daemon_socket_path_in(&runtime_dir, daemon_name)?,
        };
        // The first shells are spawned by takeover or `new_host`, before the listener serves.
        // Announce the stable socket first so they inherit `BILTERM_SOCKET`.
        #[cfg(unix)]
        if has_switch(&args, &["--host-ptys"])
            && let ListenEndpoint::Unix(p) = &cfg.endpoint
        {
            let _ = bilterm::daemon::host_adopt::announce_before_panes(&runtime_dir, daemon_name, p);
        }
        // Live restart (`--takeover`, unix): receive the old host's sessions BEFORE taking the lock.
        #[cfg(unix)]
        let mut takeover_wm = if has_switch(&args, &["--takeover"]) {
            if !has_switch(&args, &["--host-ptys"]) {
                return Err(bilterm::error::BiltermError::Config("--takeover requires --host-ptys".into()).into());
            }
            Some(takeover_receive(&runtime_dir, daemon_name)?)
        } else {
            None
        };
        let _daemon_lock = {
            let mut waited = 0u32;
            loop {
                let attempt = bilterm::daemon::supervisor::acquire_lock(&runtime_dir, daemon_name, sock_path.clone());
                let taking_over = has_switch(&args, &["--takeover"]);
                match attempt {
                    Ok(bilterm::daemon::supervisor::DaemonLockResult::Acquired(l)) => break l,
                    // A taking-over host waits for the retiring old host to release the lock (the
                    // old one holds it, with an emptied record, while it exits).
                    Ok(bilterm::daemon::supervisor::DaemonLockResult::AlreadyHeld(_)) | Err(_) if taking_over && waited < 600 => {
                        waited += 1;
                        std::thread::sleep(std::time::Duration::from_millis(50));
                    }
                    Ok(bilterm::daemon::supervisor::DaemonLockResult::AlreadyHeld(r)) => {
                        eprintln!("bilterm: daemon '{daemon_name}' already running (PID {})", r.pid);
                        return Ok(());
                    }
                    Err(e) => return Err(e.into()),
                }
            }
        };
        // Opt-in session host (P1): the daemon owns real PTYs. Default off = unchanged model-only daemon.
        let mut plane = if has_switch(&args, &["--host-ptys"]) {
            #[cfg(unix)]
            let wm = match takeover_wm.take() {
                Some(wm) => wm,
                None => bilterm::wm::WindowManager::new_host(24, 80)?,
            };
            #[cfg(not(unix))]
            let wm = bilterm::wm::WindowManager::new_host(24, 80)?;
            let state_path = bilterm::daemon::host::host_state_path_in(&runtime_dir, daemon_name)
                .map_err(bilterm::error::BiltermError::Config)?;
            // We hold the daemon lock, so any state file already here is a previous crash's leftover.
            bilterm::daemon::host::remove_host_state(&state_path);
            let mut wm = wm;
            // The host is the one place that owns the workspace: it loads the user's config.
            let (host_cfg, cfg_err) =
                bilterm::wm::host_parity::load_host_config(switch_value(&args, &["-c", "--config"]).map(PathBuf::from));
            if let Some(e) = cfg_err {
                eprintln!("bilterm: {e}");
            }
            #[cfg(unix)]
            let took_over = has_switch(&args, &["--takeover"]);
            #[cfg(not(unix))]
            let took_over = false;
            wm.apply_host_config_with(host_cfg, took_over);
            for w in wm.start_autoconnect_links() {
                eprintln!("bilterm: hosts autoconnect: {w}");
            }
            // Crash recovery (thin-client PR 8): a leftover journal means the previous host died.
            // A live takeover already carries the sessions, so it never restores.
            let state_dir = bilterm::wm::host_journal::HostJournalStore::durable_state_root().unwrap_or_else(|_| runtime_dir.clone());
            let mut journal = bilterm::wm::host_journal::HostJournalStore::open_durable(&state_dir, &runtime_dir, daemon_name).ok();
            let mut recovered = false;
            // A live restart moves running sessions only: the ones still waiting come from the file.
            if took_over && let Some(Ok((j, _))) = journal.as_ref().map(|j| j.load()) {
                wm.restore_adopt_pending(j.others);
            }
            if let Some(j) = journal.as_mut() {
                if took_over {
                    j.discard();
                } else if let Some(note) = j.recover(&mut wm).notice() {
                    eprintln!("bilterm: {note}");
                    wm.set_host_notice(note);
                    recovered = true;
                }
            }
            // Thin-client PR 7: hand shells the constant stable socket and let `main` adopt the
            // `kept-*` keepers an in-process quit left behind (same PIDs, nothing signalled).
            #[cfg(unix)]
            {
                let unix_sock = matches!(cfg.endpoint, ListenEndpoint::Unix(_)).then_some(sock_path.as_path());
                if let Some(note) = bilterm::daemon::host_adopt::host_started(&mut wm, &runtime_dir, daemon_name, unix_sock, !recovered, took_over) {
                    eprintln!("bilterm: {note}");
                    wm.set_host_notice(note);
                }
            }
            let mut p = AutomationControlPlane::new(wm, ratatui::layout::Rect::new(0, 0, 80, 24))
                .with_host_state_file(daemon_name, state_path);
            if let Some(j) = journal {
                p = p.with_host_journal(j);
            }
            #[cfg(unix)]
            let p = p.with_transfer_listener(&runtime_dir, daemon_name);
            p
        } else {
            // Model-only daemon: panes have no shell, so command-sending RPCs say so (never silent).
            AutomationControlPlane::new_headless(24, 80).with_no_pty_daemon(daemon_name)
        };
        if let Some(sess_name) = switch_value(&args, &["-s", "--session"]) {
            let _ = plane.wm.restore_session(sess_name);
        }
        if let Some(snap_dir) = switch_value(&args, &["-S", "--snapshot-dir"]) {
            plane = plane.with_snapshot_dir(PathBuf::from(snap_dir));
        }
        let endpoint_display = match &cfg.endpoint {
            ListenEndpoint::Unix(p) => format!("unix:{}", p.display()),
            ListenEndpoint::Tcp(addr) => addr.to_string(),
        };
        eprintln!("bilterm: JSON-RPC listening on {endpoint_display}");
        let http = match switch_value(&args, &["--http"]) {
            Some(addr_str) => {
                let addr = validate_http_bind(addr_str)?;
                let tok = generate_http_token()?;
                let tok_path = write_http_token_file(&tok)?;
                let listener = tokio::net::TcpListener::bind(addr).await?;
                eprintln!(
                    "bilterm: HTTP+SSE listening on http://{} (bearer token file: {})",
                    listener.local_addr()?,
                    tok_path.display()
                );
                let mut web = bilterm::api::WebServeOptions::default();
                if let Some(dir) = switch_value(&args, &["--web-dir"]) {
                    let root = bilterm::api::static_serve::StaticRoot::new(std::path::Path::new(dir))
                        .map_err(bilterm::error::BiltermError::Config)?;
                    eprintln!("bilterm: serving web UI from {}", root.path().display());
                    web.static_root = Some(root);
                }
                if let Some(origin) = switch_value(&args, &["--cors-origin"]) {
                    let o = bilterm::api::static_serve::validate_cors_origin(origin)
                        .map_err(bilterm::error::BiltermError::Config)?;
                    web.cors_origin = Some(o);
                }
                Some(HttpListen { listener, token: tok.into(), web })
            }
            None => None,
        };
        let (owner_session, owner_gen) = session_owner.map_or((None, None), |(s, g)| (Some(s), g));
        let _registration = bilterm::daemon::supervisor::register_current_daemon_owned(
            &runtime_dir,
            daemon_name,
            sock_path,
            plane.wm.list_sessions().len(),
            plane.wm.panes().len(),
            plane.wm.is_host(),
            owner_session,
            owner_gen,
        )?;
        // Main-loop heartbeat: the event loop bumps `heartbeat` lock-free; this thread flushes that
        // exact timestamp (plus RSS) without synthesizing beats when the main loop is stalled.
        let heartbeat = bilterm::daemon::heartbeat::LoopHeartbeat::new();
        {
            let (dir, name, hb, my_pid) = (runtime_dir.clone(), daemon_name.to_string(), heartbeat.clone(), std::process::id());
            let _ = std::thread::Builder::new().name("daemon-heartbeat".into()).spawn(move || loop {
                let rss = bilterm::daemon::rss::current_rss_bytes();
                let _ = bilterm::daemon::registry::DaemonRegistry::update_runtime_stats_for_pid(&dir, &name, my_pid, rss, hb.last_beat_ms());
                std::thread::sleep(bilterm::daemon::heartbeat::HEARTBEAT_FLUSH_INTERVAL);
            });
        }
        let attach = if has_switch(&args, &["--attach"]) {
            Some(bilterm::attach::host::start_attach(&runtime_dir, daemon_name, &mut plane)?)
        } else {
            None
        };
        if let Some(a) = &attach {
            eprintln!("bilterm: attach listening on unix:{}", a.socket_path.display());
        }
        run_headless_server_with_http_and_heartbeat(cfg, plane, http, Some(heartbeat)).await?;
        if let Some(a) = attach {
            a.stop().await;
        }
        return Ok(());
    }
    if let Some(shell) = switch_value(&args, &["-C", "--completions"]) {
        match shell {
            "bash" => println!(
                "complete -W \"--fresh ctl daemon agent pane workspace coords find say agents-md --install ls plot --name --daemon-name --on -G --gui --tui -m --mcp -d --headless --daemon -l --listen --http --web-dir --cors-origin -r --allow-remote -t --token-file -S --snapshot-dir -p --playbook -h --help -v -V --version -g --gui-dump -C --completions -M --man --desktop-file -s --session -c --config\" bilterm"
            ),
            "zsh" => println!(
                "#compdef bilterm\n_arguments '1:command:(ctl daemon agent pane workspace coords find say agents-md ls plot)' '--install[With agents-md: add the guide block to a file]:file:_files' '(-G --gui)'{{-G,--gui}}'[Launch standalone native GUI window]' '(-m --mcp)'{{-m,--mcp}}'[Run MCP server]' '(-d --headless --daemon)'{{-d,--headless,--daemon}}'[Headless daemon]' '(-l --listen)'{{-l,--listen}}'[Listen address]:addr:' '--name[Daemon name (with --headless)]:name:' '--daemon-name[Target named daemon (ctl/agent/pane/workspace/coords/daemon)]:name:' '--on[Run on a linked host or @tag (ctl/agent/pane/say)]:host:' '--web-dir[Serve SPA from dir (with --http)]:dir:_files -/' '--cors-origin[Allowed CORS origin (with --http)]:origin:' '(-r --allow-remote)'{{-r,--allow-remote}}'[Allow remote TCP]' '(-t --token-file)'{{-t,--token-file}}'[Bearer token file]:file:_files' '(-S --snapshot-dir)'{{-S,--snapshot-dir}}'[Snapshot directory]:dir:_files -/' '(-p --playbook)'{{-p,--playbook}}'[Run TOML playbook]:file:_files' '(-h --help)'{{-h,--help}}'[Print help]' '(-v -V --version)'{{-v,-V,--version}}'[Print version]' '(-g --gui-dump)'{{-g,--gui-dump}}'[Dump GPU PPM]:file:_files' '(-C --completions)'{{-C,--completions}}'[Shell completions]:shell:(bash zsh fish)' '(-M --man)'{{-M,--man}}'[Print manpage]' '--desktop-file[Print .desktop launcher entry]' '(-s --session)'{{-s,--session}}'[History session name]:name:' '(-c --config)'{{-c,--config}}'[Config TOML file]:file:_files'"
            ),
            "fish" => println!(
                "complete -c bilterm -n __fish_use_subcommand -a agents-md -d 'Print the control guide for AI agents'\ncomplete -c bilterm -n '__fish_seen_subcommand_from agents-md' -l install -r -d 'Add the guide block to a file (default AGENTS.md)'\ncomplete -c bilterm -s G -l gui -d 'Launch standalone native GUI window'\ncomplete -c bilterm -s m -l mcp -d 'Run MCP server'\ncomplete -c bilterm -s d -l headless -d 'Headless daemon'\ncomplete -c bilterm -s l -l listen -r -d 'Listen address'\ncomplete -c bilterm -l name -r -d 'Daemon name (with --headless)'\ncomplete -c bilterm -l daemon-name -r -d 'Target named daemon (client commands)'\ncomplete -c bilterm -l on -r -d 'Run on a linked host or @tag (ctl/agent/pane/say)'\ncomplete -c bilterm -l web-dir -r -d 'Serve SPA from dir (with --http)'\ncomplete -c bilterm -l cors-origin -r -d 'Allowed CORS origin (with --http)'\ncomplete -c bilterm -s r -l allow-remote -d 'Allow remote TCP'\ncomplete -c bilterm -s t -l token-file -r -d 'Bearer token file'\ncomplete -c bilterm -s S -l snapshot-dir -r -d 'Snapshot directory'\ncomplete -c bilterm -s p -l playbook -r -d 'Run TOML playbook'\ncomplete -c bilterm -s h -l help -d 'Print help'\ncomplete -c bilterm -s v -s V -l version -d 'Print version'\ncomplete -c bilterm -s g -l gui-dump -r -d 'Dump GPU PPM'\ncomplete -c bilterm -s C -l completions -x -a 'bash zsh fish' -d 'Shell completions'\ncomplete -c bilterm -s M -l man -d 'Print manpage'\ncomplete -c bilterm -l desktop-file -d 'Print .desktop launcher entry'\ncomplete -c bilterm -s s -l session -r -d 'History session name'\ncomplete -c bilterm -s c -l config -r -d 'Config TOML file'"
            ),
            _ => eprintln!("Supported shells: bash, zsh, fish"),
        }
        return Ok(());
    }
    if has_switch(&args, &["-M", "--man"]) {
        print!("{}", include_str!("../docs/bilterm.1"));
        return Ok(());
    }
    if has_switch(&args, &["--desktop-file"]) {
        let exe = std::env::current_exe()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| "bilterm".to_string());
        print!("{}", bilterm::launcher::desktop_entry_contents(&exe, "bilterm"));
        return Ok(());
    }
    if let Some(out_path) = switch_value(&args, &["-g", "--gui-dump"]) {
        let wm = WindowManager::new_headless(24, 80);
        let mut renderer = GuiWorkspaceRenderer::default();
        let mut surface = GuiFrameSurface::new(8, 16);
        renderer.render_workspace(&wm, Rect::new(0, 0, 80, 24), &mut surface);
        std::fs::write(out_path, surface.export_ppm())?;
        return Ok(());
    }

    // A thin-client command line that can never run fails here, before the GUI default or a
    // terminal relaunch could swallow it (piped stdout on macOS used to open a GUI that never exited).
    if let Some(e) = bilterm::thin::usage_error(&args) {
        eprintln!("bilterm: {e}");
        std::process::exit(bilterm::attach::client::EXIT_USAGE);
    }
    let _ = bilterm::launcher::normalize_desktop_working_dir();
    // A bare `bilterm` started by the desktop (app launcher, Win+R) opens the GUI; `--tui` / BILTERM_GUI=0 opt out.
    let thin_gui_flag = has_switch(&args, &[bilterm::thin::THIN_GUI_SWITCH]);
    let gui_mode = thin_gui_flag
        || has_switch(&args, &["-G", "--gui"])
        || std::env::var("BILTERM_GUI").as_deref() == Ok("1")
        || bilterm::launcher::should_default_to_gui(bilterm::launcher::LaunchContext::detect(&args));
    // GUI thin client (PR 11; windows on Linux/X11 and macOS): `--thin-gui`, or `gui_ui_mode = "thin"`
    // on a bare GUI launch; `--in-process` opts out. Opt-in until the soak (plan step 11g). No terminal needed.
    #[cfg(unix)]
    if gui_mode && bilterm::thin::gui_selected(&args) {
        let code = bilterm::thin::gui::run(&args).await;
        if code != 0 && !thin_gui_flag {
            eprintln!("bilterm: the thin GUI was selected by gui_ui_mode = \"thin\" in config.toml; start `bilterm -G --in-process` (or set gui_ui_mode = \"in-process\") for the in-process GUI");
        }
        std::process::exit(code);
    }
    // `--remote` / `--socket` / `--thin` are terminal-client commands: without a terminal they fail (usage / config
    // errors, "needs an interactive terminal") instead of being handed to a new terminal window (macOS: Terminal.app).
    if !gui_mode && !bilterm::thin::wants_terminal_client(&args) && bilterm::launcher::ensure_terminal_or_relaunch(&args)? {
        return Ok(());
    }

    let guard = TerminalRestoreGuard::new();
    guard.install_panic_hook()?;

    let log_dir = bilterm::launcher::resolve_log_directory();
    let file_appender = tracing_appender::rolling::never(log_dir, "bilterm.log");
    let (non_blocking, _log_guard) = tracing_appender::non_blocking(file_appender);
    let _ = tracing_subscriber::fmt()
        .with_writer(non_blocking)
        .with_ansi(false)
        .try_init();

    // Thin client (Unix default for a bare launch, `--tui` included, so also the GUI-fail relaunch; `--thin` / `ui_mode`; `--in-process` opts out): attach to the per-user host instead of owning terminals.
    if !gui_mode && bilterm::thin::selected(&args) {
        let code = bilterm::thin::run(&args).await;
        drop(guard);
        std::process::exit(code);
    }

    let (cols, rows) = if gui_mode {
        (100, 32)
    } else {
        terminal::size().unwrap_or((80, 24))
    };
    // Announce the live RPC socket first so the initial shell receives BILTERM_SOCKET.
    let _ = bilterm::api::live::LiveRpc::announce();
    let mut app = App::spawn_default(rows, cols)?;
    let mut cfg = BiltermConfig::default();
    let mut cfg_error = None;
    let custom_cfg_path = switch_value(&args, &["-c", "--config"]).map(PathBuf::from);
    if let Some(path) = &custom_cfg_path {
        bilterm::config::protected::note_config_path(path);
    }
    if let Some(cfg_path) = custom_cfg_path.or_else(BiltermConfig::default_path) {
        match BiltermConfig::load(&cfg_path) {
            Ok(Some(loaded)) => cfg = loaded,
            Ok(None) => cfg = BiltermConfig::fresh_install(),
            Err(msg) => {
                tracing::warn!("{msg}; using built-in defaults");
                cfg_error = Some(format!("config error: {msg} (using defaults)"));
            }
        }
    }
    let key_env = bilterm::input::keyenv::KeyEnv::new(
        bilterm::input::keyenv::HostOs::detect(),
        if gui_mode { bilterm::input::keyenv::Surface::Gui } else { bilterm::input::keyenv::Surface::Tui },
    );
    if let Some(err) = bilterm::input::keyconflict::enforce_load_policy(&mut cfg, &key_env) {
        cfg_error = Some(err);
    }
    let new_subcmd = matches!(args.first().map(String::as_str), Some("new" | "new-session"));
    let blank_subcmd = matches!(
        args.first().map(String::as_str),
        Some("blank" | "blank-session" | "clean")
    );
    let new_session_flag = new_subcmd || has_switch(&args, &["-n", "--new", "--new-session"]);
    let blank_session_flag =
        blank_subcmd || has_switch(&args, &["-B", "--blank", "--blank-session", "--clean"]);
    let cli_new_session_name: Option<String> = if new_subcmd || blank_subcmd {
        args.get(1)
            .filter(|s| !s.starts_with('-'))
            .cloned()
    } else {
        switch_value(
            &args,
            &[
                "-n",
                "--new",
                "--new-session",
                "-B",
                "--blank",
                "--blank-session",
                "--clean",
            ],
        )
        .filter(|s| !s.starts_with('-'))
        .map(str::to_string)
    }
    .or_else(|| {
        switch_value(&args, &["-s", "--session"])
            .filter(|_| new_session_flag || blank_session_flag)
            .map(str::to_string)
    });
    let attach_subcmd = matches!(args.first().map(String::as_str), Some("attach" | "a" | "resume"));
    let attach_flag = has_switch(&args, &["-a", "--attach"]);
    let explicit_attach_session = if attach_subcmd {
        args.get(1)
            .filter(|s| !s.starts_with('-'))
            .map(String::as_str)
    } else {
        switch_value(&args, &["-a", "--attach"]).filter(|s| !s.starts_with('-'))
    };
    let explicit_profile = switch_value(&args, &["-P", "--profile"]);
    if let Some(prof) = explicit_profile {
        cfg.default_layout_profile = prof.to_string();
        cfg.active_layout_profile = prof.to_string();
    }
    if let Some(name) = switch_value(&args, &["-s", "--session"]).or(explicit_attach_session) {
        cfg.history_session = name.to_string();
        if explicit_profile.is_none() {
            cfg.active_layout_profile = name.to_string();
        }
    }
    if let Some(theme_str) = switch_value(&args, &["-T", "--theme"])
        && let Some(preset) = bilterm::ui::theme::ThemePreset::from_name(theme_str)
    {
        cfg.theme = preset;
    }
    if let Some(font_file) = switch_value(&args, &["--font-file", "--gui-font-file"]) {
        cfg.font_files.push(font_file.to_string());
        if let Ok(fam) = bilterm::pane::typography::register_custom_font_file(Path::new(font_file)) {
            cfg.font_family = fam;
        }
    }
    if let Some(font_fam) = switch_value(&args, &["-F", "--font", "--gui-font"]) {
        let resolved = bilterm::pane::FontFamilyPreset::from_name(font_fam)
            .map(|p| p.display_name().to_string())
            .unwrap_or_else(|| font_fam.to_string());
        cfg.font_family = resolved;
    }
    if let Some(pt_str) = switch_value(&args, &["--font-size", "--gui-font-size"])
        && let Ok(pt) = pt_str.trim_end_matches("pt").parse::<u16>()
    {
        cfg.font_size_pt = pt.clamp(6, 72);
    }
    if has_switch(&args, &["--snazzy"]) {
        cfg.snazzy_mode = true;
    }
    if has_switch(&args, &["--glass", "--gui-glass"]) {
        cfg.glass_mode = true;
        cfg.snazzy_mode = true;
    }
    if has_switch(&args, &["--modern", "--non-retro"]) {
        cfg.modern_mode = true;
    }
    if has_switch(&args, &["--minimal"]) {
        cfg.modern_mode = true;
        if cfg.appearance.profile.is_none() {
            cfg.appearance.profile = Some(bilterm::ui::design::AppearanceProfile::Obsidian);
        }
        cfg.appearance.display_mode = bilterm::ui::design::DisplayMode::Focus;
        cfg.appearance.border = bilterm::ui::design::BorderWeight::Hairline;
        cfg.appearance.title = Some(bilterm::ui::design::TitlePolicy::None);
        cfg.appearance.focus_ring = false;
        cfg.show_top_menubar = false;
        cfg.show_dos_fkey_bar = false;
        cfg.drop_shadows = false;
        cfg.crt_scanlines = false;
        cfg.window_outline = bilterm::ui::chrome::OutlineStyle::Rounded;
        cfg.window_outline_bold = false;
    }
    if has_switch(&args, &["--liquid-glass", "--liquid"]) {
        cfg.modern_mode = true;
        cfg.glass_mode = true;
        cfg.liquid_glass = true;
    }
    bilterm::ui::design::tron::apply_cli_tron_switch(&mut cfg, &args);
    if has_switch(&args, &["--drawer-push"]) {
        cfg.drawer.layout = bilterm::wm::DrawerLayoutMode::Push;
    }
    if let Some(fk_str) = switch_value(&args, &["--raw-fkeys"])
        && let Some(fk_mode) = bilterm::ui::RawFkeyMode::from_name(fk_str)
    {
        cfg.raw_fkeys = fk_mode;
    }
    let session_to_restore = cfg.history_session.clone();
    app.wm.apply_config(cfg);
    app.wm.apply_default_layout_mode();
    app.wm.apply_startup_ui_defaults();
    // Auto-reattach: terminals kept running by the last quit come back instead of a fresh workspace.
    let explicit_fresh = has_switch(&args, &["--fresh"]) || blank_session_flag || new_session_flag || attach_subcmd || attach_flag;
    let reattach = if explicit_fresh || !app.wm.config().auto_reattach {
        bilterm::daemon::auto_reattach::StartupReattach { reattached: false, message: None }
    } else {
        bilterm::daemon::auto_reattach::reattach_at_startup(&mut app.wm)
    };
    let (reattached, reattach_msg) = (reattach.reattached, reattach.message);
    if let Some(msg) = reattach_msg {
        app.wm.active_pane_mut().set_status_message(Some(msg));
    }
    let mut restored_saved = false;
    if reattached {
        // The kept host's terminals are already live: nothing to restore. Armed at once so that if
        // the UI then fails to start, they are handed to a new keeper instead of being hung up.
        app.wm.keep_sessions_on_exit(true);
    } else if blank_session_flag || new_session_flag {
        if let Ok(sess) = app
            .wm
            .init_cli_new_session(cli_new_session_name.as_deref(), blank_session_flag)
        {
            let kind_lbl = if blank_session_flag { "blank" } else { "new" };
            app.wm.active_pane_mut().set_status_message(Some(format!(
                "Started {kind_lbl} session '{sess}' (clean 1-pane workspace)"
            )));
        }
    } else if attach_subcmd || attach_flag || app.wm.has_detached_session(&session_to_restore) {
        restored_saved = true;
        match app.wm.restore_session(&session_to_restore) {
            Ok(count) => {
                let note = app.wm.take_restore_note().map(|n| format!(" — {n}")).unwrap_or_default();
                app.wm.active_pane_mut().set_status_message(Some(format!(
                    "Re-attached session '{session_to_restore}' ({count} pane(s) window layout restored; programs restarted){note}"
                )));
            }
            Err(err) if attach_subcmd || attach_flag => {
                app.wm.active_pane_mut().set_status_message(Some(format!(
                    "Attach '{session_to_restore}': {err} (started fresh session)"
                )));
            }
            Err(err) => {
                app.wm.active_pane_mut().set_status_message(Some(format!(
                    "Session '{session_to_restore}' could not be restored: {err} (started fresh)"
                )));
            }
        }
    } else if (explicit_profile.is_some() || app.wm.config().layout_autosave)
        && let Some((prof, count)) = app.wm.restore_default_layout_profile_on_startup()
    {
        let autosave_lbl = if app.wm.config().layout_autosave { "ON" } else { "OFF" };
        app.wm.active_pane_mut().set_status_message(Some(format!(
            "Loaded layout profile '{prof}' ({count} pane(s), autosave={autosave_lbl})"
        )));
    }
    if cfg_error.is_none() {
        cfg_error = bilterm::input::keyconflict::load_time_status(app.wm.config(), &key_env);
    }
    if cfg_error.is_none() {
        let vte = std::env::var("VTE_VERSION").ok();
        cfg_error = bilterm::input::keyconflict::vte_f10_hint(app.wm.config(), &key_env, vte.as_deref());
    }
    if cfg_error.is_some() {
        app.wm.active_pane_mut().set_status_message(cfg_error);
    }
    // Crash recovery: a leftover running marker means the last run of this session died.
    app.wm.load_persisted_session_tree();
    app.wm.load_director_window();
    let fresh_flags = blank_session_flag || new_session_flag;
    // Nothing else brought terminals back: resume what the last clean quit saved.
    let resume_clean_quit = !(fresh_flags || reattached || restored_saved || explicit_profile.is_some());
    // No session named: start in the one that was active at the last quit or crash.
    if resume_clean_quit && switch_value(&args, &["-s", "--session"]).is_none() {
        app.wm.resume_last_active_session();
    }
    if let Some(note) = app.wm.begin_run_resuming(!fresh_flags, resume_clean_quit) {
        app.wm.active_pane_mut().set_status_message(Some(note));
    }

    // Quitting stops only the UI: live terminals move to a background host (`daemon::quit_handoff`).
    // Armed only once a UI is really up, so a start that fails (no terminal) never leaves a keeper behind.
    if gui_mode {
        app.wm.keep_sessions_on_exit(true);
        match bilterm::ui::gui_window::run_native_gui_window(app) {
            Err(bilterm::error::BiltermError::GuiUnavailable(why)) => {
                // No visible stderr from a launcher click: continue as the terminal UI in a native terminal.
                tracing::warn!("native GUI unavailable ({why}); falling back to the terminal UI");
                eprintln!("bilterm: native GUI unavailable ({why}); using the terminal UI");
                if let Some(code) = bilterm::launcher::fall_back_to_tui(&args)? {
                    std::process::exit(code);
                }
            }
            other => other?,
        }
        return Ok(());
    }

    let host_guard = TerminalRestoreGuard::enter_host_tui_with(app.wm.config().keys.kitty_protocol)?;
    let backend = CrosstermBackend::new(bilterm::app::CountingStdout::new(&app.wm.traffic_meter()));
    let mut terminal = Terminal::new(backend)?;
    app.wm.keep_sessions_on_exit(true);

    let run_res = app.run(&mut terminal).await;
    host_guard.restore();
    run_res?;
    app.wm.end_run();
    if app.wm.is_client_detached() {
        let sess = &app.wm.config().history_session;
        let _ = bilterm::daemon::spawn_background_daemon_for_session(sess);
        println!(
            "[bilterm: detached session '{}' ({} pane(s): layout saved; running programs were ended and restart on attach) — run 'bilterm' or 'bilterm attach {}' to resume]",
            sess,
            app.wm.pane_count(),
            sess
        );
    }
    Ok(())
}

/// `--takeover` start-up: listen on `host-<name>.takeover.sock` and adopt the old host's sessions
/// (replacing this host's own pristine session). Returns once a takeover offer is adopted (whether
/// the sender retires afterwards, as in `restart --live`, or keeps serving other sessions, as in
/// per-session migration).
#[cfg(unix)]
fn takeover_receive(runtime_dir: &std::path::Path, name: &str) -> bilterm::error::Result<bilterm::wm::WindowManager> {
    use bilterm::daemon::transfer::{serve_connection, SocketKind, TransferListener};
    let mut wm = bilterm::wm::WindowManager::new_host(24, 80)?;
    wm.set_host_name(name);
    let listener = TransferListener::bind(runtime_dir, name, SocketKind::Takeover)?;
    let overall = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while std::time::Instant::now() < overall {
        let Some(stream) = listener.accept_blocking(std::time::Duration::from_secs(1)) else { continue };
        match serve_connection(&mut wm, stream, SocketKind::Takeover) {
            Ok(Some((names, _retire))) => {
                eprintln!("bilterm: took over sessions {names:?}");
                return Ok(wm);
            }
            Ok(None) => {}
            Err(e) => {
                eprintln!("bilterm: takeover offer refused: {e}");
                if wm.check_pristine_for_takeover().is_err() {
                    return Err(bilterm::error::BiltermError::Config(format!(
                        "takeover aborted after partial install: {e}"
                    )));
                }
            }
        }
    }
    Err(bilterm::error::BiltermError::Config("takeover timed out: no sessions were handed over".into()))
}
