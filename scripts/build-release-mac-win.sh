#!/usr/bin/env bash
# ==============================================================================
# Bilterm — Build & attach macOS / Windows release archives (run on the right OS)
# ==============================================================================
# The Linux-hosted `build-release-assets.sh` (cargo-zigbuild) cannot link the
# native macOS GUI (needs CoreFoundation/AppKit/QuartzCore from a macOS SDK).
# Run this script ON A MAC to build and attach the macOS archives to an existing
# GitHub release; run it with `--windows` / `--windows-arm64` in Git Bash on
# Windows to build the native MSVC archives (either arch builds on either host
# when the VS ARM64 + x64 toolsets are installed). From a Mac, use
# `build-windows-vm.sh` to drive a Windows 11 ARM VM (win-devvm) instead.
#
# Usage:
#   ./scripts/build-release-mac-win.sh [vX.Y.Z] [--upload] [--windows] [--windows-arm64] [--no-build] [--dos] [--dry-run]
#
#   vX.Y.Z           Release tag (default: v<version in Cargo.toml>). Checked out clean
#                    in a temporary git worktree so local changes never leak in.
#   --upload         Run `gh release upload --clobber` and refresh SHA256SUMS.
#   --windows        Build x86_64-pc-windows-msvc instead of the macOS targets.
#   --windows-arm64  Build aarch64-pc-windows-msvc (combinable with --windows).
#   --no-build       Skip building; upload archives already in the dist dir
#                    (e.g. pulled back from a VM). Implies nothing without --upload.
#
#   --dos            DOS-mode variant: adds the `dos` cargo feature (appended to
#                    $BILTERM_FEATURES; BILTERM_FEATURES=dos is equivalent), names archives
#                    bilterm-<tag>-dos-<triple>.* and SKIPS the unversioned
#                    `bilterm-<triple>.*` aliases so `latest` assets are never replaced.
#   --dry-run        Print the cargo commands and archive names; build nothing.
#
#   CARGO_TARGET_DIR is honoured (keeps the build cache between runs).
#
# Output: target/release-dist/<tag>/ (same names the installers expect:
#   bilterm-<triple>.tar.gz|zip  and  bilterm-<tag>-<triple>.tar.gz|zip)
# macOS archives also carry Bilterm.app (Info.plist + Bilterm.icns) and icons/; Windows
# archives carry icons/bilterm.ico (the exe embeds it too, via build.rs).
# ==============================================================================
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=lib/release-dos.sh
source "$REPO_ROOT/scripts/lib/release-dos.sh"
# shellcheck source=lib/release-icons.sh
source "$REPO_ROOT/scripts/lib/release-icons.sh"
REPO="${BILTERM_GITHUB_REPO:-bilterm/bilterm}"
TAG=""; UPLOAD=0; BUILD=1; WIN_TRIPLES=(); DRY=0
for a in "$@"; do
    case "$a" in
        --upload) UPLOAD=1 ;;
        --no-build) BUILD=0 ;;
        --dos) ;;
        --dry-run) DRY=1 ;;
        --windows) WIN_TRIPLES+=(x86_64-pc-windows-msvc) ;;
        --windows-arm64) WIN_TRIPLES+=(aarch64-pc-windows-msvc) ;;
        v*) TAG="$a" ;;
        *) echo "unknown argument: $a" >&2; exit 2 ;;
    esac
done
release_dos_init "$@"
TAG="${TAG:-v$(awk -F'"' '/^version = / {print $2; exit}' "$REPO_ROOT/Cargo.toml")}"
WINDOWS=0; [[ ${#WIN_TRIPLES[@]} -gt 0 ]] && WINDOWS=1

if [[ $DRY -eq 1 ]]; then
    if [[ $WINDOWS -eq 1 ]]; then dry_triples=("${WIN_TRIPLES[@]}"); ext=zip
    else dry_triples=(aarch64-apple-darwin x86_64-apple-darwin); ext=tar.gz; fi
    for t in "${dry_triples[@]}"; do
        echo "cargo build --release --target $t $(release_cargo_feature_args)"
        echo "  archive: $(release_archive_name "$TAG" "$t").$ext"
        alias_n="$(release_alias_name "$t")"
        if [[ -n "$alias_n" ]]; then echo "  alias:   $alias_n.$ext"; else echo "  alias:   (skipped for DOS)"; fi
    done
    exit 0
fi

if [[ $BUILD -eq 1 && $WINDOWS -eq 0 && "$(uname -s)" != "Darwin" ]]; then
    echo "error: macOS targets must be built on macOS (needs the macOS SDK)." >&2
    exit 1
fi

DIST="$REPO_ROOT/target/release-dist/$TAG"
mkdir -p "$DIST"
if [[ $BUILD -eq 1 ]]; then
    WT="$(mktemp -d)/src"
    trap 'git -C "$REPO_ROOT" worktree remove --force "$WT" 2>/dev/null || true' EXIT
    git -C "$REPO_ROOT" fetch --tags --quiet
    git -C "$REPO_ROOT" worktree add --detach "$WT" "$TAG" >/dev/null
    TGT="${CARGO_TARGET_DIR:-$WT/target}"
fi

pkg_unix() {
    local triple="$1" name alias_n
    name="$(release_archive_name "$TAG" "$1")"; alias_n="$(release_alias_name "$1")"
    rustup target add "$triple"
    (cd "$WT" && cargo build --release --target "$triple" ${RELEASE_FEATURES:+--features "$RELEASE_FEATURES"})
    mkdir -p "$DIST/$name"
    cp "$TGT/$triple/release/bilterm" "$DIST/$name/"
    chmod 0755 "$DIST/$name/bilterm"
    if [[ "$(uname -s)" == "Darwin" && "$triple" == *apple-darwin* ]] && command -v codesign >/dev/null 2>&1; then
        codesign --force --sign - "$DIST/$name/bilterm" >/dev/null 2>&1 || true
    fi
    cp "$WT"/{README.md,LICENSE,CHANGELOG.md} "$DIST/$name/"
    release_stage_icons "$WT" "$DIST/$name" macos "$TAG"
    tar -czf "$DIST/$name.tar.gz" -C "$DIST" "$name"
    if [[ -n "$alias_n" ]]; then cp "$DIST/$name.tar.gz" "$DIST/$alias_n.tar.gz"; fi
    rm -rf "${DIST:?}/$name"
}

pkg_windows() {
    local triple="$1" name alias_n
    name="$(release_archive_name "$TAG" "$1")"; alias_n="$(release_alias_name "$1")"
    rustup target add "$triple"
    (cd "$WT" && cargo build --release --target "$triple" ${RELEASE_FEATURES:+--features "$RELEASE_FEATURES"})
    mkdir -p "$DIST/$name"
    cp "$TGT/$triple/release/bilterm.exe" "$DIST/$name/"
    cp "$WT"/{README.md,LICENSE,CHANGELOG.md} "$DIST/$name/"
    release_stage_icons "$WT" "$DIST/$name" windows "$TAG"
    local d="$DIST"; command -v cygpath >/dev/null && d="$(cygpath -m "$DIST")"   # Git Bash -> native Windows path
    # Zip with '/' separators. First Python that really runs (python3 is often the Microsoft
    # Store stub), else Windows' bsdtar. Never Compress-Archive: PowerShell 5.1 writes '\' names.
    local py zipped=0
    for py in ${PYTHON:-} python3 python py; do
        if "$py" -c "import shutil" 2>/dev/null; then
            "$py" -c "import shutil; shutil.make_archive('$d/$name','zip','$d','$name')"; zipped=1; break
        fi
    done
    if [[ $zipped -eq 0 ]]; then
        rm -f "$DIST/$name.zip"
        (cd "$DIST" && "${SYSTEMROOT:-C:\\Windows}\\System32\\tar.exe" -a -c -f "$name.zip" "$name")
    fi
    if unzip -Z1 "$DIST/$name.zip" 2>/dev/null | grep -q '\\'; then
        echo "error: $name.zip has '\\' in entry names" >&2; exit 1
    fi
    if [[ -n "$alias_n" ]]; then cp "$DIST/$name.zip" "$DIST/$alias_n.zip"; fi
    rm -rf "${DIST:?}/$name"
}

if [[ $BUILD -eq 1 ]]; then
    if [[ $WINDOWS -eq 1 ]]; then
        for t in "${WIN_TRIPLES[@]}"; do pkg_windows "$t"; done
    else
        pkg_unix aarch64-apple-darwin; pkg_unix x86_64-apple-darwin
    fi
fi

if [[ $UPLOAD -eq 1 ]]; then
    # Only this run's platform(s); nullglob so a missing .zip/.tar.gz isn't fatal.
    if [[ $WINDOWS -eq 1 ]]; then pat="$(IFS='|'; echo "${WIN_TRIPLES[*]}")"; else pat=apple-darwin; fi
    new=$(cd "$DIST" && shopt -s nullglob && printf '%s\n' bilterm-*.tar.gz bilterm-*.zip | grep -E "$pat" || true)
    # DOS runs ship only -dos- archives; normal runs never pick them up.
    if [[ $RELEASE_DOS -eq 1 ]]; then new=$(grep -- '-dos-' <<<"$new" || true); else new=$(grep -v -- '-dos-' <<<"$new" || true); fi
    [[ -n "$new" ]] || { echo "error: no archives matching '$pat' in $DIST" >&2; exit 1; }
    # Merge with the checksums already on the release, then upload new assets.
    rm -rf "$DIST/prev"
    gh release download "$TAG" -R "$REPO" -p SHA256SUMS -D "$DIST/prev" 2>/dev/null || true
    sha() { if command -v shasum >/dev/null; then shasum -a 256 "$@"; else sha256sum "$@"; fi; }
    (cd "$DIST" && sha $new > SHA256SUMS.new)
    { grep -v -F -f <(awk '{print $2}' "$DIST/SHA256SUMS.new") "$DIST/prev/SHA256SUMS" 2>/dev/null || true
      cat "$DIST/SHA256SUMS.new"; } > "$DIST/SHA256SUMS"
    (cd "$DIST" && gh release upload "$TAG" -R "$REPO" --clobber $new SHA256SUMS)
    echo "Uploaded to https://github.com/$REPO/releases/tag/$TAG"
else
    echo "Built in $DIST (re-run with --upload to attach to the release)"
fi
