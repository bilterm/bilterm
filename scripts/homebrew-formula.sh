#!/usr/bin/env bash
# Render the Homebrew formula for a published release. Writes a file; publishes nothing.
#
# Usage: scripts/homebrew-formula.sh vX.Y.Z [--sums FILE] [--out FILE]
#   --sums FILE  read checksums from FILE instead of downloading the release's SHA256SUMS
#   --out FILE   output path (default: target/homebrew/bilterm.rb)
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REPO="${BILTERM_GITHUB_REPO:-bilterm/bilterm}"
TAG=""; SUMS=""; OUT="$ROOT/target/homebrew/bilterm.rb"

while [[ $# -gt 0 ]]; do
    case "$1" in
        --sums) SUMS="${2:?--sums needs a file}"; shift 2 ;;
        --out) OUT="${2:?--out needs a file}"; shift 2 ;;
        v*) TAG="$1"; shift ;;
        *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
done
[[ "$TAG" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "usage: $0 vX.Y.Z [--sums FILE] [--out FILE]" >&2; exit 2; }

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
if [[ -z "$SUMS" ]]; then
    curl -fsSL "https://github.com/$REPO/releases/download/$TAG/SHA256SUMS" -o "$TMP/SHA256SUMS"
    SUMS="$TMP/SHA256SUMS"
fi

args=(-e "s|@TAG@|$TAG|g" -e "s|@REPO@|$REPO|g")
for triple in aarch64-apple-darwin x86_64-apple-darwin aarch64-unknown-linux-musl x86_64-unknown-linux-gnu; do
    file="bilterm-$TAG-$triple.tar.gz"
    sha="$(awk -v f="$file" '$2 == f || $2 == "*" f { print $1 }' "$SUMS")"
    [[ "$sha" =~ ^[0-9a-f]{64}$ ]] || { echo "error: no single checksum for $file in SHA256SUMS" >&2; exit 1; }
    key="${triple//-/_}"
    args+=(-e "s|@SHA_${key^^}@|$sha|g")
done

mkdir -p "$(dirname "$OUT")"
sed "${args[@]}" "$ROOT/packaging/homebrew/bilterm.rb.in" > "$OUT"
echo "wrote $OUT"
