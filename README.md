<div align="center">

<img src="macos/Assets/logo.svg" alt="dotsync logo" width="96">

# dotsync

**Keep the same apps and configs on every Mac you own.**

[![Release](https://img.shields.io/github/v/release/faulker/dotsync?style=flat-square)](https://github.com/faulker/dotsync/releases)
![Platform](https://img.shields.io/badge/platform-macOS%2013%2B-lightgrey?style=flat-square)
![Built with](https://img.shields.io/badge/built%20with-Rust%20%2B%20Swift-orange?style=flat-square)
![License](https://img.shields.io/badge/license-MIT-blue?style=flat-square)

<img src="docs/images/hero.png" alt="dotsync menu bar popover" width="380">

</div>

## What it does

dotsync is a menu bar app and CLI that installs your tools and keeps their config files in sync across Macs. Set up a new Mac, click **Set up** on each tool, and it arrives with your settings already in place.

## Why use it

- 🔄 **Two-way sync.** Edit a config on any Mac and the others pick it up.
- 📦 **Installs the app too.** Homebrew, scripts, or GitHub releases, from one small template per tool.
- 🧩 **Profiles per Mac.** Keep a work config and a personal config for the same app.
- ☁️ **Your storage.** Sync through a folder (iCloud Drive, Google Drive, Dropbox) or any S3-compatible bucket.
- 🔒 **Nothing runs without review.** Synced templates need your approval before they run any command.

## Install

```bash
curl -fsSL https://raw.githubusercontent.com/faulker/dotsync/main/install.sh | bash
```

This installs the app to `/Applications` and the CLI to `~/.local/bin`, checking every download against the release checksums.

<details>
<summary>Other install options</summary>

Pass flags after `bash -s --`:

```bash
curl -fsSL https://raw.githubusercontent.com/faulker/dotsync/main/install.sh | bash -s -- --no-app
curl -fsSL https://raw.githubusercontent.com/faulker/dotsync/main/install.sh | bash -s -- --version v1.2.3
```

- `--no-cli` skips the CLI, `--no-app` skips the app.
- `DOTSYNC_APP_DIR` and `DOTSYNC_BIN_DIR` change where things go.
- The CLI is Apple Silicon only, so Intel Macs get just the app.
- Or download the app and CLI from the [releases page](https://github.com/faulker/dotsync/releases).

</details>

## Quick start

1. Open dotsync from the menu bar and add a sync target in **Settings > Sync Targets**.
2. Turn on the tools you use, or click **Add tool...** to make a template for a new one.
3. Click **Adopt** to move your current config into dotsync.
4. On your next Mac, add the same target, then click **Set up** on each tool.

<img src="docs/images/demo.gif" alt="dotsync CLI demo" width="720">

More: [User guide](docs/GUIDE.md) · [Tool templates and profiles](docs/TEMPLATES.md) · [CLI reference](docs/CLI.md)

## Development

```bash
./build.sh               # CLI and menu bar app (needs Rust, Xcode, and XcodeGen)
cargo test --workspace
```

See [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) for setup, data paths, releases, and signing.

---

<div align="center">
<sub>MIT License · Made by <a href="https://github.com/faulker">Winter Faulk</a> · <a href="https://github.com/faulker?tab=repositories">More projects</a></sub>
</div>
