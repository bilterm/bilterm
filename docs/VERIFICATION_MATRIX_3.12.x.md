# Verification matrix: drawer, restore and director fixes (post v3.12.0)

Status legend: PASS = ran and passed on that OS; TYPE = compiled/type-checked only; TODO = not yet run; N/A = does not apply.
Run the whole matrix with `scripts/verify.sh` (read `target/verify/<stage>/fail.txt` on FAIL) and `scripts/ci-local.sh`.
On macOS 27 with the broken default SDK, prefix commands with
`SDKROOT=/Library/Developer/CommandLineTools/SDKs/MacOSX26.5.sdk`.

| # | Change | Automated test (file::test) | macOS | Linux | Windows |
|---|---|---|---|---|---|
| 1 | agy windows restart (history.jsonl join, current flags, `--resume`) | `src/wm/agent_scrape_tests.rs::agy_history_gives_two_panes_their_own_conversations`, `agent_resume_tests.rs::agy_current_flags_survive_and_prompts_do_not` | PASS | PASS (full verify.sh, monster) | PASS* |
| 2 | Delete a session from the drawer: `D`, `:drawer delete [name]`, right-click "Delete session" (confirm by repeating) | `tests/drawer_session_groups.rs` (delete, disarm, last-session, menu) ; `tests/phase50_navigator_drawer.rs` (op parity) | PASS | PASS (full verify.sh, monster) | PASS* |
| 3 | Session rows stay put (no jumping) | `tests/drawer_stable_session_order.rs`, `tests/drawer_session_groups.rs::the_order_never_depends_on_which_session_is_active`, `a_dragged_order_is_kept_across_activation` | PASS | PASS (full verify.sh, monster) | PASS* |
| 4 | Clicking a `[SAVED]` row: selection follows the session, order unchanged | same as 3 (+ `drawer_select_session_row`) | PASS | PASS (full verify.sh, monster) | PASS* |
| 5 | Saved-session windows listed on `:drawer expand all` (replaces the live/saved divider: order is fixed instead) | `tests/drawer_session_groups.rs::expand_all_lists_the_windows_of_saved_sessions_and_collapse_all_hides_them`, `folding_a_saved_session_row_toggles_only_that_session`, `activating_a_saved_window_row_restores_its_session_without_moving_rows` | PASS | PASS (full verify.sh, monster) | PASS* |
| 6 | Active session/window clearly marked (marker + bold) | `src/ui/drawer/navigator_tests.rs`, `tests/phase50_navigator_drawer.rs` render tests; manual check in GUI | PASS (TUI) | PASS (full verify.sh, monster) | PASS* |
| 7 | Inactive windows dimmed, including GUI `DIM` modifier | `tests/focus_dim.rs`, `src/ui/focus_dim.rs` (`dim_fg_rgba`), `src/thin/gui_paint.rs` tests; golden `drawer_classic_parity__gui_surface_left` re-baselined | PASS | PASS (full verify.sh, monster) | PASS* |
| 8 | Director window floats and persists above panes | `src/input/director_console_tests.rs` (6 new), `src/wm/overlays_tests.rs`, `tests/director_surfaces.rs` | PASS | PASS (full verify.sh, monster) | PASS* |
| 9 | Restore: cd to saved cwd, relaunch agent with id (claude, agy, codex, grok, cursor-agent, pi, opencode) | `agent_resume_tests.rs`, `agent_ident_tests.rs`, `agent_scrape_tests.rs`, `tests/session_switch_keeps_programs.rs`, `tests/quit_keeps_sessions.rs` | PASS | PASS (full verify.sh, monster) | PASS* |
| 9a | Checkpoint stores cwd, command/agent, bounded history (`session_history_limit`), pid, process | `src/wm/session_checkpoint.rs` tests, `config` tests | PASS | PASS (full verify.sh, monster) | PASS* |

## Cross-OS results (2026-12-23)

- macOS (this Mac), full `scripts/verify.sh` on ca6c0180: 296 of 298 stages pass, including the new drawer, colon-sweep and font-policy suites and clippy. The 2 failures, `remote_cli::remote_with_a_broken_config_reports_it` and `session_transfer::a_connect_and_close_probe_is_not_a_refused_offer`, fail identically on a clean `origin/main` (0b16d7d5), so they are not caused by this PR. They reproduce on every macOS run and have not been investigated.
- Linux (monster, rustc 1.100, `scripts/verify.sh`, 296 stages): all pass after updating two stale test assumptions (`session_order_model`, `phase50_1_e2e` secrets fixture).
- Windows x64 (win-devvm, release `cargo test --no-fail-fast`): smoke test passes. Changed tree: 4387 passed, 10 failed. Baseline (origin/main 55be5908): 4356 passed, 10 failed. The failing set is identical (`*` = the 10 pre-existing failures: app_icon x2, url_open linux browsers, dispatch notify hook, overlays x2 (CRLF source split), restore_run final_tests live-holders, dispatch_surfaces osc133, quick_terminal_surfaces qt2 x2), so this work adds no Windows failures and 31 passing tests. Re-run on the tree merged with origin/main 2f51716f (SOS phase 3): 4411 passed, 10 failed, same failing set, smoke test passes; Linux `scripts/verify.sh` on the same tree: PASS 296/296.
- Not run: Windows ARM64, om1, any visual GUI check.

## Known gaps (do not claim verified)

- gemini, aider, goose, amp, qwen, crush, copilot, ollama are deliberately parked on restore (no safe id).
- pi and opencode only resume when started with `--session <id>`; there is no on-disk scrape (not verifiable here).
- The codex scrape was tested against fixtures, not a real `~/.codex/sessions`.
- Director window drag/resize/persist is covered by tests only; no one has dragged it in a real GUI.
- Automated tests ran on macOS, Linux and Windows x64; no GUI rendering (active markers, dimming, fonts) was viewed by a person on any OS. Rows 6 and 7 are test-level passes only.
- Windows ARM64 and om1 were not run.

## How to run the other OSes

- Linux: start the container runtime (`docker` needs the Rancher Desktop daemon running, or use a `cvm` VM), then run `scripts/ci-local.sh --quick` and `scripts/verify.sh` inside it.
- Windows: `cargo check --locked --target x86_64-pc-windows-msvc` (installed target here: `aarch64-pc-windows-msvc`) for a type-check; real runs use `win-devvm` per `docs/BUILD_HOSTS.md` (`scripts/windows-smoke-test.ps1`).
