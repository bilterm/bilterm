# Checkpoint — post-v3.12.0 drawer/restore/director/font fixes + cross-OS verification — 2026-12-23
**Status:** IN PROGRESS — needs resume (nothing committed; Windows baseline comparison and matrix update pending)

## Goal (user's words)
> "found a few lingering bugs and missing features: 1. agy sessions don't restart. 2. way to remove (or delete) a session in the slide-out drawer (`:drawer`), plus right-click delete. 3. session list should not jump around on macOS (stay put like Linux; ensure Windows too). 4. clicking [SAVED] sessions causes reordering/visual chaos. 5. separator between live sessions on top and saved below. 6. clear indications of active session and window. 7. double-check on macOS that all but the active window is slightly dimmed. also: purpose of multiple bilterm daemons, do they share session info?"
> 8. "director window needs to be able to float and persist atop other windows (like the agent window does)"
> 9/9a. "session window's restart or restore needs to also remember cwd, cd into it, start agy with the correct session id... check claude code, pi, opencode, etc." + cwd, command/agent, shell history (configurable limit), pid, process name, checkpoint/restart info.
> 10/10a/10b. "full verification matrix", "full test suite", "verify on MacOS, Linux, Windows, etc."
> 12. "do font changes actually work on MacOS???"

## Decisions and corrections (verbatim)
- "fast-forward main to origin/main" — done earlier (main == origin/main @ 55be5908, v3.12.0).
- "Font persistence: should :font write the choice to your config, or into the saved session? ==> YES" — implemented BOTH (config.toml write-back + session `[font]` table).
- "Missing fonts: should a missing font show a visible "not installed, using Menlo" notice? ==> YES" — implemented (`src/ui/gui_font/notice.rs`); NOT in thin GUI clients (macOS thin, X11 thin).
- "these can run on om1 or monster linux with their facilities for VMs, Windows VMs, etc" — authorized monster/om1 incl. win-devvm.
- "run the full suite on monster ; and in parallel: Monster can get to this machine (bigmac) and om1 the other linux build box. so sling the correct SSH keys so bigmac can get to om1 and om1 can get to bigmac and monster." — done (public keys only; new `~/.ssh/id_ed25519_fleet` on bigmac, no passphrase; om1 reaches monster by IP 192.168.1.245; all 6 directions tested OK).
- My design choice (not user-stated): running sessions above a `── saved ──` divider, saved below; each group keeps persisted order; selection follows a session that changes group; delete = `D` / `:drawer delete [name]` / menu "Delete session", arm-then-repeat confirm, refuses the only session.

## Done (with evidence)
- Build workaround on this Mac: `export SDKROOT=/Library/Developer/CommandLineTools/SDKs/MacOSX26.5.sdk CARGO_INCREMENTAL=0` (default MacOSX27.2 SDK .tbd breaks linking). Disk ~98% full; rm `target/verify` before `verify.sh --only`.
- Implemented (all uncommitted, 65 changed paths): drawer divider/delete/active-bold/selection-follow (`src/wm/drawer*.rs`, `src/ui/drawer*`, keymap, `:drawer delete`, completion+help catalog); agy/pi/opencode/codex restore + `session_history_limit` + process/pid fields (`src/wm/agent_{scrape,resume,ident}.rs`, `session_checkpoint.rs`, `session.rs`, `window_manage_bulk.rs`, `layout_profile.rs`, config); GUI DIM modifier (`ui/focus_dim.rs`, `ui/renderer.rs`, `thin/gui_paint.rs`; golden `drawer_classic_parity__gui_surface_left.snap` re-baselined); director floating window (`src/wm/director/window.rs`, `:director float|unfloat`); macOS CoreText fixes (`gui_font/macos_ct.rs`); font persistence + notice (`wm/session_font.rs`, `gui_font/notice.rs`, `ui/typography.rs`); tests `tests/drawer_session_groups.rs`, updated `drawer_stable_session_order`, `phase50_navigator_drawer`, `session_order_model`, `phase50_1_e2e` (secret fixture).
- macOS: unit PASS, arch PASS (after `arch-check.py --update`), ~270 targeted integration tests PASS; `cargo check --target aarch64-pc-windows-msvc` clean. Mac-only failure: `phase50_1_e2e::sources_ordered_live_saved_log_and_identical_across_surfaces` (long macOS TMPDIR path overflows fixed-width frame; passes on Linux; baseline not verified). clippy fails here only on `large_enum_variant` in `src/pane/transport.rs:50` (rustc 1.90; passes on monster's rustc 1.100).
- Linux (monster, scratch `~/bilterm-verify`, `scripts/verify.sh`, 296 stages): 294 PASS; 2 failures were stale test assumptions (`session_order_model`, `phase50_1_e2e` secrets fixture) → fixed in repo, both pass on monster after re-sync (full suite not rerun after those two test-file edits).
- Windows x64 (win-devvm on monster; `build-windows-vm.sh v-local-verify --arch x64 --test --cargo-test` on a throwaway scratch commit 74e3fb56 + tag, never pushed): build OK, smoke "all checks passed", cargo test 4387 passed / 10 failed: lib (7) `ui::app_icon` ×2, `url_open::detects_linux_browsers_on_path_only`, `wm::dispatch::notify` hook, `wm::overlays::tests` ×2 (split on "\n}\n" vs CRLF checkout), `wm::restore_run::final_tests::nothing_is_resumed_without_a_clean_quit_tag_with_live_holders_or_when_off`; integration: `dispatch_surfaces::osc133_*`, `quick_terminal_surfaces::qt2_*` ×2. Repo issue #189 already lists ~16 failing Windows integration targets on main. NOT verified these 10 fail on baseline; the restore_run one is in an area I changed.
- Daemon question: from docs/USER_GUIDE.md only — default single daemon `default` (singleton lock); multi-daemon opt-in (`--daemon --name`, `[daemon] mode="multi"`), each with own socket/lock/registry JSON. Whether named daemons SHARE session info was never answered to the user: check `src/daemon/` first.

## Dead ends (don't retry)
- Default cargo on this Mac without SDKROOT → `tapi error: malformed file` (arm64e.x1-macos).
- Full `scripts/verify.sh` locally → disk filled; stale `target/verify` pollutes later `--only` runs.
- zsh: unquoted `$args`/`$o` strings do not word-split — use arrays.
- ssh to om1 originally `Permission denied (publickey)` (fixed by the key exchange above); om1 cannot resolve `monster` by name.
- Docker daemon (Rancher) not running locally; not needed — use monster.

## Working-tree state
- Branch: main @ 55be5908 (== origin/main). Nothing committed.
- `git status --short`: 59 modified (src/, docs/CHANGELOG.md, docs/running.md, docs/CODEBASE_MAP.md, docs/architecture/module-map.json, tests/*, one .snap) + untracked: `docs/VERIFICATION_MATRIX_3.12.x.md`, `src/ui/gui_font/notice.rs`, `src/wm/director/window.rs`, `src/wm/session_checkpoint.rs`, `src/wm/session_font.rs`, `tests/drawer_session_groups.rs`.
- Stashes: `stash@{0}` pre-reconcile 2026-12-14 (old, not mine). Background: none running locally; on monster win-devvm VM was told to shut down (status still showed "running" at last check) — confirm with `ssh monster 'cd ~/src/infra/win-devvm && ./vm.sh status'`, stop if still running (I started it). `src/wm/session.rs` ~1011 lines (soft limit 1000, arch warning only).

## Authorizations and scope (RE-CONFIRM after reset)
- Authorized: running tests/builds on monster (incl. its win-devvm) and om1; SSH key exchange among bigmac/monster/om1 (done). Scratch copy `~/bilterm-verify` on monster may be reused.
- NOT authorized: commit, push, PR, release, tags on the real repo. Outward-facing actions need fresh confirmation.

## Open decisions for the user
1. Windows: run a baseline (origin/main) on win-devvm to prove the 10 failures pre-exist (~25 min)?
2. Session saves now always record the current font → older saved sessions override a hand-edited config font on restore. Save font only after a runtime font change instead?
3. Debounce the `config.toml` rewrite on each Cmd+=/-/wheel step?
4. Clippy `large_enum_variant` on rustc 1.90 (Box PtySession or allow)?
5. Director window: add drag/resize + persist open state?
6. Update `docs/VERIFICATION_MATRIX_3.12.x.md` with Linux/Windows results, then commit (user must ask)?

## Baseline check
- macOS: `scripts/verify.sh --only unit` PASS, `--only arch` PASS. Linux: 296 stages (294 PASS + 2 fixed). Windows: 4387 pass / 10 fail (above).

## Exact next command
`ssh monster 'cd ~/src/infra/win-devvm && ./vm.sh status'` (confirm the VM is stopped), then answer the open decisions and the daemon-sharing question (`grep -rn "session" ~/src/tools/bilterm/src/daemon | head`).
