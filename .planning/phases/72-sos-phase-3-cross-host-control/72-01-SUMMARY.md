# 72-01 Summary: real-binary end-to-end test of cross-host control

Run on macOS (Darwin 27.2.0, arm64), branch `sos72-close` from `1c0bd3d2`. No Linux host was used.

- `tests/hosts_on_e2e.rs`: eight tests, a second isolated daemon standing in for machine B.
- A1: `bilterm ctl` is gated by `[api] allow_config_write`.
- A2: isolated. Each daemon reports its own pid and a socket under its own runtime dir. `daemon start main` works; `[hosts] autoconnect` brings the link up.
- A5: see the PR for the full `scripts/verify.sh` line (macOS, not the recorded Linux gate).
- Static no-listener check (`src` lines added since `4b1a5e43` that bind or listen): 0.
- Not run: `linking_adds_no_listener` (reads `/proc`, Linux only; reported as SKIPPED).

## Deviations from the plan

- The plan's `[remotes.box]` config lacks the required `name` key; the test sets it.
- `bilterm ctl`, `pane` and `agent` exit 0 on a JSON-RPC error reply, so failures are asserted on the reply envelope. Behaviour unchanged.
- `pane.read` carries no `pane_key`, so the selector test marks the remote pane's text instead.
- `say` runs with silent stub players on `PATH`.
- No `src/` change.
