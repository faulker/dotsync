#!/usr/bin/env bash
# Stamps a release version (X.Y.Z) into every manifest that carries one:
# the workspace member Cargo.toml files, the XcodeGen spec and the committed
# Xcode project. Used by the release workflow; safe to run locally.
# Usage: scripts/stamp-version.sh X.Y.Z [repo-root]
set -euo pipefail

VERSION="${1:-}"
ROOT="${2:-$(cd "$(dirname "$0")/.." && pwd)}"

if ! [[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    echo "usage: $0 X.Y.Z [repo-root] (got '${VERSION}')" >&2
    exit 1
fi

# Portable in-place sed: BSD sed (macOS) needs the -i suffix form.
stamp() {
    local file="$1" expr="$2" check="$3"
    sed -i.bak "$expr" "$file"
    rm -f "$file.bak"
    local stamped
    # sort -u: every occurrence (pbxproj has one per build config) must match.
    stamped="$(sed -n "$check" "$file" | sort -u)"
    if [ "$stamped" != "$VERSION" ]; then
        echo "Failed to stamp ${file}: wanted ${VERSION}, got '${stamped}'" >&2
        exit 1
    fi
}

for manifest in cli/Cargo.toml core/Cargo.toml; do
    stamp "$ROOT/$manifest" \
        's/^version = ".*"/version = "'"$VERSION"'"/' \
        's/^version = "\(.*\)"/\1/p'
done

stamp "$ROOT/macos/project.yml" \
    's/MARKETING_VERSION: ".*"/MARKETING_VERSION: "'"$VERSION"'"/' \
    's/.*MARKETING_VERSION: "\(.*\)"/\1/p'

stamp "$ROOT/macos/Dotsync.xcodeproj/project.pbxproj" \
    's/MARKETING_VERSION = [^;]*;/MARKETING_VERSION = '"$VERSION"';/' \
    's/.*MARKETING_VERSION = \([^;]*\);/\1/p'

echo "Stamped version ${VERSION}"
