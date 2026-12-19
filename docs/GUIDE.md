# User guide

Everyday use of the dotsync menu bar app, sync targets, and multiple Macs.

[Back to README](../README.md)

## Setting up a second Mac

1. Install dotsync and add the same sync target (Settings > Sync Targets, or `dotsync target add ...`).
2. Sync. The tools from your other Mac show up under **Available** in the menu bar, switched off. Nothing is installed or changed yet.
3. Click **Set up** on each tool you want. You review the template first (see [Template approval](TEMPLATES.md#template-approval)), then dotsync installs the app and puts the synced config in place.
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
3. Put the file in `~/Library/Application Support/dotsync/store/_templates/` (Settings, Tools, Open templates folder), or keep it in the repo's `templates/` and copy it there. A file added by hand needs approving once (see [Template approval](TEMPLATES.md#template-approval)).
4. Click **Set up** on it (or enable it in Settings). The menu bar then shows only the actions that apply: **Install**, **Adopt** (move this Mac's existing config into dotsync), or **Use synced** (replace this Mac's config with the synced copy, backing up the old one; this is `dotsync link` on the CLI). A tool that's fully in place shows no buttons.

## Menu bar and conflicts

The popover's tool list scrolls once it gets taller than the screen allows (at most 520 points), and category headers can be collapsed. The popover's Sync card only appears once a target is set up. Each target has its own Sync button, and Sync all and Pause sit in the card header (Sync all shows when both a folder and an S3 target exist).

The Conflicts window groups conflicts by tool. Each file shows this Mac's version and the other Mac's side by side, marks the newer one, and has a "Show differences" diff for text files under 256 KB. A tool with several conflicts gets "Keep all" buttons for either side.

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

## Config

`config.toml` holds non-secret settings. A missing `machine_name` is an error. Sync intervals default to a 300 second poll and a 10 second debounce. The app's Schedule settings show the poll in minutes and store it as seconds.

There can be one `s3` target and one `folder` target. Adding a second of the same kind fails; edit the existing one instead (in the app, or by re-running `dotsync target add` with the same id). When editing an S3 target in the app, leave the keys blank to keep the ones in the Keychain.

`enabled_tools` lists exactly the tools that are on for this Mac. It is per Mac and never syncs. So is `tool_profiles`, which maps a tool to the config profile this Mac uses (see [Config profiles](TEMPLATES.md#config-profiles)). Tools not listed use `default`. Configs written by older versions (no `version` key, where an empty list meant "all") are upgraded on launch to list the tools approved on that Mac.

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
