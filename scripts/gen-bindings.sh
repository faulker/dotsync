#!/usr/bin/env bash
# Generates the UniFFI Swift bindings into macos/Generated/.
# Builds the dotsync-core cdylib first and runs uniffi-bindgen in library
# mode against it, so the bindings always match the compiled surface.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

SWIFT_OUT="$ROOT/macos/Generated"

case "$(uname -s)" in
    Darwin) LIB="$ROOT/target/release/libdotsync_core.dylib" ;;
    *)      LIB="$ROOT/target/release/libdotsync_core.so" ;;
esac

echo "==> building dotsync-core cdylib (release)"
cargo build -p dotsync-core --release

if [[ ! -f "$LIB" ]]; then
    echo "error: expected cdylib at $LIB after build" >&2
    exit 1
fi

mkdir -p "$SWIFT_OUT"

echo "==> generating Swift bindings into $SWIFT_OUT"
cargo run -p dotsync-core --features cli --bin uniffi-bindgen -- \
    generate --library "$LIB" --language swift --out-dir "$SWIFT_OUT"

# Fail loudly if the generator silently produced nothing.
for f in "$SWIFT_OUT/dotsync_core.swift" \
         "$SWIFT_OUT/dotsync_coreFFI.h" \
         "$SWIFT_OUT/dotsync_coreFFI.modulemap"; do
    if [[ ! -f "$f" ]]; then
        echo "error: expected generated file missing: $f" >&2
        exit 1
    fi
done

echo "==> bindings generated:"
ls -1 "$SWIFT_OUT"
