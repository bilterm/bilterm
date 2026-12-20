#!/usr/bin/env bash
# Put the formula for a release into the Homebrew tap. Dry run unless --push is given.
#
# Usage: scripts/homebrew-publish.sh vX.Y.Z [--push]
#   BILTERM_HOMEBREW_TAP  tap repository (default: bilterm/homebrew-tap). It must exist.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TAP="${BILTERM_HOMEBREW_TAP:-bilterm/homebrew-tap}"
TAG=""; PUSH=0
for a in "$@"; do
    case "$a" in
        --push) PUSH=1 ;;
        v*) TAG="$a" ;;
        *) echo "unknown argument: $a" >&2; exit 2 ;;
    esac
done
[[ -n "$TAG" ]] || { echo "usage: $0 vX.Y.Z [--push]" >&2; exit 2; }

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
"$ROOT/scripts/homebrew-formula.sh" "$TAG" --out "$TMP/bilterm.rb"

if ! gh repo clone "$TAP" "$TMP/tap" -- --quiet 2>/dev/null; then
    echo "error: cannot clone $TAP (create it first: docs/homebrew.md)" >&2
    exit 1
fi
mkdir -p "$TMP/tap/Formula"
cp "$TMP/bilterm.rb" "$TMP/tap/Formula/bilterm.rb"
git -C "$TMP/tap" add Formula/bilterm.rb
if git -C "$TMP/tap" diff --cached --quiet; then
    echo "$TAP already has the $TAG formula; nothing to do"
    exit 0
fi
git -C "$TMP/tap" --no-pager diff --cached

if [[ $PUSH -eq 0 ]]; then
    echo "dry run: nothing pushed. Re-run with --push to publish to $TAP."
    exit 0
fi
git -C "$TMP/tap" commit --quiet -m "bilterm ${TAG#v}"
git -C "$TMP/tap" push --quiet origin HEAD
echo "published bilterm ${TAG#v} to $TAP"
