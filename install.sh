#!/usr/bin/env bash
# Installs the latest dotsync release (menu bar app and CLI) from GitHub.
#
#   curl -fsSL https://raw.githubusercontent.com/faulker/dotsync/main/install.sh | bash
#   curl -fsSL .../install.sh | bash -s -- --no-app --version v1.2.3
#
# Environment overrides:
#   DOTSYNC_VERSION   tag to install (same as --version), default: latest release
#   DOTSYNC_APP_DIR   where Dotsync.app goes, default: /Applications (or ~/Applications)
#   DOTSYNC_BIN_DIR   where the CLI goes, default: ~/.local/bin
#   DOTSYNC_REPO      GitHub repo, default: faulker/dotsync
#   DOTSYNC_BASE_URL  asset URL prefix, default: the release's download URL
set -euo pipefail

# Prints an error and exits non-zero.
die() {
    echo "dotsync install: $*" >&2
    exit 1
}

# Prints a progress line.
say() {
    echo "==> $*"
}

# Prints usage.
usage() {
    cat <<'EOF'
Usage: install.sh [--no-app] [--no-cli] [--version vX.Y.Z]

  --no-app            skip Dotsync.app
  --no-cli            skip the dotsync CLI
  --version vX.Y.Z    install this release instead of the latest
  -h, --help          show this help
EOF
}

# Looks up the tag of the latest GitHub release for the repo in $1.
latest_tag() {
    local json tag
    json="$(curl -fsSL "https://api.github.com/repos/$1/releases/latest" 2> /dev/null)" \
        || die "could not find a release for $1 (none published yet?)"
    tag="$(printf '%s' "$json" | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
    [ -n "$tag" ] || die "could not read the latest release tag for $1"
    printf '%s' "$tag"
}

# Installs Dotsync.app from the zip at $1 into the directory $2.
install_app() {
    local zip="$1" app_dir="$2" work
    work="$(dirname "$zip")/app"
    mkdir -p "$work"
    ditto -x -k "$zip" "$work"
    [ -d "$work/Dotsync.app" ] || die "Dotsync.app missing from $(basename "$zip")"

    mkdir -p "$app_dir"
    # Quit only a copy running from the path we're about to replace.
    if pgrep -f "$app_dir/Dotsync.app/Contents/MacOS/" > /dev/null 2>&1; then
        say "Quitting the running Dotsync"
        osascript -e 'quit app "Dotsync"' > /dev/null 2>&1 || true
        sleep 1
    fi
    rm -rf "$app_dir/Dotsync.app"
    mv "$work/Dotsync.app" "$app_dir/Dotsync.app"
    # Builds may be ad-hoc signed; drop quarantine so Gatekeeper lets it open.
    xattr -dr com.apple.quarantine "$app_dir/Dotsync.app" 2> /dev/null || true
    say "Installed $app_dir/Dotsync.app"
}

# Installs the dotsync CLI from the tarball at $1 into the directory $2.
install_cli() {
    local tarball="$1" bin_dir="$2" work
    work="$(dirname "$tarball")/cli"
    mkdir -p "$work"
    tar -xzf "$tarball" -C "$work"
    [ -f "$work/dotsync" ] || die "dotsync binary missing from $(basename "$tarball")"

    mkdir -p "$bin_dir"
    install -m 755 "$work/dotsync" "$bin_dir/dotsync"
    say "Installed $bin_dir/dotsync"
    case ":$PATH:" in
        *":$bin_dir:"*) ;;
        *) echo "    $bin_dir is not on your PATH. Add this to your shell profile:"
           echo "    export PATH=\"$bin_dir:\$PATH\"" ;;
    esac
}

# Parses flags, downloads and verifies the release, then installs it.
main() {
    local want_app=1 want_cli=1
    local version="${DOTSYNC_VERSION:-}"
    local repo="${DOTSYNC_REPO:-faulker/dotsync}"

    while [ $# -gt 0 ]; do
        case "$1" in
            --no-app) want_app=0 ;;
            --no-cli) want_cli=0 ;;
            --version)
                [ $# -ge 2 ] || die "--version needs a value"
                version="$2"
                shift ;;
            -h|--help) usage; exit 0 ;;
            *) usage >&2; die "unknown option: $1" ;;
        esac
        shift
    done

    [ "$(uname -s)" = "Darwin" ] || die "dotsync only runs on macOS"
    if [ "$want_cli" = 1 ] && [ "$(uname -m)" != "arm64" ]; then
        echo "dotsync install: the CLI is Apple Silicon only, skipping it" >&2
        want_cli=0
    fi
    [ "$want_app" = 1 ] || [ "$want_cli" = 1 ] || die "nothing to install"

    if [ -z "$version" ]; then
        version="$(latest_tag "$repo")"
    fi
    case "$version" in v*) ;; *) version="v$version" ;; esac
    say "Installing dotsync $version"

    local base="${DOTSYNC_BASE_URL:-https://github.com/$repo/releases/download/$version}"
    local app_zip="Dotsync-$version-macos.zip"
    local cli_tar="dotsync-$version-aarch64-apple-darwin.tar.gz"
    local files=()
    [ "$want_app" = 1 ] && files+=("$app_zip")
    [ "$want_cli" = 1 ] && files+=("$cli_tar")

    local tmp
    tmp="$(mktemp -d)"
    # shellcheck disable=SC2064 # expand $tmp now, it's local to main
    trap "rm -rf '$tmp'" EXIT

    local f
    for f in checksums-sha256.txt "${files[@]}"; do
        curl -fsSL -o "$tmp/$f" "$base/$f" || die "download failed: $base/$f"
    done

    # Check only the files we downloaded, and require a line for each.
    : > "$tmp/wanted.txt"
    for f in "${files[@]}"; do
        grep -E "^[0-9a-f]{64}  \*?$f\$" "$tmp/checksums-sha256.txt" >> "$tmp/wanted.txt" \
            || die "no checksum listed for $f"
    done
    (cd "$tmp" && shasum -a 256 -c wanted.txt > /dev/null 2>&1) \
        || die "checksum mismatch, refusing to install"

    if [ "$want_app" = 1 ]; then
        local app_dir="${DOTSYNC_APP_DIR:-}"
        if [ -z "$app_dir" ]; then
            if [ -w /Applications ]; then app_dir=/Applications; else app_dir="$HOME/Applications"; fi
        fi
        install_app "$tmp/$app_zip" "$app_dir"
    fi
    if [ "$want_cli" = 1 ]; then
        install_cli "$tmp/$cli_tar" "${DOTSYNC_BIN_DIR:-$HOME/.local/bin}"
    fi

    say "dotsync $version is installed"
}

main "$@"
