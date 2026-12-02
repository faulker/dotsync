# Tool research for dotsync (macOS)

Researched 2026-11-30. Sources are linked in each section. Facts marked "not in docs" were not found in official documentation.

## Zed

**Config paths**
- Settings: `~/.config/zed/settings.json`. The FAQ says it "can be found at `~/.config/zed/settings.json`" (no separate macOS-only path is given).
- Keymap: `~/.config/zed/keymap.json`.
- Project overrides: `.zed/settings.json` in the project root (not managed by dotsync).
- Related but not config: `~/Library/Application Support/Zed/debug.json` (global debug configs), `~/Library/Application Support/Zed/languages` (language server downloads).
- Precedence/override env vars (`ZED_CONFIG_DIR`, `XDG_CONFIG_HOME`): not in docs.

**Symlink tolerance and strategy**
- Not documented either way. The user's existing setup already symlinks `~/.config/zed` into the backup folder (per PLAN-dotsync.md), which is evidence that it works in practice, but that is not an official guarantee.
- Recommended: `link` (link the whole `~/.config/zed` directory, or `settings.json` and `keymap.json` individually). Verify once after setup.

**Install method**
- Homebrew cask `zed` (verified with `brew info --cask zed`, version 1.30.2, requires macOS 12+, artifact `Zed.app`). Cask source: https://github.com/Homebrew/homebrew-cask/blob/HEAD/Casks/z/zed.rb
- Download/site: https://zed.dev/

**Installed check**
- App bundle: `/Applications/Zed.app` (present on this machine as of this research). `brew list --cask zed` will not show apps installed outside brew.

**Sources**
- https://zed.dev/faq (settings.json and keymap.json paths)
- https://zed.dev/docs/reference/all-settings (fetched, no path section found)
- https://github.com/Homebrew/homebrew-cask/blob/HEAD/Casks/z/zed.rb

## Ghostty

**Config paths** (loaded in this order, later files override earlier ones; the macOS paths load after the XDG paths)
1. `$XDG_CONFIG_HOME/ghostty/config.ghostty` (defaults to `~/.config/ghostty/config.ghostty`)
2. `$XDG_CONFIG_HOME/ghostty/config` (defaults to `~/.config/ghostty/config`)
3. `~/Library/Application Support/com.mitchellh.ghostty/config.ghostty`
4. `~/Library/Application Support/com.mitchellh.ghostty/config`

The filename is `config.ghostty` (or `config` before 1.2.3). Configuration is optional.

**Symlink tolerance and strategy**
- Docs do not mention symlinks. Ghostty reads the file by path, so a symlink should work, but this is not documented.
- Recommended: `link` for `~/Library/Application Support/com.mitchellh.ghostty/config` (the path the user already has, per PLAN-dotsync.md). Verify after setup. If it breaks, switch to `copy`.

**Install method**
- Homebrew cask `ghostty` (verified with `brew info --cask ghostty`, version 1.4.0, requires macOS 13+, artifact `Ghostty.app`). Cask source: https://github.com/Homebrew/homebrew-cask/blob/HEAD/Casks/g/ghostty.rb
- Site: https://ghostty.org/

**Installed check**
- App bundle: `/Applications/Ghostty.app` (present on this machine as of this research).

**Sources**
- https://ghostty.org/docs/config (config file paths and load order)
- https://github.com/Homebrew/homebrew-cask/blob/HEAD/Casks/g/ghostty.rb

## Oh My Zsh and zsh

**Config paths**
- `~/.zshrc` (Oh My Zsh's installer writes this file unless `KEEP_ZSHRC=yes`). This is the file dotsync should link.
- `~/.oh-my-zsh` is the Oh My Zsh git clone (default `ZSH` path). It is installed by the script, not synced.
- `~/.p10k.zsh` or similar is theme-specific and is not part of this research. The user's backup folder has `zsh.p10k.zsh`.

**Symlink tolerance and strategy**
- Not documented, but zsh reads `~/.zshrc` by path, so a symlink is expected to work.
- Recommended: `link` for `~/.zshrc`. Use `KEEP_ZSHRC=yes` on the installer so it never overwrites an existing file.

**Install method**
- Script (not a Homebrew formula; `brew info oh-my-zsh` reports no such formula):
  `sh -c "$(curl -fsSL https://raw.githubusercontent.com/ohmyzsh/ohmyzsh/master/tools/install.sh)"`
  Mirror if raw.githubusercontent.com is blocked: `https://install.ohmyz.sh/`
- Unattended flags (read from `tools/install.sh`):
  - `RUNZSH=no`: do not launch zsh after install. Default `yes`. Also forced to `no` when stdin is not a TTY.
  - `CHSH=no`: do not change the login shell. Default `yes`. Also forced to `no` when stdin is not a TTY.
  - `KEEP_ZSHRC=yes`: leave an existing `.zshrc` in place. Default `no`.
  - `--unattended` (passed as an argument, e.g. `sh -c "$(curl ...)" "" --unattended`): sets `RUNZSH=no` and `CHSH=no`. The script also sets `OVERWRITE_CONFIRMATION=no`, which the header comment does not mention.
  - `ZSH` sets the install dir (default `$HOME/.oh-my-zsh`). `REPO`, `REMOTE`, `BRANCH` select the source.
- Recommended command for dotsync: `RUNZSH=no CHSH=no KEEP_ZSHRC=yes sh -c "$(curl -fsSL https://raw.githubusercontent.com/ohmyzsh/ohmyzsh/master/tools/install.sh)"`
- zsh itself ships with macOS. Homebrew formula `zsh` exists (`brew info --formula zsh`, stable 5.9.2). Changing the default shell requires `chsh`, which the installer should not run (`CHSH=no`).

**Installed check**
- `[ -d ~/.oh-my-zsh ]` (the default install dir from `tools/install.sh`).
- Shell presence: `command -v zsh`.

**Sources**
- https://github.com/ohmyzsh/ohmyzsh/wiki/Installing-ZSH (the wiki covers installing zsh itself and `chsh`, not Oh My Zsh's installer flags)
- https://github.com/ohmyzsh/ohmyzsh (README install commands and `--unattended`)
- https://raw.githubusercontent.com/ohmyzsh/ohmyzsh/master/tools/install.sh (env var defaults and behavior)
- https://www.zsh.org/ (zsh project)

## Numi

**Settings location**
- Could be partly determined, not fully.
- Preferences plist: `~/Library/Preferences/com.dmitrynikolaev.numi.plist` exists (name seen locally; contents not read). Managed by `cfprefsd`, so do not symlink it. Use `defaults export`/`defaults import` (copy strategy) if dotsync needs to sync it.
- Container: `~/Library/Containers/com.dmitrynikolaev.numi.NumiExtension` exists. Its `Data/Library/Preferences` holds only system-level plists (`com.apple.security*.plist`) by name. No Numi settings file was found there.
- Extensions folder: `~/Library/Application Support/com.dmitrynikolaev.numi/extensions` (per the Numi wiki). This did not match a local name search, so it may not exist yet.
- Documents use plain UTF-8 text with a `.numi` extension (exports, not settings). Per the wiki.
- Not found in the official site or wiki: a config file or documented settings path, or whether settings sync via iCloud.

**Symlink tolerance and strategy**
- Unknown for settings, because the settings are in a `cfprefsd`-managed plist. Symlinking a preferences plist is known to break (cfprefsd caches and rewrites it).
- Recommended: `copy` via `defaults export com.dmitrynikolaev.numi <file>` and `defaults import com.dmitrynikolaev.numi <file>`. Needs a local test on this machine before relying on it. Do not run `defaults import` on the real domain during development.

**Install method**
- Homebrew cask `numi` (verified with `brew info --cask numi`, version 3.35.743, requires macOS, artifact `Numi.app`). Cask source: https://github.com/Homebrew/homebrew-cask/blob/HEAD/Casks/n/numi.rb
- Site: https://numi.app/ (Mac download is a direct `.dmg` link on the site).

**Installed check**
- App bundle: `/Applications/Numi.app` (present on this machine as of this research).

**Sources**
- https://numi.app/
- https://github.com/nikolaeu/numi/wiki (extensions folder, document format; no settings docs)
- https://github.com/Homebrew/homebrew-cask/blob/HEAD/Casks/n/numi.rb

## Recommended strategy summary

| Tool | Strategy | Install | Installed check |
|---|---|---|---|
| Zed | link `~/.config/zed` | cask `zed` | `/Applications/Zed.app` |
| Ghostty | link `~/Library/Application Support/com.mitchellh.ghostty/config` | cask `ghostty` | `/Applications/Ghostty.app` |
| Oh My Zsh | link `~/.zshrc`, installer with `RUNZSH=no CHSH=no KEEP_ZSHRC=yes` | script | `~/.oh-my-zsh` dir |
| Numi | copy via `defaults export`/`import` (unverified locally) | cask `numi` | `/Applications/Numi.app` |
