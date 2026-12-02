#!/bin/bash
# Builds the dotsync CLI and the macOS app.
# Usage: ./build.sh [Debug|Release]

set -euo pipefail

INPUT="${1:-Debug}"
CONFIG="$(tr '[:lower:]' '[:upper:]' <<< "${INPUT:0:1}")$(tr '[:upper:]' '[:lower:]' <<< "${INPUT:1}")"

case "$CONFIG" in
    Debug|Release) ;;
    *)
        echo "Usage: ./build.sh [Debug|Release]" >&2
        exit 1
        ;;
esac

cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
ROOT="$(pwd)"

if [ "$CONFIG" = "Release" ]; then
    echo "==> Building CLI (release)..."
    cargo build --release -p dotsync-cli
    CLI="$ROOT/target/release/dotsync"
else
    echo "==> Building CLI (debug)..."
    cargo build -p dotsync-cli
    CLI="$ROOT/target/debug/dotsync"
fi

echo "==> Building macOS app ($CONFIG)..."
( cd macos && ./build.sh "$CONFIG" )

APP="$ROOT/macos/build/$CONFIG/Dotsync.app"
BIN="$APP/Contents/MacOS/Dotsync"

echo ""
echo "Binaries:"
echo "  CLI:  $CLI"
echo "  App:  $APP"
echo "  Bin:  $BIN"
