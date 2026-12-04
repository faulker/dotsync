//! New-template wizard: FFI-friendly draft types that mirror a tool template,
//! their conversion into `template::Tool`, validation with the same rules as
//! `load_templates`, TOML serialization, and a no-overwrite atomic write.
//! The `Dotsync` methods that use these live in `app.rs`.

use crate::app::DotsyncError;
use crate::install::{find_brew_real, CommandRunner, RealRunner};
use crate::paths::{expand_tilde_with, Paths};
use crate::template::{validate_tool, Check, ConfigEntry, InstallSpec, Kind, PostInstall, SetupSpec, Strategy, Tool};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// One environment variable for a script install.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct EnvVar {
    /// Variable name.
    pub key: String,
    /// Variable value.
    pub value: String,
}

/// Install method of a draft (mirrors `InstallSpec`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum DraftInstall {
    /// `brew install --cask <name>`.
    BrewCask {
        /// Cask name.
        name: String,
    },
    /// `brew install <name>`.
    BrewFormula {
        /// Formula name.
        name: String,
    },
    /// Run a shell command with extra environment variables.
    Script {
        /// Command run with `sh -c`.
        command: String,
        /// Extra environment variables; keys must be unique.
        env: Vec<EnvVar>,
    },
    /// A multiline shell script run with `sh -e`.
    MultiStep {
        /// Script body.
        script: String,
        /// Extra environment variables; keys must be unique.
        env: Vec<EnvVar>,
    },
    /// Download a file over https and run it.
    Download {
        /// https URL.
        url: String,
        /// Arguments passed to the downloaded file.
        args: Vec<String>,
        /// Extra environment variables; keys must be unique.
        env: Vec<EnvVar>,
    },
    /// Install the latest GitHub release asset for this Mac.
    GithubRelease {
        /// `owner/name`.
        repo: String,
        /// Optional asset glob.
        asset: Option<String>,
        /// Optional binary name.
        bin: Option<String>,
    },
    /// Nothing to install (config only).
    None,
}

/// Installed check of a draft (mirrors `Check`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum DraftCheck {
    /// An app bundle exists.
    App {
        /// Bundle path.
        app: String,
    },
    /// A path exists (`~` allowed).
    Path {
        /// Path to test.
        path: String,
    },
    /// A shell command exits 0.
    Command {
        /// Command run with `sh -c`.
        command: String,
    },
}

/// One managed path of a draft (mirrors `ConfigEntry` without `import_from`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct DraftEntry {
    /// Live path on the machine; `~` is expanded.
    pub live: String,
    /// Path inside `store/<tool>/`; relative, no `..`.
    pub store: String,
    /// Link or copy.
    pub strategy: Strategy,
    /// File or dir; inferred from the live path when absent.
    pub kind: Option<Kind>,
}

/// A tool template being built by the wizard.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct ToolDraft {
    /// Unique tool name; also the template file name and store folder.
    pub name: String,
    /// Optional human description.
    pub description: Option<String>,
    /// Optional category; `None` or blank leaves the tool uncategorized.
    pub category: Option<String>,
    /// Optional store folder name; `None` or empty uses `name`.
    pub store_folder: Option<String>,
    /// How to install the tool.
    pub install: DraftInstall,
    /// How to tell the tool is already installed.
    pub check: Option<DraftCheck>,
    /// Config paths the tool manages.
    pub entries: Vec<DraftEntry>,
    /// Commands run with `sh -c`, in order, after dotsync installs the tool.
    /// Blank lines are dropped.
    pub post_install: Vec<String>,
    /// Script run once per Mac after the configs are first in place; `None`
    /// or blank means no setup script.
    pub setup_script: Option<String>,
    /// Extra environment variables for the setup script.
    pub setup_env: Vec<EnvVar>,
}

/// Builds a `DotsyncError` from a message.
fn fail(message: impl Into<String>) -> DotsyncError {
    DotsyncError::Message { message: message.into() }
}

/// Builds an env map from draft rows; fails on blank or duplicate names.
fn env_map(env: Vec<EnvVar>) -> Result<BTreeMap<String, String>, DotsyncError> {
    let mut map = BTreeMap::new();
    for EnvVar { key, value } in env {
        if key.trim().is_empty() {
            return Err(fail("environment variable names must not be empty"));
        }
        if map.insert(key.clone(), value).is_some() {
            return Err(fail(format!("duplicate environment variable {key:?}")));
        }
    }
    Ok(map)
}

/// Draft rows from an env map.
fn env_rows(env: &BTreeMap<String, String>) -> Vec<EnvVar> {
    env.iter().map(|(k, v)| EnvVar { key: k.clone(), value: v.clone() }).collect()
}

/// `None` for a blank optional string, else the trimmed value.
fn non_blank(s: Option<String>) -> Option<String> {
    s.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

impl TryFrom<ToolDraft> for Tool {
    type Error = DotsyncError;

    /// Converts a draft into a template tool. Fails on duplicate env keys.
    fn try_from(d: ToolDraft) -> Result<Self, DotsyncError> {
        let install = match d.install {
            DraftInstall::BrewCask { name } => InstallSpec::BrewCask { name },
            DraftInstall::BrewFormula { name } => InstallSpec::BrewFormula { name },
            DraftInstall::Script { command, env } => InstallSpec::Script { command, env: env_map(env)? },
            DraftInstall::MultiStep { script, env } => InstallSpec::MultiStep { script, env: env_map(env)? },
            DraftInstall::Download { url, args, env } => InstallSpec::Download {
                url: url.trim().to_string(),
                args: args.into_iter().filter(|a| !a.is_empty()).collect(),
                env: env_map(env)?,
            },
            DraftInstall::GithubRelease { repo, asset, bin } => InstallSpec::GithubRelease {
                repo: repo.trim().to_string(),
                asset: non_blank(asset),
                bin: non_blank(bin),
            },
            DraftInstall::None => InstallSpec::None,
        };
        let check = d.check.map(|c| match c {
            DraftCheck::App { app } => Check::App { app },
            DraftCheck::Path { path } => Check::Path { path },
            DraftCheck::Command { command } => Check::Command { command },
        });
        let config = d
            .entries
            .into_iter()
            .map(|e| ConfigEntry { live: e.live, store: e.store, strategy: e.strategy, kind: e.kind, import_from: None })
            .collect();
        let store_folder = d.store_folder.map(|f| f.trim().to_string()).filter(|f| !f.is_empty());
        let category = d.category.map(|c| c.trim().to_string()).filter(|c| !c.is_empty());
        let post_install = d
            .post_install
            .into_iter()
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty())
            .map(|command| PostInstall { command })
            .collect();
        let setup = match d.setup_script.filter(|s| !s.trim().is_empty()) {
            Some(script) => Some(SetupSpec { script, env: env_map(d.setup_env)? }),
            None => None,
        };
        Ok(Tool { name: d.name, description: d.description, category, store_folder, install, check, config, post_install, setup, profile: None })
    }
}

impl From<&Tool> for ToolDraft {
    /// Converts a template tool into an editable draft (drops `import_from`,
    /// which the edit path restores from the original by live path).
    fn from(t: &Tool) -> Self {
        let install = match &t.install {
            InstallSpec::BrewCask { name } => DraftInstall::BrewCask { name: name.clone() },
            InstallSpec::BrewFormula { name } => DraftInstall::BrewFormula { name: name.clone() },
            InstallSpec::Script { command, env } => DraftInstall::Script { command: command.clone(), env: env_rows(env) },
            InstallSpec::MultiStep { script, env } => DraftInstall::MultiStep { script: script.clone(), env: env_rows(env) },
            InstallSpec::Download { url, args, env } => {
                DraftInstall::Download { url: url.clone(), args: args.clone(), env: env_rows(env) }
            }
            InstallSpec::GithubRelease { repo, asset, bin } => {
                DraftInstall::GithubRelease { repo: repo.clone(), asset: asset.clone(), bin: bin.clone() }
            }
            InstallSpec::None => DraftInstall::None,
        };
        let check = t.check.as_ref().map(|c| match c {
            Check::App { app } => DraftCheck::App { app: app.clone() },
            Check::Path { path } => DraftCheck::Path { path: path.clone() },
            Check::Command { command } => DraftCheck::Command { command: command.clone() },
        });
        let entries = t
            .config
            .iter()
            .map(|e| DraftEntry { live: e.live.clone(), store: e.store.clone(), strategy: e.strategy, kind: e.kind })
            .collect();
        ToolDraft {
            name: t.name.clone(),
            description: t.description.clone(),
            category: t.category.clone(),
            store_folder: t.store_folder.clone(),
            install,
            check,
            entries,
            post_install: t.post_install.iter().map(|p| p.command.clone()).collect(),
            setup_script: t.setup.as_ref().map(|s| s.script.clone()),
            setup_env: t.setup.as_ref().map(|s| env_rows(&s.env)).unwrap_or_default(),
        }
    }
}

/// Converts and validates a draft against the already loaded `existing`
/// tools, using the same rules as `load_templates` (name, store paths, unique
/// names and store folders). A live path may repeat another tool's (only one
/// of them can be enabled per Mac). Returns the tool and its TOML text.
///
/// `original` is the tool being edited, if any: it is left out of the clash
/// checks, and its own template file (`original_file`) may be the target.
pub(crate) fn check_draft(
    draft: ToolDraft,
    existing: &[Tool],
    templates_dir: &Path,
    original: Option<(&str, &Path)>,
) -> Result<(Tool, String), DotsyncError> {
    if draft.name.trim().is_empty() {
        return Err(fail("tool name is required"));
    }
    let tool = Tool::try_from(draft)?;
    let file = template_path(templates_dir, &tool.name);
    validate_tool(&tool, &file)?;
    let existing: Vec<&Tool> = existing.iter().filter(|t| Some(t.name.as_str()) != original.map(|o| o.0)).collect();
    if existing.iter().any(|t| t.name == tool.name) {
        return Err(fail(format!("a tool named {:?} already exists", tool.name)));
    }
    if file.exists() && original.map(|o| o.1) != Some(file.as_path()) {
        return Err(fail(format!("template file {} already exists", file.display())));
    }
    if let Some(other) = existing.iter().find(|t| t.store_folder() == tool.store_folder()) {
        return Err(fail(format!("store folder {:?} is already used by tool {:?}", tool.store_folder(), other.name)));
    }
    let mut lives = BTreeSet::new();
    for e in &tool.config {
        if !lives.insert(e.live.as_str()) {
            return Err(fail(format!("live path {:?} is listed twice", e.live)));
        }
    }
    let text = toml::to_string(&tool).map_err(|e| fail(format!("could not serialize template: {e}")))?;
    Ok((tool, text))
}

/// The template file path for tool `name`.
pub(crate) fn template_path(templates_dir: &Path, name: &str) -> PathBuf {
    templates_dir.join(format!("{name}.toml"))
}

/// Writes `text` to `<dir>/<name>.toml` atomically without ever replacing an
/// existing file: writes a temp file in the same folder, then hard-links it
/// into place (which fails if the target exists) and removes the temp file.
pub(crate) fn write_new_template(dir: &Path, name: &str, text: &str) -> Result<PathBuf, DotsyncError> {
    let target = template_path(dir, name);
    let tmp = dir.join(format!(".{name}.toml.{}.tmp", std::process::id()));
    let io = |p: &Path, e: std::io::Error| fail(format!("could not write {}: {e}", p.display()));
    std::fs::write(&tmp, text).map_err(|e| io(&tmp, e))?;
    let linked = std::fs::hard_link(&tmp, &target);
    let _ = std::fs::remove_file(&tmp);
    match linked {
        Ok(()) => Ok(target),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            Err(fail(format!("template file {} already exists", target.display())))
        }
        Err(e) => Err(io(&target, e)),
    }
}

/// Writes `text` to `<dir>/<name>.toml` atomically, replacing any existing
/// file: writes a temp file in the same folder, then renames it into place.
pub(crate) fn write_template_replacing(dir: &Path, name: &str, text: &str) -> Result<PathBuf, DotsyncError> {
    let target = template_path(dir, name);
    let tmp = dir.join(format!(".{name}.toml.{}.tmp", std::process::id()));
    let io = |p: &Path, e: std::io::Error| fail(format!("could not write {}: {e}", p.display()));
    std::fs::write(&tmp, text).map_err(|e| io(&tmp, e))?;
    if let Err(e) = std::fs::rename(&tmp, &target) {
        let _ = std::fs::remove_file(&tmp);
        return Err(io(&target, e));
    }
    Ok(target)
}

/// Finds the template file in `dir` whose tool name is `name`. File names
/// need not match tool names, so every `*.toml` is parsed; unparsable files
/// are skipped (`load_templates` already rejected them at load time).
pub(crate) fn find_template_file(dir: &Path, name: &str) -> Result<PathBuf, DotsyncError> {
    let entries = std::fs::read_dir(dir).map_err(|e| fail(format!("could not read {}: {e}", dir.display())))?;
    for entry in entries.flatten() {
        let p = entry.path();
        if !(p.is_file() && p.extension().is_some_and(|e| e == "toml")) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        if toml::from_str::<Tool>(&text).is_ok_and(|t| t.name == name) {
            return Ok(p);
        }
    }
    Err(fail(format!("no template file for tool {name:?} in {}", dir.display())))
}

/// Default store name for a live path: its last component with any leading
/// dots removed (`~/.zshrc` gives `zshrc`, `~/.config/zed` gives `zed`).
/// Falls back to `config` when nothing usable is left.
pub fn suggest_store_name(live: &str) -> String {
    let name = Path::new(live.trim())
        .file_name()
        .map(|n| n.to_string_lossy().trim_start_matches('.').to_string())
        .unwrap_or_default();
    if name.is_empty() || name == "~" {
        "config".to_string()
    } else {
        name
    }
}

/// Where a discovered app came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum AppSource {
    /// A `*.app` bundle in an applications folder.
    App,
    /// A Homebrew cask without a matching bundle.
    BrewCask,
    /// A Homebrew formula.
    BrewFormula,
}

/// An installed app or brew package offered as a template starting point.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct AppCandidate {
    /// Suggested tool name (lowercase, dash separated).
    pub name: String,
    /// Name to show to the user.
    pub display_name: String,
    /// `CFBundleIdentifier` when known.
    pub bundle_id: Option<String>,
    /// Where it was found.
    pub source: AppSource,
    /// Prefilled install method.
    pub install: DraftInstall,
    /// Prefilled installed check.
    pub check: Option<DraftCheck>,
}

/// A config path that exists on this machine, suggested for a template.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct PathSuggestion {
    /// Live path in `~` form, as written in a template.
    pub live: String,
    /// File or dir, from the filesystem.
    pub kind: Kind,
    /// Recommended strategy (copy for preference plists, else link).
    pub strategy: Strategy,
    /// Suggested store path, unique within the suggestion list.
    pub store: String,
}

/// Lowercases `name` and joins its alphanumeric runs with dashes
/// ("Visual Studio Code" gives "visual-studio-code").
fn slugify(name: &str) -> String {
    name.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

/// Reads one key from a plist with `plutil`; any failure or empty value is `None`.
fn plist_value(runner: &dyn CommandRunner, plist: &Path, key: &str) -> Option<String> {
    let args = ["-extract", key, "raw", "-o", "-"].map(String::from).into_iter().chain([plist.display().to_string()]).collect::<Vec<_>>();
    let out = runner.run("/usr/bin/plutil", &args, &BTreeMap::new()).ok()?;
    let v = out.stdout.trim();
    (out.status_code == 0 && !v.is_empty()).then(|| v.to_string())
}

/// Runs `brew list <flag> -1` and returns the names; `None` on any failure.
fn brew_list(runner: &dyn CommandRunner, brew: &Path, flag: &str) -> Option<Vec<String>> {
    let args = ["list", flag, "-1"].map(String::from).to_vec();
    let out = runner.run(&brew.to_string_lossy(), &args, &BTreeMap::new()).ok()?;
    (out.status_code == 0).then(|| out.stdout.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
}

/// Discovers apps using the real filesystem, `plutil` and brew (if present).
pub(crate) fn discover_apps_real(paths: &Paths) -> Vec<AppCandidate> {
    let (casks, formulae) = match find_brew_real() {
        Some(brew) => (brew_list(&RealRunner, &brew, "--cask"), brew_list(&RealRunner, &brew, "--formula")),
        None => (None, None),
    };
    discover_apps_with(&paths.app_dirs, &RealRunner, casks, formulae)
}

/// Builds candidates from the top level of `app_dirs` plus the given brew
/// cask and formula lists (`None` when brew is unavailable or failed).
/// De-duplicates by name (app, then cask, then formula) and sorts by display
/// name, case-insensitive.
pub(crate) fn discover_apps_with(
    app_dirs: &[PathBuf],
    runner: &dyn CommandRunner,
    casks: Option<Vec<String>>,
    formulae: Option<Vec<String>>,
) -> Vec<AppCandidate> {
    let casks = casks.unwrap_or_default();
    let mut by_name: BTreeMap<String, AppCandidate> = BTreeMap::new();
    for dir in app_dirs {
        let Ok(rd) = std::fs::read_dir(dir) else { continue };
        let mut apps: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "app")).collect();
        apps.sort();
        for app in apps {
            let stem = app.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let plist = app.join("Contents").join("Info.plist");
            let display_name = plist_value(runner, &plist, "CFBundleName").unwrap_or_else(|| stem.clone());
            let name = slugify(&stem);
            if name.is_empty() || by_name.contains_key(&name) {
                continue;
            }
            let install = match casks.iter().find(|c| slugify(c) == name) {
                Some(cask) => DraftInstall::BrewCask { name: cask.clone() },
                None => DraftInstall::None,
            };
            by_name.insert(
                name.clone(),
                AppCandidate {
                    name,
                    display_name,
                    bundle_id: plist_value(runner, &plist, "CFBundleIdentifier"),
                    source: AppSource::App,
                    install,
                    check: Some(DraftCheck::App { app: app.display().to_string() }),
                },
            );
        }
    }
    for cask in casks {
        let name = slugify(&cask);
        if name.is_empty() || by_name.contains_key(&name) {
            continue;
        }
        let install = DraftInstall::BrewCask { name: cask.clone() };
        by_name.insert(name.clone(), AppCandidate { name, display_name: cask, bundle_id: None, source: AppSource::BrewCask, install, check: None });
    }
    for formula in formulae.unwrap_or_default() {
        let name = slugify(&formula);
        if name.is_empty() || by_name.contains_key(&name) {
            continue;
        }
        let check = Some(DraftCheck::Command { command: format!("command -v {formula}") });
        let install = DraftInstall::BrewFormula { name: formula.clone() };
        by_name.insert(name.clone(), AppCandidate { name, display_name: formula, bundle_id: None, source: AppSource::BrewFormula, install, check });
    }
    let mut out: Vec<AppCandidate> = by_name.into_values().collect();
    out.sort_by_key(|c| c.display_name.to_lowercase());
    out
}

/// Returns the existing candidate config paths for an app under `home`
/// (`~/.config/<name>`, dotfiles, Application Support, Preferences plist and
/// Containers). Plists get `Copy`, everything else `Link`. Store names come
/// from `suggest_store_name` and are made unique with a numeric suffix.
pub(crate) fn suggest_paths(home: &Path, name: &str, bundle_id: Option<&str>) -> Vec<PathSuggestion> {
    let mut candidates: Vec<(String, Strategy)> = vec![
        (format!("~/.config/{name}"), Strategy::Link),
        (format!("~/.{name}"), Strategy::Link),
        (format!("~/.{name}rc"), Strategy::Link),
        (format!("~/Library/Application Support/{name}"), Strategy::Link),
    ];
    if let Some(id) = bundle_id {
        candidates.push((format!("~/Library/Application Support/{id}"), Strategy::Link));
        candidates.push((format!("~/Library/Preferences/{id}.plist"), Strategy::Copy));
        candidates.push((format!("~/Library/Containers/{id}"), Strategy::Link));
    }
    let mut used = BTreeSet::new();
    let mut out = Vec::new();
    for (live, strategy) in candidates {
        let Ok(meta) = std::fs::metadata(expand_tilde_with(&live, home)) else { continue };
        let kind = if meta.is_dir() { Kind::Dir } else { Kind::File };
        let base = suggest_store_name(&live);
        let mut store = base.clone();
        let mut n = 2;
        while !used.insert(store.clone()) {
            store = format!("{base}-{n}");
            n += 1;
        }
        out.push(PathSuggestion { live, kind, strategy, store });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::template::load_templates;
    use crate::Dotsync;
    use std::sync::Arc;

    /// Opens a `Dotsync` under a fresh temp root.
    fn open() -> (tempfile::TempDir, Arc<Dotsync>) {
        let root = tempfile::tempdir().unwrap();
        let ds = Dotsync::with_keychain(Some(root.path().display().to_string()), "dotsync-test-wizard".into()).unwrap();
        (root, ds)
    }

    /// A draft with one link entry.
    fn draft(name: &str, install: DraftInstall, check: Option<DraftCheck>) -> ToolDraft {
        ToolDraft {
            name: name.into(),
            description: Some(format!("{name} tool")),
            category: None,
            store_folder: None,
            install,
            check,
            entries: vec![DraftEntry { live: format!("~/.{name}rc"), store: format!("{name}rc"), strategy: Strategy::Link, kind: None }],
            post_install: vec![],
            setup_script: None,
            setup_env: vec![],
        }
    }

    /// Category and post-install commands survive preview, load and edit;
    /// blanks are dropped and values trimmed.
    #[test]
    fn category_and_post_install_round_trip() {
        let mut d = draft("cat", DraftInstall::BrewFormula { name: "jq".into() }, None);
        d.category = Some("  Shell ".into());
        d.post_install = vec!["echo one".into(), "   ".into(), " echo two ".into()];
        let tool = Tool::try_from(d.clone()).unwrap();
        assert_eq!(tool.category.as_deref(), Some("Shell"));
        let cmds: Vec<_> = tool.post_install.iter().map(|p| p.command.as_str()).collect();
        assert_eq!(cmds, ["echo one", "echo two"]);
        assert_round_trip(d);
        let back = ToolDraft::from(&tool);
        assert_eq!(back.category.as_deref(), Some("Shell"));
        assert_eq!(back.post_install, vec!["echo one", "echo two"]);
    }

    /// Writes a hand-made template into the templates folder and reloads.
    fn drop_template(ds: &Dotsync, name: &str, live: &str) {
        let text = format!("name = \"{name}\"\n[install]\nmethod = \"none\"\n[[config]]\nlive = \"{live}\"\nstore = \"{name}\"\n");
        std::fs::write(Path::new(&ds.templates_dir()).join(format!("{name}.toml")), text).unwrap();
        ds.reload_templates().unwrap();
        // A dropped-in template starts off; enable it unless it would clash.
        let _ = ds.set_tool_enabled(name.into(), true);
    }

    /// Previews `d`, writes the text to a fresh folder, and checks
    /// `load_templates` parses it into the same tool.
    fn assert_round_trip(d: ToolDraft) {
        let (_root, ds) = open();
        let text = ds.preview_template(d.clone()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("t.toml"), &text).unwrap();
        let loaded = load_templates(dir.path()).unwrap();
        assert_eq!(loaded, vec![Tool::try_from(d).unwrap()], "{text}");
    }

    #[test]
    fn round_trip_each_install_method() {
        assert_round_trip(draft("a", DraftInstall::BrewCask { name: "zed".into() }, None));
        assert_round_trip(draft("b", DraftInstall::BrewFormula { name: "jq".into() }, None));
        assert_round_trip(draft("c", DraftInstall::None, None));
        let env = vec![EnvVar { key: "RUNZSH".into(), value: "no".into() }, EnvVar { key: "A".into(), value: "1 2".into() }];
        assert_round_trip(draft("d", DraftInstall::Script { command: "sh -c 'echo \"hi\"'".into(), env }, None));
        assert_round_trip(draft("e", DraftInstall::Script { command: "true".into(), env: vec![] }, None));
        let env = vec![EnvVar { key: "K".into(), value: "v".into() }];
        assert_round_trip(draft("f", DraftInstall::MultiStep { script: "echo 1\necho \"$CONFIG_PATH\"\n".into(), env }, None));
        let dl = DraftInstall::Download { url: "https://x.dev/i.sh".into(), args: vec!["-y".into()], env: vec![] };
        assert_round_trip(draft("g", dl, None));
        let gh = DraftInstall::GithubRelease { repo: "o/r".into(), asset: Some("*.zip".into()), bin: None };
        assert_round_trip(draft("h", gh, None));
        let mut with_setup = draft("i", DraftInstall::None, None);
        with_setup.setup_script = Some("ln -s \"$CONFIG_PATH_1\" ~/x\n".into());
        with_setup.setup_env = vec![EnvVar { key: "A".into(), value: "1".into() }];
        assert_round_trip(with_setup);
    }

    /// Blank setup scripts and blank GitHub asset/bin fields are dropped.
    #[test]
    fn blank_optional_fields_dropped() {
        let mut d = draft("a", DraftInstall::GithubRelease { repo: " o/r ".into(), asset: Some(" ".into()), bin: Some("".into()) }, None);
        d.setup_script = Some("  ".into());
        let t = Tool::try_from(d).unwrap();
        assert_eq!(t.install, InstallSpec::GithubRelease { repo: "o/r".into(), asset: None, bin: None });
        assert!(t.setup.is_none());
    }

    #[test]
    fn round_trip_each_check_kind() {
        let none = || DraftInstall::None;
        assert_round_trip(draft("a", none(), Some(DraftCheck::App { app: "/Applications/Zed.app".into() })));
        assert_round_trip(draft("b", none(), Some(DraftCheck::Path { path: "~/.oh-my-zsh".into() })));
        assert_round_trip(draft("c", none(), Some(DraftCheck::Command { command: "command -v jq".into() })));
    }

    #[test]
    fn round_trip_copy_kind_and_no_entries() {
        let mut d = draft("a", DraftInstall::None, None);
        d.entries.push(DraftEntry { live: "~/Library/Preferences/a.plist".into(), store: "a.plist".into(), strategy: Strategy::Copy, kind: Some(Kind::File) });
        d.entries.push(DraftEntry { live: "~/.config/a".into(), store: "dir".into(), strategy: Strategy::Link, kind: Some(Kind::Dir) });
        assert_round_trip(d);
        let mut empty = draft("b", DraftInstall::None, None);
        empty.entries.clear();
        empty.description = None;
        assert_round_trip(empty);
    }

    #[test]
    fn preview_output_is_clean_toml() {
        let (_root, ds) = open();
        let text = ds.preview_template(draft("a", DraftInstall::BrewCask { name: "zed".into() }, None)).unwrap();
        assert!(text.contains("[install]\nmethod = \"brew_cask\""), "{text}");
        assert!(text.contains("[[config]]"), "{text}");
        assert!(!text.contains("import_from") && !text.contains("kind"), "{text}");
    }

    /// Error text of a rejected preview.
    fn preview_err(ds: &Dotsync, d: ToolDraft) -> String {
        ds.preview_template(d).unwrap_err().to_string()
    }

    #[test]
    fn rejects_duplicate_name_and_existing_file() {
        let (_root, ds) = open();
        drop_template(&ds, "a", "~/other");
        let e = preview_err(&ds, draft("a", DraftInstall::None, None));
        assert!(e.contains("already exists"), "{e}");
        assert!(ds.save_template(draft("a", DraftInstall::None, None)).is_err());

        // A file named <name>.toml whose content uses a different tool name.
        let text = "name = \"other\"\n[install]\nmethod = \"none\"\n";
        std::fs::write(Path::new(&ds.templates_dir()).join("b.toml"), text).unwrap();
        ds.reload_templates().unwrap();
        let e = preview_err(&ds, draft("b", DraftInstall::None, None));
        assert!(e.contains("b.toml") && e.contains("already exists"), "{e}");
        assert!(ds.save_template(draft("b", DraftInstall::None, None)).is_err());
        assert_eq!(std::fs::read_to_string(Path::new(&ds.templates_dir()).join("b.toml")).unwrap(), text);
    }

    #[test]
    fn rejects_bad_store_paths() {
        let (_root, ds) = open();
        for store in ["/etc/passwd", "../x", "a/../../x", ""] {
            let mut d = draft("a", DraftInstall::None, None);
            d.entries[0].store = store.into();
            let e = preview_err(&ds, d);
            assert!(e.contains("relative"), "{store}: {e}");
        }
    }

    #[test]
    fn rejects_duplicate_live_paths() {
        let (_root, ds) = open();
        let mut d = draft("a", DraftInstall::None, None);
        d.entries.push(DraftEntry { live: "~/.arc".into(), store: "other".into(), strategy: Strategy::Copy, kind: None });
        assert!(preview_err(&ds, d).contains("listed twice"));

        // Another tool's live path is allowed; its store folder is not.
        drop_template(&ds, "z", "~/.brc");
        ds.preview_template(draft("b", DraftInstall::None, None)).unwrap();
        let mut d = draft("b", DraftInstall::None, None);
        d.store_folder = Some("z".into());
        let e = preview_err(&ds, d);
        assert!(e.contains("store folder \"z\" is already used by tool \"z\""), "{e}");
    }

    #[test]
    fn shared_live_path_saves_disabled_when_it_would_clash() {
        let (_root, ds) = open();
        drop_template(&ds, "other", "~/.other");
        drop_template(&ds, "zed", "~/.config/zed");
        let mut d = draft("zed-personal", DraftInstall::None, None);
        d.entries[0].live = "~/.config/zed".into();
        d.store_folder = Some("zed-personal".into());
        ds.save_template(d.clone()).unwrap();
        let tools = ds.tools().unwrap();
        assert!(tools.iter().find(|t| t.name == "zed").unwrap().enabled);
        assert!(!tools.iter().find(|t| t.name == "zed-personal").unwrap().enabled);
        assert!(ds.set_tool_enabled("zed-personal".into(), true).unwrap_err().to_string().contains("enable only one"));
        ds.set_tool_enabled("zed".into(), false).unwrap();
        ds.set_tool_enabled("zed-personal".into(), true).unwrap();
        assert_eq!(ds.tool_draft("zed-personal".into()).unwrap().store_folder.as_deref(), Some("zed-personal"));
    }

    #[test]
    fn rejects_empty_name_and_duplicate_env_keys() {
        let (_root, ds) = open();
        assert!(preview_err(&ds, draft("  ", DraftInstall::None, None)).contains("name is required"));
        assert!(preview_err(&ds, draft("_x", DraftInstall::None, None)).contains("invalid tool name"));
        let env = vec![EnvVar { key: "K".into(), value: "1".into() }, EnvVar { key: "K".into(), value: "2".into() }];
        let e = preview_err(&ds, draft("a", DraftInstall::Script { command: "true".into(), env }, None));
        assert!(e.contains("duplicate environment variable \"K\""), "{e}");
    }

    #[test]
    fn save_writes_enables_and_lists_tool() {
        let (_root, ds) = open();
        let d = draft("a", DraftInstall::None, Some(DraftCheck::Path { path: "~/nope".into() }));
        let path = ds.save_template(d.clone()).unwrap();
        assert_eq!(path, template_path(Path::new(&ds.templates_dir()), "a").display().to_string());
        let loaded = load_templates(Path::new(&ds.templates_dir())).unwrap();
        assert_eq!(loaded, vec![Tool::try_from(d.clone()).unwrap()]);
        let tools = ds.tools().unwrap();
        assert_eq!(tools.len(), 1);
        assert!(tools[0].enabled);
        let leftovers: Vec<_> = std::fs::read_dir(ds.templates_dir()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(leftovers.len(), 1, "{leftovers:?}");
        assert!(ds.save_template(d).is_err());
    }

    #[test]
    fn save_does_not_disable_other_tools() {
        // Others keep their state, new tool is added.
        let (_root, ds) = open();
        drop_template(&ds, "x", "~/x");
        drop_template(&ds, "y", "~/y");
        ds.set_tool_enabled("y".into(), false).unwrap();
        ds.save_template(draft("a", DraftInstall::None, None)).unwrap();
        let state: Vec<(String, bool)> = ds.tools().unwrap().into_iter().map(|t| (t.name, t.enabled)).collect();
        assert_eq!(state, [("a".to_string(), true), ("x".to_string(), true), ("y".to_string(), false)]);
    }

    #[test]
    fn suggests_store_names() {
        assert_eq!(suggest_store_name("~/.zshrc"), "zshrc");
        assert_eq!(suggest_store_name("~/.config/zed"), "zed");
        assert_eq!(suggest_store_name("~/.config/zed/"), "zed");
        assert_eq!(suggest_store_name("~/Library/Preferences/com.a.b.plist"), "com.a.b.plist");
        assert_eq!(suggest_store_name("~"), "config");
        assert_eq!(suggest_store_name(""), "config");
        assert_eq!(suggest_store_name("~/..."), "config");
    }

    #[test]
    fn write_new_template_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        write_new_template(dir.path(), "a", "one").unwrap();
        assert!(write_new_template(dir.path(), "a", "two").is_err());
        assert_eq!(std::fs::read_to_string(dir.path().join("a.toml")).unwrap(), "one");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    /// Writes a fake `<dir>/<stem>.app` with an XML Info.plist.
    fn fake_app(dir: &Path, stem: &str, bundle_id: &str, bundle_name: &str) -> PathBuf {
        let app = dir.join(format!("{stem}.app"));
        std::fs::create_dir_all(app.join("Contents")).unwrap();
        let plist = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>{bundle_id}</string><key>CFBundleName</key><string>{bundle_name}</string></dict></plist>\n"
        );
        std::fs::write(app.join("Contents/Info.plist"), plist).unwrap();
        app
    }

    /// Discovery over `<root>/Applications` with the given brew lists.
    fn discover(root: &Path, casks: Option<Vec<&str>>, formulae: Option<Vec<&str>>) -> Vec<AppCandidate> {
        let own = |v: Option<Vec<&str>>| v.map(|v| v.into_iter().map(String::from).collect());
        discover_apps_with(&Paths::with_root(root).app_dirs, &RealRunner, own(casks), own(formulae))
    }

    #[test]
    fn discovers_bundles_without_brew() {
        let root = tempfile::tempdir().unwrap();
        let apps = root.path().join("Applications");
        let code = fake_app(&apps, "Visual Studio Code", "com.microsoft.VSCode", "Code");
        fake_app(&apps, "alpha", "com.a", "Alpha");
        std::fs::create_dir_all(apps.join("Not An App")).unwrap();
        // Bundle with no plist falls back to the file stem and no bundle id.
        std::fs::create_dir_all(apps.join("Bare.app")).unwrap();
        let found = discover(root.path(), None, None);
        let names: Vec<_> = found.iter().map(|c| c.display_name.as_str()).collect();
        assert_eq!(names, ["Alpha", "Bare", "Code"]);
        let c = found.iter().find(|c| c.display_name == "Code").unwrap();
        assert_eq!(c.name, "visual-studio-code");
        assert_eq!(c.bundle_id.as_deref(), Some("com.microsoft.VSCode"));
        assert_eq!(c.source, AppSource::App);
        assert_eq!(c.install, DraftInstall::None);
        assert_eq!(c.check, Some(DraftCheck::App { app: code.display().to_string() }));
        let bare = found.iter().find(|c| c.name == "bare").unwrap();
        assert_eq!(bare.bundle_id, None);
    }

    #[test]
    fn missing_app_dir_is_skipped() {
        let root = tempfile::tempdir().unwrap();
        assert!(discover(root.path(), None, None).is_empty());
    }

    #[test]
    fn merges_cask_with_bundle_and_dedupes() {
        let root = tempfile::tempdir().unwrap();
        fake_app(&root.path().join("Applications"), "Zed", "dev.zed.Zed", "Zed");
        let found = discover(root.path(), Some(vec!["zed", "iterm2"]), None);
        assert_eq!(found.len(), 2);
        let zed = found.iter().find(|c| c.name == "zed").unwrap();
        assert_eq!(zed.install, DraftInstall::BrewCask { name: "zed".into() });
        assert_eq!(zed.source, AppSource::App);
        assert!(matches!(zed.check, Some(DraftCheck::App { .. })));
        let it = found.iter().find(|c| c.name == "iterm2").unwrap();
        assert_eq!(it.source, AppSource::BrewCask);
        assert_eq!(it.install, DraftInstall::BrewCask { name: "iterm2".into() });
        assert_eq!(it.check, None);
    }

    #[test]
    fn formula_prefill() {
        let root = tempfile::tempdir().unwrap();
        let found = discover(root.path(), Some(vec![]), Some(vec!["jq"]));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].source, AppSource::BrewFormula);
        assert_eq!(found[0].install, DraftInstall::BrewFormula { name: "jq".into() });
        assert_eq!(found[0].check, Some(DraftCheck::Command { command: "command -v jq".into() }));
    }

    #[test]
    fn discover_apps_under_test_root() {
        let (root, ds) = open();
        fake_app(&root.path().join("Applications"), "Zed", "dev.zed.Zed", "Zed");
        let found = ds.discover_apps().unwrap();
        assert!(found.iter().any(|c| c.name == "zed" && c.bundle_id.as_deref() == Some("dev.zed.Zed")));
    }

    #[test]
    fn suggest_paths_only_existing_and_copy_for_plist() {
        let (root, ds) = open();
        let h = root.path();
        std::fs::create_dir_all(h.join(".config/zed")).unwrap();
        std::fs::write(h.join(".zedrc"), "x").unwrap();
        std::fs::create_dir_all(h.join("Library/Preferences")).unwrap();
        std::fs::write(h.join("Library/Preferences/dev.zed.Zed.plist"), "x").unwrap();
        std::fs::create_dir_all(h.join("Library/Application Support/zed")).unwrap();
        std::fs::create_dir_all(h.join("Library/Application Support/dev.zed.Zed")).unwrap();
        let got = ds.suggest_paths("zed".into(), Some("dev.zed.Zed".into()));
        let lives: Vec<_> = got.iter().map(|s| s.live.as_str()).collect();
        assert_eq!(
            lives,
            ["~/.config/zed", "~/.zedrc", "~/Library/Application Support/zed", "~/Library/Application Support/dev.zed.Zed", "~/Library/Preferences/dev.zed.Zed.plist"]
        );
        let plist = got.last().unwrap();
        assert_eq!((plist.strategy, plist.kind), (Strategy::Copy, Kind::File));
        assert!(got.iter().filter(|s| s.strategy == Strategy::Copy).count() == 1);
        assert_eq!(got[0].kind, Kind::Dir);
        assert_eq!(got[0].strategy, Strategy::Link);
        let stores: BTreeSet<_> = got.iter().map(|s| s.store.as_str()).collect();
        assert_eq!(stores.len(), got.len(), "store names must be unique: {got:?}");
    }

    #[test]
    fn suggest_paths_nothing_exists_and_no_bundle_id() {
        let (_root, ds) = open();
        assert!(ds.suggest_paths("zed".into(), None).is_empty());
        assert!(ds.suggest_paths("zed".into(), Some("dev.zed.Zed".into())).is_empty());
    }

    /// Saves `draft("a")` and links its `~/.arc` entry with content "hi".
    fn saved_and_linked(root: &Path, ds: &Dotsync) {
        ds.save_template(draft("a", DraftInstall::None, None)).unwrap();
        std::fs::write(root.join(".arc"), "hi").unwrap();
        assert_eq!(ds.adopt("a".into(), false, false).unwrap()[0].action, "adopted");
    }

    #[test]
    fn tool_draft_round_trips_through_edit_preview() {
        let (_root, ds) = open();
        let env = vec![EnvVar { key: "A".into(), value: "1".into() }];
        let d = draft("a", DraftInstall::Script { command: "true".into(), env }, Some(DraftCheck::Path { path: "~/.x".into() }));
        ds.save_template(d.clone()).unwrap();
        assert_eq!(ds.tool_draft("a".into()).unwrap(), d);
        assert_eq!(ds.preview_template_edit("a".into(), d.clone()).unwrap(), ds.preview_template_edit("a".into(), d).unwrap());
        assert!(ds.tool_draft("nope".into()).is_err());
    }

    #[test]
    fn edit_in_place_keeps_import_from() {
        let (_root, ds) = open();
        let text = "name = \"a\"\n[install]\nmethod = \"none\"\n[[config]]\nlive = \"~/.arc\"\nstore = \"arc\"\nimport_from = \"old-arc\"\n";
        let file = Path::new(&ds.templates_dir()).join("custom-file.toml");
        std::fs::write(&file, text).unwrap();
        ds.reload_templates().unwrap();
        let mut d = ds.tool_draft("a".into()).unwrap();
        d.description = Some("new description".into());
        let written = ds.update_template("a".into(), d).unwrap();
        // The file is renamed to <name>.toml; the old custom name is gone.
        assert!(written.ends_with("a.toml") && !file.exists());
        let out = std::fs::read_to_string(&written).unwrap();
        assert!(out.contains("new description") && out.contains("import_from = \"old-arc\""), "{out}");
        assert_eq!(ds.tools().unwrap()[0].description, "new description");
    }

    #[test]
    fn rename_moves_store_and_relinks() {
        let (root, ds) = open();
        saved_and_linked(root.path(), &ds);
        drop_template(&ds, "z", "~/.zrc");
        ds.set_tool_enabled("z".into(), false).unwrap();
        let mut d = ds.tool_draft("a".into()).unwrap();
        d.name = "b".into();
        ds.update_template("a".into(), d).unwrap();
        let tpl = PathBuf::from(ds.templates_dir());
        assert!(tpl.join("b.toml").exists() && !tpl.join("a.toml").exists());
        let store = root.path().join("Library/Application Support/dotsync/store");
        assert!(store.join("b/arc").exists() && !store.join("a").exists());
        let target = std::fs::read_link(root.path().join(".arc")).unwrap();
        assert!(target.ends_with("b/arc"), "{}", target.display());
        let tools = ds.tools().unwrap();
        let b = tools.iter().find(|t| t.name == "b").unwrap();
        assert!(b.enabled);
        assert_eq!(b.entries[0].status, "linked");
        assert!(!tools.iter().find(|t| t.name == "z").unwrap().enabled);
    }

    #[test]
    fn rename_onto_existing_tool_or_store_is_rejected() {
        let (root, ds) = open();
        ds.save_template(draft("a", DraftInstall::None, None)).unwrap();
        drop_template(&ds, "z", "~/.zrc");
        let mut d = ds.tool_draft("a".into()).unwrap();
        d.name = "z".into();
        assert!(ds.preview_template_edit("a".into(), d.clone()).unwrap_err().to_string().contains("already exists"));
        assert!(ds.update_template("a".into(), d).is_err());

        std::fs::create_dir_all(root.path().join("Library/Application Support/dotsync/store/c")).unwrap();
        let mut d = ds.tool_draft("a".into()).unwrap();
        d.name = "c".into();
        let e = ds.update_template("a".into(), d).unwrap_err().to_string();
        assert!(e.contains("store folder"), "{e}");
        assert!(Path::new(&ds.templates_dir()).join("a.toml").exists());
    }

    #[test]
    fn removed_linked_entry_becomes_real_file() {
        let (root, ds) = open();
        saved_and_linked(root.path(), &ds);
        let mut d = ds.tool_draft("a".into()).unwrap();
        d.entries.clear();
        ds.update_template("a".into(), d).unwrap();
        let live = root.path().join(".arc");
        assert!(!std::fs::symlink_metadata(&live).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_to_string(live).unwrap(), "hi");
    }

    #[test]
    fn delete_removes_template_only() {
        let (root, ds) = open();
        saved_and_linked(root.path(), &ds);
        drop_template(&ds, "z", "~/.zrc");
        ds.set_tool_enabled("z".into(), false).unwrap();
        ds.set_tool_enabled("z".into(), true).unwrap();
        ds.delete_template("a".into()).unwrap();
        assert!(!Path::new(&ds.templates_dir()).join("a.toml").exists());
        let names: Vec<String> = ds.tools().unwrap().into_iter().map(|t| t.name).collect();
        assert_eq!(names, ["z"]);
        // The symlink and store data are untouched.
        assert!(std::fs::symlink_metadata(root.path().join(".arc")).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_to_string(root.path().join(".arc")).unwrap(), "hi");
        let cfg = std::fs::read_to_string(root.path().join("Library/Application Support/dotsync/config.toml")).unwrap();
        assert!(!cfg.contains("\"a\""), "{cfg}");
        assert!(ds.delete_template("a".into()).is_err());
    }
}
