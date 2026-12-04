//! Tool templates: one TOML file per tool describing how to install it and
//! which config paths dotsync manages. Adding a tool means dropping a new
//! `*.toml` into the templates folder; no code changes.

use crate::{Config, Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

/// A tool template (one TOML file).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tool {
    /// Unique tool name; also the store folder name unless `store_folder` is set.
    pub name: String,
    /// Optional human description.
    #[serde(default)]
    pub description: Option<String>,
    /// Optional category used to group tools in the app (e.g. "Editors").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// Folder inside the store (`store/<store_folder>/`). Defaults to `name`.
    /// Lets two templates (e.g. zed-work, zed-personal) keep separate copies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub store_folder: Option<String>,
    /// How to install the tool.
    pub install: InstallSpec,
    /// How to tell the tool is already installed.
    #[serde(default)]
    pub check: Option<Check>,
    /// Config paths this tool manages (`[[config]]` tables).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub config: Vec<ConfigEntry>,
    /// Commands run in order right after dotsync installs the tool
    /// (`[[post_install]]` tables). Skipped when it was already installed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub post_install: Vec<PostInstall>,
    /// Script run once per Mac after the configs are first put in place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<SetupSpec>,
    /// Config profile this Mac uses for the tool (from `config.toml`, never
    /// part of the template). `None` is the default profile.
    #[serde(skip)]
    pub profile: Option<String>,
}

/// Name of the profile kept in the tool's plain store folder.
pub const DEFAULT_PROFILE: &str = "default";

/// Separates a store folder from a profile name in a profile's folder
/// (`store/<store_folder>@<profile>/`). Not allowed in tool or folder names.
pub const PROFILE_SEPARATOR: char = '@';

/// True for a usable profile name: 1 to 40 lowercase letters, digits, '-'
/// or '_', starting with a letter or digit.
pub fn valid_profile_name(n: &str) -> bool {
    n.len() <= 40
        && n.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && n.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// Store folder name for `profile` of a tool whose base folder is `base`.
pub fn profile_folder(base: &str, profile: &str) -> String {
    if profile == DEFAULT_PROFILE {
        base.to_string()
    } else {
        format!("{base}{PROFILE_SEPARATOR}{profile}")
    }
}

/// One command run after a successful install.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PostInstall {
    /// Command run with `sh -c`.
    pub command: String,
}

/// `[setup]` table: a shell script run with `sh -e` after setup or adopt.
/// It sees `CONFIG_PATH`, `CONFIG_PATH_<n>`, `TOOL_NAME` and `HOME`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetupSpec {
    /// Script body (may span many lines).
    pub script: String,
    /// Extra environment variables.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
}

/// Install method, tagged by `method` in TOML.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum InstallSpec {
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
        /// Extra environment variables.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        env: BTreeMap<String, String>,
    },
    /// A multiline shell script run with `sh -e` (stops at the first failing line).
    MultiStep {
        /// Script body.
        script: String,
        /// Extra environment variables.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        env: BTreeMap<String, String>,
    },
    /// Download a file over https and run it (.pkg opens Installer, .sh runs
    /// with sh, anything else is made executable and run).
    Download {
        /// https URL of the file.
        url: String,
        /// Arguments passed to the downloaded file (not used for .pkg).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        args: Vec<String>,
        /// Extra environment variables.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        env: BTreeMap<String, String>,
    },
    /// Install the latest GitHub release asset for this Mac.
    GithubRelease {
        /// `owner/name`.
        repo: String,
        /// Optional glob (`*`, `?`) choosing the asset; picked automatically when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        asset: Option<String>,
        /// Optional binary name when the release holds several executables.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bin: Option<String>,
    },
    /// Nothing to install (config only).
    None,
}

/// Installed check; exactly one key per template.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Check {
    /// An app bundle exists, e.g. `/Applications/Zed.app`.
    App {
        /// Bundle path.
        app: String,
    },
    /// A path exists (`~` allowed), e.g. `~/.oh-my-zsh`.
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

/// How a live path relates to the store.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
#[serde(rename_all = "lowercase")]
pub enum Strategy {
    /// Live path is a symlink into the store (default).
    #[default]
    Link,
    /// Live path is a real file kept in sync by copying.
    Copy,
}

/// Whether an entry is a file or a directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A single file.
    File,
    /// A directory.
    Dir,
}

/// One managed path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigEntry {
    /// Live path on the machine; `~` is expanded.
    pub live: String,
    /// Path inside `store/<tool>/`; relative, no `..`.
    pub store: String,
    /// Link (default) or copy.
    #[serde(default)]
    pub strategy: Strategy,
    /// File or dir; inferred from the live path when absent.
    #[serde(default)]
    pub kind: Option<Kind>,
    /// Name inside an existing backup folder used by a one-time import.
    #[serde(default)]
    pub import_from: Option<String>,
}

impl Tool {
    /// Folder name inside the store: `store_folder` when set, else `name`.
    pub fn store_folder(&self) -> &str {
        match self.store_folder.as_deref() {
            Some(f) if !f.trim().is_empty() => f,
            _ => &self.name,
        }
    }

    /// Active profile name (`default` when none is set).
    pub fn profile(&self) -> &str {
        self.profile.as_deref().filter(|p| !p.is_empty()).unwrap_or(DEFAULT_PROFILE)
    }

    /// Store folder of the active profile: `store_folder` for the default
    /// profile, `<store_folder>@<profile>` for any other.
    pub fn profile_store_folder(&self) -> String {
        profile_folder(self.store_folder(), self.profile())
    }

    /// Trimmed category, or `None` when unset or blank.
    pub fn category(&self) -> Option<&str> {
        self.category.as_deref().map(str::trim).filter(|c| !c.is_empty())
    }
}

/// True for a usable tool or store folder name (no '/' or '@', no leading '_' or '.').
fn valid_folder_name(n: &str) -> bool {
    !(n.is_empty() || n.contains('/') || n.contains(PROFILE_SEPARATOR) || n.starts_with('_') || n.starts_with('.'))
}

/// True for `owner/name` with two non-empty parts and no whitespace.
fn valid_repo(repo: &str) -> bool {
    let mut parts = repo.split('/');
    let ok = |p: Option<&str>| p.is_some_and(|p| !p.is_empty() && !p.chars().any(char::is_whitespace));
    ok(parts.next()) && ok(parts.next()) && parts.next().is_none()
}

/// Builds a template error naming the offending file.
fn bad(path: &Path, message: impl Into<String>) -> Error {
    Error::TemplateInvalid { path: path.to_path_buf(), message: message.into() }
}

/// Validates a single tool (name, entries, store paths, in-tool duplicates).
pub(crate) fn validate_tool(tool: &Tool, path: &Path) -> Result<()> {
    let n = &tool.name;
    if !valid_folder_name(n) {
        return Err(bad(path, format!("invalid tool name {n:?} (no '/' or '@', must not start with '_' or '.')")));
    }
    if let Some(f) = &tool.store_folder {
        if !valid_folder_name(f) {
            return Err(bad(path, format!("invalid store folder {f:?} (no '/' or '@', must not start with '_' or '.')")));
        }
    }
    if tool.post_install.iter().any(|p| p.command.trim().is_empty()) {
        return Err(bad(path, "post_install entry has an empty `command`"));
    }
    match &tool.install {
        InstallSpec::Download { url, .. } if !url.starts_with("https://") => {
            return Err(bad(path, format!("download url {url:?} must start with https://")));
        }
        InstallSpec::MultiStep { script, .. } if script.trim().is_empty() => {
            return Err(bad(path, "multi_step install has an empty `script`"));
        }
        InstallSpec::GithubRelease { repo, .. } if !valid_repo(repo) => {
            return Err(bad(path, format!("github repo {repo:?} must look like owner/name")));
        }
        _ => {}
    }
    if tool.setup.as_ref().is_some_and(|s| s.script.trim().is_empty()) {
        return Err(bad(path, "[setup] has an empty `script`"));
    }
    let mut stores = BTreeSet::new();
    for e in &tool.config {
        if e.live.trim().is_empty() {
            return Err(bad(path, "config entry has an empty `live`"));
        }
        let store = Path::new(&e.store);
        let escapes = store.components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir));
        if e.store.is_empty() || store.is_absolute() || escapes {
            return Err(bad(path, format!("store {:?} must be a relative path without '..'", e.store)));
        }
        if !stores.insert(e.store.clone()) {
            return Err(bad(path, format!("duplicate store {:?} in tool {n:?}", e.store)));
        }
    }
    Ok(())
}

/// Reads every `*.toml` in `dir` (non-recursive, sorted by file name),
/// validates each, and checks names and store folders are unique across all.
/// Live paths may repeat across templates (only one of them can be enabled
/// on a Mac; see [`check_enabled_clashes`]). Errors name the offending file.
pub fn load_templates(dir: &Path) -> Result<Vec<Tool>> {
    let io = |source| Error::Io { path: dir.to_path_buf(), source };
    let mut files: Vec<PathBuf> = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(io)? {
        let p = entry.map_err(io)?.path();
        if p.is_file() && p.extension().is_some_and(|e| e == "toml") {
            files.push(p);
        }
    }
    files.sort();
    let mut tools = Vec::new();
    let mut names: BTreeMap<String, PathBuf> = BTreeMap::new();
    let mut folders: BTreeMap<String, String> = BTreeMap::new();
    for file in files {
        let text = std::fs::read_to_string(&file).map_err(|source| Error::Io { path: file.clone(), source })?;
        let tool: Tool = toml::from_str(&text).map_err(|e| bad(&file, e.to_string()))?;
        validate_tool(&tool, &file)?;
        if let Some(prev) = names.insert(tool.name.clone(), file.clone()) {
            return Err(bad(&file, format!("duplicate tool name {:?} (also in {})", tool.name, prev.display())));
        }
        if let Some(other) = folders.insert(tool.store_folder().to_string(), tool.name.clone()) {
            return Err(bad(&file, format!("store folder {:?} already used by tool {other:?}", tool.store_folder())));
        }
        tools.push(tool);
    }
    Ok(tools)
}

/// Returns the tools enabled in `config`. The list is literal: an empty
/// `enabled_tools` means no tool is enabled (`Dotsync::build` migrates older
/// configs where empty meant "all").
pub fn enabled<'a>(tools: &'a [Tool], config: &Config) -> Vec<&'a Tool> {
    tools
        .iter()
        .filter(|t| config.enabled_tools.contains(&t.name))
        .collect()
}

/// Fails when two tools enabled in `config` manage the same live path. Two
/// templates may share a live path (work and personal setups), but only one
/// of them can be on for a given Mac.
pub fn check_enabled_clashes(tools: &[Tool], config: &Config) -> Result<()> {
    let mut lives: BTreeMap<&str, &str> = BTreeMap::new();
    for t in enabled(tools, config) {
        for e in &t.config {
            if let Some(other) = lives.insert(e.live.as_str(), t.name.as_str()) {
                return Err(Error::Sync(format!(
                    "tools {other:?} and {:?} both manage {:?}; enable only one of them on this Mac",
                    t.name, e.live
                )));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes `files` (name, content) into a fresh temp dir.
    fn dir_with(files: &[(&str, &str)]) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        for (n, c) in files {
            std::fs::write(d.path().join(n), c).unwrap();
        }
        d
    }

    /// Builds a minimal template with one config entry.
    fn tpl(name: &str, live: &str, store: &str) -> String {
        format!(
            "name = \"{name}\"\n[install]\nmethod = \"none\"\n[[config]]\nlive = \"{live}\"\nstore = \"{store}\"\n"
        )
    }

    /// Returns the error text of a failed load.
    fn err_of(files: &[(&str, &str)]) -> String {
        let d = dir_with(files);
        load_templates(d.path()).unwrap_err().to_string()
    }

    #[test]
    fn shipped_templates_parse() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../templates");
        let tools = load_templates(&dir).unwrap();
        let names: Vec<_> = tools.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["ghostty", "numi", "zed", "zsh"]);
        let numi = tools.iter().find(|t| t.name == "numi").unwrap();
        assert_eq!(numi.config[0].strategy, Strategy::Copy);
        let zsh = tools.iter().find(|t| t.name == "zsh").unwrap();
        assert!(matches!(&zsh.install, InstallSpec::Script { env, .. } if env["RUNZSH"] == "no"));
    }

    #[test]
    fn default_strategy_is_link() {
        let d = dir_with(&[("a.toml", &tpl("a", "~/a", "a"))]);
        let t = load_templates(d.path()).unwrap();
        assert_eq!(t[0].config[0].strategy, Strategy::Link);
    }

    #[test]
    fn duplicate_names_rejected() {
        let e = err_of(&[("a.toml", &tpl("x", "~/a", "a")), ("b.toml", &tpl("x", "~/b", "b"))]);
        assert!(e.contains("duplicate tool name") && e.contains("b.toml"), "{e}");
    }

    #[test]
    fn absolute_store_rejected() {
        assert!(err_of(&[("a.toml", &tpl("a", "~/a", "/etc/passwd"))]).contains("relative"));
    }

    #[test]
    fn dotdot_store_rejected() {
        assert!(err_of(&[("a.toml", &tpl("a", "~/a", "../x"))]).contains("relative"));
        assert!(err_of(&[("a.toml", &tpl("a", "~/a", "a/../../x"))]).contains("relative"));
    }

    #[test]
    fn duplicate_live_allowed_but_not_both_enabled() {
        let d = dir_with(&[("a.toml", &tpl("a", "~/same", "a")), ("b.toml", &tpl("b", "~/same", "b"))]);
        let tools = load_templates(d.path()).unwrap();
        let mut cfg: Config = toml::from_str("machine_name = \"m\"").unwrap();
        cfg.enabled_tools = vec!["a".into(), "b".into()];
        let e = check_enabled_clashes(&tools, &cfg).unwrap_err().to_string();
        assert!(e.contains("enable only one"), "{e}");
        cfg.enabled_tools = vec!["b".into()];
        check_enabled_clashes(&tools, &cfg).unwrap();
    }

    #[test]
    fn store_folder_defaults_validates_and_is_unique() {
        let with_folder = |name: &str, folder: &str| {
            format!("name = \"{name}\"\nstore_folder = \"{folder}\"\n[install]\nmethod = \"none\"\n")
        };
        let d = dir_with(&[("a.toml", &tpl("a", "~/a", "a")), ("b.toml", &with_folder("b", "zed-work"))]);
        let t = load_templates(d.path()).unwrap();
        assert_eq!(t[0].store_folder(), "a");
        assert_eq!(t[1].store_folder(), "zed-work");
        assert!(err_of(&[("a.toml", &with_folder("a", "_x"))]).contains("invalid store folder"));
        let e = err_of(&[("a.toml", &tpl("a", "~/a", "a")), ("b.toml", &with_folder("b", "a"))]);
        assert!(e.contains("store folder") && e.contains("already used"), "{e}");
    }

    #[test]
    fn duplicate_store_and_bad_names_rejected() {
        let two = format!("{}[[config]]\nlive = \"~/b\"\nstore = \"a\"\n", tpl("a", "~/a", "a"));
        assert!(err_of(&[("a.toml", &two)]).contains("duplicate store"));
        assert!(err_of(&[("a.toml", &tpl("_a", "~/a", "a"))]).contains("invalid tool name"));
        assert!(err_of(&[("a.toml", &tpl("a/b", "~/a", "a"))]).contains("invalid tool name"));
    }

    /// The download, multi-step and GitHub methods and `[setup]` parse.
    #[test]
    fn new_methods_and_setup_parse() {
        let dl = "name = \"d\"\n[install]\nmethod = \"download\"\nurl = \"https://x.dev/i.sh\"\nargs = [\"-y\"]\n";
        let ms = "name = \"m\"\n[install]\nmethod = \"multi_step\"\nscript = \"\"\"\necho 1\necho 2\n\"\"\"\n[setup]\nscript = \"echo $CONFIG_PATH\"\n";
        let gh = "name = \"g\"\n[install]\nmethod = \"github_release\"\nrepo = \"BurntSushi/ripgrep\"\nbin = \"rg\"\n";
        let d = dir_with(&[("d.toml", dl), ("g.toml", gh), ("m.toml", ms)]);
        let t = load_templates(d.path()).unwrap();
        assert!(matches!(&t[0].install, InstallSpec::Download { url, args, .. } if url == "https://x.dev/i.sh" && args == &["-y"]));
        assert!(matches!(&t[1].install, InstallSpec::GithubRelease { repo, asset: None, bin: Some(b) } if repo == "BurntSushi/ripgrep" && b == "rg"));
        assert!(matches!(&t[2].install, InstallSpec::MultiStep { script, .. } if script.contains("echo 2")));
        assert_eq!(t[2].setup.as_ref().unwrap().script, "echo $CONFIG_PATH");
    }

    /// http URLs, bad repos and empty scripts are rejected.
    #[test]
    fn new_methods_validated() {
        let http = "name = \"d\"\n[install]\nmethod = \"download\"\nurl = \"http://x.dev/i.sh\"\n";
        assert!(err_of(&[("a.toml", http)]).contains("https://"));
        let repo = "name = \"g\"\n[install]\nmethod = \"github_release\"\nrepo = \"nope\"\n";
        assert!(err_of(&[("a.toml", repo)]).contains("owner/name"));
        let ms = "name = \"m\"\n[install]\nmethod = \"multi_step\"\nscript = \" \"\n";
        assert!(err_of(&[("a.toml", ms)]).contains("empty `script`"));
        let setup = "name = \"s\"\n[install]\nmethod = \"none\"\n[setup]\nscript = \"\"\n";
        assert!(err_of(&[("a.toml", setup)]).contains("[setup]"));
    }

    #[test]
    fn new_toml_is_picked_up_without_code_changes() {
        let d = dir_with(&[("a.toml", &tpl("a", "~/a", "a"))]);
        assert_eq!(load_templates(d.path()).unwrap().len(), 1);
        std::fs::write(d.path().join("new.toml"), "name = \"new\"\n[install]\nmethod = \"brew_formula\"\nname = \"jq\"\n").unwrap();
        std::fs::write(d.path().join("notes.txt"), "ignored").unwrap();
        let t = load_templates(d.path()).unwrap();
        assert_eq!(t.len(), 2);
        assert_eq!(t[1].install, InstallSpec::BrewFormula { name: "jq".into() });
    }

    #[test]
    fn category_and_post_install_parse() {
        let text = "name = \"a\"\ncategory = \" Editors \"\n[install]\nmethod = \"none\"\n[[post_install]]\ncommand = \"echo 1\"\n[[post_install]]\ncommand = \"echo 2\"\n";
        let d = dir_with(&[("a.toml", text)]);
        let t = &load_templates(d.path()).unwrap()[0];
        assert_eq!(t.category(), Some("Editors"));
        let cmds: Vec<_> = t.post_install.iter().map(|p| p.command.as_str()).collect();
        assert_eq!(cmds, ["echo 1", "echo 2"]);
        // Round-trips through the canonical TOML.
        let back: Tool = toml::from_str(&toml::to_string(t).unwrap()).unwrap();
        assert_eq!(&back, t);
        let empty = "name = \"b\"\n[install]\nmethod = \"none\"\n[[post_install]]\ncommand = \" \"\n";
        assert!(err_of(&[("b.toml", empty)]).contains("empty `command`"));
    }

    /// Templates without the new keys serialize exactly as before, so
    /// existing approvals (hashes of that text) stay valid.
    #[test]
    fn unset_category_and_post_install_are_not_serialized() {
        let d = dir_with(&[("a.toml", &tpl("a", "~/a", "a"))]);
        let text = toml::to_string(&load_templates(d.path()).unwrap()[0]).unwrap();
        assert!(!text.contains("category") && !text.contains("post_install"), "{text}");
    }

    #[test]
    fn enabled_filters_and_empty_means_none() {
        let d = dir_with(&[("a.toml", &tpl("a", "~/a", "a")), ("b.toml", &tpl("b", "~/b", "b"))]);
        let tools = load_templates(d.path()).unwrap();
        let mut cfg: Config = toml::from_str("machine_name = \"m\"").unwrap();
        assert!(enabled(&tools, &cfg).is_empty());
        cfg.enabled_tools = vec!["b".into()];
        let on = enabled(&tools, &cfg);
        assert_eq!(on.len(), 1);
        assert_eq!(on[0].name, "b");
    }
}
