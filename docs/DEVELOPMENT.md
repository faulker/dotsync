# Development

Build, test, and release dotsync from source.

[Back to README](../README.md)

## Setup

Rust (for the core and CLI) and Xcode (for the menu bar app). XcodeGen generates the Xcode project (`brew install xcodegen` if you do not have it).

The app is not sandboxed. It needs your home directory and Homebrew. Secrets (S3 keys) go in the macOS Keychain under the service name `dotsync`. Nothing secret is written into `config.toml`.

Data lives under your home directory:

| Path | What |
| --- | --- |
| `~/Library/Application Support/dotsync/store/<tool>/` | The config store. Live paths point here. |
| `~/Library/Application Support/dotsync/store/_templates/` | Tool templates. These sync with the store. |
| `~/Library/Application Support/dotsync/config.toml` | Machine name, enabled tools, intervals, targets. |
| `~/Library/Application Support/dotsync/approved-templates.json` | Templates this Mac has approved. Never synced. |
| `~/Library/Application Support/dotsync/setup-done.json` | Tools whose setup script already ran on this Mac. Never synced. |
| `~/Library/Application Support/dotsync/github-releases.json` | Release tag and install path of tools installed from GitHub. Never synced. |
| `~/Library/Application Support/dotsync/state.db` | Last-synced hash of each file, per target. |
| `~/Library/Logs/dotsync/sync.log` | JSON log lines, rotated by size. |

The CLI and the app accept an alternate root so tests never touch the real home. The CLI uses `--root`. The app uses the `DOTSYNC_ROOT` environment variable.

## Build

From `dotsync/`:

```bash
./build.sh           # Debug
./build.sh Release
```

That builds the CLI and the menu bar app, then prints the paths. Debug lands at `target/debug/dotsync` and `macos/build/Debug/Dotsync.app`. Release uses `target/release/dotsync` and `macos/build/Release/Dotsync.app`.

`cargo build --workspace` builds the CLI and the core without the app. `macos/build.sh` builds only the app.

## Test

```bash
cargo test --workspace
cargo clippy --workspace -- -D warnings
```

App view-model tests, from `dotsync/macos/`:

```bash
xcodebuild -project Dotsync.xcodeproj -scheme Dotsync -derivedDataPath build test CODE_SIGN_IDENTITY="-"
```

`./build.sh` regenerates the Xcode project first. Run it once if `Dotsync.xcodeproj` is missing.

An S3 integration test runs only when `DOTSYNC_TEST_S3_*` environment variables are set. Without them it is skipped.

## Release

`.github/workflows/release.yml` builds on macOS only (the core links `security-framework`). It ships the CLI as `dotsync-vX.Y.Z-aarch64-apple-darwin.tar.gz`, the app as `Dotsync-vX.Y.Z-macos.zip` (universal), and a `checksums-sha256.txt` file.

You can start a release in two ways. Run the workflow from the Actions tab and pick patch, minor or major. It builds first, then commits the version bump to `main` and pushes the tag. Or push a `vX.Y.Z` tag yourself.

`scripts/stamp-version.sh X.Y.Z` writes the version into both crates, `macos/project.yml` and the Xcode project. `scripts/stamp-version_test.sh` tests it.

Signing is optional. Without secrets, builds are ad-hoc signed. Set `APPLE_CERTIFICATE_P12` (base64), `APPLE_CERTIFICATE_PASSWORD` and `APPLE_SIGNING_IDENTITY` for Developer ID signing. Add `APPLE_NOTARY_KEY` (base64 .p8), `APPLE_NOTARY_KEY_ID` and `APPLE_NOTARY_ISSUER_ID` to notarize as well (the app also gets a stapled ticket). If `main` is protected, set `RELEASE_PAT` so the bump commit can be pushed.

## Icon

The app icon, popover logo, and menu bar template image are drawn by `scripts/make-icon.swift` (no extra tools needed). `macos/Assets/logo.svg` is the same mark as an SVG. To regenerate the PNGs:

```bash
swift scripts/make-icon.swift macos/Dotsync/Assets.xcassets
```
