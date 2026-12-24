---
phase: 72-sos-phase-3-cross-host-control
verified: 2026-12-24T00:00:00Z
status: human_needed
score: 4/4 success criteria met in code (criterion 4 by recorded exception)
requirements: [SOS-01, SOS-02, SOS-03, SOS-04, SOS-05]
uniformity_exceptions:
  - "Mouse and Keys: cross-host calls (`hosts.call`, `--on`, `on`, host selectors) have no mouse or key path. Host, remote-session and remote-pane rows in the drawer stay view-only and show a status message that names the `:hosts` command. Reason: Phase 72.2 is reworking drawer row clicks, and Phase 79 already requires a mouse and key action ('Open here') on the same rows; an interim action would be built twice. Accepted by owner 2026-12-24. Expires with Phase 79."
human_verification:
  - "Two real machines linked over ssh: run `--on NAME`, `--on @tag` and a host-prefixed selector; stop one host and confirm a per-host failure in the tag result."
---

# Phase 72 Verification: SOS Phase 3, Cross-Host Control

Shipped in PR #362 (merge `dd2ef7b`, branch head `2ef2846`) without a GSD plan; this file is the as-built record.

| # | Success criterion | Result | Evidence |
|---|---|---|---|
| 1 | `--on`, `on` param, host selectors, clear errors | Met | `src/api/rpc_on.rs`, `src/cli/on_flag.rs`, `src/hosts/selector.rs`; `src/api/rpc_on_tests.rs` (down link stays a host, unknown link, empty tag, mistyped prefix fails locally) |
| 2 | Bounded tickets, one result per host | Met | `src/hosts/calls.rs` (256 tickets, 512 pending host calls); `src/hosts/calls_tests.rs`, `src/api/rpc_hosts.rs` tests |
| 3 | Write gate; ssh only, no new listener | Met | `forwarding_needs_the_write_gate`; the PR adds no listener or socket under `src/` |
| 4 | `UNI-R01` paths | Met by exception | Command and API paths exist; Mouse and Keys: see `uniformity_exceptions` above |

**Gate:** `scripts/ci-local.sh` at `2ef2846` on Linux: CI-LOCAL PASS (`verify` 295/295, `goldens` 11, `deny`, `n1`, `windows` type-check).

**Deferred:** the automated tests use a fake remote. The check in `human_verification` has not been run. On 2026-12-24 the owner chose to close the phase without it; it is carried in `.planning/STATE.md` under Deferred Items, and `status` stays `human_needed` until it is run.
