# dotsync

<img src="macos/Assets/logo.svg" alt="dotsync logo" width="96">

dotsync keeps the same tools and their configs on every Mac. A menu bar app and a CLI share one Rust core. The core installs a tool (Homebrew or a script), adopts the config you already have, and syncs it two ways.

Live config paths are symlinked into a store dotsync owns. Apps that break on symlinks (Numi, for example) use a copy instead. The store syncs to one folder, one S3-compatible bucket, or both. On a conflict, that one file pauses until you pick a side. Everything else keeps syncing.

## Install

Install the latest release (app and CLI) with one command:

```bash
curl -fsSL https://raw.githubusercontent.com/faulker/dotsync/main/install.sh | bash
```

The app goes to `/Applications` (or `~/Applications` if that isn't writable) and the CLI to `~/.local/bin`. Every download is checked against the release's `checksums-sha256.txt`. The CLI is Apple Silicon only, so Intel Macs get just the app.

Pass flags after `bash -s --`:

```bash
curl -fsSL https://raw.githubusercontent.com/faulker/dotsync/main/install.sh | bash -s -- --no-app
curl -fsSL https://raw.githubusercontent.com/faulker/dotsync/main/install.sh | bash -s -- --version v1.2.3
```

`--no-cli` skips the CLI. `DOTSYNC_APP_DIR` and `DOTSYNC_BIN_DIR` change where things go. `scripts/install_test.sh` tests the script against fake release assets.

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

## Config

`config.toml` holds non-secret settings. A missing `machine_name` is an error. Sync intervals default to a 300 second poll and a 10 second debounce. The app's Schedule settings show the poll in minutes and store it as seconds.

There can be one `s3` target and one `folder` target. Adding a second of the same kind fails; edit the existing one instead (in the app, or by re-running `dotsync target add` with the same id). When editing an S3 target in the app, leave the keys blank to keep the ones in the Keychain.

`enabled_tools` lists exactly the tools that are on for this Mac. It is per Mac and never syncs. So is `tool_profiles`, which maps a tool to the config profile this Mac uses (see Config profiles). Tools not listed use `default`. Configs written by older versions (no `version` key, where an empty list meant "all") are upgraded on launch to list the tools approved on that Mac.

```toml
version = 2
machine_name = "studio"
enabled_tools = ["zed", "ghostty", "zsh"]

[tool_profiles]
zed = "work"

[sync]
poll_interval_secs = 300
debounce_secs = 10

[[targets]]
type = "folder"
id = "drive"
path = "~/My Drive/Backup/dotsync"

[[targets]]
type = "s3"
id = "r2"
endpoint = "https://ACCOUNT.r2.cloudflarestorage.com"
region = "auto"
bucket = "dotsync"
prefix = "configs"
path_style = true
```

S3 access keys are not in this file. The app saves them to the Keychain when you add a target. The CLI reads the secret from `DOTSYNC_SECRET_KEY`.

`~` in a folder path is expanded. A leading `$HOME` is expanded the same way.

## Templates

One TOML file per tool, in the templates folder (and shipped as examples in `templates/`). Adding a tool is dropping in a file. No code change.

```toml
# name           unique tool name
# category       optional group name shown in the menu bar and Settings
# store_folder   optional store folder name (default: name), unique across tools
# [install]      method = brew_cask | brew_formula (with name) | script (command, env)
#                | multi_step (script, env) | download (url, args, env)
#                | github_release (repo, asset, bin) | none
# [check]        how to detect it is installed: app, path, or command
# [setup]        optional script (and env) run once per Mac after the configs are in place
# [[config]]     live = path on this Mac (~ ok); store = path inside store/<store_folder>/
#                strategy = "link" (default, symlink) or "copy"
#                kind = "file" | "dir" (optional, inferred)
#                import_from = filename in an old backup folder, used by import
# [[post_install]] command = shell command run after dotsync installs the tool (repeatable)

name = "ghostty"
description = "Ghostty terminal config"
category = "Terminal"

[install]
method = "brew_cask"
name = "ghostty"

[check]
app = "/Applications/Ghostty.app"

[[config]]
live = "~/Library/Application Support/com.mitchellh.ghostty/config"
store = "config"
kind = "file"
import_from = "ghostty.cfg"

[[post_install]]
command = "open -a Ghostty"
```

`category` groups tools under collapsible headers in the menu bar popover and under headings in Settings > Tools. Tools without one go under "Other". Categories are only shown once at least one template has one.

`[[post_install]]` commands run with `sh -c`, in order, right after dotsync installs the tool (from Setup, Install, or `dotsync install`). They don't run when the tool was already installed, and the first one that fails stops the rest and is reported as an install failure. `dotsync install --dry-run` lists them. The wizard's Install step has an "After install" list for these. Use `post_install` for steps tied to installing the app, and a `[setup]` script (below) for steps that need the configs in place.

`strategy = "copy"` is for apps that rewrite their own file and would break a symlink. Numi's preferences plist is the shipped example.

A script install can set environment variables. The zsh template runs the Oh My Zsh installer with `RUNZSH=no`, `CHSH=no`, and `KEEP_ZSHRC=yes`.

Store paths must be relative, unique per tool, and must not escape the store with `..`.

### Install methods

- `script` runs one command with `sh -c`.
- `multi_step` runs a multiline `script` with `sh -e`, so it stops at the first failing line.
- `download` fetches an `https://` URL and runs the file. A `.pkg` opens in Installer (`open -W`), a `.sh` runs with `sh`, and anything else is made executable and run. `args` go to the downloaded file.
- `github_release` installs the latest release of `repo` (`owner/name`). dotsync picks the asset for this Mac's architecture by name (darwin, macos, apple, arm64, aarch64, x86_64, universal), skipping checksum files. Set `asset` to a glob like `"*-aarch64-apple-darwin.tar.gz"` when the automatic pick is wrong. Archives (`.tar.gz`, `.tgz`, `.tar.xz`, `.zip`, `.dmg`) are unpacked. An `.app` goes to `~/Applications`, a `.pkg` opens in Installer, and a lone program goes to `~/.local/bin`. Set `bin` when the release holds several programs. Without a `[check]`, the tool counts as installed when its recorded release is still in place.

```toml
[install]
method = "github_release"
repo = "BurntSushi/ripgrep"
bin = "rg"
```

dotsync remembers which release tag it installed. The app checks for newer releases when the menu opens (at most every 6 hours) and from **Check for tool updates** in Settings > Tools, and then shows an **Update** button on the tool. On the CLI, `dotsync update --check` lists them and `dotsync update [tool]` installs them.

### Setup scripts and variables

A `[setup]` script runs once per Mac, after `dotsync setup` or `adopt` has put the tool's configs in place. It runs with `sh -e`. dotsync records that it ran in `setup-done.json`, so it won't run again. Use **Run setup** in Settings > Tools, or `dotsync run-setup <tool>`, to run it again.

```toml
[setup]
script = """
mkdir -p ~/.config/example
ln -sf "${CONFIG_PATH_2}" ~/.config/example/extra.toml
"""
```

Scripts in `script`, `multi_step`, `download` and `[setup]` get these environment variables:

| Variable | Value |
| --- | --- |
| `CONFIG_PATH` | The first `[[config]]` entry's live path on this Mac, with `~` expanded |
| `CONFIG_PATH_1`, `CONFIG_PATH_2`, ... | Each entry's live path, in the order they appear |
| `TOOL_NAME` | The tool's name |
| `HOME` | The home directory (the test root under `--root`) |

These win over an `env` entry with the same name.

### Config profiles

One tool can keep several synced versions of its config, called profiles. Use them when you install the same apps everywhere but want, say, a work config on your work laptop and a personal one at home. The install, checks and live paths stay the same; only the config files differ.

- The `default` profile lives in `store/<store_folder>/`, as before. Any other profile lives next to it in `store/<store_folder>@<profile>/`, so every profile syncs to every Mac.
- Each Mac picks a profile per tool, saved in its own `config.toml` (`tool_profiles`). Switching relinks the live paths to that profile's copy. Copy-strategy files are saved to the profile you leave first.
- Pick one from **Profile** on the tool in Settings > Tools. **New profile...** starts a profile from this Mac's current config files or as a copy of another profile, then switches to it. If the name is already taken, its old files are kept as `*.dotsync-bak-<timestamp>` in the store.
- Setting up a tool that already has several profiles asks which one this Mac should use first, then carries on as usual (including the "Use synced config" or "Keep this Mac's config" choice).
- Profile names use lowercase letters, digits, `-` and `_`. Tool names and store folders can't contain `@`.

```bash
dotsync profile zed                 # list profiles; * marks this Mac's
dotsync profile zed work --local    # new (or replaced) profile from this Mac's files
dotsync profile zed spare --from work
dotsync profile zed default         # switch to an existing profile
```

### Separate setups for the same app

Config profiles (above) are usually simpler. `store_folder` also lets two templates manage the same live path with separate synced copies. For example, `zed-work` (`store_folder = "zed-work"`) and `zed-personal` (`store_folder = "zed-personal"`) can both point at `~/.config/zed/settings.json`. Turn on `zed-work` on your work Mac and `zed-personal` on your personal Mac. Both folders sync to every Mac, but each Mac only links the one it has enabled. dotsync refuses to enable two tools that share a live path on the same Mac, and a new tool that would clash is saved switched off. The wizard has an optional "Store folder" field for this.

You can also add a tool from Settings > Tools, using the "Add tool..." button that opens a wizard. Pick an app from /Applications, ~/Applications, or your Homebrew casks and formulae (or type one in), and the pick fills in the name, install method, and installed check. Category is a dropdown of the categories your tools already use, and you can type a new one into it. Then set the install method and check, tick any suggested config paths that exist on this Mac or add your own, and choose link or copy for each (preference plists default to copy). Save stays disabled until the exact TOML validates, and saving writes `<name>.toml` to the templates folder, enables the tool, and never overwrites an existing template. After saving, "Adopt now" shows a dry run first and only moves the live files into the store once you confirm. If the tool has no config files (or the dry run finds nothing to move), you just get a Finish button. The wizard doesn't set `import_from`, so add that by hand if you need it.

Each tool in Settings > Tools also has **Edit**, **Duplicate** and **Delete**. Duplicate opens the wizard filled in from that tool as a new one named `<name>-copy`, with a blank store folder so the copy keeps its own synced files. Edit opens the same wizard filled in from the current template, and saving rewrites it as `<name>.toml` (any comments in the old file are lost, but `import_from` values are kept). If you remove a path that was linked, dotsync turns that symlink back into a real file first. Changing a tool's store folder (or renaming a tool that has none) moves the old folder to the new one and relinks its files on this Mac. Your other Macs get the new template through sync, but you need to use "Use synced" there (`dotsync link` on the CLI) to repoint their symlinks. Delete removes only the template, which also syncs to every Mac. Live files, symlinks, and the `store/<name>/` data are left alone.

## Template approval

Templates sync between your Macs, so anyone who can write to a sync target can change one. A template can run shell commands (an install script or download, a GitHub release, a `command` check, `post_install` commands, or a `[setup]` script) and decides which paths get linked. So each Mac only acts on templates it has approved.

- A template that's new on this Mac, or whose content changed (for example, edited on another Mac), shows as **needs review**. Until you approve it, dotsync runs none of its commands and won't install, adopt, link, or copy it. Its synced files still sync as data.
- Review it from the menu bar or Settings > Tools. The review lists every command it can run, every path it touches, and the full template. Approving records a hash of exactly that content in `approved-templates.json`.
- Templates you create or edit in the wizard on this Mac are approved automatically.
- On the first run of a version with approval, the templates already on that Mac are approved, since they were already in use.

CLI equivalent:

```bash
dotsync review zed            # prints what it runs and links, plus the approve command
dotsync approve zed <hash>    # the hash from review; refused if the template changed since
```

## Setting up a second Mac

1. Install dotsync and add the same sync target (Settings > Sync Targets, or `dotsync target add ...`).
2. Sync. The tools from your other Mac show up under **Available** in the menu bar, switched off. Nothing is installed or changed yet.
3. Click **Set up** on each tool you want. You review the template first (see Template approval), then dotsync installs the app and puts the synced config in place.
4. If the app was already installed here and its config differs from the synced one, dotsync asks which to keep: **Use synced config** or **Keep this Mac's config**. The one you don't keep is backed up as `*.dotsync-bak-<timestamp>`. A config created by the install itself is a fresh default, so the synced one always wins there.

CLI equivalent:

```bash
dotsync sync                   # lists new tools that arrived
dotsync review zed && dotsync approve zed <hash>
dotsync setup zed              # stops and asks for a flag if this Mac's config differs
dotsync setup zed --use-synced # or --keep-local
```

## Adding a tool

1. Copy `templates/ghostty.toml` to a new name.
2. Set `name`, the install method, a check, and each live path.
3. Put the file in `~/Library/Application Support/dotsync/store/_templates/` (Settings, Tools, Open templates folder), or keep it in the repo's `templates/` and copy it there. A file added by hand needs approving once (see Template approval).
4. Click **Set up** on it (or enable it in Settings). The menu bar then shows only the actions that apply: **Install**, **Adopt** (move this Mac's existing config into dotsync), or **Use synced** (replace this Mac's config with the synced copy, backing up the old one; this is `dotsync link` on the CLI). A tool that's fully in place shows no buttons.

## Menu bar and conflicts

The popover's tool list scrolls once it gets taller than the screen allows (at most 520 points), and category headers can be collapsed. The popover's Sync card only appears once a target is set up. Each target has its own Sync button, and Sync all and Pause sit in the card header (Sync all shows when both a folder and an S3 target exist).

The Conflicts window groups conflicts by tool. Each file shows this Mac's version and the other Mac's side by side, marks the newer one, and has a "Show differences" diff for text files under 256 KB. A tool with several conflicts gets "Keep all" buttons for either side.

## Icon

The app icon, popover logo, and menu bar template image are drawn by `scripts/make-icon.swift` (no extra tools needed). `macos/Assets/logo.svg` is the same mark as an SVG. To regenerate the PNGs:

```bash
swift scripts/make-icon.swift macos/Dotsync/Assets.xcassets
```

`import` seeds the store once from an existing backup folder, matching each entry's `import_from` name.

## S3-compatible storage

Any target that speaks the S3 API works. Path-style addressing is a checkbox in Settings and `--path-style` on the CLI. The app has a Test connection button. The CLI equivalent is `dotsync target test <id>`.

Cloudflare R2. Path-style, region `auto`:

```bash
export DOTSYNC_SECRET_KEY="your-secret"
dotsync target add s3 r2 \
  --endpoint "https://ACCOUNT_ID.r2.cloudflarestorage.com" \
  --region auto \
  --bucket dotsync \
  --prefix configs \
  --path-style \
  --access-key "your-access-key"
```

MinIO on localhost. Path-style:

```bash
export DOTSYNC_SECRET_KEY="your-secret"
dotsync target add s3 minio \
  --endpoint "http://127.0.0.1:9000" \
  --region us-east-1 \
  --bucket dotsync \
  --path-style \
  --access-key "your-access-key"
```

Backblaze B2. Virtual-host style, so leave path-style off. Use the region in the endpoint:

```bash
export DOTSYNC_SECRET_KEY="your-secret"
dotsync target add s3 b2 \
  --endpoint "https://s3.us-west-004.backblazeb2.com" \
  --region us-west-004 \
  --bucket dotsync \
  --prefix configs \
  --access-key "your-key-id"
```

A folder target needs no credentials:

```bash
dotsync target add folder drive "$HOME/My Drive/Backup/dotsync"
```

## CLI

`cargo run -p dotsync-cli --` or the built `dotsync` binary. `--root DIR` puts every dotsync file under that directory instead of your home. `--dry-run` on the state-changing commands prints what would happen and changes nothing.

```text
dotsync install [--dry-run] [TOOL]
dotsync link [--dry-run] [TOOL]
dotsync adopt TOOL [--force] [--dry-run]
dotsync unlink [--dry-run] [TOOL]
dotsync import FOLDER [--dry-run]
dotsync setup TOOL [--keep-local|--use-synced]
dotsync profile TOOL [PROFILE] [--local | --from PROFILE]
dotsync run-setup TOOL
dotsync update [--check] [TOOL]
dotsync status
dotsync sync
dotsync conflicts
dotsync resolve TARGET PATH --keep local|remote|both
dotsync logs [--limit N] [--level info|warn|error]
dotsync target add folder ID PATH
dotsync target add s3 ID --endpoint URL --region R --bucket B --access-key KEY [--prefix P] [--path-style]
dotsync target test ID
dotsync target list
dotsync target remove ID
```

`target add s3` reads the secret key from `DOTSYNC_SECRET_KEY`.

`adopt` moves the live file into the store and links it back. If the live path is already a symlink somewhere else (an old backup folder, say), adopt follows it, copies what it points at into the store, and repoints the live path at the store. The old target is left untouched. A symlink that points at nothing, or into the dotsync store, is refused. It refuses when the store already has that file, unless you pass `--force` (the existing store file is backed up first). `link` renames a real file that is in the way to `*.dotsync-bak-<timestamp>` and does not delete it. `unlink` leaves a real copy behind.

## App

The menu bar icon follows the engine: a check when idle, the sync arrows while a pass runs, a pause mark when paused, an exclamation circle on error, and a triangle when a file is in conflict.

The popover shows the last sync time, one line per target, Sync now, and Pause or Resume. Each tool is a card with its install and link state and Install, Link, and Adopt. Under it, a line says when the tool's config files last changed and where (for example "Changed 2 hr. ago on this Mac · synced 5 min. ago", or "on studio" when the change came from another Mac), plus the profile when the tool has more than one. Settings > Tools shows the same line. Opening Settings, Logs or Conflicts closes the popover and puts that window in front. If Homebrew is missing, a banner offers to open Terminal with the official installer. Dotsync does not run that installer itself, because it needs an interactive sudo.

Settings has five sections:

- **Sync Targets.** Cloud storage (S3 endpoint, region, bucket, folder in bucket, path-style, and keys saved to the Keychain) and synced folders (a folder that iCloud Drive, Google Drive, Dropbox, or similar already syncs). Test connection reports success or the error.
- **Schedule.** How often to check other Macs (default 300 seconds) and how long to wait after a local edit (default 10 seconds).
- **Tools.** Add, edit, delete, enable or disable a template, open the templates folder, import an existing backup folder.
- **General.** Machine name, and launch at login.
- **Updates.** The running version, a "Check for updates automatically" toggle (on by default), and Check now.

### Auto-update

The app checks [GitHub releases](https://github.com/faulker/dotsync/releases) at launch and once a day while automatic checks are on. When it finds a newer release it asks first: **Update now**, **Later** (ask again at the next check), or **Skip this version** (don't ask about that version again; a newer one still asks). Update now downloads `Dotsync-vX.Y.Z-macos.zip`, checks it against the release's `checksums-sha256.txt`, confirms the bundle id, version and code signature (and, if the running app is Developer ID signed, the same team), then swaps the app in place and relaunches. Check now in Settings never installs on its own; it reports a new version (even a skipped one) and offers an Install button. With automatic checks off, nothing runs on its own.

The app has to live in a folder it can write to (such as `/Applications`) and not be running from a Gatekeeper-translocated copy. Debug builds never check on their own, so a dev build is never replaced by a release. Only the app updates itself; update the CLI from the release page.

The app lives in the menu bar only. While Settings, Logs, or Conflicts is open it also shows in the Dock and Cmd+Tab, and drops back out when the last window closes.

Logs lists recent sync events with an Info, Warn, or Error filter. Conflicts shows both versions of a file (machine, time, size) and Keep local, Keep remote, or Keep both. Keep both leaves the local file in place and saves the remote copy beside it as `.conflict-<machine>-<timestamp>`.
