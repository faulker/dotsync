#!/usr/bin/env bash
# Tests scripts/stamp-version.sh against a scratch copy of the real manifests.
# Usage: scripts/stamp-version_test.sh
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SCRIPT="$ROOT/scripts/stamp-version.sh"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

FILES=(cli/Cargo.toml core/Cargo.toml macos/project.yml macos/Dotsync.xcodeproj/project.pbxproj)
for f in "${FILES[@]}"; do
    mkdir -p "$WORK/$(dirname "$f")"
    cp "$ROOT/$f" "$WORK/$f"
done

fail() { echo "FAIL: $*" >&2; exit 1; }

# Stamps every manifest, including both pbxproj build configs.
"$SCRIPT" 9.8.7 "$WORK" > /dev/null
grep -q '^version = "9.8.7"' "$WORK/cli/Cargo.toml" || fail "cli/Cargo.toml"
grep -q '^version = "9.8.7"' "$WORK/core/Cargo.toml" || fail "core/Cargo.toml"
grep -q 'MARKETING_VERSION: "9.8.7"' "$WORK/macos/project.yml" || fail "project.yml"
[ "$(grep -c 'MARKETING_VERSION = 9.8.7;' "$WORK/macos/Dotsync.xcodeproj/project.pbxproj")" -ge 2 ] \
    || fail "project.pbxproj"
grep -q 'MARKETING_VERSION = 0\.' "$WORK/macos/Dotsync.xcodeproj/project.pbxproj" \
    && fail "project.pbxproj still has an old version"

# Leaves dependency version strings alone.
grep -q 'clap = { version = "4"' "$WORK/cli/Cargo.toml" || fail "clap dependency changed"

# No .bak files left behind.
[ -z "$(find "$WORK" -name '*.bak')" ] || fail ".bak files left behind"

# Rejects versions that aren't X.Y.Z.
for bad in "" "v1.2.3" "1.2" "1.2.3-beta"; do
    if "$SCRIPT" "$bad" "$WORK" > /dev/null 2>&1; then
        fail "accepted bad version '$bad'"
    fi
done

echo "stamp-version tests passed"
