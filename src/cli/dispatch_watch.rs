//! `bilterm dispatch watch` local inbox/command watcher (`Layer 3`).
//!
//! Polls either a filesystem inbox directory (`--dir <path>`) or a user-specified shell command
//! (`--cmd <cmd>`) and submits valid `v1` `DispatchBatchSpec` payloads via `dispatch.batch`.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::api::JsonValue;
use crate::secure_fs::{create_private_dir_all, write_private_file};
use crate::wm::dispatch::DispatchBatchSpec;

use super::{CliEnv, base_params, resolve_endpoint_prefer_main, stale_env_socket};

const DEFAULT_POLL_MS: u64 = 500;
const INBOX_SUBDIRS: [&str; 4] = ["inbox", "processing", "done", "failed"];

/// Summary counters returned by [`poll_inbox_once`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WatchStats {
    pub dispatched: usize,
    pub failed: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum WatchSource {
    Dir(PathBuf),
    Cmd(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct WatchOptions {
    source: WatchSource,
    poll_ms: u64,
    once: bool,
    token_file: Option<PathBuf>,
}

fn watch_usage() -> &'static str {
    "usage: bilterm dispatch watch (--dir <path> | --cmd <cmd>) [--poll-ms <ms>] [--once]"
}

fn parse_watch_args(args: &[String]) -> Result<WatchOptions, String> {
    let mut dir: Option<PathBuf> = None;
    let mut cmd: Option<String> = None;
    let mut poll_ms = DEFAULT_POLL_MS;
    let mut once = false;
    let mut token_file: Option<PathBuf> = None;

    let mut it = args.iter();
    while let Some(arg) = it.next() {
        if arg == "--once" {
            once = true;
            continue;
        }
        let (key, inline) = match arg.split_once('=') {
            Some((k, v)) if arg.starts_with("--") => (k, Some(v.to_string())),
            _ => (arg.as_str(), None),
        };
        let next_val = |it: &mut std::slice::Iter<'_, String>, flag: &str| -> Result<String, String> {
            match inline {
                Some(v) => Ok(v),
                None => it
                    .next()
                    .cloned()
                    .ok_or_else(|| format!("{flag} needs a value\n{}", watch_usage())),
            }
        };
        match key {
            "--dir" => dir = Some(PathBuf::from(next_val(&mut it, "--dir")?)),
            "--cmd" => cmd = Some(next_val(&mut it, "--cmd")?),
            "--poll-ms" => {
                let raw = next_val(&mut it, "--poll-ms")?;
                let parsed = raw
                    .parse::<u64>()
                    .map_err(|_| format!("invalid --poll-ms '{raw}' (expected positive integer)"))?;
                if parsed == 0 {
                    return Err("--poll-ms must be >= 1".to_string());
                }
                poll_ms = parsed;
            }
            "-t" | "--token-file" => {
                token_file = Some(PathBuf::from(next_val(&mut it, key)?));
            }
            other => {
                return Err(format!("unknown dispatch watch option '{other}'\n{}", watch_usage()));
            }
        }
    }

    let source = match (dir, cmd) {
        (Some(d), None) => WatchSource::Dir(d),
        (None, Some(c)) => WatchSource::Cmd(c),
        (Some(_), Some(_)) => {
            return Err(format!(
                "dispatch watch accepts either --dir or --cmd, not both\n{}",
                watch_usage()
            ));
        }
        (None, None) => {
            return Err(format!(
                "dispatch watch requires --dir <path> or --cmd <cmd>\n{}",
                watch_usage()
            ));
        }
    };

    Ok(WatchOptions {
        source,
        poll_ms,
        once,
        token_file,
    })
}

fn ensure_inbox_layout(dir: &Path) -> Result<(), String> {
    for sub in INBOX_SUBDIRS {
        create_private_dir_all(&dir.join(sub))
            .map_err(|e| format!("failed to prepare watch dir '{}': {e}", dir.join(sub).display()))?;
    }
    Ok(())
}

fn collect_sorted_inbox_files(dir: &Path) -> Result<Vec<String>, String> {
    let inbox = dir.join("inbox");
    let entries = std::fs::read_dir(&inbox)
        .map_err(|e| format!("failed to read inbox '{}': {e}", inbox.display()))?;
    let mut names = Vec::new();
    for entry in entries {
        let Ok(entry) = entry else { continue };
        let Ok(ft) = entry.file_type() else { continue };
        if !ft.is_file() {
            continue;
        }
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else { continue };
        if name_str.starts_with('.') {
            continue;
        }
        names.push(name_str.to_string());
    }
    names.sort();
    Ok(names)
}

enum ClaimedItem {
    Skipped,
    Ready(DispatchBatchSpec),
    Invalid(String),
}

fn claim_and_parse_inbox_file(dir: &Path, name: &str) -> Result<ClaimedItem, String> {
    let src = dir.join("inbox").join(name);
    let processing = dir.join("processing").join(name);
    match std::fs::rename(&src, &processing) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(ClaimedItem::Skipped),
        Err(e) => return Err(format!("failed to claim '{}': {e}", src.display())),
    }

    let raw = match std::fs::read_to_string(&processing) {
        Ok(s) => s,
        Err(e) => return Ok(ClaimedItem::Invalid(format!("failed to read '{}': {e}", processing.display()))),
    };
    let batch = match DispatchBatchSpec::parse_str(&raw) {
        Ok(b) => b,
        Err(e) => return Ok(ClaimedItem::Invalid(e)),
    };
    // Validate schema/names locally; daemon remains authoritative on `[api] allow_dispatch_hooks`.
    if let Err(e) = batch.validate(true) {
        return Ok(ClaimedItem::Invalid(e));
    }
    Ok(ClaimedItem::Ready(batch))
}

fn finalize_inbox_file(dir: &Path, name: &str, outcome: Result<(), String>) -> bool {
    let processing = dir.join("processing").join(name);
    match outcome {
        Ok(()) => {
            let done = dir.join("done").join(name);
            if let Err(e) = std::fs::rename(&processing, &done) {
                eprintln!("bilterm dispatch watch: failed to move '{name}' to done/: {e}");
                return false;
            }
            true
        }
        Err(err) => {
            let failed = dir.join("failed").join(name);
            if let Err(e) = std::fs::rename(&processing, &failed) {
                eprintln!("bilterm dispatch watch: failed to move '{name}' to failed/: {e}");
            }
            let err_file = dir.join("failed").join(format!("{name}.error.txt"));
            if let Err(e) = write_private_file(&err_file, format!("{err}\n").as_bytes()) {
                eprintln!("bilterm dispatch watch: failed to write '{}': {e}", err_file.display());
            }
            false
        }
    }
}

/// Polls `dir/inbox` once, moving valid specs to `dir/done` and invalid/failed ones to `dir/failed`.
pub fn poll_inbox_once<F>(dir: &Path, submit: &mut F) -> WatchStats
where
    F: FnMut(&DispatchBatchSpec) -> Result<(), String>,
{
    let mut stats = WatchStats::default();
    if let Err(e) = ensure_inbox_layout(dir) {
        eprintln!("bilterm dispatch watch: {e}");
        return stats;
    }
    let names = match collect_sorted_inbox_files(dir) {
        Ok(n) => n,
        Err(e) => {
            eprintln!("bilterm dispatch watch: {e}");
            return stats;
        }
    };

    for name in names {
        let outcome = match claim_and_parse_inbox_file(dir, &name) {
            Ok(ClaimedItem::Skipped) => continue,
            Ok(ClaimedItem::Invalid(err)) => Err(err),
            Ok(ClaimedItem::Ready(batch)) => submit(&batch),
            Err(e) => {
                eprintln!("bilterm dispatch watch: {e}");
                continue;
            }
        };
        if finalize_inbox_file(dir, &name, outcome) {
            stats.dispatched += 1;
        } else {
            stats.failed += 1;
        }
    }
    stats
}

async fn poll_inbox_once_async(
    dir: &Path,
    endpoint: &str,
    token: Option<&str>,
    env: &CliEnv,
) -> WatchStats {
    let mut stats = WatchStats::default();
    if let Err(e) = ensure_inbox_layout(dir) {
        eprintln!("bilterm dispatch watch: {e}");
        return stats;
    }
    let names = match collect_sorted_inbox_files(dir) {
        Ok(n) => n,
        Err(e) => {
            eprintln!("bilterm dispatch watch: {e}");
            return stats;
        }
    };

    for name in names {
        let outcome = match claim_and_parse_inbox_file(dir, &name) {
            Ok(ClaimedItem::Skipped) => continue,
            Ok(ClaimedItem::Invalid(err)) => Err(err),
            Ok(ClaimedItem::Ready(batch)) => submit_batch_rpc(endpoint, token, env, &batch).await,
            Err(e) => {
                eprintln!("bilterm dispatch watch: {e}");
                continue;
            }
        };
        if finalize_inbox_file(dir, &name, outcome) {
            stats.dispatched += 1;
        } else {
            stats.failed += 1;
        }
    }
    stats
}

fn run_watch_shell_cmd(cmd: &str) -> Result<Option<DispatchBatchSpec>, String> {
    #[cfg(unix)]
    let output = Command::new("sh").arg("-c").arg(cmd).output();
    #[cfg(not(unix))]
    let output = Command::new("cmd").arg("/C").arg(cmd).output();

    let output = output.map_err(|e| format!("failed to run watch command: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        return Err(if detail.is_empty() {
            format!("watch command exited with {}", output.status)
        } else {
            format!("watch command exited with {}: {detail}", output.status)
        });
    }
    let stdout = String::from_utf8(output.stdout)
        .map_err(|e| format!("watch command stdout is not UTF-8: {e}"))?;
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let batch = DispatchBatchSpec::parse_str(trimmed)?;
    if batch.jobs.is_empty() {
        return Ok(None);
    }
    batch.validate(true)?;
    Ok(Some(batch))
}

#[cfg(test)]
fn poll_cmd_once<F>(cmd: &str, submit: &mut F) -> Result<bool, String>
where
    F: FnMut(&DispatchBatchSpec) -> Result<(), String>,
{
    match run_watch_shell_cmd(cmd)? {
        Some(batch) => {
            submit(&batch)?;
            Ok(true)
        }
        None => Ok(false),
    }
}

fn check_rpc_response(resp: &str) -> Result<(), String> {
    let Some(parsed) = JsonValue::parse(resp) else {
        return Err(format!("invalid JSON-RPC response: {}", resp.trim()));
    };
    if let Some(err) = parsed.get("error") {
        let msg = err
            .get("message")
            .and_then(JsonValue::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| err.to_json_string());
        return Err(msg);
    }
    Ok(())
}

async fn submit_batch_rpc(
    endpoint: &str,
    token: Option<&str>,
    env: &CliEnv,
    batch: &DispatchBatchSpec,
) -> Result<(), String> {
    let spec_json =
        serde_json::to_string(batch).map_err(|e| format!("failed to serialize dispatch batch: {e}"))?;
    let params = base_params(env, vec![("spec", JsonValue::String(spec_json))]);
    let resp = crate::api::send_rpc_request_with_token(endpoint, "dispatch.batch", params, token)
        .await
        .map_err(|e| format!("RPC dispatch.batch failed at {endpoint}: {e}"))?;
    check_rpc_response(&resp)
}

fn resolve_token(explicit: Option<&str>, token_file: Option<&Path>) -> Result<Option<String>, String> {
    if let Some(t) = explicit {
        return Ok(Some(t.to_string()));
    }
    let path = token_file
        .map(Path::to_path_buf)
        .or_else(|| std::env::var_os("BILTERM_TOKEN_FILE").map(PathBuf::from));
    match path {
        Some(p) => crate::api::load_token_file(&p)
            .map(Some)
            .map_err(|e| format!("failed to read token file '{}': {e}", p.display())),
        None => Ok(None),
    }
}

fn resolve_default_endpoint(env: &CliEnv) -> Result<String, String> {
    if let Some(msg) = stale_env_socket(env) {
        return Err(msg);
    }
    let runtime = crate::secure_fs::private_runtime_dir().ok();
    let daemon_rt = crate::daemon::supervisor::resolve_runtime_dir().ok();
    Ok(resolve_endpoint_prefer_main(env, runtime.as_deref(), daemon_rt.as_deref())
        .or_else(|| {
            crate::api::default_socket_path()
                .ok()
                .map(|p| format!("unix:{}", p.display()))
        })
        .unwrap_or_else(|| crate::api::DEFAULT_TCP_LISTEN.to_string()))
}

/// Runs the `bilterm dispatch watch` loop against an already-resolved RPC endpoint and token.
pub async fn run_watch_async(
    args: &[String],
    env: &CliEnv,
    endpoint: &str,
    token: Option<&str>,
) -> i32 {
    let opts = match parse_watch_args(args) {
        Ok(o) => o,
        Err(msg) => {
            eprintln!("{msg}");
            return 2;
        }
    };
    let effective_token = match resolve_token(token, opts.token_file.as_deref()) {
        Ok(t) => t,
        Err(msg) => {
            eprintln!("bilterm: {msg}");
            return 1;
        }
    };

    loop {
        let had_error = match &opts.source {
            WatchSource::Dir(dir) => {
                let stats =
                    poll_inbox_once_async(dir, endpoint, effective_token.as_deref(), env).await;
                stats.failed > 0
            }
            WatchSource::Cmd(cmd) => match run_watch_shell_cmd(cmd) {
                Ok(Some(batch)) => {
                    if let Err(e) =
                        submit_batch_rpc(endpoint, effective_token.as_deref(), env, &batch).await
                    {
                        eprintln!("bilterm dispatch watch: {e}");
                        true
                    } else {
                        false
                    }
                }
                Ok(None) => false,
                Err(e) => {
                    eprintln!("bilterm dispatch watch: {e}");
                    true
                }
            },
        };

        if opts.once {
            return i32::from(had_error);
        }

        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(opts.poll_ms)) => {}
            _ = tokio::signal::ctrl_c() => return 0,
        }
    }
}

/// Synchronous entry point for `bilterm dispatch watch` (`--dir <path> | --cmd <cmd>`, `--poll-ms <ms>`, `--once`).
pub fn run_watch(args: &[String], env: &CliEnv) -> i32 {
    let endpoint = match resolve_default_endpoint(env) {
        Ok(ep) => ep,
        Err(msg) => {
            eprintln!("{msg}");
            return 1;
        }
    };

    let run = || -> i32 {
        match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(rt) => rt.block_on(run_watch_async(args, env, &endpoint, None)),
            Err(e) => {
                eprintln!("bilterm dispatch watch: failed to start runtime: {e}");
                1
            }
        }
    };

    if tokio::runtime::Handle::try_current().is_ok() {
        let args_owned = args.to_vec();
        let env_owned = env.clone();
        let ep_owned = endpoint;
        std::thread::spawn(move || match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(rt) => rt.block_on(run_watch_async(&args_owned, &env_owned, &ep_owned, None)),
            Err(e) => {
                eprintln!("bilterm dispatch watch: failed to start runtime: {e}");
                1
            }
        })
        .join()
        .unwrap_or(1)
    } else {
        run()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    fn vec_args(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn watch_dir_moves_valid_to_done_and_invalid_to_failed() {
        let tmp = tempfile::tempdir().unwrap();
        let inbox = tmp.path().join("inbox");
        std::fs::create_dir_all(&inbox).unwrap();
        std::fs::write(inbox.join("good.json"), r#"{"version":1,"jobs":[{"job_id":"g1"}]}"#).unwrap();
        std::fs::write(inbox.join("bad.json"), r#"{"version":99,"jobs":[]}"#).unwrap();

        let mut seen = Vec::new();
        let stats = poll_inbox_once(tmp.path(), &mut |batch| {
            seen.push(batch.jobs[0].job_id.clone());
            Ok(())
        });
        assert_eq!(seen, vec!["g1"]);
        assert_eq!(stats.dispatched, 1);
        assert_eq!(stats.failed, 1);
        assert!(tmp.path().join("done/good.json").exists());
        assert!(tmp.path().join("failed/bad.json").exists());
        assert!(tmp.path().join("failed/bad.json.error.txt").exists());
    }

    #[test]
    fn watch_dir_moves_rpc_error_to_failed_with_error_txt_and_sorts_entries() {
        let tmp = tempfile::tempdir().unwrap();
        let inbox = tmp.path().join("inbox");
        std::fs::create_dir_all(&inbox).unwrap();
        std::fs::write(inbox.join("b.json"), r#"{"version":1,"jobs":[{"job_id":"j2"}]}"#).unwrap();
        std::fs::write(inbox.join("a.json"), r#"{"version":1,"jobs":[{"job_id":"j1"}]}"#).unwrap();
        std::fs::write(inbox.join(".hidden.tmp"), r#"{"version":1,"jobs":[{"job_id":"h"}]}"#).unwrap();

        let mut order = Vec::new();
        let stats = poll_inbox_once(tmp.path(), &mut |batch| {
            let id = batch.jobs[0].job_id.clone();
            order.push(id.clone());
            if id == "j2" {
                Err("daemon rejected j2".to_string())
            } else {
                Ok(())
            }
        });
        assert_eq!(order, vec!["j1", "j2"]);
        assert_eq!(stats.dispatched, 1);
        assert_eq!(stats.failed, 1);
        assert!(tmp.path().join("done/a.json").exists());
        assert!(tmp.path().join("failed/b.json").exists());
        let err_txt = std::fs::read_to_string(tmp.path().join("failed/b.json.error.txt")).unwrap();
        assert!(err_txt.contains("daemon rejected j2"));
        assert!(inbox.join(".hidden.tmp").exists());

        #[cfg(unix)]
        for sub in INBOX_SUBDIRS {
            if sub == "inbox" {
                continue;
            }
            let mode = std::fs::metadata(tmp.path().join(sub)).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700, "subdir {sub} should be 0700");
        }
    }

    #[test]
    fn parses_watch_args_and_rejects_invalid_combinations() {
        let dir_opts = parse_watch_args(&vec_args(&["--dir", "/tmp/w", "--poll-ms", "250", "--once"]))
            .unwrap();
        assert_eq!(dir_opts.source, WatchSource::Dir(PathBuf::from("/tmp/w")));
        assert_eq!(dir_opts.poll_ms, 250);
        assert!(dir_opts.once);

        let cmd_opts = parse_watch_args(&vec_args(&["--cmd=echo ok"])).unwrap();
        assert_eq!(cmd_opts.source, WatchSource::Cmd("echo ok".to_string()));
        assert_eq!(cmd_opts.poll_ms, DEFAULT_POLL_MS);
        assert!(!cmd_opts.once);

        assert!(parse_watch_args(&vec_args(&[])).is_err());
        assert!(parse_watch_args(&vec_args(&["--dir", "/a", "--cmd", "true"])).is_err());
        assert!(parse_watch_args(&vec_args(&["--dir", "/a", "--poll-ms", "0"])).is_err());
        assert!(parse_watch_args(&vec_args(&["--dir", "/a", "--bogus"])).is_err());
    }

    #[test]
    fn cmd_mode_parses_non_empty_skips_empty_and_errors_on_failure() {
        let mut seen = Vec::new();
        assert!(!poll_cmd_once("printf ''", &mut |_| Ok(())).unwrap());
        assert!(
            !poll_cmd_once(r#"printf '{"version":1,"jobs":[]}'"#, &mut |_| {
                panic!("empty jobs should not submit")
            })
            .unwrap()
        );
        assert!(
            poll_cmd_once(r#"printf '{"version":1,"jobs":[{"job_id":"c1"}]}'"#, &mut |b| {
                seen.push(b.jobs[0].job_id.clone());
                Ok(())
            })
            .unwrap()
        );
        assert_eq!(seen, vec!["c1"]);
        assert!(poll_cmd_once("exit 7", &mut |_| Ok(())).is_err());
    }

    #[test]
    fn checks_json_rpc_error_envelope() {
        assert!(check_rpc_response(r#"{"jsonrpc":"2.0","id":1,"result":{"ok":true}}"#).is_ok());
        let err = check_rpc_response(
            r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32602,"message":"bad spec"}}"#,
        )
        .unwrap_err();
        assert_eq!(err, "bad spec");
    }

    #[test]
    fn repo_dispatch_templates_parse_and_validate() {
        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        for rel in [
            "scripts/dispatch/templates/build-and-agent.json",
            "scripts/dispatch/templates/build-and-agent.toml",
        ] {
            let raw = std::fs::read_to_string(manifest_dir.join(rel)).unwrap();
            let batch = DispatchBatchSpec::parse_str(&raw).unwrap();
            batch.validate(false).unwrap();
            assert_eq!(batch.jobs.len(), 2);
        }
    }
}
