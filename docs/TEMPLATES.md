# Tool templates

How a tool template works, how to write one, and how approval keeps synced templates safe.

[Back to README](../README.md)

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
