# Workspace export, import and repository records

Status: PROPOSED (2026-12-12). Nothing here is implemented.

## 1. Goal

Save a bilterm setup to one file or folder and bring it back elsewhere: backup, moving to
another machine, setting up a new workstation, sharing with other people. Record the git
remotes each session works in, so that list can be fed into later research and tooling.

## 2. What exists today

| Item | Where | Portable? |
|---|---|---|
| Config (`config.toml`: keys, UI, `[agents]`, `[remotes]`) | XDG config dir | Mostly; absolute paths and hosts are machine-specific |
| Saved sessions (`<name>.toml`, format v2) | `session_dir`, default `$XDG_STATE_HOME/bilterm/sessions` | Cwds are absolute; holds scrollback, history, prompt and yank text |
| `session_order.toml`, `layout_profile_meta.toml` | same directory | Yes |
| Command and clipboard history | `history_dir` | Private; not for sharing |
| Git remotes per session | not recorded | n/a |

There is no export or import command for any of this.

## 3. Bundle format

A directory, or a `.tar.gz` of it, so it can be read, diffed and kept in git:

```
bilterm-bundle/
  manifest.toml          # bundle version, bilterm version, profile, created, file list with sha256
  config/config.toml     # filtered (section 5)
  layouts/<name>.toml    # layout only: split tree, geometry, window names, colors, cwd, shell
  sessions/<name>.toml   # full saved session (backup profile only)
  repos.toml             # repositories and remotes per session (section 4)
```

`bundle_version` is separate from the session `format_version`. A newer bundle is refused with a
message, the same way a newer session file is today.

## 4. Git remotes per session

### 4.1 Capture

- At checkpoint and at export, walk up from each pane's cwd to the nearest `.git`.
- Read `config` and `HEAD` as files (`.git` file and `commondir` for worktrees). Do not run
  `git`: a repository's config can name programs that `git` would execute.
- Same limits as other disk reads: regular files only, size cap, bounded walk depth.
- Run it off the UI tick.

### 4.2 Stored form

```toml
[[sessions.research.repos]]
path = "~/src/ai/bilterm"
remotes = { origin = "https://github.com/bsommers/bilterm.git" }
branch = "main"
head = "700204e"
source = "detected"        # detected | pinned
panes = [1, 4]
last_seen = "2026-12-12T13:00:00Z"
```

- Credentials are stripped from URLs (`https://user:token@host/...` becomes
  `https://host/...`); query strings and fragments are dropped.
- A session keeps repos it has seen (capped, oldest dropped) so a `cd` elsewhere does not erase
  the record.
- Pinned entries are never dropped: `:session repo add <url|path>`, `:session repo remove <n>`.
- `[sessions] record_repos = true` turns detection on or off.
- "repos" is the term throughout; "remotes" already means SSH hosts.

### 4.3 Use

- `:session repo list` and `bilterm repos [--session S] [--json]`: one list of repositories,
  remotes, branch and last use, as input for research agents and scripts.
- RPC `session.repos` and an MCP tool with the same data.
- On import, missing repositories are listed with their clone commands. Cloning happens only
  with `--clone` and a confirmation.

## 5. Export profiles and privacy

| Content | `share` (default) | `backup` |
|---|---|---|
| Layouts, window names, themes | yes | yes |
| Config | without `[remotes]` hosts, `font_files`, custom dirs | full |
| Cwds | rewritten to `~/...`; outside home: basename | `~/...` or absolute |
| Running commands | agent or program name only | full, secret-looking lines dropped |
| Agent conversation ids, resume flags | no | yes |
| Scrollback, history, prompt and yank text | no | only with `--with-history` |
| Repos | remotes and branch, no local paths | full |

- `share` is the default because a mistake there is the costly one.
- Command text goes through `pane::redact::classify`. It is a filter for known shapes, not a
  guarantee; export prints what it included and says to read it before sharing.
- Private repository names are themselves sensitive: `--no-repos` omits them.
- Files are written `0600` through `secure_fs`.

## 6. Import

An imported bundle is untrusted input.

- `bilterm import <bundle> --dry-run` (also what runs first without `--yes`): shows what would
  be added, replaced or skipped, plus missing directories, programs and repositories.
- Nothing from a bundle runs. Imported commands are parked (the existing restore "parked"
  state) until the user launches them.
- Config is merged per key. Keys that execute or widen access (keybindings with shell
  commands, `[agents]` programs, `[remotes]`, `[api]`) are listed one by one and skipped unless
  `--trust`.
- Names pass `validate_safe_name`; no absolute paths, `..` or symlinks from the archive; size
  and entry-count caps.
- Existing sessions are not overwritten: they are renamed (`name-2`) unless `--replace`, which
  keeps a `.bak`.
- `--map OLD=NEW` rewrites directory prefixes for a different home or source tree layout.

## 7. Surfaces

All lower to `Action` and `WindowManager::apply`.

- CLI: `bilterm export [--profile share|backup] [--session S]... [-o PATH]`,
  `bilterm import PATH [--dry-run] [--map A=B] [--clone]`, `bilterm repos`.
- TUI: `:bundle export`, `:bundle import`, `:session repo list|add|remove`.
- RPC and MCP: export and `session.repos` are read operations; import needs
  `[api] allow_config_write`.

## 8. Phases

| Phase | Content | Done when |
|---|---|---|
| E1 | Repo detection, `repos.toml` data model, `:session repo`, `bilterm repos --json` | Worktree, submodule, credential-URL and hostile `.git` fixtures pass |
| E2 | Export with both profiles and manifest | Planted secrets and home paths are absent from a `share` bundle |
| E3 | Import with dry run, parking, merge rules, path mapping | Export, then import into empty XDG dirs, gives the same layouts; hostile archives refused |
| E4 | New-workstation flow: `--clone`, missing-program report, user guide | Fresh machine to working layout from one bundle |
| E5 | Later: scheduled backup, bundle in a private git repo, encrypted bundle | Separate decision |

E1 is useful on its own and comes first.

## 9. Open questions

1. Should detection be on by default? Proposed: yes, data stays local until export.
2. Should `backup` be encrypted (for example with `age`) from the start? Proposed: no, E5.
3. Should sharing support a single session by default rather than all? Proposed: `share`
   requires `--session` or `--all`.
4. Is per-conversation history wanted in a backup? Agent conversations live in each agent's own
   files and are out of scope here; only their ids are recorded.
