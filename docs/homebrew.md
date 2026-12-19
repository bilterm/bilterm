# Homebrew

bilterm is packaged for Homebrew through a personal tap. The tap is `bilterm/homebrew-tap`; it carries bilterm 3.10.0. Tested on Linux x86_64 only: macOS and Linux arm64 installs are not yet verified.

## Install

```bash
brew install bilterm/tap/bilterm
brew upgrade bilterm
brew uninstall bilterm
```

macOS (arm64, x86_64) and Linux (arm64, x86_64) get the prebuilt release archive, checked
against its SHA-256. The arm64 Linux build is the static musl one.

## Maintainer: first-time setup

The tap already exists (created once with):

```bash
gh repo create bilterm/homebrew-tap --public --add-readme \
  --description "Homebrew formulae for bilterm"
```

## Maintainer: publish a release

Run this only after the release has all its archives and `SHA256SUMS`, that is, after the
`release-binaries` workflow and `scripts/build-release-assets.sh vX.Y.Z --upload`.

```bash
scripts/homebrew-publish.sh vX.Y.Z          # dry run: shows the formula diff
scripts/homebrew-publish.sh vX.Y.Z --push   # publishes it
```

The formula embeds checksums. If an archive of a published tag is rebuilt, run the publish
step again, or installs will fail with a checksum mismatch.

## Test the formula without publishing

```bash
scripts/homebrew-formula.sh vX.Y.Z
brew tap-new local/bilterm-test
cp target/homebrew/bilterm.rb "$(brew --repository local/bilterm-test)/Formula/"
brew trust local/bilterm-test
brew install local/bilterm-test/bilterm
brew test local/bilterm-test/bilterm
brew audit --strict --formula local/bilterm-test/bilterm
brew uninstall bilterm && brew untap local/bilterm-test
```

## homebrew/core

`brew install bilterm` without a tap needs inclusion in `homebrew/core`. That is not
possible yet:

- A self-submission needs at least 225 stars, 90 forks or 90 watchers
  ([Package Acceptance Policy](https://docs.brew.sh/Package-Acceptance-Policy)).
- It must build from source, so it needs a second formula that uses `depends_on "rust"`
  ([Acceptable Formulae](https://docs.brew.sh/Acceptable-Formulae)).

## Not covered

- `Bilterm.app` is not copied into `/Applications`; the formula prints how to do it. A
  cask would do this better, but unsigned apps are blocked by Gatekeeper when installed
  from a cask. It needs Developer ID signing and notarisation first.
- The man page is not in the release archives, so Homebrew does not install it.
