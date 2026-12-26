# Phase 72: SOS Phase 3: Cross-Host Control - Research

**Researched:** 2026-12-24
**Domain:** bilterm control plane (Rust): `src/hosts/` ssh link layer, `src/api/` RPC/MCP `on` forwarding, `src/cli/` `--on`, host-prefixed selectors
**Confidence:** HIGH on what is merged and how it is built (read this session); MEDIUM on what a plan should add (judgement); the two-machine behaviour is untested by anyone

## READ THIS FIRST: the task premise is stale

The brief says the work sits on `origin/feat/sos-phase3` "not merged, no PR". **That is no longer true.** Verified this session with git (read-only):

- `git merge-base --is-ancestor 7f89fdf1 main` and `git merge-base --is-ancestor origin/feat/sos-phase3 main` both succeed. The branch head `2ef28462` and the commit `7f89fdf1` are ancestors of `main`. `[VERIFIED: git merge-base]`
- Merge commit `dd2ef7b0` "Merge pull request #362 from bilterm/feat/sos-phase3" (feat(hosts): complete SOS phase 3 (cross-host control)). `[VERIFIED: git log]`
- Docs follow-up `c38e5129` "docs(planning): record Phase 72 as merged with a mouse/key exception", merged as PR #363 (`2f51716f`). It wrote `.planning/phases/72-sos-phase-3-cross-host-control/72-VERIFICATION.md`. `[VERIFIED: git show --stat c38e5129]`
- `.planning/REQUIREMENTS.md` lines 546-550 mark SOS-01..05 `Complete (PR #362)`; `ROADMAP.md` line 1625 says `Code merged (PR #362); two-machine check open`; `STATE.md` says `VERIFYING`. `[VERIFIED: grep of those files]`

**Consequence for planning:** there is nothing to rebase, no conflicts to resolve, and no rewrite. The branch needs no action; `git diff main..origin/feat/sos-phase3` shows only the later `.planning` docs commit, in the other direction. The phase is **as-built, awaiting close-out**. A plan for it is a *closing* plan: one open human check, a few verification/documentation gaps, and the paperwork to flip `72-VERIFICATION.md` from `human_needed` to `passed`. Do not plan feature work.

I could not run the Rust test suite here: `cargo` fails to link on this machine (`ld: ... tapi error: malformed file ... MacOSX27.2.sdk/usr/lib/libSystem.B.tbd:4:20: error: unknown architecture`, hit on the very first build script). That is a local CLT/SDK fault, not a project fault. Test status below therefore comes from the recorded gate (`scripts/ci-local.sh` at `2ef2846` on Linux: `CI-LOCAL PASS (verify 295/295, goldens 11, deny, n1, windows type-check)`, quoted from `72-VERIFICATION.md`) and from reading the tests, not from a fresh run. `[VERIFIED: build log; CITED: 72-VERIFICATION.md]`

<user_constraints>
## User Constraints (from CONTEXT.md)

No `72-CONTEXT.md` exists. The owner chose "Continue without context" when asked. Constraints that nevertheless bind the plan, taken from the roadmap and the verification record (owner decisions, treat as locked):

### Locked Decisions
- Transport stays ssh only; no new listener, no new credential store (`docs/plans/swarm-of-swarms.md` design rule 1; success criterion 3).
- API and MCP callers need `[api] allow_config_write = true` to make any cross-host call; `hosts.list` and `hosts.result` are reads (`src/wm/wm_accessors.rs`, `config_write_denied`).
- **Mouse and Keys exception (owner, 2026-12-24):** cross-host calls (`hosts.call`, `--on`, `on`, host selectors) have no mouse or key path. Host, remote-session and remote-pane drawer rows stay view-only and show a status message naming `:hosts`. Reason: Phase 72.2 is reworking drawer row clicks and Phase 79 already requires an "Open here" mouse and key action on the same rows. **Expires with Phase 79.** Recorded as `uniformity_exceptions` in `72-VERIFICATION.md`.
- `UNI-R01` paths that DO exist: Command `:hosts call [--async] <name|@tag> <method> [json]`, `:hosts result <ticket>`, CLI `--on`; API `hosts.call`, `hosts.result`, `on` on every RPC method and MCP tool.

### Claude's Discretion
- Everything else: what verification and documentation closes the phase, and in how many plans.

### Deferred Ideas (OUT OF SCOPE)
- Anything in Phase 78 (playbook `host:`, broadcast/gather, remote events: SOS-06..08) and Phase 79 (nesting, attach-through, the host-row "Open here" action: SOS-09).
- `on` on `hosts.*` (nesting is Phase 79); async form of `on`; `--on` for `window`/`workspace`/`find`/`director` subcommands (use `ctl --on`). These are the documented "Limits carried forward" in `docs/plans/swarm-of-swarms.md`.
- Any change to the drawer click behaviour (Phase 72.2 owns it; it is in progress on `review/arch-ui-uniformity`).
</user_constraints>

<phase_requirements>
## Phase Requirements

| ID | Description | Research Support |
|----|-------------|------------------|
| SOS-01 | `--on NAME\|@tag` on `ctl`, `agent`, `pane`, `say` runs on the chosen host(s); clear errors for unknown hosts and empty tags | Built: `src/cli/on_flag.rs`, `src/cli/mod.rs` (parse), `src/main.rs` (ctl, say). Tested at unit level. Gap: no real-binary end-to-end, no two-machine run. |
| SOS-02 | RPC and MCP accept `on` under the existing write gate | Built: `src/api/rpc_on.rs` (`plan_forward`), `src/api/mcp.rs` (schema `on`), gate in `config_write_denied`. Tested: `forwarding_needs_the_write_gate`, `mcp_tools_accept_on`. |
| SOS-03 | `hosts.call` can be asynchronous; bounded ticket polled by `hosts.result` | Built: `src/hosts/calls.rs` (`TicketStore`, `submit`, `result`), `src/api/rpc_hosts.rs`. Tested: `call_shapes_single_tag_and_async`, `calls_tests.rs`. |
| SOS-04 | Tag fan-out collects one result per host; partial failure is a first-class result | Built: `run_all`, `HostResult`. Tested: `x.boom` fan-out stays a result; down link yields a per-host error. |
| SOS-05 | Selectors accept a host part (`monster:w1:p2`, `@gpu`) | Built: `src/hosts/selector.rs`, `rpc_on.rs` (`host_prefix`, `plan_selector`, `HOST_SELECTOR_METHODS`). Tested: `selector_tests.rs` (215 lines), `host_prefixed_selectors_forward_and_local_ones_do_not`. |
</phase_requirements>

## Summary

Phase 72 shipped as PR #362 without a GSD plan: 35 files, +1779/-119 (`git diff --stat 4b1a5e43 dd2ef7b0`). It delivers async tickets and tag fan-out (`src/hosts/calls.rs`), host-prefixed selector parsing (`src/hosts/selector.rs`), `on` forwarding resolved once at the top of `dispatch_method` (`src/api/rpc_on.rs`), the `--on` CLI flag (`src/cli/on_flag.rs`), and the `:hosts call --async` / `:hosts result` colon forms. All of it lowers to one `Action::Hosts(HostsOp::Call{..})` through `WindowManager::apply`, so the gate, the colon form and the RPC form share one code path. I found no defect in the code I read.

What is genuinely open is narrow. (1) The only human check, `human_verification` in `72-VERIFICATION.md`, has never been run: every automated test uses a shell-script fake remote (`src/hosts/test_support.rs`), and `tests/rpc_proxy_e2e.rs` covers only `rpc-proxy`, not a link or `--on`. (2) There is no phase-level `UNI-R01` parity test that names the recorded Mouse/Keys exception, which AGENTS.md convention 6 requires ("a feature is not done until a parity test shows all paths reach the same Action/state"). (3) User-facing docs lag: `CHANGELOG.md` `[Unreleased]` is empty on `main`, and no user-guide chapter covers linked hosts. (4) The roadmap success criterion says a tag matching no host is "reported as an empty match", but the code returns an error, which is a wording decision for the owner.

**Primary recommendation:** Plan three small plans, no feature work: (A) a real-binary `--on` end-to-end test that uses `BILTERM_HOSTS_COMMAND` to point a link at a second isolated daemon (the automatable stand-in for two machines), (B) a Phase 72 parity test plus `CHANGELOG`/user-guide closure, (C) a `checkpoint:human-verify` plan that runs the written two-machine runbook and then updates `72-VERIFICATION.md`, `STATE.md`, `ROADMAP.md`. Build in a separate worktree (`scripts/worktree.sh new`), never in the current dirty tree.

## Architectural Responsibility Map

| Capability | Primary Tier | Secondary Tier | Rationale |
|------------|-------------|----------------|-----------|
| Link transport (`ssh -T DEST bilterm rpc-proxy`, heartbeat, backoff) | Local bilterm host (`src/hosts/link.rs`) | Remote bilterm (`rpc-proxy`) | The local process owns the ssh child; remote state is never owned by the link (design rule 3) |
| `--on` flag parsing | CLI process (`src/cli/on_flag.rs`) | none | The CLI only adds `"on"` to params; it never opens ssh itself |
| `on` / selector forwarding, write gate | Local control plane (`src/api/rpc_on.rs`, `rpc_dispatch.rs`) | `WindowManager::apply` | Resolved once before local dispatch; the gate lives in `config_write_denied` |
| Ticket table, fan-out threads | Local `HostLinks` (`src/hosts/calls.rs`) | none | Bounded: 256 tickets, 512 pending host calls |
| Tag resolution (`@gpu`) | Config (`[remotes.NAME] tags`) read via `HostLinks::resolve_target` | none | Tags come from the profile a link was made from |
| Remote execution of the forwarded method | Remote bilterm control plane | its own gates | "The remote host applies its own gates too" (`docs/API.md`) |
| Drawer host rows | Local UI, read-only | none | Mouse/Keys exception; Phase 79 adds the action |

## Branch audit: what is merged, per requirement and per success criterion

Evidence is from files opened this session. "Tested" means a named test exists and, per the recorded gate, passed on Linux at `2ef2846`; I did not re-run it.

| Item | Status | Where (source of truth) | Gap |
|------|--------|-------------------------|-----|
| SC1a `ctl`/`agent`/`pane`/`say --on` | Done, unit tested | `src/cli/on_flag.rs` tests `ctl_takes_on_from_anywhere_before_dashes`, `agent_and_pane_inject_on_and_others_refuse_it`, `say_with_on_becomes_a_speech_call`; `src/cli/mod.rs` `parse` | No test runs the real binary |
| SC1b RPC/MCP `on` | Done, tested | `rpc_on.rs`; `on_forwards_to_one_host_or_a_tag`, `mcp_tools_accept_on` | none |
| SC1c `monster:w1:p2`, `@gpu` resolve | Done, tested | `selector.rs`; `host_prefixed_selectors_forward_and_local_ones_do_not` (`a:w1:p2` -> `w1:p2`, `a:2` -> pane_id 2, `@GPU:p1` fans out) | none |
| SC1d unknown host prefix = clear local error | Done, tested | `on` with unknown link: `no host link named box (see :hosts list)`; a mistyped selector prefix is resolved locally and the error "says which selector failed" (`typo.contains("aa:w1:p2")`) | see Open Question 2 |
| SC1e down link still counts as a host | Done, tested | `dead` link: `rpc(&mut p, "pane.read", {"selector":"dead:p1"})` errors naming `dead`, never resolved locally | none |
| SC1f tag matching no host reported as empty match | Done as an **error**, tested | `HostLinks::resolve_target`: `format!("no host links tagged @{tag}")`; test `(r#"{"on":"@none"}"#, "no host links tagged @none")` | Wording vs criterion: Open Question 1 |
| SC2a slow call returns ticket; bounded | Done, tested | `calls.rs`: `MAX_TICKETS`, `MAX_PENDING_HOST_CALLS`, `TICKET_TTL`; `calls_tests.rs` | none |
| SC2b one result per host; partial failure normal | Done, tested | `HostResult::to_json` `{"host","ok","result"\|"error"}`; `x.boom` fan-out stays `{"results":[...]}` | none |
| SC3a no write gate => no cross-host call | Done, tested | `config_write_denied`: `Hosts(op)` denied unless `List \| Result(_)`; `forwarding_needs_the_write_gate`; `mutating_hosts_verbs_need_allow_config_write_for_api_callers_only` | none |
| SC3b ssh only, no new listener | Done per the PR record | Verification says "the PR adds no listener or socket under `src/`". I did not independently grep every added line for `bind`/`listen`; the diff file list shows no new network module | Cheap to re-check in plan A (see Validation) |
| SC4 `UNI-R01` Command + API | Done | `:hosts` in `command_registry.rs` `EXTRA`; `Action::Hosts` samples in `src/action_tests.rs` lines 567-569 | no phase-level parity test |
| SC4 Mouse + Keys | **Recorded exception**, not code | `72-VERIFICATION.md` frontmatter `uniformity_exceptions`; drawer status text in `src/wm/drawer/ops.rs` lines 183-185 | exception is not asserted by any test |
| Branch needs rebase? | **No** | merged; `origin/feat/sos-phase3` is an ancestor of `main` | none |

Quoted values the plan may rely on (read from source this session):

- `pub(super) const MAX_TICKETS: usize = 256;`, `pub(super) const MAX_PENDING_HOST_CALLS: usize = 512;`, `pub(super) const TICKET_TTL: Duration = Duration::from_secs(600);`, `const MAX_TAG: usize = 64;` `[VERIFIED: src/hosts/calls.rs:13-20]`
- `pub const MAX_CALL_WAIT: Duration = Duration::from_secs(10);` and `pub const MAX_LINKS: usize = 64;` `[VERIFIED: src/hosts/mod.rs:32,34 via grep and diff context]`
- Gate: `(!matches!(op, crate::hosts::HostsOp::List | crate::hosts::HostsOp::Result(_)) && !self.config.api.allow_config_write)` then `"host link changes and calls over the API are disabled; set [api] allow_config_write = true in config.toml"` `[VERIFIED: src/wm/wm_accessors.rs, config_write_denied]`
- `HOST_SELECTOR_METHODS` has 20 entries, `agent.approve` ... `sem.alias` `[VERIFIED: src/api/rpc_on.rs:16-37]`
- `MAX_SELECTOR_LEN: usize = 256` `[VERIFIED: src/hosts/selector.rs:9]`
- Env hook `HOSTS_COMMAND_ENV: &str = "BILTERM_HOSTS_COMMAND"` `[VERIFIED: src/hosts/mod.rs:36 via grep]`; read at `connect` time: `let template = std::env::var(HOSTS_COMMAND_ENV).ok();` `[VERIFIED: diff of src/hosts/mod.rs]`
- `HostsOp::Call { name: String, method: String, params: String, async_call: bool }` and `HostsOp::Result(String)` `[VERIFIED: src/hosts/op.rs diff]`

## Standard Stack

No new dependencies. Phase 72 is Rust on the existing crate set (`tokio`, `serde`, `ratatui`, `portable-pty`, etc. per `CLAUDE.md`). Closing work uses only what exists:

| Tool | Purpose | Note |
|------|---------|------|
| `scripts/verify.sh` | the done gate; one line, `PASS n/m` | `[CITED: AGENTS.md convention 5; script header]` |
| `scripts/ci-local.sh` | merge gate (build, verify, goldens, cargo-deny, N-1 hand-over, Windows type-check) | `[CITED: scripts/ci-local.sh header]` |
| `tests/common/mod.rs` | isolated env, deadlines instead of sleeps, visible skips | `[CITED: AGENTS.md]` |
| `src/hosts/test_support.rs` | `fake_remote`, `echo_remote` shell-script remotes | `#[cfg(all(test, unix))]`, crate-private, so integration tests under `tests/` cannot use it |

## Package Legitimacy Audit

No external packages are installed or recommended by this phase. The audit table is empty.

**Packages removed due to [SLOP] verdict:** none
**Packages flagged as suspicious [SUS]:** none

## Architecture Patterns

### System Architecture Diagram

```
 operator / agent
   |  bilterm ctl|agent|pane|say --on NAME|@tag        RPC/MCP {"on": "..."}  or  selector "monster:w1:p2"
   v                                                         |
 src/cli/on_flag.rs  (adds "on" to params; say --on => ctl speech.say)
   |  JSON-RPC over the LOCAL control socket                 |
   +---------------------------+-----------------------------+
                               v
              AutomationControlPlane::dispatch_method        (src/api/rpc_dispatch.rs)
                 dispatch_forward -> plan_forward            (src/api/rpc_on.rs)
                    |  "on" present?  -> validate target (no hosts.* nesting, link must exist)
                    |  else selector/pane_id/coord has host prefix? (HOST_SELECTOR_METHODS only)
                    |  neither -> run locally (unchanged path)
                    v
              Action::Hosts(HostsOp::Call{name, method, params, async_call:false})
                    v
              WindowManager::apply  -> config_write_denied (API callers need allow_config_write)
                    v
              execute_hosts::call_one (NAME)   |   call_many (@tag, or --async)
                    |                              |  resolve_target -> hosts, fan_out threads / submit ticket
                    v                              v
              HostLink::call  --one request in flight per link, <=10 s-->  ssh -T DEST bilterm rpc-proxy
                    v                                                       (BatchMode=yes, --no-start on reconnect)
              remote bilterm control plane (its own gates) -> reply
                    v
   one host: remote result unchanged;  @tag: {"results":[{"host","ok","result"|"error"}]};  async: {"ticket","hosts"} -> hosts.result
```

### Recommended structure for the closing work
```
tests/hosts_on_e2e.rs            # NEW (plan A): real binary, link via BILTERM_HOSTS_COMMAND -> second daemon
tests/phase72_hosts_parity.rs    # NEW (plan B): UNI-R01 matrix + the named Mouse/Keys exception
docs/user-guide/20-linked-hosts.md   # NEW (plan B): index.md currently ends at chapter 19
CHANGELOG.md                     # [Unreleased] entry (empty on main)
.planning/phases/72-.../72-VERIFICATION.md  # status human_needed -> passed after the check
```

### Pattern: everything lowers to `Action`
**What:** `on`, host selectors, `:hosts call` and `hosts.call` all end in `Action::Hosts(HostsOp::Call{..})` run through `WindowManager::apply`. `[VERIFIED: src/api/rpc_on.rs fn forward; src/api/rpc_hosts.rs]`
**When to use:** any new test should assert on that action or its `colon_form()` round trip rather than on text output.

### Pattern: how earlier phases recorded `uniformity_exceptions`
- Phase 51: `51-CONTRACT.md` lines 188-191 list numbered exceptions, each "recorded as `uniformity_exceptions` in the owning plan and asserted by name in 51-12" (the parity plan), with a short reason code (`entity-id`, `numeric`). `[VERIFIED: grep of 51-CONTRACT.md]`
- Phase 72 recorded its exception in `72-VERIFICATION.md` frontmatter (a list of strings, with reason and expiry "Expires with Phase 79"). What is missing relative to the Phase 51 pattern is the **assertion by name** in a parity test. `AGENTS.md` convention 6 permits "an entry with a reason in the exclusion table (palette parity) or the plan's `uniformity_exceptions`". `[VERIFIED: AGENTS.md lines 175-179]`
- Phase 79 criterion 3 already says its host-row action "also ends the Phase 72 mouse/key exception" (`ROADMAP.md` line 1523), so the exception has a defined end. The plan should add a test that fails when that action appears, so the exception cannot silently outlive its reason (see plan B).

### Anti-Patterns to Avoid
- **Building in the current working tree.** `git status` shows ~65 changed paths including two unmerged files (`UU docs/CODEBASE_MAP.md`, `UU docs/architecture/module-map.json`) from another session (Phase 72.2 work). Create a worktree with `scripts/worktree.sh new <name>`; do not touch `main`'s tree. `[VERIFIED: git status at session start]`
- **Adding a drawer action "just to satisfy UNI-R01".** The owner explicitly declined (built twice; 72.2 is rewriting row clicks). Do not touch `src/wm/drawer/*` or `src/input/*` drawer paths in this phase.
- **Re-planning the forwarding design.** It is merged, tested and documented in `docs/API.md` "Cross-host control".

## Don't Hand-Roll

| Problem | Don't Build | Use Instead | Why |
|---------|-------------|-------------|-----|
| Second machine in tests | a fake sshd or a new listener | `BILTERM_HOSTS_COMMAND` template + a second `bilterm` daemon in its own `BILTERM_RUNTIME_DIR` | Exercises the real `rpc-proxy`, real socket, real peer-credential check; adds no listener |
| Isolated test env, ports, temp dirs | ad hoc `std::env::temp_dir` | `tests/common/mod.rs` and the `Sandbox` pattern in `tests/rpc_proxy_e2e.rs` | Short socket paths (macOS `sun_path` 104 bytes), cleanup of stray daemons |
| Runtime files | `std::fs::write` | `src/secure_fs.rs` (`0700` dirs, `0600` atomic files, `validate_safe_name`) | ARCH rule; ticket ids already use `secure_fs::random_token_hex` |
| Name/method/selector validation | new regexes | `validate_link_name`, `validate_method`, `CallTarget::parse`, `parse_host_selector` | already bounded and tested |
| Colon-form round trip | string munging | `HostsOp::colon_form()` / `HostsOp::parse_line` | tested round trip in `src/hosts/op.rs` |

**Key insight:** the work left is *evidence*, not code. Any new production code is a smell; if the e2e test finds a defect, fix that defect minimally and say so.

## Existing seams and rules the plans must respect

- **Link layer** `[VERIFIED: src/hosts/link.rs, src/hosts/mod.rs]`: each `HostLink` is a tokio task running `ssh -T ... -- DEST sh -c '... exec bilterm rpc-proxy ...'` (argv built by `thin::transport::proxy_argv`, with `BatchMode=yes` for links). `--no-start` is added on every reconnect after the first connect (`proxy_argv("rpc-proxy", &dest, true, ever_up || attempt > 0, &opts)`). One request in flight per link. A down link answers calls immediately: `host link '{name}' is {state}{ (last_error)}`. `Caller` (new in PR #362) lets fan-out threads call without owning the link.
- **`rpc-proxy`**: `bilterm rpc-proxy [--host NAME] [--no-start]`; covered by `tests/rpc_proxy_e2e.rs` (3 tests: relay, `--no-start` without host => `EXIT_IO` and silent stdout, bad `--host ../x` => `EXIT_USAGE`). It never tests a link or `--on`. `[VERIFIED: tests/rpc_proxy_e2e.rs]`
- **Action vocabulary (ARCH-R01/UNI-R01):** every command lowers to `crate::action::Action` and runs via `WindowManager::apply` (`CLAUDE.md`). `Action::Hosts(op)` renders via `op.colon_form()` (`src/action.rs:722`) and has samples in `every_action_is_reachable_from_keymap_colon_or_rpc` (`src/action_tests.rs:567-569`). `handle_wm_key_event` must stay <= 80 lines; this phase does not touch it.
- **ARCH-R02/R04:** fields private; files target ~800-1000 lines, hard backstop 1200 (`tests/session_lessons_and_regression_suite.rs:377-381`). Largest relevant files (working tree = `main` for these, none are in the modified list): `src/api/rpc_dispatch.rs` 947, `src/main.rs` 1085 (grew +37 in PR #362; **within 115 lines of the hard backstop**, so do not add to it; the plan needs no `main.rs` edit), `src/hosts/link.rs` 448, `src/hosts/mod.rs` 346, `src/hosts/calls.rs` 223. `[VERIFIED: wc -l]`
- **secure_fs:** ticket ids are `crate::secure_fs::random_token_hex()` truncated to 32 hex chars `[VERIFIED: src/hosts/calls.rs:203-204]`. The phase writes no runtime files.
- **Write gate nuance:** `apply_automation` only applies `config_write_denied` when `confine.is_some()`, i.e. for API-origin callers; local operators (colon commands typed in the UI) are never gated (`src/wm/mod.rs:620-626`, doc comment "Local (non-API) callers are never gated"). `execute_hosts` re-checks when `wm.is_api_origin()` so API-typed keys (`pane.send_keys`) cannot bypass it. `[VERIFIED: src/wm/mod.rs, src/colon_command/execute_hosts.rs:104-110]`
- **Explorer token:** the scoped explorer HTTP token is refused `on`: `"'on' is not allowed for the explorer"` (403) `[VERIFIED: PR diff, src/api/explorer_http.rs]`. There is a diff hunk but I did not find a test named for it; plan A may add one assertion if cheap.

## Common Pitfalls

### Pitfall 1: Treating the phase as unbuilt
**What goes wrong:** a planner reading the brief writes a rebase-and-finish plan against a branch that is already merged, or re-implements `--on`.
**How to avoid:** the first task of any plan is `git merge-base --is-ancestor 7f89fdf1 main`; if true, no code porting.
**Warning signs:** a plan with tasks touching `src/api/rpc_on.rs` creation.

### Pitfall 2: Two-machine check that proves nothing
**What goes wrong:** running `--on` against a link that points at the same machine/daemon, or with `allow_config_write` left on, so the refusal path is never seen.
**How to avoid:** the runbook below makes the operator run each case on BOTH sides (gate shut: refused; gate open: result) and confirm the remote pane list differs from the local one.

### Pitfall 3: Tags cannot be set from the CLI
**What goes wrong:** `bilterm remote add NAME DEST [--port N] [--identity FILE] [--bilterm-path PATH]` has no tag option (`src/remote_cli.rs:21` usage string), but `@tag` needs `[remotes.NAME] tags = [...]` in `config.toml` (`tags: Vec<String>` in `src/remote/mod.rs:41`). A tester following only the CLI help gets `no host links tagged @gpu`.
**How to avoid:** the runbook edits `config.toml` by hand and notes that a link made with `connect X as Y` inherits `X`'s tags.

### Pitfall 4: Test hook is process-global
**What goes wrong:** `BILTERM_HOSTS_COMMAND` is read from the daemon's process env at each `connect` (`HostLinks::connect`). Setting it in the test process, not in the spawned daemon, does nothing; setting it in a shared env races other tests.
**How to avoid:** set it only on the spawned local daemon's `Command` (as `Sandbox::cmd` sets other env in `tests/rpc_proxy_e2e.rs`). The template is split on whitespace (`expand_template`), so no spaces in paths and no `VAR=x` prefix: use `env BILTERM_RUNTIME_DIR=<dir> <bilterm path> rpc-proxy`. `[VERIFIED: src/thin/transport.rs:197-203]`

### Pitfall 5: A synchronous forwarded call holds the control plane up to 10 s
**What goes wrong:** `agent.wait` mail form or `agent.events` through `on` with a long timeout stalls the local plane; documented in `docs/API.md` "Limits". A tag fan-out is parallel, so the worst case is still ~10 s, not 10 s times hosts.
**How to avoid:** verification cases use short timeouts; do not try to "fix" this here (Phase 78 owns events).

### Pitfall 6: macOS cannot build here
**What goes wrong:** an executor on this machine hits the linker error recorded above and burns time.
**How to avoid:** run builds/tests on the Linux box (the recorded gate was Linux), or fix the local CLT/SDK first. `tests/rpc_proxy_e2e.rs` also reads `/proc` for process hygiene (`tagged_pids`, `alive`), so it is effectively Linux-targeted; a new e2e test copying it inherits that.

## Code Examples

### The shape of the real-binary test (plan A), adapted from `tests/rpc_proxy_e2e.rs`
```rust
// Source: pattern of tests/rpc_proxy_e2e.rs (Sandbox::new / Sandbox::cmd / Drop); template per src/thin/transport.rs expand_template
#![cfg(unix)]
mod common;
const EXE: &str = env!("CARGO_BIN_EXE_bilterm");

// Two sandboxes: `remote` (the daemon a link reaches) and `local` (the daemon under test).
// local config.toml:   [api] allow_config_write = true
//                      [remotes.box]  destination = "box"   tags = ["gpu"]
// local daemon env:    BILTERM_HOSTS_COMMAND = "env BILTERM_RUNTIME_DIR=<remote.rt> <EXE> rpc-proxy"
// Steps (each via the real binary):
//   local: bilterm ctl hosts.connect '{"target":"box"}'           // wait for state "up" via hosts.list (deadline, no sleep loop)
//   local: bilterm ctl --on box workspace.status                   // equals remote's own workspace.status session/panes
//   local: bilterm ctl --on @gpu workspace.status                  // {"results":[{"host":"box","ok":true,...}]}
//   local: bilterm pane list --on box                              // CLI path, same data
//   local: bilterm ctl pane.read '{"selector":"box:p1"}'           // host-prefixed selector
//   local: bilterm ctl --on @none workspace.status                 // clear error, non-zero exit
//   remote: daemon stop; then --on @gpu => {"results":[{"host":"box","ok":false,"error":...}]}  (partial failure is a result)
//   gate:  rewrite config with allow_config_write = false; same calls => "allow_config_write" in the error
```
`[ASSUMED]` that `BILTERM_RUNTIME_DIR` fully isolates a second daemon and that `hosts.connect` can be driven over `ctl` against a daemon started from `Sandbox`; both are how `tests/rpc_proxy_e2e.rs` already works for one daemon. The planner should have the executor confirm with a first spike task.

### Two-machine runbook (plan C, the `human_verification` item)
Prerequisites: machine B has `bilterm` >= 3.12.0 on its PATH or `--bilterm-path` set (local `bilterm --version` prints `bilterm 3.12.0`); key or agent ssh login from A to B with no prompt (`bilterm remote check B` must pass; links run `BatchMode=yes`).
1. On A, `config.toml`: `[remotes.B]` with `destination`, `tags = ["gpu"]`; `[api] allow_config_write = true`. Start (or restart) A's host.
2. `:hosts connect B`; `:hosts list` shows `up`. `bilterm ctl hosts.list` agrees.
3. `bilterm ctl --on B workspace.status` returns B's session, not A's. `bilterm pane list --on B`, `bilterm agent list --on B`.
4. `bilterm ctl pane.read '{"selector":"B:p1"}'` reads B's pane 1. `... '{"selector":"@gpu:p1"}'` returns `{"results":[...]}`.
5. `bilterm say --on B "hello"` (speaks on B).
6. `bilterm ctl hosts.call '{"name":"@gpu","method":"workspace.status","async":true}'` returns a ticket; `hosts.result` reads `pending` then `done`.
7. Stop B's bilterm host (or drop the network): `--on @gpu` still returns a `results` array with `"ok":false` and ssh's own reason for B; `--on B` returns an error naming B and `down`; B returns to `up` by itself after restart (backoff 1 s to 30 s).
8. Gate shut: set `allow_config_write = false`, repeat step 3: refused with `allow_config_write`; `hosts.list` and `hosts.result` still work.
9. Mistyped prefix `bB:p1` resolves locally and fails naming `bB:p1`.
10. Record the date, versions of both ends, and pass/fail per step in `72-VERIFICATION.md`.
`[ASSUMED]` that `bilterm ctl` over the local socket is treated as an API-origin (gated) caller; the test `forwarding_needs_the_write_gate` proves the gate for the control-plane entry used by RPC, and step 8 is exactly the check that settles it for the CLI.

## State of the Art

| Old approach | Current approach | When | Impact |
|--------------|------------------|------|--------|
| `hosts.call` blocks the control plane up to 10 s, one host | async ticket + `@tag` fan-out in threads | PR #362 | slow work no longer needs to hold the plane (sync `on` still does) |
| Host links only reachable via `:hosts` / `hosts.call` | `on` on every method, `--on`, host-prefixed selectors | PR #362 | one command surface for local and remote |

**Deferred (not this phase):** async `on`, nested links, remote event subscription (Phases 78-79).

## Assumptions Log

| # | Claim | Section | Risk if Wrong |
|---|-------|---------|---------------|
| A1 | `bilterm ctl` over the local socket is gated like other API callers, so `--on` needs `allow_config_write = true` | Runbook | Operator CLI use would be ungated (bigger issue) or blocked unexpectedly; runbook step 8 settles it |
| A2 | `BILTERM_RUNTIME_DIR` isolates a second daemon well enough to act as "machine B" in one test | Code Examples | Plan A needs a different stand-in (a container, or the Linux box with a second user) |
| A3 | Tag-matching-nothing as an error satisfies "reported as an empty match" | Branch audit | Owner may want `{"results":[]}`; see Open Question 1 |
| A4 | `scripts/verify.sh --only unit --match <pat>` narrows the unit stage as the header says | Validation | Slower feedback loop only |
| A5 | The recorded Linux `CI-LOCAL PASS` at `2ef2846` still holds on `main` (merge `dd2ef7b0` and later docs-only commits) | Summary | A regression from the later merge of `main` into the branch (`2ef28462`) would be invisible; plan A's first task should run `scripts/verify.sh` on a Linux worktree |

## Open Questions

1. **Empty tag: error or empty result?**
   - Known: a tag with no matching link returns the error `no host links tagged @none` (`resolve_target`), for `on`, `hosts.call` and selectors alike. The roadmap says "reported as an empty match".
   - Unclear: whether the owner means an error or `{"results":[]}`.
   - Recommendation: keep the error. An empty `results` array reads as success and hides a mistyped tag; the criterion is met by "reported". Ask the owner once at the start of the checkpoint plan; if they want an empty result, it is a two-line change in `execute_hosts::call_many` plus tests, but it also changes the documented behaviour in `docs/API.md`.
2. **What counts as "unknown host prefix gives a clear local error"?**
   - Known: with `on`, an unknown link errors clearly. With a selector, a mistyped host is *resolved locally* and the local error names the whole selector (documented precedence: "Anything else, including a mistyped host name, is resolved on this host").
   - Unclear: whether the criterion wants a host-specific message for `aa:w1:p2`.
   - Recommendation: accept as built (a host-specific message would need to guess that `aa` was meant as a host, which conflicts with local agent names like `@claude-2`). State this reading in the parity test.
3. **Where does the second machine come from?** I could not tell whether the owner has a reachable second host with `bilterm` installed; I deliberately did not read `~/.ssh/config` or `[remotes.*]` (private). Plan C is a human checkpoint; plan A is the substitute that needs no second machine.

## Environment Availability

| Dependency | Required By | Available | Version | Fallback |
|------------|------------|-----------|---------|----------|
| `ssh` client | link transport, runbook | yes (`/usr/bin/ssh`) | not probed | none needed |
| `bilterm` binary on PATH | runbook (this machine) | yes (`~/.local/bin/bilterm`) | 3.12.0 | build from worktree |
| `cargo` / Rust 1.90 | build, tests | present but **cannot link on this macOS** | cargo 1.90.0 | use the Linux CI box or fix CLT SDK |
| `docker` | possible Linux stand-in | yes (`~/.rd/bin/docker`) | not probed | n/a |
| Second machine with `bilterm` >= 3.12.0 + ssh key login | SOS-01..05 two-machine check | unknown | unknown | plan A stand-in (does not replace the human check) |
| `/proc` | `tests/rpc_proxy_e2e.rs` style cleanup | Linux only | n/a | copy its fallback behaviour, accept weaker cleanup on macOS |

**Missing dependencies with no fallback:** a second real machine (blocks only the final human check).
**Missing dependencies with fallback:** a working local toolchain (use Linux).

## Validation Architecture

`workflow.nyquist_validation` is `true` in `.planning/config.json`, so this section applies.

### Test Framework
| Property | Value |
|----------|-------|
| Framework | Rust built-in tests + `tokio::test`; integration tests in `tests/*.rs` with `tests/common/mod.rs` |
| Config file | none; `scripts/verify.sh` is the runner (`[CITED: script header]`) |
| Quick run command | `scripts/verify.sh --quick` (clippy + unit); narrower: `scripts/verify.sh --only unit --match rpc_on` `[ASSUMED A4]` |
| Full suite command | `scripts/verify.sh`; merge gate `scripts/ci-local.sh` |
| Single integration stage | `scripts/verify.sh --only t:hosts_on_e2e` (stages are `t:<tests file stem>`; new files are picked up automatically `[CITED: AGENTS.md]`) |
| Read the result | one line; on FAIL read only `target/verify/<stage>/fail.txt`, then `log` |

### Phase Requirements -> Test Map
| Req ID | Behavior | Test Type | Automated Command | File Exists? |
|--------|----------|-----------|-------------------|-------------|
| SOS-01 | `--on` on ctl/agent/pane/say, errors for unknown host and empty tag | unit + new e2e | `scripts/verify.sh --only unit --match on_flag` ; `--only t:hosts_on_e2e` | unit yes (`src/cli/on_flag.rs`), e2e Wave 0 |
| SOS-02 | RPC/MCP `on` under write gate | unit | `--only unit --match rpc_on` | yes (`src/api/rpc_on_tests.rs`) |
| SOS-03 | async ticket, bounded, `hosts.result` | unit | `--only unit --match calls` | yes (`src/hosts/calls_tests.rs`, `rpc_hosts.rs`) |
| SOS-04 | one result per host, partial failure is a result | unit + new e2e | same; e2e stops the remote then re-calls | unit yes, e2e Wave 0 |
| SOS-05 | `monster:w1:p2`, `@gpu` selectors | unit | `--only unit --match selector` | yes (`src/hosts/selector_tests.rs`) |
| UNI-R01 | Command + API reach the same `Action`; Mouse/Keys exception asserted by name | integration | `--only t:phase72_hosts_parity` | Wave 0 |
| SC3 | no new listener | static check | `rg -n "TcpListener::bind\|UnixListener::bind\|\.listen\(" $(git diff --name-only 4b1a5e43 dd2ef7b0 -- src)` returns nothing new | one-off, in plan A |
| (human) | two real machines, runbook above | manual | `checkpoint:human-verify` | `72-VERIFICATION.md` |

### Sampling Rate
- **Per task commit:** `scripts/verify.sh --quick`
- **Per wave merge:** `scripts/verify.sh` (full)
- **Phase gate:** `scripts/ci-local.sh` PASS on Linux, then the human check, before `/gsd-verify-work`

### Wave 0 Gaps
- [ ] `tests/hosts_on_e2e.rs`: real binary, link to a second isolated daemon via `BILTERM_HOSTS_COMMAND`; covers SOS-01/04 end to end and gate refusal
- [ ] `tests/phase72_hosts_parity.rs`: `UNI-R01` matrix for `hosts.call`/`hosts.result`/`on`/`:hosts`; names the Mouse/Keys exception and asserts drawer host rows stay view-only (status text names `:hosts`), so the exception cannot outlive Phase 79 unnoticed
- [ ] A Linux worktree build to confirm A5 (`scripts/worktree.sh new sos72-close`)

## Security Domain

`security_enforcement` is not set to `false` in the config, so it applies. `[VERIFIED: .planning/config.json read; key absent in the first 30 lines, treat as enabled]`

### Applicable ASVS Categories

| ASVS Category | Applies | Standard Control |
|---------------|---------|-----------------|
| V2 Authentication | no (ssh keys, no new credential store) | `BatchMode=yes`; `bilterm remote check` |
| V3 Session Management | tickets only | 128-bit random hex ticket (`random_token_hex`, truncated to 32 chars), TTL 600 s, bounded table |
| V4 Access Control | yes | `[api] allow_config_write` gate in `config_write_denied`; explorer scoped token refused `on`; remote host applies its own gates and same-user peer-credential check (`swarm-of-swarms.md` security notes) |
| V5 Input Validation | yes | `validate_link_name`, `validate_method` (`[A-Za-z0-9_.]`), `CallTarget::parse` (tag charset, 64 max), `parse_host_selector` (256 bytes, no control chars, no leading `-`), params parsed and re-serialised, never spliced |
| V6 Cryptography | no | ssh |
| V12/V13 Resources | yes | 64 links, 256 tickets, 512 pending host calls, 10 s call cap, bounded reply size (`reply too large or truncated`) |

### Known Threat Patterns

| Pattern | STRIDE | Standard Mitigation |
|---------|--------|---------------------|
| API caller without write permission reaches other machines | Elevation | write gate on every `Hosts` op except `List`/`Result`; `forwarding_needs_the_write_gate` |
| Scoped explorer token pivots to other hosts via `on` | Elevation | explicit 403 in `explorer_http.rs` |
| Remote-controlled text (titles, errors) injects terminal escapes | Tampering | `sanitize_display` in drawer rows and in `summary()` (`crate::vt::sanitize_display(.., 60)`) |
| Ticket guessing to read another caller's result | Info disclosure | 128-bit token; low residual risk because any API caller already has `hosts.list` |
| Flooding with async calls | DoS | ticket and pending caps; `too many host calls in flight` |
| Selector with leading `-` or control chars reaching ssh/remote | Injection | rejected in `parse_host_selector`; destinations validated (no leading `-`, no whitespace) |
| `BILTERM_HOSTS_COMMAND` replaces ssh with an arbitrary command | Tampering | trust equals the user's own process environment (not attacker-reachable over the API); worth one line in the user-guide chapter |

## Sources

### Primary (HIGH confidence): read this session
- `src/api/rpc_on.rs`, `rpc_on_tests.rs`, `rpc_hosts.rs`; `src/hosts/calls.rs`, `selector.rs`, `test_support.rs`, `op.rs` (diff), `mod.rs` (diff), `link.rs` (diff); `src/cli/on_flag.rs`, `src/cli/mod.rs` (diff); `src/main.rs` (diff); `src/colon_command/execute_hosts.rs`; `src/wm/wm_accessors.rs` (`config_write_denied`), `src/wm/mod.rs` (`apply_automation`); `src/thin/transport.rs` (`expand_template`, `proxy_argv`); `tests/rpc_proxy_e2e.rs`
- `.planning/ROADMAP.md` (Phase 72, 72.2, 79), `REQUIREMENTS.md` (SOS-01..05, UNI-R01), `STATE.md`, `72-VERIFICATION.md`
- `docs/plans/swarm-of-swarms.md`, `docs/API.md` "Cross-host control", `AGENTS.md` conventions 5-6, `CLAUDE.md`, `.planning/phases/51-ui-tweaks-and-command-parity/51-CONTRACT.md` (exception pattern)
- git: `merge-base --is-ancestor`, `log`, `show --stat`, `diff --stat 4b1a5e43 dd2ef7b0`

### Secondary / Tertiary
- None. No web or library-docs lookups were needed: this phase uses only in-repo code and ssh. No new packages, so no Context7 or registry checks apply.

## Metadata

**Confidence breakdown:**
- Branch/merge status and per-requirement code state: HIGH (git plus source read)
- Test pass status: MEDIUM (recorded gate, not re-run; local build impossible)
- Standard stack: HIGH (no change)
- Closing-plan recommendations: MEDIUM (judgement; A1/A2 need a spike)

**Research date:** 2026-12-24
**Valid until:** 2026-12-31 (fast-moving: Phase 72.2 is editing the same working tree and `docs/CODEBASE_MAP.md`/`module-map.json` are mid-merge there)

## Project Constraints (from CLAUDE.md)

- Read `AGENTS.md` and `docs/DEVELOPER_AND_AGENT_GUIDE.md` first.
- Every `src/**/*.rs` file targets ~800-1000 lines (`ARCH-R04`, soft; hard backstop 1200). `src/main.rs` is at 1085: do not add to it.
- `handle_wm_key_event` <= 80 lines (`ARCH-R01`); not touched here.
- All user-triggerable commands/keybindings/RPC calls lower to `Action` and run via `WindowManager::apply` (`src/colon_command/execute_wm.rs`).
- `WindowManager` and `CompositePane` fields private (`ARCH-R02`); pane removal only via `WindowManager::remove_pane(id)`; command submission only via `CompositePane::submit_command(&mut self)`.
- Runtime dirs and files go through `src/secure_fs.rs` (`0700` dirs, `0600` atomic files, `validate_safe_name`).
- Verification: run `scripts/verify.sh` and read its single output line; on FAIL read only `target/verify/<stage>/fail.txt`, then `log`. Always pass `-q` to cargo. Merge gate is `scripts/ci-local.sh`; do not push to "see if CI passes".
- Headless tests: `WindowManager::new_headless(cols, rows)` and `CompositePane::new_headless(id, title, cols, rows)`.
- Worktrees via `scripts/worktree.sh new <name> [branch]`, not under `/tmp`.
- Global: new repos get Apache-2.0 (not relevant here).
