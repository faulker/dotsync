#!/usr/bin/env bash
# Tests install.sh against fake release assets served from a local file:// dir.
# Usage: scripts/install_test.sh
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SCRIPT="$ROOT/install.sh"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

VERSION="v9.8.7"
REL="$WORK/release"
mkdir -p "$REL" "$WORK/src/cli" "$WORK/src/Dotsync.app/Contents/MacOS"

fail() { echo "FAIL: $*" >&2; exit 1; }

# Fake assets shaped like the release workflow's output.
printf '#!/bin/sh\necho dotsync 9.8.7\n' > "$WORK/src/cli/dotsync"
chmod +x "$WORK/src/cli/dotsync"
tar -czf "$REL/dotsync-$VERSION-aarch64-apple-darwin.tar.gz" -C "$WORK/src/cli" dotsync
printf 'fake' > "$WORK/src/Dotsync.app/Contents/MacOS/Dotsync"
ditto -c -k --keepParent "$WORK/src/Dotsync.app" "$REL/Dotsync-$VERSION-macos.zip"
(cd "$REL" && shasum -a 256 -- * > checksums-sha256.txt)

# Runs install.sh into fresh dirs under $WORK/<name>, passing any extra flags.
run_install() {
    local name="$1"; shift
    DOTSYNC_VERSION="$VERSION" \
    DOTSYNC_BASE_URL="file://$REL" \
    DOTSYNC_APP_DIR="$WORK/$name/Applications" \
    DOTSYNC_BIN_DIR="$WORK/$name/bin" \
        "$SCRIPT" "$@" > "$WORK/$name.log" 2>&1
}

# Installs both the app and the CLI.
run_install both || fail "default install failed: $(cat "$WORK/both.log")"
[ -f "$WORK/both/Applications/Dotsync.app/Contents/MacOS/Dotsync" ] || fail "app not installed"
[ -x "$WORK/both/bin/dotsync" ] || fail "CLI not installed or not executable"
[ "$("$WORK/both/bin/dotsync")" = "dotsync 9.8.7" ] || fail "CLI content wrong"

# Re-running replaces an existing install.
run_install both || fail "reinstall failed: $(cat "$WORK/both.log")"

# --no-app and --no-cli skip their part.
run_install noapp --no-app || fail "--no-app failed"
[ ! -e "$WORK/noapp/Applications/Dotsync.app" ] || fail "--no-app installed the app"
[ -x "$WORK/noapp/bin/dotsync" ] || fail "--no-app skipped the CLI"
run_install nocli --no-cli || fail "--no-cli failed"
[ ! -e "$WORK/nocli/bin/dotsync" ] || fail "--no-cli installed the CLI"
[ -d "$WORK/nocli/Applications/Dotsync.app" ] || fail "--no-cli skipped the app"

# Skipping both is an error.
if run_install none --no-app --no-cli; then fail "accepted --no-app --no-cli"; fi

# Unknown flags are rejected.
if run_install badflag --bogus; then fail "accepted unknown flag"; fi

# A checksum mismatch aborts and installs nothing.
cp "$REL/checksums-sha256.txt" "$WORK/checksums.bak"
ZEROS="$(printf '0%.0s' {1..64})"
sed -i '' -E "s/^[0-9a-f]{64}/$ZEROS/" "$REL/checksums-sha256.txt"
cmp -s "$REL/checksums-sha256.txt" "$WORK/checksums.bak" && fail "test setup did not corrupt checksums"
if run_install corrupt; then fail "installed despite checksum mismatch"; fi
grep -q "checksum mismatch" "$WORK/corrupt.log" || fail "no checksum error: $(cat "$WORK/corrupt.log")"
[ ! -e "$WORK/corrupt/Applications/Dotsync.app" ] && [ ! -e "$WORK/corrupt/bin/dotsync" ] \
    || fail "files installed despite checksum mismatch"
cp "$WORK/checksums.bak" "$REL/checksums-sha256.txt"

# A missing asset fails cleanly.
rm "$REL/Dotsync-$VERSION-macos.zip"
if run_install missing; then fail "installed with a missing asset"; fi
grep -q "download failed" "$WORK/missing.log" || fail "no download error: $(cat "$WORK/missing.log")"

echo "install tests passed"
