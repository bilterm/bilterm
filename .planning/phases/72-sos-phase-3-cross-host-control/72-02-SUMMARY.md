# 72-02 Summary: parity matrix and user docs

Run on macOS (Darwin 27.2.0, arm64). No Linux host was used.

- `tests/phase72_hosts_parity.rs` (seven tests) and `scoped_token_cannot_reach_other_hosts_with_on` in `tests/explorer_http.rs`: pass.
- CHANGELOG bullet, user guide chapter 20, index entry, `docs/API.md` sentence, ROADMAP criterion 1 wording.

## Deviations from the plan

- The tests build their runtime after the one environment write instead of using `#[tokio::test]`.
- The chapter states that `[remotes.NAME]` needs a `name` key and that CLI error replies exit 0.
- `docs/API.md` says the empty-tag error applies to `hosts.call` and `on`. In a selector such a tag is resolved locally, so the plan's "and tag selectors" would have been wrong.
- No `src/` change.

## Names in chapter 20 and where they were checked

`bilterm remote add|check`, `--port`, `--identity`, `--bilterm-path` (`src/remote_cli.rs`); `:hosts` verbs (`src/hosts/op.rs`, `src/ui/help_catalog.rs`); `--on` (`src/cli/on_flag.rs`); `on`, selectors (`src/api/rpc_on.rs`); `hosts.call`, `hosts.result` (`src/api/rpc_hosts.rs`); limits and `no host links tagged @x` (`src/hosts/calls.rs`, `src/hosts/mod.rs`, `src/hosts/link.rs`); gate message (`src/wm/wm_accessors.rs`); `BILTERM_HOSTS_COMMAND` (`src/hosts/mod.rs`).
