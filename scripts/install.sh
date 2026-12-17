#!/usr/bin/env bash
# ==============================================================================
# Bilterm — Plain Binary, Desktop Launcher & Multi-Scope Installer (Linux & macOS)
# ==============================================================================
# Installs the `bilterm` binary, manpage (`bilterm.1`), shell completions, and
# OS application launcher integration:
#   - Linux (Ubuntu GNOME / KDE / Rofi): `bilterm.desktop` + `bilterm.png` icon
#   - macOS (Spotlight / Launchpad / Finder): `Bilterm.app` bundle
#
# Scopes:
#   --local (default)   ~/.local/bin/bilterm, ~/.local/share/applications/bilterm.desktop
#   --cargo             ~/.cargo/bin/bilterm
#   --global            /usr/local/bin/bilterm, /usr/local/share/applications/bilterm.desktop
#   --prefix <DIR>      <DIR>/bin/bilterm, <DIR>/share/man/man1/bilterm.1
# ==============================================================================

set -euo pipefail

GITHUB_REPO="${BILTERM_GITHUB_REPO:-bilterm/bilterm}"
if [[ -n "${BASH_SOURCE[0]:-}" && -f "${BASH_SOURCE[0]}" ]]; then
    SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" 2>/dev/null && pwd)"
    REPO_ROOT="$(cd "${SCRIPT_DIR}/.." 2>/dev/null && pwd)"
else
    # Piped (`curl | bash`): not a checkout; never guess a repo root from $PWD.
    SCRIPT_DIR="$PWD"
    REPO_ROOT="/nonexistent-bilterm-checkout"
fi

SCOPE="local"
CUSTOM_PREFIX="${PREFIX:-}"
DRY_RUN=0
UNINSTALL=0
FORCE=0
FROM_SOURCE=0
BINARY_ONLY=0
NO_DESKTOP=0
RELEASE_TAG="latest"

usage() {
    cat <<'EOF'
Bilterm Plain Binary & Desktop Launcher Installer (Linux & macOS)

Usage:
  ./scripts/install.sh [OPTIONS]

Install Scopes:
  -l, --local             Install to user home (~/.local/bin & ~/.local/share) [default]
      --cargo             Install to Cargo bin directory (~/.cargo/bin)
  -g, --global            Install system-wide (/usr/local/bin & /usr/local/share)
  -p, --prefix <DIR>      Install into custom prefix (<DIR>/bin & <DIR>/share)

Source / Binary Selection:
  -b, --binary-only       Only download the prebuilt release binary (never build; implied when piped)
  -s, --from-source       Build with cargo (local checkout, else cargo install --git); needs Rust
  -t, --tag <TAG>         Release tag to download (default: latest; falls back to the newest
                          release that has a binary for this platform, with a warning)

Operations:
      --no-desktop        Skip Linux .desktop / macOS Bilterm.app launcher installation
  -u, --uninstall         Remove installed bilterm binary, manpage, completions, and desktop launcher
  -f, --force             Overwrite existing unmanaged target files
  -n, --dry-run           Print actions without modifying the filesystem
  -h, --help              Print this help message
EOF
}

log_info()  { printf '\033[1;34m[bilterm-install]\033[0m %s\n' "$*" >&2; }
log_ok()    { printf '\033[1;32m  [OK]\033[0m %s\n' "$*" >&2; }
log_warn()  { printf '\033[1;33m[WARN]\033[0m %s\n' "$*" >&2; }
log_err()   { printf '\033[1;31m [ERR]\033[0m %s\n' "$*" >&2; }

run_cmd() {
    if [[ "$DRY_RUN" -eq 1 ]]; then
        printf '  [dry-run] %s\n' "$*" >&2
        return 0
    fi
    "$@"
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        -l|--local)
            SCOPE="local"
            shift
            ;;
        --cargo)
            SCOPE="cargo"
            shift
            ;;
        -g|--global)
            SCOPE="global"
            shift
            ;;
        -p|--prefix)
            if [[ $# -lt 2 ]]; then
                log_err "--prefix requires a directory argument"
                exit 1
            fi
            SCOPE="prefix"
            CUSTOM_PREFIX="$2"
            shift 2
            ;;
        --prefix=*)
            SCOPE="prefix"
            CUSTOM_PREFIX="${1#*=}"
            shift
            ;;
        -b|--binary-only)
            BINARY_ONLY=1
            shift
            ;;
        -s|--from-source)
            FROM_SOURCE=1
            shift
            ;;
        -t|--tag)
            if [[ $# -lt 2 ]]; then
                log_err "--tag requires a version tag argument"
                exit 1
            fi
            RELEASE_TAG="$2"
            shift 2
            ;;
        --no-desktop)
            NO_DESKTOP=1
            shift
            ;;
        -u|--uninstall)
            UNINSTALL=1
            shift
            ;;
        -f|--force)
            FORCE=1
            shift
            ;;
        -n|--dry-run)
            DRY_RUN=1
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            log_err "Unknown option: $1 (try --help)"
            exit 1
            ;;
    esac
done

resolve_abs_path() {
    local target="$1"
    if [[ "$target" == /* ]]; then
        echo "$target"
    else
        echo "$(pwd)/${target#./}"
    fi
}

if [[ "$SCOPE" == "local" && -n "$CUSTOM_PREFIX" ]]; then
    SCOPE="prefix"
fi

case "$SCOPE" in
    local)
        BIN_DIR="${XDG_BIN_HOME:-$HOME/.local/bin}"
        SHARE_ROOT="${XDG_DATA_HOME:-$HOME/.local/share}"
        MAC_APPS_DIR="${HOME}/Applications"
        ;;
    cargo)
        BIN_DIR="${CARGO_HOME:-$HOME/.cargo}/bin"
        SHARE_ROOT="${XDG_DATA_HOME:-$HOME/.local/share}"
        MAC_APPS_DIR="${HOME}/Applications"
        ;;
    global)
        BIN_DIR="/usr/local/bin"
        SHARE_ROOT="/usr/local/share"
        MAC_APPS_DIR="/Applications"
        ;;
    prefix)
        ABS_PREFIX="$(resolve_abs_path "$CUSTOM_PREFIX")"
        BIN_DIR="${ABS_PREFIX}/bin"
        SHARE_ROOT="${ABS_PREFIX}/share"
        MAC_APPS_DIR="${HOME}/Applications"
        ;;
esac

SHARE_DIR="${SHARE_ROOT}"
DATA_DIR="${SHARE_ROOT}/bilterm"
MAN_DIR="${SHARE_ROOT}/man/man1"
DESKTOP_DIR="${SHARE_ROOT}/applications"
ICON_DIR="${SHARE_ROOT}/icons/hicolor/256x256/apps"
TARGET_BIN="${BIN_DIR}/bilterm"
TARGET_MAN="${MAN_DIR}/bilterm.1"
TARGET_DESKTOP="${DESKTOP_DIR}/bilterm.desktop"
TARGET_ICON="${ICON_DIR}/bilterm.png"
TARGET_MAC_APP="${MAC_APPS_DIR}/Bilterm.app"
# App icons: the checkout's docs/assets/icons, or the icons/ dir of a downloaded release
# archive (fetch_and_install keeps it in ARCHIVE_ICON_DIR until the script exits).
ARCHIVE_ICON_DIR=""
icon_src_dir() {
    if [[ -f "${REPO_ROOT}/docs/assets/icons/bilterm-256.png" ]]; then
        printf '%s\n' "${REPO_ROOT}/docs/assets/icons"
    elif [[ -n "$ARCHIVE_ICON_DIR" && -d "$ARCHIVE_ICON_DIR" ]]; then
        printf '%s\n' "$ARCHIVE_ICON_DIR"
    fi
}
COMP_DIR="${DATA_DIR}/completions"

check_write_access() {
    local dir="$1"
    local probe="$dir"
    while [[ ! -d "$probe" && "$probe" != "/" && "$probe" != "." ]]; do
        probe="$(dirname "$probe")"
    done
    if [[ ! -w "$probe" ]]; then
        log_err "No write permission for '${dir}' (parent '${probe}' is not writable)."
        if [[ "$SCOPE" == "global" ]]; then
            log_err "Remedy: re-run with 'sudo ./scripts/install.sh --global' or use '--local' for unprivileged install."
        fi
        exit 1
    fi
}

if [[ "$DRY_RUN" -eq 0 ]]; then
    check_write_access "$BIN_DIR"
fi

# Uninstall mode
if [[ "$UNINSTALL" -eq 1 ]]; then
    log_info "Uninstalling bilterm from ${BIN_DIR}..."
    for item in "$TARGET_BIN" "$TARGET_MAN" "$TARGET_DESKTOP" "$TARGET_ICON"; do
        if [[ -e "$item" || -L "$item" ]]; then
            run_cmd rm -f "$item"
            log_ok "Removed ${item}"
        fi
    done
    # The other icon sizes and the SVG installed next to the 256px icon.
    for item in "$SHARE_ROOT"/icons/hicolor/*/apps/bilterm.png "${SHARE_ROOT}/icons/hicolor/scalable/apps/bilterm.svg"; do
        if [[ -e "$item" || -L "$item" ]]; then
            run_cmd rm -f "$item"
            log_ok "Removed ${item}"
        fi
    done
    for dir_item in "$DATA_DIR" "$TARGET_MAC_APP"; do
        if [[ -d "$dir_item" ]]; then
            run_cmd rm -rf "$dir_item"
            log_ok "Removed ${dir_item}"
        fi
    done
    log_ok "Uninstall complete."
    exit 0
fi

detect_target_triple() {
    local os arch
    os="$(uname -s 2>/dev/null || echo unknown)"
    arch="$(uname -m 2>/dev/null || echo unknown)"
    case "$arch" in
        x86_64|amd64) arch="x86_64" ;;
        aarch64|arm64) arch="aarch64" ;;
    esac
    case "$os" in
        Linux*)
            # ARM64 releases ship only the static musl build.
            if [[ "$arch" == "aarch64" ]]; then echo "${arch}-unknown-linux-musl"
            else echo "${arch}-unknown-linux-gnu"; fi ;;
        Darwin*) echo "${arch}-apple-darwin" ;;
        *)       echo "unknown" ;;
    esac
}

RELEASE_BASE_URL="${BILTERM_RELEASE_BASE_URL:-https://github.com/${GITHUB_REPO}/releases}"
API_BASE_URL="${BILTERM_API_BASE_URL:-https://api.github.com/repos/${GITHUB_REPO}}"
RELEASES_PAGE="https://github.com/${GITHUB_REPO}/releases"

install_bin_file() {
    local src_bin="$1"
    local dest_bin="$2"
    run_cmd rm -f "$dest_bin"
    run_cmd cp -f "$src_bin" "$dest_bin"
    run_cmd chmod 0755 "$dest_bin"
    if [[ "$DRY_RUN" -eq 0 && "$(uname -s)" == "Darwin" ]]; then
        command -v xattr >/dev/null 2>&1 && xattr -cr "$dest_bin" 2>/dev/null || true
        command -v codesign >/dev/null 2>&1 && codesign --force --sign - "$dest_bin" >/dev/null 2>&1 || true
    fi
}

sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | awk '{print $1}'
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | awk '{print $1}'
    fi
}

# Verify archive $1 (published as asset name $2) against SHA256SUMS fetched from
# $3. Mismatch is fatal; a missing sums file or hasher only warns.
verify_checksum() {
    local archive="$1" asset="$2" sums_url="$3"
    local sums_file="${archive}.sums" expected actual
    if ! curl -fsSL "$sums_url" -o "$sums_file" 2>/dev/null; then
        log_warn "No SHA256SUMS found at ${sums_url}; skipping checksum verification."
        return 0
    fi
    expected="$(awk -v n="$asset" '{f=$2; sub(/^\*/,"",f); if (f==n) {print $1; exit}}' "$sums_file")"
    if [[ -z "$expected" ]]; then
        log_warn "SHA256SUMS has no entry for ${asset}; skipping checksum verification."
        return 0
    fi
    actual="$(sha256_of "$archive")"
    if [[ -z "$actual" ]]; then
        log_warn "Neither sha256sum nor shasum is available; skipping checksum verification."
        return 0
    fi
    if [[ "$expected" != "$actual" ]]; then
        log_err "SHA256 mismatch for ${asset}: expected ${expected}, got ${actual}. Refusing to install."
        exit 1
    fi
    log_ok "SHA256 verified for ${asset}"
}

# Download $1 (asset name) from URL $2, verify, extract, install to $3.
# Returns 0 on success, 1 when the asset could not be downloaded.
fetch_and_install() {
    local asset="$1" url="$2" dest_bin="$3"
    local tmp_dir found_bin=""
    tmp_dir="$(mktemp -d)"
    if ! curl -fsSL "$url" -o "${tmp_dir}/${asset}" 2>/dev/null; then
        rm -rf "$tmp_dir"
        return 1
    fi
    verify_checksum "${tmp_dir}/${asset}" "$asset" "${url%/*}/SHA256SUMS"
    if ! tar -xzf "${tmp_dir}/${asset}" -C "$tmp_dir"; then
        rm -rf "$tmp_dir"
        log_err "Downloaded ${asset} is not a valid tar.gz archive."
        exit 1
    fi
    if [[ -f "${tmp_dir}/bilterm" ]]; then
        found_bin="${tmp_dir}/bilterm"
    else
        found_bin="$(find "$tmp_dir" -name "bilterm" -type f | head -n 1 || true)"
    fi
    if [[ -z "$found_bin" ]]; then
        rm -rf "$tmp_dir"
        log_err "Archive ${asset} does not contain a 'bilterm' binary."
        exit 1
    fi
    install_bin_file "$found_bin" "$dest_bin"
    local archive_icons
    archive_icons="$(find "$tmp_dir" -type d -name icons | head -n 1 || true)"
    if [[ -n "$archive_icons" ]]; then
        ARCHIVE_ICON_DIR="$(mktemp -d)"
        cp -R "$archive_icons"/. "$ARCHIVE_ICON_DIR"/
        trap 'rm -rf "$ARCHIVE_ICON_DIR"' EXIT
    fi
    rm -rf "$tmp_dir"
    return 0
}

# Print "<prerelease> <tag> <url>" for the newest release carrying asset $1,
# non-prereleases first. Parses the GitHub API JSON without jq.
find_release_with_asset() {
    local asset="$1" json rows
    json="$(curl -fsSL "${API_BASE_URL}/releases?per_page=30" 2>/dev/null)" || return 1
    rows="$(printf '%s' "$json" | tr ',{}' '\n\n\n' | awk -v n="$asset" '
        /"tag_name"[[:space:]]*:/ { t=$0; sub(/.*"tag_name"[[:space:]]*:[[:space:]]*"/,"",t); sub(/".*/,"",t); tag=t }
        /"prerelease"[[:space:]]*:/ { pre = ($0 ~ /true/) ? "true" : "false" }
        /"browser_download_url"[[:space:]]*:/ {
            u=$0; sub(/.*"browser_download_url"[[:space:]]*:[[:space:]]*"/,"",u); sub(/".*/,"",u)
            if (u ~ ("/" n "$")) print pre, tag, u
        }')"
    [[ -n "$rows" ]] || return 1
    printf '%s\n' "$rows" | awk '$1=="false"{print; found=1; exit} END{if(!found) exit 1}' && return 0
    printf '%s\n' "$rows" | head -n 1
}

print_no_binary_help() {
    log_err "No prebuilt bilterm binary is available for $1."
    log_err "Options:"
    log_err "  --tag <TAG>     install a specific release that has a binary (see ${RELEASES_PAGE})"
    log_err "  --from-source   build from source (requires Rust: https://rustup.rs)"
    log_err "  Releases page:  ${RELEASES_PAGE}"
}

try_download_prebuilt() {
    local dest_bin="$1"
    local triple asset url
    triple="$(detect_target_triple)"
    if [[ "$triple" == "unknown" ]]; then
        log_err "Unsupported platform: $(uname -s)/$(uname -m)."
        print_no_binary_help "this platform"
        return 1
    fi
    if ! command -v curl >/dev/null 2>&1; then
        log_err "curl is required to download the prebuilt binary."
        return 1
    fi
    asset="bilterm-${triple}.tar.gz"

    if [[ "$RELEASE_TAG" == "latest" ]]; then
        url="${RELEASE_BASE_URL}/latest/download/${asset}"
    else
        url="${RELEASE_BASE_URL}/download/${RELEASE_TAG}/${asset}"
    fi

    log_info "Checking for prebuilt binary at ${url}..."
    if [[ "$DRY_RUN" -eq 1 ]]; then
        printf '  [dry-run] curl -fsSL "%s" | tar -xz -C "%s"\n' "$url" "$(dirname "$dest_bin")" >&2
        return 0
    fi

    if fetch_and_install "$asset" "$url" "$dest_bin"; then
        log_ok "Downloaded prebuilt bilterm (${triple}, ${RELEASE_TAG})"
        return 0
    fi

    if [[ "$RELEASE_TAG" != "latest" ]]; then
        log_err "Release '${RELEASE_TAG}' has no asset ${asset} (${url})."
        log_err "Check ${RELEASES_PAGE}/tag/${RELEASE_TAG}, pick another --tag, or use --from-source (requires Rust)."
        return 1
    fi

    log_info "Latest release has no ${asset}; looking for the newest release that does..."
    local hit pre tag fb_url
    if ! hit="$(find_release_with_asset "$asset")" || [[ -z "$hit" ]]; then
        print_no_binary_help "$triple"
        return 1
    fi
    pre="${hit%% *}"; hit="${hit#* }"
    tag="${hit%% *}"; fb_url="${hit#* }"
    log_warn "The latest release has no prebuilt binary for ${triple}; installing ${tag}$([[ "$pre" == "true" ]] && echo ' (pre-release)') instead."
    if fetch_and_install "$asset" "$fb_url" "$dest_bin"; then
        log_ok "Downloaded prebuilt bilterm (${triple}, ${tag})"
        return 0
    fi
    log_err "Failed to download ${fb_url}."
    print_no_binary_help "$triple"
    return 1
}

acquire_binary() {
    local dest_bin="$1"

    # Explicit binary-only: never touch cargo.
    if [[ "$BINARY_ONLY" -eq 1 ]]; then
        try_download_prebuilt "$dest_bin" && return 0
        exit 1
    fi

    local in_checkout=0
    [[ -f "${REPO_ROOT}/Cargo.toml" ]] && in_checkout=1

    if [[ "$FROM_SOURCE" -eq 0 && -f "${REPO_ROOT}/target/release/bilterm" ]]; then
        local stale=0
        if [[ -f "${REPO_ROOT}/Cargo.toml" ]] && [[ -n "$(find "${REPO_ROOT}/Cargo.toml" "${REPO_ROOT}/src" -newer "${REPO_ROOT}/target/release/bilterm" -print -quit 2>/dev/null || true)" ]]; then
            stale=1
        fi
        if [[ "$stale" -eq 0 ]]; then
            log_info "Using existing release binary at ${REPO_ROOT}/target/release/bilterm"
            install_bin_file "${REPO_ROOT}/target/release/bilterm" "$dest_bin"
            return 0
        fi
    fi

    # Piped / standalone install without --from-source: prebuilt binary only.
    if [[ "$FROM_SOURCE" -eq 0 && "$in_checkout" -eq 0 ]]; then
        try_download_prebuilt "$dest_bin" && return 0
        exit 1
    fi

    # From here on a source build was requested (--from-source) or we are in a checkout.
    if [[ -f "$HOME/.cargo/env" ]]; then
        # shellcheck disable=SC1091
        source "$HOME/.cargo/env"
    fi

    if ! command -v cargo >/dev/null 2>&1; then
        log_err "Cargo is not installed. Install Rust (https://rustup.rs) or run './scripts/setup.sh --yes --install'."
        exit 1
    fi

    if [[ "$in_checkout" -eq 1 ]]; then
        log_info "Building optimized release binary from ${REPO_ROOT}/Cargo.toml..."
        (cd "$REPO_ROOT" && run_cmd cargo build -q --release)
        install_bin_file "${REPO_ROOT}/target/release/bilterm" "$dest_bin"
    else
        log_info "Building bilterm from https://github.com/${GITHUB_REPO}.git via cargo (--from-source)..."
        local tmp_root
        tmp_root="$(mktemp -d)"
        run_cmd cargo install --git "https://github.com/${GITHUB_REPO}.git" --root "$tmp_root"
        if [[ "$DRY_RUN" -eq 0 ]]; then
            install_bin_file "${tmp_root}/bin/bilterm" "$dest_bin"
            rm -rf "$tmp_root"
        fi
    fi
}

if [[ -e "$TARGET_BIN" && "$FORCE" -eq 0 && "$DRY_RUN" -eq 0 ]]; then
    if ! "$TARGET_BIN" --version 2>/dev/null | grep -q "^bilterm "; then
        log_err "Target '${TARGET_BIN}' already exists and does not appear to be bilterm. Pass --force to overwrite."
        exit 1
    fi
fi

run_cmd mkdir -p "$BIN_DIR" "$MAN_DIR" "$COMP_DIR"

acquire_binary "$TARGET_BIN"
log_ok "Installed binary: ${TARGET_BIN}"

# Install manpage and shell completions
if [[ "$DRY_RUN" -eq 1 ]]; then
    printf '  [dry-run] "%s" --man > "%s"\n' "$TARGET_BIN" "$TARGET_MAN" >&2
    printf '  [dry-run] "%s" --completions bash|zsh|fish > "%s/..."\n' "$TARGET_BIN" "$COMP_DIR" >&2
else
    if [[ -f "${REPO_ROOT}/docs/bilterm.1" ]]; then
        cp -f "${REPO_ROOT}/docs/bilterm.1" "$TARGET_MAN"
    else
        "$TARGET_BIN" --man > "$TARGET_MAN" 2>/dev/null || true
    fi
    "$TARGET_BIN" --completions bash > "${COMP_DIR}/bilterm.bash" 2>/dev/null || true
    "$TARGET_BIN" --completions zsh  > "${COMP_DIR}/_bilterm"     2>/dev/null || true
    "$TARGET_BIN" --completions fish > "${COMP_DIR}/bilterm.fish" 2>/dev/null || true
fi
log_ok "Installed manpage: ${TARGET_MAN}"
log_ok "Installed shell completions: ${COMP_DIR}"

# Install OS Desktop Launcher (Linux GNOME/KDE .desktop or macOS Bilterm.app)
if [[ "$NO_DESKTOP" -eq 0 ]]; then
    OS_NAME="$(uname -s 2>/dev/null || echo unknown)"
    if [[ "$OS_NAME" == "Linux"* ]]; then
        run_cmd mkdir -p "$DESKTOP_DIR" "$ICON_DIR"
        if [[ "$DRY_RUN" -eq 1 ]]; then
            printf '  [dry-run] install desktop launcher "%s"\n' "$TARGET_DESKTOP" >&2
        else
            ICON_SRC="$(icon_src_dir)"
            if [[ -n "$ICON_SRC" ]]; then
                # 16/24/32 are the simplified small-size artwork; the rest is the full icon.
                cp -f "${ICON_SRC}/bilterm-256.png" "$TARGET_ICON"
                for sz in 16 24 32 48 64 128 256 512; do
                    if [[ -f "${ICON_SRC}/bilterm-${sz}.png" ]]; then
                        mkdir -p "${SHARE_ROOT}/icons/hicolor/${sz}x${sz}/apps"
                        cp -f "${ICON_SRC}/bilterm-${sz}.png" "${SHARE_ROOT}/icons/hicolor/${sz}x${sz}/apps/bilterm.png"
                    fi
                done
                if [[ -f "${ICON_SRC}/bilterm.svg" ]]; then
                    mkdir -p "${SHARE_ROOT}/icons/hicolor/scalable/apps"
                    cp -f "${ICON_SRC}/bilterm.svg" "${SHARE_ROOT}/icons/hicolor/scalable/apps/bilterm.svg"
                fi
            fi
            if ! "$TARGET_BIN" --desktop-file > "$TARGET_DESKTOP" 2>/dev/null; then
                cat > "$TARGET_DESKTOP" <<DESK_EOF
[Desktop Entry]
Version=1.0
Type=Application
Name=Bilterm
GenericName=Composite Terminal Multiplexer
Comment=IBM 3270 Mainframe & Borland Turbo Vision Composite Terminal Multiplexer
Exec=${TARGET_BIN} --gui
TryExec=${TARGET_BIN}
Icon=bilterm
Terminal=false
Categories=System;TerminalEmulator;Utility;
Keywords=terminal;tmux;3270;borland;multiplexer;shell;ssh;
StartupNotify=true
StartupWMClass=bilterm
Actions=Terminal;

[Desktop Action Terminal]
Name=Open in a Terminal (TUI)
Exec=${TARGET_BIN} --tui
Terminal=true
DESK_EOF
            fi
            chmod 0644 "$TARGET_DESKTOP"
            command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$DESKTOP_DIR" 2>/dev/null || true
            command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -f -t "${SHARE_ROOT}/icons/hicolor" 2>/dev/null || true
        fi
        log_ok "Installed Linux desktop launcher: ${TARGET_DESKTOP}"
    elif [[ "$OS_NAME" == "Darwin"* ]]; then
        run_cmd mkdir -p "${TARGET_MAC_APP}/Contents/MacOS" "${TARGET_MAC_APP}/Contents/Resources"
        if [[ "$DRY_RUN" -eq 1 ]]; then
            printf '  [dry-run] create macOS app bundle "%s"\n' "$TARGET_MAC_APP" >&2
        else
            ICON_SRC="$(icon_src_dir)"
            if [[ -n "$ICON_SRC" && -f "${ICON_SRC}/bilterm.icns" ]]; then
                cp -f "${ICON_SRC}/bilterm.icns" "${TARGET_MAC_APP}/Contents/Resources/Bilterm.icns"
            fi
            cat > "${TARGET_MAC_APP}/Contents/Info.plist" <<PLIST_EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>Bilterm</string>
  <key>CFBundleDisplayName</key>
  <string>Bilterm</string>
  <key>CFBundleIdentifier</key>
  <string>dev.bilterm.app</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleExecutable</key>
  <string>bilterm-launcher</string>
  <key>CFBundleIconFile</key>
  <string>Bilterm</string>
  <key>CFBundleIconName</key>
  <string>Bilterm</string>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
PLIST_EOF
            cat > "${TARGET_MAC_APP}/Contents/MacOS/bilterm-launcher" <<LAUNCH_EOF
#!/usr/bin/env bash
export PATH="\$HOME/.local/bin:\$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:\$PATH"
exec "${TARGET_BIN}" --gui "\$@"
LAUNCH_EOF
            chmod 0755 "${TARGET_MAC_APP}/Contents/MacOS/bilterm-launcher"
            command -v xattr >/dev/null 2>&1 && xattr -cr "${TARGET_MAC_APP}" 2>/dev/null || true
            command -v codesign >/dev/null 2>&1 && codesign --force --deep --sign - "${TARGET_MAC_APP}" >/dev/null 2>&1 || true
            touch "${TARGET_MAC_APP}" 2>/dev/null || true
            if [[ -x "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister" ]]; then
                /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "${TARGET_MAC_APP}" >/dev/null 2>&1 || true
            fi
        fi
        log_ok "Installed macOS Spotlight / Launchpad bundle: ${TARGET_MAC_APP}"
    fi
fi

case ":${PATH}:" in
    *":${BIN_DIR}:"*)
        PATH_HINT=""
        ;;
    *)
        PATH_HINT="export PATH=\"${BIN_DIR}:\$PATH\""
        ;;
esac

if [[ -n "$PATH_HINT" ]]; then
    log_warn "'${BIN_DIR}' is not currently in your \$PATH."
    printf '\n  Add it to your shell profile (~/.bashrc or ~/.zshrc):\n    %s\n' "$PATH_HINT" >&2
fi

cat >&2 <<EOF

Next steps:
  1. bilterm -v                         # verify installed version
  2. bilterm                            # launch interactive TUI (or open from GNOME / Spotlight launcher)
  3. bilterm --gui                      # launch standalone Native GUI window
EOF
