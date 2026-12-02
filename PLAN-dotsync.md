# Plan: dotsync, a macOS menu bar app for tool installs and config sync

## Background
The user runs the same tools on every Mac (Zed, Ghostty, zsh with Oh My Zsh, Numi, and more over time) and keeps their configs in a backup folder plus S3-compatible storage. Today that is manual. The current backup folder is `~/My Drive/Backup/System/OSX Configs` (Google Drive). It holds `zed/`, `zed.work/`, `karabiner/`, `ghostty.cfg`, `zsh.zshrc`, `zsh.p10k.zsh`, `iterm2-Profiles.json`. `~/.config/zed` is already a symlink into that folder, and dotsync generalizes that pattern.

`dotsync` is a new subproject in the `ai-slop` monorepo at `/Users/sane/Dev/ai-slop/dotsync/`. Every subproject there is self-contained. The user's conventions are Rust, `cargo test`, docblocks on every function, explicit error handling, simple code and no over-engineering. Swift menu bar apps in this repo use XcodeGen (`project.yml`) plus a `build.sh`.

Decisions made with the user:
- **Architecture:** a Rust core with a SwiftUI menu bar app on top, joined with UniFFI (same pattern as `aetr/`). There is also a thin CLI on the same core.
- **Templates:** one TOML file per tool, covering the install method, config path mappings and link/copy strategy. Adding a tool means dropping in a file.
- **Store:** dotsync keeps its own store. Live config paths are symlinked into it, or copied for apps that break symlinks.
- **Sync targets:** S3-compatible storage (R2, MinIO, B2, Wasabi, AWS) and a local folder (for example the Google Drive backup folder). Each is optional, and both are handled internally with no external sync tools. S3 uses a lightweight SigV4 client (`rusty-s3` + blocking `ureq`) with a custom endpoint and a path-style option, not the AWS SDK.
- **Sync model:** two-way across Macs. On a conflict, that one file pauses until the user picks a side in the app. Other files keep syncing.
- **Credentials:** macOS Keychain.
- **Installs:** Homebrew cask/formula, or a script (for example Oh My Zsh). If Homebrew is missing, the app offers to install it.
- **Background running:** the app does the watching itself. Launch at login is an optional toggle (`SMAppService`).

Layout:
- `core/`: Rust crate `dotsync_core` with `crate-type = ["rlib", "staticlib", "cdylib"]`, `uniffi = "0.29"` proc-macros (no UDL), and a `uniffi-bindgen` bin behind a `cli` feature.
- `cli/`: thin clap binary `dotsync`.
- `macos/`: SwiftUI app, XcodeGen `project.yml` + `build-rust.sh` + `build.sh`, macOS 13+, ad-hoc signing, `Generated/` bindings + static lib. Menu bar only (`MenuBarExtra` window style, `LSUIElement = YES`), not sandboxed because it needs `~` and Homebrew.

Data locations (all overridable with a root directory for tests):
- Store: `~/Library/Application Support/dotsync/store/<tool>/...`. Templates live in `store/_templates/` so they sync between Macs.
- Config: `~/Library/Application Support/dotsync/config.toml` (non-secret settings: targets, machine name, intervals).
- Sync state DB: `~/Library/Application Support/dotsync/state.db`.
- Logs: JSON lines at `~/Library/Logs/dotsync/sync.log`, rotated.
- Secrets: Keychain, service `dotsync`, account = target id. Accessed through the `security-framework` crate so the CLI and the app share them.

Environment: Homebrew is at `/opt/homebrew/bin/brew`. GUI apps don't inherit the shell PATH. Ghostty's current config is at `~/Library/Application Support/com.mitchellh.ghostty/config`. Numi has a container at `~/Library/Containers/com.dmitrynikolaev.numi.NumiExtension`, and its real settings location needs confirming. The repo has no existing S3 or file-watching code.

## Goal
**Menu bar app**
- A status icon showing idle, syncing, error or conflicts.
- A popover with last sync time, per-target status, Sync now, pause/resume, and a tool list showing installed and link state with Install / Link / Adopt buttons. If Homebrew is missing, a banner offers to install it.
- A Settings window with these tabs:
  - **Targets:** S3 (endpoint, region, bucket, prefix, path-style, access key and secret saved to Keychain, Test connection) and Folder (path picker).
  - **Sync:** remote poll interval (default 5 min) and debounce (default 10 s).
  - **Tools:** enable/disable templates, open the templates folder, import from an existing backup folder.
  - **General:** machine name and launch at login.
- A Logs window listing recent sync events, with a level filter.
- A Conflicts view. For each file it shows both versions (machine, time, size) with Keep local / Keep remote / Keep both.

**Sync engine**
- Watches the store and the live paths of copy-strategy entries, with debouncing, and polls targets on an interval.
- Runs a three-way compare: local hash vs last-synced hash vs remote hash (from a remote `.dotsync/manifest.json`). From that it uploads, downloads, propagates deletes, or flags a conflict.
- S3 and folder targets go through the same `Target` trait.

**CLI** `dotsync`
- Commands: `install`, `link`, `adopt`, `unlink`, `status`, `sync`, `conflicts`, `resolve`, `logs`, `target add`, `target test`.
- Every state-changing command supports `--dry-run`.

**Templates:** examples for Zed, Ghostty, zsh/Oh My Zsh and Numi.

**Out of scope:** Linux/Windows, encryption at rest, Mac App Store installs, notarization or distribution, auto-update, the AWS SDK, a separate background agent outside the app, and migrating the user's real configs (the user runs Adopt/Import themselves after review).

## References
- Backup folder: `~/My Drive/Backup/System/OSX Configs`
- Repo conventions: `/Users/sane/Dev/ai-slop/CLAUDE.md`
- UniFFI and bindings pattern:
  - `aetr/core/Cargo.toml`
  - `aetr/core/uniffi-bindgen.rs`
  - `aetr/scripts/gen-bindings.sh` (library-mode generate into `macos/Generated/`)
  - `aetr/macos/build-rust.sh` (arm64 + optional x86_64, `lipo` to `lib*.a`)
  - `aetr/macos/project.yml`
  - `aetr/macos/build.sh`
- Menu bar app conventions: `spell-i/project.yml` (`INFOPLIST_KEY_LSUIElement: YES`, XCTest bundle target, `xcodebuild ... test`)
- Keychain from Rust: `claude-usage/src/keychain.rs` (`security_framework::passwords`)
- Launch at login: `disable-imusic/Sources/DisableIMusic/LoginItem.swift` (`SMAppService.mainApp`)
- Zed: https://zed.dev/
- Ghostty: https://ghostty.org/
- Oh My Zsh install: https://github.com/ohmyzsh/ohmyzsh/wiki/Installing-ZSH
- Numi: https://numi.app/
- rusty-s3: https://crates.io/crates/rusty-s3
- UniFFI: https://mozilla.github.io/uniffi-rs/

## Role
You are a task manager agent. You do not implement tasks yourself -- you delegate each step to a subagent, verify its output against the acceptance criteria below, and decide whether to proceed, retry, or escalate.

## Plan
The following steps must be completed in order:
1. **Confirm config paths and install methods** (`quick-search` / haiku, with web access)
   For Zed, Ghostty, Oh My Zsh and Numi, find the official macOS config/settings paths, whether they tolerate symlinks, and the install method (brew cask/formula name, or the script URL plus unattended flags such as `RUNZSH=no CHSH=no KEEP_ZSHRC=yes`). Write the findings to `dotsync/docs/tool-research.md` with a source link per fact.
2. **Workspace scaffold** (`implementer` / sonnet)
   - Create the Cargo workspace (`core`, `cli`), copying aetr's UniFFI setup (`setup_scaffolding!`, the `ffi` feature, the `uniffi-bindgen` bin).
   - Add `core/src/paths.rs` for the data locations, with an overridable root.
   - Add `core/src/config.rs`: load/save `config.toml`, `~` expansion, clear errors for missing keys.
   - `cli` gets a clap command tree with every Goal command (stubs allowed).
3. **Templates** (`implementer` / sonnet)
   - `core/src/template.rs` defines the schema:
     - `name`, optional `description`
     - `install`: `brew_cask`, `brew_formula`, `script` (URL or command + env) or `none`
     - optional `check` (app path or command)
     - `[[config]]` entries with `live`, `store` (relative path), `strategy` (`link` default or `copy`) and `kind` (file/dir, inferred if omitted)
   - Validation: unique names, no absolute `store` paths, no `..` escaping the store.
   - Load from `store/_templates/`, plus a per-machine enabled list in config.
   - Ship example templates in `dotsync/templates/{zed,ghostty,zsh,numi}.toml`, built from step 1's facts.
4. **Link engine** (`deep-reasoner` / opus)
   `core/src/link.rs`. This is the data-loss-sensitive step.
   - `link`: does nothing if the correct symlink already exists. A real file or dir is renamed to `<path>.dotsync-bak-<timestamp>` first. Parent dirs are created. Copy strategy copies the store to live and records a hash.
   - `adopt`: moves live into the store, then links. It refuses if the store entry already exists, unless forced.
   - `unlink`: leaves a real copy behind.
   - `status`: reports `linked`, `missing-store`, `missing-live`, `conflict`, `wrong-target` or `drifted`.
   - `import_folder`: a one-time seed from an existing backup folder, using a per-template `import_from` name.
   - Everything is idempotent and supports `dry_run`.
5. **Installer** (`implementer` / sonnet)
   `core/src/install.rs`:
   - Resolve brew at `/opt/homebrew/bin/brew` or `/usr/local/bin/brew`.
   - Detect installed state via `check`, `brew list --cask` or `brew list --formula`.
   - Install missing tools and return a result per tool. One failure doesn't stop the rest.
   - All commands go through a `CommandRunner` trait so tests can fake them.
   - `install_homebrew_command()` returns the official command. The app opens Terminal with it, because it needs interactive sudo.
6. **Targets and credentials** (`implementer` / sonnet)
   - `core/src/target/` defines a `Target` trait: `list`, `get`, `put`, `delete`, `read_manifest`, `write_manifest`, `test_connection`.
   - Implementations: `FolderTarget`, `S3Target` (`rusty-s3` + `ureq`, custom endpoint, region, path-style, prefix) and an in-memory `MemoryTarget` for tests.
   - `core/src/keychain.rs`: store/load/delete secrets, with the service name injectable for tests.
   - The S3 integration test only runs when the `DOTSYNC_TEST_S3_*` env vars are set.
7. **Sync engine** (`deep-reasoner` / opus)
   - `core/src/sync/` holds a `rusqlite` (bundled) state DB of the last-synced hash per file per target.
   - A pure decision function maps (local, base, remote) to an action, covering upload, download, delete local, delete remote, no-op and conflict.
   - A conflict pauses only that file. A resolution API offers keep local, keep remote, or keep both (renamed `.conflict-<machine>-<ts>` copy).
   - The remote manifest records hash, size, machine name and timestamp per file. It is written after each successful pass.
   - `notify` watcher with a debouncer, plus a poll loop.
   - JSON-lines logger with size-based rotation.
   - A `SyncObserver` callback trait for status and log events.
8. **UniFFI API and CLI** (`implementer` / sonnet)
   - `core/src/api.rs` exposes a `Dotsync` object covering tools, status, install, link, adopt, unlink, sync now, pause/resume, start/stop watching, conflicts, resolve, recent logs, target config, saving secrets, test connection and observer registration.
   - The CLI calls the same functions. The CLI and app must not reimplement core logic.
   - Add `scripts/gen-bindings.sh`, modeled on aetr's.
9. **macOS app scaffold** (`implementer` / sonnet)
   - `macos/project.yml`, `macos/build-rust.sh` and `macos/build.sh` (modeled on aetr), producing `build/<Config>/Dotsync.app`.
   - `DotsyncApp.swift` with a `MenuBarExtra` and `LSUIElement`.
   - A `DotsyncTests` XCTest target.
   - A `CoreClient` protocol wrapping the generated bindings, so view models can be tested with a mock.
   - The observer bridge pushes core events onto the main actor.
10. **App: status and tools** (`implementer` / sonnet)
    Popover with the status icon state, last sync, per-target status, Sync now, pause/resume, the tool list with Install/Link/Adopt and progress, and the Homebrew-missing banner. View-model tests use the mock client.
11. **App: settings, logs, conflicts, login item** (`implementer` / sonnet)
    - The Settings window tabs from the Goal, with credential fields saved through the core's Keychain API, Test connection, and a folder picker.
    - The Logs window with a level filter.
    - The Conflicts view with the three resolutions.
    - A launch-at-login toggle via `SMAppService.mainApp`.
    - View-model tests.
12. **Docs** (`quick-search` / haiku)
    - `dotsync/README.md` covers: what it is, setup, build (`macos/build.sh`, `cargo build`), test (`cargo test`, `xcodebuild test`), config format, template format with an annotated example, adding a tool, S3-compatible setup examples (R2, MinIO, B2), CLI reference, and an app tour.
    - Add a one-line `dotsync/` entry to the Subprojects list in `/Users/sane/Dev/ai-slop/CLAUDE.md`.
13. **End-to-end verification** (task manager, run directly)
    - Use temp roots for two simulated machines (A and B) with a temp folder target. Add a local MinIO only if the user approves installing it.
    - Run the flow: adopt on A → edit → sync → sync on B (file arrives) → edit the same file on both → sync both → exactly one conflict → resolve → both converge.
    - Build the app with `macos/build.sh`, launch it, and confirm the menu bar item, popover, Settings, Logs and Conflicts views render (screenshots), pointed at a temp root.

> If a step's output does not meet the acceptance criteria, retry once with corrective
> guidance. If it fails again, stop and report the failure before proceeding.

## Acceptance Criteria
**Step 1: Confirm config paths and install methods**
- [x] `dotsync/docs/tool-research.md` lists config path(s), symlink tolerance and install method for all 4 tools, each with a source link.
- [x] Numi's settings location is stated, or marked unknown along with what was checked.

**Step 2: Workspace scaffold**
- [x] `cargo build --workspace` succeeds in `dotsync/`.
- [x] `cargo run -p dotsync-cli -- --help` (or the chosen package name) lists every Goal command.
- [x] `cargo test` passes with tests for config round-trip, `~` expansion, root override and the missing-key error.
- [x] `grep -rn "My Drive\|/Users/sane" dotsync/core/src dotsync/cli/src` returns nothing.

**Step 3: Templates**
- [x] All four example templates parse in a test.
- [x] Tests cover: default strategy `link`, duplicate names rejected, absolute `store` rejected, `..` escape rejected, and a new TOML dropped into `_templates/` getting picked up with no code change.

**Step 4: Link engine**
- [x] Temp-dir tests cover: link creates the symlink; re-link is a no-op; an existing real file is renamed to `*.dotsync-bak-*` with its content preserved; adopt moves and links; adopt refuses an existing store entry without force; unlink leaves a real copy; copy strategy reports `drifted` after a live edit; import_folder seeds the store; every status variant is produced at least once.
- [x] Dry-run tests show no filesystem changes.
- [x] Reading `core/src/link.rs` confirms there is no `remove_file`/`remove_dir_all` on a live path that isn't a symlink.

**Step 5: Installer**
- [x] Fake-runner tests cover: already-installed skipped, cask install, formula install, script install with env, one failure not stopping the next, brew-missing detection.
- [x] `dotsync install --dry-run` against the example templates prints commands and runs none.

**Step 6: Targets and credentials**
- [x] A shared trait test suite passes for both `MemoryTarget` and `FolderTarget` (put/get/list/delete/manifest round-trip, nested paths).
- [x] An S3 unit test checks the presigned URL shape for path-style vs virtual-host and a custom endpoint.
- [x] The S3 integration test is skipped (not failed) without env vars.
- [x] The Keychain round-trip test uses a test-only service name and deletes its item afterwards.

**Step 7: Sync engine**
- [x] Decision-table tests cover: local-only change, remote-only change, both changed (conflict), local delete, remote delete, delete vs edit (conflict), first sync with an existing remote, and an identical change on both sides (no conflict).
- [x] A two-machine simulation over one `MemoryTarget` converges after edits on each side.
- [x] A concurrent edit produces exactly one conflict, other files still sync, and each of the three resolutions clears it with the expected file contents.
- [x] A watcher test with a short debounce shows several rapid writes trigger exactly one sync.
- [x] A log rotation test passes.

**Step 8: UniFFI API and CLI**
- [x] `scripts/gen-bindings.sh` produces `macos/Generated/dotsync_core.swift` and the FFI modulemap.
- [x] The CLI e2e test in a temp root runs `link`, `status`, `sync` against a folder target, `conflicts` and `resolve` successfully.
- [x] Reading the CLI confirms it only calls `dotsync_core` APIs (no duplicated sync, link or install logic).

**Step 9: macOS app scaffold**
- [x] `macos/build.sh` produces `macos/build/Debug/Dotsync.app`.
- [x] `xcodebuild -project macos/Dotsync.xcodeproj -scheme Dotsync test` passes.
- [x] The built app's Info.plist has `LSUIElement` true.

**Step 10: App: status and tools**
- [x] View-model tests cover: status icon state per core status, Sync now calling the core, install/link/adopt actions updating tool state, and the Homebrew banner shown only when brew is missing.

**Step 11: App: settings, logs, conflicts, login item**
- [x] View-model tests cover: saving an S3 target writes the secret through the core (mocked), Test connection success and failure states, log level filtering, each conflict resolution calling the core, and the login toggle reflecting `SMAppService` status (behind a protocol).

**Step 12: Docs**
- [x] `dotsync/README.md` contains every section listed in step 12.
- [x] `/Users/sane/Dev/ai-slop/CLAUDE.md` has a one-line `dotsync/` entry.

**Step 13: End-to-end verification**
- [x] The two-machine scenario completes as described, with command output captured.
- [x] Screenshots show the menu bar item, popover, Settings, Logs and Conflicts views.
- [x] No files under the real `~/.config`, the real backup folder, real `~/Library` app data, real Keychain items or any real bucket were touched.

**Overall**
- [x] `cargo test --workspace` and `cargo clippy --workspace -- -D warnings` pass.
- [x] `xcodebuild ... test` passes and `macos/build.sh` builds the app.
- [x] Every Goal feature exists in the app and in the CLI where listed, and works in the e2e run.
- [x] A new tool can be added by dropping in a TOML file, with no code changes.

## Constraints
- **Do not make assumptions.** If something is ambiguous or missing, ask before proceeding.
- **Batch clarifying questions.** If you need to ask, collect all questions and ask at once
  before starting any steps.
- **Do not proceed past a failed step** without explicit instruction.
- Never read or write the real backup folder, real `~/.config`, real `~/Library` app data, real Keychain items (other than a test-only service name) or any real bucket during development or tests. Use temp roots only.
- Never run a real `brew install`, the Oh My Zsh installer or the Homebrew installer during development. Use the fake runner or dry-run.
- Don't bake the user's own paths, usernames, endpoints or bucket names into code as defaults. Use config, and fail with instructions when it's missing.
- Ask before installing MinIO or any other system tool for testing.
- Don't use `git stash` in this repo (concurrent sessions share it). No commits unless the user asks.
- Only touch files under `ai-slop/dotsync/`, plus the one-line entry in `ai-slop/CLAUDE.md`.
- Keep dependencies modest: `clap`, `serde`, `toml`, `serde_json`, `uniffi`, `notify` + debouncer, `rusty-s3`, `ureq`, `rusqlite` (bundled), `security-framework`, `sha2`, `anyhow`/`thiserror`, `tempfile` (dev). Ask before adding anything heavier (tokio, the AWS SDK).
