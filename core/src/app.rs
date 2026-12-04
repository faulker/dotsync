//! The `Dotsync` object: the single entry point used by the CLI and (over
//! UniFFI) the macOS app. It owns paths, config, templates, the Keychain and
//! the sync engine, and exposes FFI-friendly types only.

use crate::approval::{self, Approvals};
use crate::config::TargetConfig;
use crate::install::{find_brew_real, install_all, install_homebrew_command, is_installed, run_setup, InstallOutcome, RealRunner};
use crate::keychain::Keychain;
use crate::link::{self, EntryStatus, ImportAction, LinkAction};
use crate::log::{LogEvent, LogLevel};
use crate::sync::{start_watching, Conflict, ConflictVersions, EngineStatus, Resolution, SyncEngine, SyncObserver, WatchHandle, WatchOptions};
use crate::target::{self, S3Secrets, Target};
use crate::template::{check_enabled_clashes, enabled, load_templates, profile_folder, valid_profile_name, Check, Strategy, Tool, DEFAULT_PROFILE, PROFILE_SEPARATOR};
use crate::wizard::{self, AppCandidate, PathSuggestion, ToolDraft};
use crate::config::CONFIG_VERSION;
use crate::{Config, Paths};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

/// The one error type surfaced over FFI; carries a human-readable message.
#[derive(Debug, thiserror::Error)]
#[cfg_attr(feature = "ffi", derive(uniffi::Error))]
pub enum DotsyncError {
    /// Any failure, with a message ready to show to the user.
    #[error("{message}")]
    Message {
        /// What went wrong and, where possible, how to fix it.
        message: String,
    },
}

impl From<crate::Error> for DotsyncError {
    /// Wraps a core error's display text.
    fn from(e: crate::Error) -> Self {
        DotsyncError::Message { message: e.to_string() }
    }
}

/// Builds a `DotsyncError` from a message.
fn fail(message: impl Into<String>) -> DotsyncError {
    DotsyncError::Message { message: message.into() }
}

/// One managed path of a tool and its on-disk status.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct EntryInfo {
    /// Expanded live path.
    pub live: String,
    /// Store path.
    pub store: String,
    /// "link" or "copy".
    pub strategy: String,
    /// linked, copied, missing_store, missing_live, conflict, wrong_target, drifted, stale or error: <msg>.
    pub status: String,
}

/// A tool from the templates with its install and link state.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct ToolInfo {
    /// Tool name.
    pub name: String,
    /// Template description, empty when none.
    pub description: String,
    /// Template category, empty when none.
    pub category: String,
    /// Whether this Mac approved the template's current content. Unapproved
    /// tools run no commands and are not installed, linked or adopted.
    pub approved: bool,
    /// Folder inside the store (the tool name unless the template sets one).
    pub store_folder: String,
    /// Whether the tool is enabled in the config.
    pub enabled: bool,
    /// Whether the tool is installed (false when the check fails).
    pub installed: bool,
    /// brew_cask, brew_formula, script, multi_step, download, github_release or none.
    pub install_method: String,
    /// Managed paths.
    pub entries: Vec<EntryInfo>,
    /// Whether the template has a `[setup]` script.
    pub has_setup: bool,
    /// Config profile this Mac uses for the tool ("default" unless switched).
    #[cfg_attr(feature = "ffi", uniffi(default = ""))]
    pub profile: String,
    /// Every config profile in the store, "default" first.
    #[cfg_attr(feature = "ffi", uniffi(default = []))]
    pub profiles: Vec<String>,
    /// Newest change to the active profile's files, Unix seconds (0 = none known).
    #[cfg_attr(feature = "ffi", uniffi(default = 0))]
    pub last_changed_unix: i64,
    /// Machine that made that change; empty when unknown.
    #[cfg_attr(feature = "ffi", uniffi(default = ""))]
    pub last_changed_by: String,
    /// True when that change was made on this Mac.
    #[cfg_attr(feature = "ffi", uniffi(default = false))]
    pub last_changed_here: bool,
    /// Latest time the active profile's files were synced with a target, Unix seconds (0 = never).
    #[cfg_attr(feature = "ffi", uniffi(default = 0))]
    pub last_synced_unix: i64,
}

/// Where a new or replaced config profile gets its files.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum ProfileSource {
    /// Use the profile's synced files as they are (it must already exist).
    Synced,
    /// Copy what this Mac has at the live paths now.
    Local,
    /// Copy the files of another profile of the same tool.
    Clone {
        /// Profile to copy.
        from: String,
    },
}

/// A newer GitHub release than the one installed by dotsync.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct UpdateInfo {
    /// Tool name.
    pub tool: String,
    /// Installed tag.
    pub installed: String,
    /// Latest tag (empty when the check failed).
    pub latest: String,
    /// Why the check failed; empty on success.
    pub error: String,
}

/// What setting up a tool on this Mac would need decided first.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct SetupPlan {
    /// Tool name.
    pub tool: String,
    /// Whether the tool is already installed here.
    pub installed: bool,
    /// Entries where this Mac already has its own config that differs from
    /// the synced copy. Non-empty only when `installed`; the user picks a side.
    pub choices: Vec<EntryInfo>,
}

/// Result of installing one tool.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct InstallReport {
    /// Tool name.
    pub tool: String,
    /// already_installed, installed, would_install, failed or brew_missing.
    pub outcome: String,
    /// Command, error message or instructions; empty when not needed.
    pub detail: String,
}

/// Result of a link, adopt, unlink or import step for one path.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct LinkReport {
    /// Tool name.
    pub tool: String,
    /// Live path (import: the source path).
    pub live: String,
    /// Snake-case action, or "error".
    pub action: String,
    /// Backup path, old link target, store path or error message.
    pub detail: String,
}

/// What a template would do, for review before approving it on this Mac.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct TemplateReview {
    /// Tool name.
    pub name: String,
    /// The exact template text being approved.
    pub text: String,
    /// Hash of `text`; pass it back to `approve_template`.
    pub hash: String,
    /// Whether this content is already approved.
    pub approved: bool,
    /// Shell commands and package installs the template can run.
    pub commands: Vec<String>,
    /// Paths on this Mac the template would link or copy.
    pub live_paths: Vec<String>,
}

/// A configured sync target without its secrets.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct TargetInfo {
    /// Target id.
    pub id: String,
    /// "s3" or "folder".
    pub kind: String,
    /// S3 endpoint (empty for folders).
    pub endpoint: String,
    /// S3 region (empty for folders).
    pub region: String,
    /// S3 bucket (empty for folders).
    pub bucket: String,
    /// S3 key prefix (empty for folders).
    pub prefix: String,
    /// S3 path-style addressing.
    pub path_style: bool,
    /// Folder path (empty for S3).
    pub path: String,
    /// S3: whether credentials are saved in the Keychain. Folders: true.
    pub has_secret: bool,
}

/// User-editable settings.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct Settings {
    /// Name of this machine (recorded in manifests and conflict copies).
    pub machine_name: String,
    /// Seconds between remote polls.
    pub poll_interval_secs: u64,
    /// Quiet period after a file change before syncing.
    pub debounce_secs: u64,
}

/// Mutable state behind the object's mutex.
struct Inner {
    config: Config,
    tools: Vec<Tool>,
    engine: Option<Arc<SyncEngine>>,
    watch: Option<WatchHandle>,
    observer: Option<Arc<dyn SyncObserver>>,
    paused: bool,
    approvals: Approvals,
}

/// Enabled tools whose current content this Mac approved: the only tools
/// dotsync runs commands for or touches live paths of.
fn active(inner: &Inner) -> Vec<&Tool> {
    enabled(&inner.tools, &inner.config).into_iter().filter(|t| inner.approvals.is_approved(t)).collect()
}

/// The dotsync application object.
#[cfg_attr(feature = "ffi", derive(uniffi::Object))]
pub struct Dotsync {
    paths: Paths,
    keychain: Keychain,
    inner: Mutex<Inner>,
}

/// Locks the state, turning poisoning into an error.
fn lock(m: &Mutex<Inner>) -> Result<MutexGuard<'_, Inner>, DotsyncError> {
    m.lock().map_err(|_| fail("internal state lock poisoned"))
}

/// Snake-case name of an entry status.
fn status_name(s: EntryStatus) -> &'static str {
    match s {
        EntryStatus::Linked => "linked",
        EntryStatus::Copied => "copied",
        EntryStatus::MissingStore => "missing_store",
        EntryStatus::MissingLive => "missing_live",
        EntryStatus::Conflict => "conflict",
        EntryStatus::WrongTarget => "wrong_target",
        EntryStatus::Drifted => "drifted",
        EntryStatus::Stale => "stale",
    }
}

/// Snake-case name of a link action.
fn action_name(a: &LinkAction) -> &'static str {
    match a {
        LinkAction::AlreadyLinked => "already_linked",
        LinkAction::Linked => "linked",
        LinkAction::ReplacedSymlink => "replaced_symlink",
        LinkAction::CopiedToLive => "copied_to_live",
        LinkAction::InSync => "in_sync",
        LinkAction::MissingStore => "missing_store",
        LinkAction::Adopted => "adopted",
        LinkAction::Unlinked => "unlinked",
        LinkAction::NotLinked => "not_linked",
    }
}

/// Converts a link outcome into a report.
fn link_report(o: &link::LinkOutcome) -> LinkReport {
    let detail = [&o.live_backup, &o.store_backup, &o.old_target]
        .iter()
        .find_map(|p| p.as_ref())
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    LinkReport { tool: o.tool.clone(), live: o.live.display().to_string(), action: action_name(&o.action).into(), detail }
}

/// Builds an error report for one entry.
fn error_report(tool: &Tool, live: &str, e: &crate::Error) -> LinkReport {
    LinkReport { tool: tool.name.clone(), live: live.to_string(), action: "error".into(), detail: e.to_string() }
}

/// Install method name for a tool.
fn method_name(tool: &Tool) -> &'static str {
    use crate::template::InstallSpec;
    match tool.install {
        InstallSpec::BrewCask { .. } => "brew_cask",
        InstallSpec::BrewFormula { .. } => "brew_formula",
        InstallSpec::Script { .. } => "script",
        InstallSpec::MultiStep { .. } => "multi_step",
        InstallSpec::Download { .. } => "download",
        InstallSpec::GithubRelease { .. } => "github_release",
        InstallSpec::None => "none",
    }
}

/// Tools whose setup script already ran on this Mac (`setup-done.json`).
fn load_setup_done(paths: &Paths) -> crate::Result<std::collections::BTreeSet<String>> {
    let file = &paths.setup_done;
    match std::fs::read_to_string(file) {
        Ok(text) => serde_json::from_str(&text).map_err(|e| crate::Error::Install(format!("{}: {e}", file.display()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Default::default()),
        Err(source) => Err(crate::Error::Io { path: file.clone(), source }),
    }
}

/// Records that `tool`'s setup script ran on this Mac.
fn mark_setup_done(paths: &Paths, tool: &str) -> crate::Result<()> {
    let mut done = load_setup_done(paths)?;
    done.insert(tool.to_string());
    let file = &paths.setup_done;
    let io = |source| crate::Error::Io { path: file.clone(), source };
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(io)?;
    }
    let text = serde_json::to_string_pretty(&done).map_err(|e| crate::Error::Serialize(e.to_string()))?;
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(io)?;
    std::fs::rename(&tmp, file).map_err(io)
}

/// Runs `tool`'s setup script and records it as done. The report's action
/// is `setup_script` (detail: script output) or `error`.
fn setup_script_report(paths: &Paths, tool: &Tool) -> LinkReport {
    let result = run_setup(tool, &RealRunner, &paths.home).and_then(|out| {
        mark_setup_done(paths, &tool.name)?;
        Ok(out.stdout.trim().to_string())
    });
    match result {
        Ok(detail) => LinkReport { tool: tool.name.clone(), live: String::new(), action: "setup_script".into(), detail },
        Err(e) => error_report(tool, "", &e),
    }
}

/// After configs were put in place: runs the setup script once per Mac,
/// when the tool has one, nothing failed and it has not run here yet.
fn setup_once(paths: &Paths, tool: &Tool, reports: &[LinkReport]) -> Option<LinkReport> {
    tool.setup.as_ref()?;
    if reports.iter().any(|r| r.action == "error") {
        return None;
    }
    match load_setup_done(paths) {
        Ok(done) if done.contains(&tool.name) => None,
        Ok(_) => Some(setup_script_report(paths, tool)),
        Err(e) => Some(error_report(tool, "", &e)),
    }
}

/// What setting up one entry does, decided from its on-disk state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntrySetup {
    /// Nothing synced and nothing here: leave it.
    Skip,
    /// Only this Mac has a config: take it into the store.
    Adopt,
    /// Put the synced copy in place (nothing here, same content, or ours already).
    Link,
    /// Both sides have a config and they differ: the user picks.
    Choose,
}

/// Decides how `setup_tool` handles one entry.
fn entry_setup(paths: &Paths, tool: &Tool, entry: &crate::template::ConfigEntry) -> crate::Result<EntrySetup> {
    let (live, store) = link::entry_paths(paths, tool, entry)?;
    Ok(match link::status(paths, tool, entry)? {
        EntryStatus::MissingStore if live.symlink_metadata().is_ok() && live.exists() => EntrySetup::Adopt,
        EntryStatus::MissingStore => EntrySetup::Skip,
        EntryStatus::Conflict | EntryStatus::Drifted | EntryStatus::WrongTarget => {
            if live.exists() && link::hash_path(&live)? != link::hash_path(&store)? {
                EntrySetup::Choose
            } else {
                EntrySetup::Link
            }
        }
        _ => EntrySetup::Link,
    })
}

/// Sets each tool's active profile from this Mac's config.
fn apply_profiles(tools: &mut [Tool], config: &Config) {
    for t in tools {
        t.profile = config.tool_profiles.get(&t.name).filter(|p| p.as_str() != DEFAULT_PROFILE).cloned();
    }
}

/// Profiles of `tool` found in the store: "default", then every
/// `<store_folder>@<name>` folder A to Z, plus the active one if missing.
fn list_profiles(paths: &Paths, tool: &Tool) -> Vec<String> {
    let prefix = format!("{}{PROFILE_SEPARATOR}", tool.store_folder());
    let mut names: Vec<String> = std::fs::read_dir(&paths.store_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_prefix(&prefix)).map(str::to_string))
        .filter(|n| valid_profile_name(n) && n != DEFAULT_PROFILE)
        .collect();
    if tool.profile() != DEFAULT_PROFILE && !names.iter().any(|n| n == tool.profile()) {
        names.push(tool.profile().to_string());
    }
    names.sort();
    names.insert(0, DEFAULT_PROFILE.to_string());
    names
}

/// Modification times of the regular files under `dir`, keyed by store key
/// (`<prefix><relative path>`). Skips symlinks and names the sync ignores.
fn store_mtimes(dir: &Path, prefix: &str, out: &mut Vec<(String, i64)>) {
    let Ok(items) = std::fs::read_dir(dir) else { return };
    for item in items.flatten() {
        let name = item.file_name().to_string_lossy().into_owned();
        if crate::sync::scan::is_ignored_name(&name) {
            continue;
        }
        let Ok(kind) = item.file_type() else { continue };
        let key = format!("{prefix}{name}");
        if kind.is_dir() {
            store_mtimes(&item.path(), &format!("{key}/"), out);
        } else if kind.is_file() {
            let mtime = item
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            out.push((key, mtime));
        }
    }
}

/// Last change to the files in `folder` (a store folder name): (when, by
/// which machine, made here) and the last time they synced. A file whose
/// mtime no longer matches its recorded sync was edited here since.
fn folder_activity(paths: &Paths, db: Option<&crate::sync::StateDb>, folder: &str, machine: &str) -> (i64, String, bool, i64) {
    let prefix = format!("{folder}/");
    let mut files = Vec::new();
    store_mtimes(&paths.store_dir.join(folder), &prefix, &mut files);
    let act = db.and_then(|db| db.folder_activity(&prefix).ok()).unwrap_or_default();
    let mut best: (i64, String, bool) = (0, String::new(), false);
    for (key, mtime) in files {
        let candidate = match act.changes.get(&key) {
            Some(rec) if rec.file_mtime == mtime => (rec.changed_at, rec.machine.clone(), rec.machine == machine),
            // Synced before changes were recorded: the origin is unknown.
            None if act.synced.contains(&key) => (mtime, String::new(), false),
            _ => (mtime, machine.to_string(), true),
        };
        if candidate.0 > best.0 {
            best = candidate;
        }
    }
    (best.0, best.1, best.2, act.last_synced)
}

impl Dotsync {
    /// Builds the object from paths and a keychain: loads (or defaults) the
    /// config and the templates, creating the templates folder if needed.
    fn build(paths: Paths, keychain: Keychain) -> Result<Arc<Self>, DotsyncError> {
        let config = Config::load_or_default(&paths.config_file)?;
        std::fs::create_dir_all(&paths.templates_dir)
            .map_err(|source| crate::Error::Io { path: paths.templates_dir.clone(), source })?;
        let tools = load_templates(&paths.templates_dir)?;
        let approvals = match Approvals::load(&paths.approvals)? {
            Some(a) => a,
            None => {
                // First run with approvals: trust the templates already on this Mac
                // (they were in use before). Anything arriving later needs review.
                let mut a = Approvals::default();
                for t in &tools {
                    a.approve(t)?;
                }
                a.save(&paths.approvals)?;
                a
            }
        };
        let mut config = config;
        let fresh = !paths.config_file.exists();
        if fresh || config.version < CONFIG_VERSION {
            // Old configs used an empty list for "all", and a first run used to
            // turn on every template. Keep exactly the tools in use here (the
            // approved ones); templates synced from another Mac start off.
            if config.enabled_tools.is_empty() {
                config.enabled_tools =
                    tools.iter().filter(|t| approvals.is_approved(t)).map(|t| t.name.clone()).collect();
            }
            config.version = CONFIG_VERSION;
            // Saved even on a first run, so later runs don't redo this and
            // switch on tools that were approved meanwhile.
            config.save(&paths.config_file)?;
        }
        let mut tools = tools;
        apply_profiles(&mut tools, &config);
        let inner = Inner { config, tools, engine: None, watch: None, observer: None, paused: false, approvals };
        Ok(Arc::new(Dotsync { paths, keychain, inner: Mutex::new(inner) }))
    }

    /// Saves the config file.
    fn save(&self, inner: &Inner) -> Result<(), DotsyncError> {
        Ok(inner.config.save(&self.paths.config_file)?)
    }

    /// Reads a target's S3 secrets from the Keychain (None when absent).
    fn secrets(&self, id: &str) -> Result<Option<S3Secrets>, DotsyncError> {
        Ok(self.keychain.get(id)?.map(|s| {
            let (access_key, secret_key) = s.split_once('\n').unwrap_or((s.as_str(), ""));
            S3Secrets { access_key: access_key.to_string(), secret_key: secret_key.to_string() }
        }))
    }

    /// Builds the target for one config entry.
    fn make_target(&self, cfg: &TargetConfig) -> Result<Box<dyn Target>, DotsyncError> {
        let secrets = match cfg {
            TargetConfig::S3 { id, .. } => self.secrets(id)?,
            TargetConfig::Folder { .. } => None,
        };
        Ok(target::from_config(cfg, secrets.as_ref())?)
    }

    /// Builds the engine from the current config, with the copy-back hook and
    /// the live paths of copy entries as extra watch paths.
    fn build_engine(&self, inner: &Inner) -> Result<Arc<SyncEngine>, DotsyncError> {
        check_enabled_clashes(&inner.tools, &inner.config)?;
        let targets = inner.config.targets.iter().map(|t| self.make_target(t)).collect::<Result<Vec<_>, _>>()?;
        let active: Vec<Tool> = active(inner).into_iter().cloned().collect();
        let mut watch_paths = Vec::new();
        for tool in &active {
            for entry in tool.config.iter().filter(|e| e.strategy == Strategy::Copy) {
                watch_paths.push(link::entry_paths(&self.paths, tool, entry)?.0);
            }
        }
        let paths = self.paths.clone();
        let hook: crate::sync::PreSyncHook = Box::new(move || {
            for tool in &active {
                for entry in &tool.config {
                    link::copy_back(&paths, tool, entry)?;
                }
            }
            Ok(())
        });
        let engine = SyncEngine::new(self.paths.clone(), &inner.config, targets, inner.observer.clone())?
            .with_extra_watch_paths(watch_paths)
            .with_pre_sync(hook);
        let engine = Arc::new(engine);
        if inner.paused {
            engine.pause()?;
        }
        Ok(engine)
    }

    /// Starts the watcher for `engine` using the configured timings.
    fn spawn_watch(inner: &Inner, engine: &Arc<SyncEngine>) -> Result<WatchHandle, DotsyncError> {
        Ok(start_watching(engine.clone(), WatchOptions::from_config(&inner.config.sync))?)
    }

    /// Rebuilds the engine after a config change, restarting the watcher if
    /// one was running.
    fn rebuild(&self, inner: &mut Inner) -> Result<(), DotsyncError> {
        let was_watching = inner.watch.is_some();
        if let Some(mut w) = inner.watch.take() {
            w.stop()?;
        }
        let engine = self.build_engine(inner)?;
        if was_watching {
            inner.watch = Some(Self::spawn_watch(inner, &engine)?);
        }
        inner.engine = Some(engine);
        Ok(())
    }

    /// Returns the engine, building it on first use.
    fn engine(&self) -> Result<Arc<SyncEngine>, DotsyncError> {
        let mut inner = lock(&self.inner)?;
        if inner.engine.is_none() {
            inner.engine = Some(self.build_engine(&inner)?);
        }
        inner.engine.clone().ok_or_else(|| fail("engine unavailable"))
    }

    /// Runs `f` over each (tool, entry) of the selected enabled tools and
    /// collects reports; per-entry errors become "error" reports.
    fn each_entry(
        &self,
        tool: Option<String>,
        f: impl Fn(&Paths, &Tool, &crate::template::ConfigEntry) -> crate::Result<link::LinkOutcome>,
    ) -> Result<Vec<LinkReport>, DotsyncError> {
        let inner = lock(&self.inner)?;
        let selected = self.select(&inner, tool.as_deref())?;
        let mut out = Vec::new();
        for t in selected {
            for e in &t.config {
                out.push(match f(&self.paths, t, e) {
                    Ok(o) => link_report(&o),
                    Err(err) => error_report(t, &e.live, &err),
                });
            }
        }
        Ok(out)
    }

    /// Looks up an approved tool by name (any enabled state).
    fn approved_tool(&self, name: &str) -> Result<Tool, DotsyncError> {
        let inner = lock(&self.inner)?;
        let tool = inner.tools.iter().find(|t| t.name == name).cloned().ok_or_else(|| fail(format!("unknown tool {name:?}")))?;
        if !inner.approvals.is_approved(&tool) {
            return Err(fail(format!(
                "tool {name:?} is new or changed and not approved on this Mac; review it in Settings > Tools or run `dotsync review {name}`"
            )));
        }
        Ok(tool)
    }

    /// Enabled tools, narrowed to `name` when given (error when unknown).
    fn select<'a>(&self, inner: &'a Inner, name: Option<&str>) -> Result<Vec<&'a Tool>, DotsyncError> {
        let on = enabled(&inner.tools, &inner.config);
        match name {
            None => Ok(active(inner)),
            Some(n) => {
                let found: Vec<&Tool> = on.into_iter().filter(|t| t.name == n).collect();
                if found.is_empty() {
                    return Err(fail(format!("no enabled tool named {n:?}; run `dotsync status` to list tools")));
                }
                if found.iter().any(|t| !inner.approvals.is_approved(t)) {
                    return Err(fail(format!(
                        "tool {n:?} is new or changed and not approved on this Mac; review it in Settings > Tools or run `dotsync review {n}`"
                    )));
                }
                Ok(found)
            }
        }
    }
}

#[cfg_attr(feature = "ffi", uniffi::export)]
impl Dotsync {
    /// Opens dotsync. `root` None uses the real home; Some puts everything
    /// under that directory (tests, `--root`). Uses the production Keychain.
    #[cfg_attr(feature = "ffi", uniffi::constructor)]
    pub fn new(root: Option<String>) -> Result<Arc<Self>, DotsyncError> {
        Self::with_keychain(root, "dotsync".to_string())
    }

    /// Like [`Dotsync::new`] but with a custom Keychain service (tests).
    #[cfg_attr(feature = "ffi", uniffi::constructor)]
    pub fn with_keychain(root: Option<String>, keychain_service: String) -> Result<Arc<Self>, DotsyncError> {
        let paths = match root {
            Some(r) => Paths::with_root(Path::new(&r)),
            None => Paths::from_env()?,
        };
        Self::build(paths, Keychain::with_service(&keychain_service))
    }

    /// Every template tool with install and per-entry link status.
    pub fn tools(&self) -> Result<Vec<ToolInfo>, DotsyncError> {
        let inner = lock(&self.inner)?;
        let brew = find_brew_real();
        let on: Vec<&str> = enabled(&inner.tools, &inner.config).iter().map(|t| t.name.as_str()).collect();
        let db = if self.paths.state_db.exists() { crate::sync::StateDb::open(&self.paths.state_db).ok() } else { None };
        let machine = inner.config.machine_name.clone();
        Ok(inner
            .tools
            .iter()
            .map(|t| (t, folder_activity(&self.paths, db.as_ref(), &t.profile_store_folder(), &machine)))
            .map(|(t, (changed, by, here, synced))| ToolInfo {
                name: t.name.clone(),
                description: t.description.clone().unwrap_or_default(),
                category: t.category().unwrap_or_default().to_string(),
                approved: inner.approvals.is_approved(t),
                store_folder: t.store_folder().to_string(),
                enabled: on.contains(&t.name.as_str()),
                // A command check runs a shell command, so only for approved templates.
                installed: (inner.approvals.is_approved(t) || !matches!(t.check, Some(Check::Command { .. })))
                    && is_installed(t, &RealRunner, brew.as_deref(), &self.paths).unwrap_or(false),
                install_method: method_name(t).into(),
                entries: t
                    .config
                    .iter()
                    .map(|e| {
                        let live = link::entry_paths(&self.paths, t, e).map(|(l, s)| (l.display().to_string(), s.display().to_string()));
                        let (live, store) = live.unwrap_or_else(|_| (e.live.clone(), e.store.clone()));
                        let status = match link::status(&self.paths, t, e) {
                            Ok(s) => status_name(s).to_string(),
                            Err(err) => format!("error: {err}"),
                        };
                        let strategy = if e.strategy == Strategy::Copy { "copy" } else { "link" };
                        EntryInfo { live, store, strategy: strategy.into(), status }
                    })
                    .collect(),
                has_setup: t.setup.is_some(),
                profile: t.profile().to_string(),
                profiles: list_profiles(&self.paths, t),
                last_changed_unix: changed,
                last_changed_by: by,
                last_changed_here: here,
                last_synced_unix: synced,
            })
            .collect())
    }

    /// Whether Homebrew is installed.
    pub fn brew_available(&self) -> bool {
        find_brew_real().is_some()
    }

    /// The official Homebrew install command (shown to the user, never run).
    pub fn install_homebrew_command(&self) -> String {
        install_homebrew_command()
    }

    /// Installs missing tools (all enabled, or just `tool`). Dry run runs nothing.
    pub fn install(&self, tool: Option<String>, dry_run: bool) -> Result<Vec<InstallReport>, DotsyncError> {
        let inner = lock(&self.inner)?;
        let selected = self.select(&inner, tool.as_deref())?;
        let brew = find_brew_real();
        let results = install_all(&selected, &RealRunner, brew.as_deref(), &self.paths, dry_run);
        Ok(results
            .into_iter()
            .map(|r| {
                let (outcome, detail) = match r.outcome {
                    InstallOutcome::AlreadyInstalled => ("already_installed", String::new()),
                    InstallOutcome::Installed => ("installed", String::new()),
                    InstallOutcome::WouldInstall(cmd) => ("would_install", cmd),
                    InstallOutcome::Failed(msg) => ("failed", msg),
                    InstallOutcome::BrewMissing => ("brew_missing", install_homebrew_command()),
                };
                InstallReport { tool: r.tool, outcome: outcome.into(), detail }
            })
            .collect())
    }

    /// Links store entries into place for all enabled tools (or one).
    pub fn link(&self, tool: Option<String>, dry_run: bool) -> Result<Vec<LinkReport>, DotsyncError> {
        self.each_entry(tool, |p, t, e| link::link(p, t, e, dry_run))
    }

    /// Moves existing live files of `tool` into the store and links them
    /// back, then runs its setup script if it has not run on this Mac yet.
    pub fn adopt(&self, tool: String, force: bool, dry_run: bool) -> Result<Vec<LinkReport>, DotsyncError> {
        let mut out = self.each_entry(Some(tool.clone()), |p, t, e| link::adopt(p, t, e, force, dry_run))?;
        if !dry_run {
            let t = self.approved_tool(&tool)?;
            out.extend(setup_once(&self.paths, &t, &out));
        }
        Ok(out)
    }

    /// Runs `name`'s setup script now (again, if it ran before) and records
    /// it as done. Fails when the tool has no setup script or it fails.
    pub fn run_setup_script(&self, name: String) -> Result<LinkReport, DotsyncError> {
        let tool = self.approved_tool(&name)?;
        let report = setup_script_report(&self.paths, &tool);
        if report.action == "error" {
            return Err(fail(report.detail));
        }
        Ok(report)
    }

    /// Looks for newer GitHub releases of the enabled, approved tools that
    /// dotsync installed from a release. Hits the network.
    pub fn check_updates(&self) -> Result<Vec<UpdateInfo>, DotsyncError> {
        let tools: Vec<Tool> = {
            let inner = lock(&self.inner)?;
            active(&inner)
                .into_iter()
                .filter(|t| matches!(t.install, crate::template::InstallSpec::GithubRelease { .. }))
                .cloned()
                .collect()
        };
        let mut out = Vec::new();
        for t in &tools {
            match crate::github::check_update(t, &RealRunner, &self.paths) {
                Ok(Some((installed, latest))) => {
                    out.push(UpdateInfo { tool: t.name.clone(), installed, latest, error: String::new() })
                }
                Ok(None) => {}
                Err(e) => out.push(UpdateInfo {
                    tool: t.name.clone(),
                    installed: String::new(),
                    latest: String::new(),
                    error: e.to_string(),
                }),
            }
        }
        Ok(out)
    }

    /// Installs the latest GitHub release of `name` even though an older one
    /// is installed. The report's detail is the new tag or the error.
    pub fn update_tool(&self, name: String) -> Result<InstallReport, DotsyncError> {
        let tool = self.approved_tool(&name)?;
        Ok(match crate::github::install(&tool, &RealRunner, &self.paths) {
            Ok(rec) => InstallReport { tool: name, outcome: "installed".into(), detail: rec.tag },
            Err(e) => InstallReport { tool: name, outcome: "failed".into(), detail: e.to_string() },
        })
    }

    /// Replaces links with real copies for all enabled tools (or one).
    pub fn unlink(&self, tool: Option<String>, dry_run: bool) -> Result<Vec<LinkReport>, DotsyncError> {
        self.each_entry(tool, |p, t, e| link::unlink(p, t, e, dry_run))
    }

    /// Seeds the store from an existing backup folder (never overwrites).
    pub fn import_folder(&self, folder: String, dry_run: bool) -> Result<Vec<LinkReport>, DotsyncError> {
        let inner = lock(&self.inner)?;
        let tools: Vec<Tool> = active(&inner).into_iter().cloned().collect();
        let outcomes = link::import_folder(&self.paths, &tools, &crate::expand_tilde(&folder)?, dry_run)?;
        Ok(outcomes
            .into_iter()
            .map(|o| LinkReport {
                tool: o.tool,
                live: o.source.display().to_string(),
                action: match o.action {
                    ImportAction::Imported => "imported",
                    ImportAction::StoreExists => "store_exists",
                    ImportAction::SourceMissing => "source_missing",
                }
                .into(),
                detail: o.store.display().to_string(),
            })
            .collect())
    }

    /// Enables or disables a tool. Enabling fails when it shares a live path
    /// with another enabled tool.
    pub fn set_tool_enabled(&self, name: String, enabled_flag: bool) -> Result<(), DotsyncError> {
        let mut inner = lock(&self.inner)?;
        if !inner.tools.iter().any(|t| t.name == name) {
            return Err(fail(format!("unknown tool {name:?}")));
        }
        let mut list = inner.config.enabled_tools.clone();
        list.retain(|n| *n != name);
        if enabled_flag {
            list.push(name);
        }
        let mut next = inner.config.clone();
        next.enabled_tools = list;
        check_enabled_clashes(&inner.tools, &next)?;
        inner.config = next;
        self.save(&inner)?;
        self.rebuild(&mut inner)
    }

    /// What setting up `name` needs decided: entries where this Mac already
    /// has its own config that differs from the synced copy. Only an
    /// installed tool can have one; a fresh install's defaults never win.
    pub fn setup_plan(&self, name: String) -> Result<SetupPlan, DotsyncError> {
        let tool = self.approved_tool(&name)?;
        let installed = is_installed(&tool, &RealRunner, find_brew_real().as_deref(), &self.paths).unwrap_or(false);
        let mut choices = Vec::new();
        if installed {
            for e in &tool.config {
                if entry_setup(&self.paths, &tool, e)? == EntrySetup::Choose {
                    let (live, store) = link::entry_paths(&self.paths, &tool, e)?;
                    let status = status_name(link::status(&self.paths, &tool, e)?).to_string();
                    let strategy = if e.strategy == Strategy::Copy { "copy" } else { "link" };
                    choices.push(EntryInfo {
                        live: live.display().to_string(),
                        store: store.display().to_string(),
                        strategy: strategy.into(),
                        status,
                    });
                }
            }
        }
        Ok(SetupPlan { tool: name, installed, choices })
    }

    /// Sets up an approved tool on this Mac: enables it, installs it if
    /// missing, then puts its configs in place. A config only this Mac has is
    /// adopted; a synced one is linked. Where both exist and differ,
    /// `keep_local` picks this Mac's config (adopted, synced copy backed up)
    /// or the synced one (linked, local copy backed up). If the tool was not
    /// installed before, its config is a fresh default and the synced copy
    /// always wins.
    pub fn setup_tool(&self, name: String, keep_local: bool) -> Result<Vec<LinkReport>, DotsyncError> {
        let tool = self.approved_tool(&name)?;
        let was_installed = is_installed(&tool, &RealRunner, find_brew_real().as_deref(), &self.paths).unwrap_or(false);
        self.set_tool_enabled(name.clone(), true)?;
        if !was_installed {
            for r in self.install(Some(name.clone()), false)? {
                if r.outcome == "failed" || r.outcome == "brew_missing" {
                    return Err(fail(format!("could not install {name}: {}", r.detail)));
                }
            }
        }
        let local_wins = keep_local && was_installed;
        let mut out = Vec::new();
        for e in &tool.config {
            let step = entry_setup(&self.paths, &tool, e).and_then(|s| match s {
                EntrySetup::Skip => Ok(None),
                EntrySetup::Adopt => link::adopt(&self.paths, &tool, e, false, false).map(Some),
                EntrySetup::Choose if local_wins => link::adopt(&self.paths, &tool, e, true, false).map(Some),
                EntrySetup::Link | EntrySetup::Choose => link::link(&self.paths, &tool, e, false).map(Some),
            });
            match step {
                Ok(Some(o)) => out.push(link_report(&o)),
                Ok(None) => {}
                Err(err) => out.push(error_report(&tool, &e.live, &err)),
            }
        }
        out.extend(setup_once(&self.paths, &tool, &out));
        Ok(out)
    }

    /// Config profiles of tool `name` in the store, "default" first.
    pub fn tool_profiles(&self, name: String) -> Result<Vec<String>, DotsyncError> {
        let inner = lock(&self.inner)?;
        let tool = inner.tools.iter().find(|t| t.name == name).ok_or_else(|| fail(format!("unknown tool {name:?}")))?;
        Ok(list_profiles(&self.paths, tool))
    }

    /// Switches tool `name` on this Mac to config profile `profile`, which
    /// may be new. `source` says where its files come from: `Synced` uses the
    /// profile as it is in the store (it must exist), `Local` copies this
    /// Mac's current files into it, and `Clone` copies another profile. For
    /// `Local` and `Clone`, files the profile already had are kept as
    /// `*.dotsync-bak-<ts>` in the store. Copy-strategy edits are saved to the
    /// old profile first. When the tool is enabled here its live paths are
    /// then pointed at the profile; otherwise the choice is only recorded and
    /// setting the tool up uses it. The profile choice is per Mac.
    pub fn set_tool_profile(&self, name: String, profile: String, source: ProfileSource) -> Result<Vec<LinkReport>, DotsyncError> {
        let profile = profile.trim().to_string();
        if !valid_profile_name(&profile) {
            return Err(fail(format!(
                "invalid profile name {profile:?}: use 1 to 40 lowercase letters, digits, '-' or '_', starting with a letter or digit"
            )));
        }
        let old = self.approved_tool(&name)?;
        let existing = list_profiles(&self.paths, &old);
        let exists = existing.contains(&profile) && self.paths.store_dir.join(profile_folder(old.store_folder(), &profile)).is_dir();
        let mut new = old.clone();
        new.profile = (profile != DEFAULT_PROFILE).then(|| profile.clone());
        let active_here = {
            let inner = lock(&self.inner)?;
            active(&inner).iter().any(|t| t.name == name)
        };
        let mut out = Vec::new();
        if active_here {
            // Keep edits made to copy-strategy files in the profile being left.
            for e in &old.config {
                if let Err(err) = link::copy_back(&self.paths, &old, e) {
                    return Err(fail(format!("could not save {} to profile {:?}: {err}", e.live, old.profile())));
                }
            }
        }
        match &source {
            ProfileSource::Synced if !exists && profile != DEFAULT_PROFILE => {
                return Err(fail(format!("tool {name:?} has no profile {profile:?} yet; create it from this Mac's files or a copy of another profile")));
            }
            ProfileSource::Synced => {}
            ProfileSource::Local => {
                for e in &new.config {
                    link::seed_from_live(&self.paths, &new, e)?;
                }
            }
            ProfileSource::Clone { from } => {
                if !existing.contains(from) {
                    return Err(fail(format!("tool {name:?} has no profile {from:?} to copy")));
                }
                if *from == profile {
                    return Err(fail(format!("profile {profile:?} cannot be copied onto itself")));
                }
                let mut src = old.clone();
                src.profile = (from != DEFAULT_PROFILE).then(|| from.clone());
                for e in &new.config {
                    link::seed_from_profile(&self.paths, &src, &new, e)?;
                }
            }
        }
        // A profile with no files yet still gets its folder, so it is listed.
        let folder = self.paths.store_dir.join(new.profile_store_folder());
        std::fs::create_dir_all(&folder).map_err(|e| fail(format!("could not create {}: {e}", folder.display())))?;
        {
            let mut inner = lock(&self.inner)?;
            if profile == DEFAULT_PROFILE {
                inner.config.tool_profiles.remove(&name);
            } else {
                inner.config.tool_profiles.insert(name.clone(), profile.clone());
            }
            self.save(&inner)?;
            let config = inner.config.clone();
            apply_profiles(&mut inner.tools, &config);
            self.rebuild(&mut inner)?;
        }
        if active_here {
            for e in &new.config {
                out.push(match link::link(&self.paths, &new, e, false) {
                    Ok(o) => link_report(&o),
                    Err(err) => error_report(&new, &e.live, &err),
                });
            }
        }
        Ok(out)
    }

    /// The folder holding tool template TOML files.
    pub fn templates_dir(&self) -> String {
        self.paths.templates_dir.display().to_string()
    }

    /// Re-reads the template folder (a dropped-in or synced TOML appears as a
    /// tool, switched off). Does nothing when the templates are unchanged, so
    /// it is cheap to call after every sync. Returns the names of tools that
    /// were not loaded before.
    pub fn reload_templates(&self) -> Result<Vec<String>, DotsyncError> {
        let mut tools = load_templates(&self.paths.templates_dir)?;
        let mut inner = lock(&self.inner)?;
        apply_profiles(&mut tools, &inner.config);
        if tools == inner.tools {
            return Ok(vec![]);
        }
        let added: Vec<String> =
            tools.iter().filter(|t| !inner.tools.iter().any(|o| o.name == t.name)).map(|t| t.name.clone()).collect();
        inner.tools = tools;
        self.rebuild(&mut inner)?;
        Ok(added)
    }

    /// Validates a wizard draft with the same rules as `load_templates` (plus
    /// no clash with a loaded tool or an existing `<name>.toml`) and returns
    /// the TOML text that `save_template` would write.
    pub fn preview_template(&self, draft: ToolDraft) -> Result<String, DotsyncError> {
        let inner = lock(&self.inner)?;
        Ok(wizard::check_draft(draft, &inner.tools, &self.paths.templates_dir, None)?.1)
    }

    /// Writes a validated draft to `<templates_dir>/<name>.toml` (never
    /// overwriting), reloads templates and enables the tool. Returns the
    /// written path. The file is removed again if the reload fails.
    pub fn save_template(&self, draft: ToolDraft) -> Result<String, DotsyncError> {
        let (tool, text, clashes) = {
            let inner = lock(&self.inner)?;
            let (tool, text) = wizard::check_draft(draft, &inner.tools, &self.paths.templates_dir, None)?;
            let clashes = enabled(&inner.tools, &inner.config)
                .iter()
                .any(|t| t.config.iter().any(|e| tool.config.iter().any(|n| n.live == e.live)));
            (tool, text, clashes)
        };
        // Written here, so it is the user's own: approve it on this Mac.
        self.set_approval(&tool, None)?;
        let path = wizard::write_new_template(&self.paths.templates_dir, &tool.name, &text)?;
        if let Err(e) = self.reload_templates() {
            let _ = std::fs::remove_file(&path);
            let _ = self.reload_templates();
            return Err(e);
        }
        // A tool sharing a live path with an enabled one is saved switched off.
        if !clashes {
            self.set_tool_enabled(tool.name, true)?;
        }
        Ok(path.display().to_string())
    }

    /// The editable draft of an existing tool (prefills the edit wizard).
    pub fn tool_draft(&self, name: String) -> Result<ToolDraft, DotsyncError> {
        let inner = lock(&self.inner)?;
        let tool = inner.tools.iter().find(|t| t.name == name).ok_or_else(|| fail(format!("unknown tool {name:?}")))?;
        Ok(ToolDraft::from(tool))
    }

    /// Like `preview_template`, but for an edit of tool `original`: the
    /// original is left out of the clash checks and its file may be replaced.
    pub fn preview_template_edit(&self, original: String, draft: ToolDraft) -> Result<String, DotsyncError> {
        let inner = lock(&self.inner)?;
        let file = wizard::find_template_file(&self.paths.templates_dir, &original)?;
        Ok(wizard::check_draft(draft, &inner.tools, &self.paths.templates_dir, Some((&original, &file)))?.1)
    }

    /// Replaces tool `original` with `draft`. Keeps `import_from` by live
    /// path, turns removed (or moved) linked entries back into real files,
    /// moves `store/<old>` to `store/<new>` on a rename, relinks entries that
    /// were linked, and carries the enabled flag over. Returns the written path.
    pub fn update_template(&self, original: String, draft: ToolDraft) -> Result<String, DotsyncError> {
        let dir = self.paths.templates_dir.clone();
        let old_file = wizard::find_template_file(&dir, &original)?;
        let old_text = std::fs::read_to_string(&old_file).map_err(|e| fail(format!("could not read {}: {e}", old_file.display())))?;
        let (old_tool, mut tool) = {
            let inner = lock(&self.inner)?;
            let old = inner.tools.iter().find(|t| t.name == original).cloned().ok_or_else(|| fail(format!("unknown tool {original:?}")))?;
            let (tool, _) = wizard::check_draft(draft, &inner.tools, &dir, Some((&original, &old_file)))?;
            (old, tool)
        };
        for e in &mut tool.config {
            e.import_from = old_tool.config.iter().find(|o| o.live == e.live).and_then(|o| o.import_from.clone());
        }
        tool.profile = old_tool.profile.clone();
        let other_profiles: Vec<String> =
            list_profiles(&self.paths, &old_tool).into_iter().filter(|p| p != DEFAULT_PROFILE).collect();
        let text = toml::to_string(&tool).map_err(|e| fail(format!("could not serialize template: {e}")))?;
        let renamed = tool.name != old_tool.name;
        let refolded = tool.store_folder() != old_tool.store_folder();
        let old_store = self.paths.store_dir.join(old_tool.store_folder());
        let new_store = self.paths.store_dir.join(tool.store_folder());
        if refolded && new_store.exists() {
            return Err(fail(format!("store folder {} already exists; pick another name", new_store.display())));
        }
        // Other profiles live in sibling folders and move along with the tool.
        let profile_moves: Vec<(std::path::PathBuf, std::path::PathBuf)> = if refolded {
            other_profiles
                .iter()
                .map(|p| {
                    (
                        self.paths.store_dir.join(profile_folder(old_tool.store_folder(), p)),
                        self.paths.store_dir.join(profile_folder(tool.store_folder(), p)),
                    )
                })
                .filter(|(from, _)| from.is_dir())
                .collect()
        } else {
            vec![]
        };
        if let Some((_, to)) = profile_moves.iter().find(|(_, to)| to.exists()) {
            return Err(fail(format!("store folder {} already exists; pick another name", to.display())));
        }

        // Link entries that are symlinked now, keyed by live path.
        let linked: Vec<&crate::template::ConfigEntry> = old_tool
            .config
            .iter()
            .filter(|e| e.strategy == Strategy::Link && matches!(link::status(&self.paths, &old_tool, e), Ok(EntryStatus::Linked)))
            .collect();
        for e in &linked {
            let kept = tool.config.iter().any(|n| n.live == e.live && n.strategy == Strategy::Link);
            if !kept {
                link::unlink(&self.paths, &old_tool, e, false)?;
            }
        }

        self.set_approval(&tool, renamed.then_some(old_tool.name.as_str()))?;
        let moved = refolded && old_store.exists();
        if moved {
            std::fs::rename(&old_store, &new_store).map_err(|e| fail(format!("could not move {} to {}: {e}", old_store.display(), new_store.display())))?;
        }
        let mut profiles_moved = Vec::new();
        for (from, to) in &profile_moves {
            if let Err(e) = std::fs::rename(from, to) {
                for (f, t) in profiles_moved.iter().rev() {
                    let _ = std::fs::rename(t, f);
                }
                if moved {
                    let _ = std::fs::rename(&new_store, &old_store);
                }
                return Err(fail(format!("could not move {} to {}: {e}", from.display(), to.display())));
            }
            profiles_moved.push((from.clone(), to.clone()));
        }
        if renamed {
            // The profile choice follows the tool to its new name.
            let mut inner = lock(&self.inner)?;
            if let Some(p) = inner.config.tool_profiles.remove(&old_tool.name) {
                inner.config.tool_profiles.insert(tool.name.clone(), p);
                self.save(&inner)?;
            }
        }
        let written = wizard::write_template_replacing(&dir, &tool.name, &text);
        let written = match written {
            Ok(p) => p,
            Err(e) => {
                if moved {
                    let _ = std::fs::rename(&new_store, &old_store);
                }
                for (f, t) in profiles_moved.iter().rev() {
                    let _ = std::fs::rename(t, f);
                }
                return Err(e);
            }
        };
        if written != old_file {
            let _ = std::fs::remove_file(&old_file);
        }
        if let Err(e) = self.reload_templates() {
            if written != old_file {
                let _ = std::fs::remove_file(&written);
            }
            let _ = std::fs::write(&old_file, &old_text);
            if moved {
                let _ = std::fs::rename(&new_store, &old_store);
            }
            for (f, t) in profiles_moved.iter().rev() {
                let _ = std::fs::rename(t, f);
            }
            let _ = self.reload_templates();
            return Err(e);
        }

        // Repoint symlinks that were linked and are still listed.
        for e in tool.config.iter().filter(|n| linked.iter().any(|o| o.live == n.live) && n.strategy == Strategy::Link) {
            link::link(&self.paths, &tool, e, false)?;
        }
        if renamed {
            let mut inner = lock(&self.inner)?;
            if let Some(slot) = inner.config.enabled_tools.iter_mut().find(|n| **n == old_tool.name) {
                *slot = tool.name.clone();
                self.save(&inner)?;
                self.rebuild(&mut inner)?;
            }
        }
        Ok(written.display().to_string())
    }

    /// Deletes tool `name`'s template file only. Its live files, symlinks and
    /// `store/<name>/` data are left as they are.
    pub fn delete_template(&self, name: String) -> Result<(), DotsyncError> {
        if !lock(&self.inner)?.tools.iter().any(|t| t.name == name) {
            return Err(fail(format!("unknown tool {name:?}")));
        }
        let file = wizard::find_template_file(&self.paths.templates_dir, &name)?;
        std::fs::remove_file(&file).map_err(|e| fail(format!("could not delete {}: {e}", file.display())))?;
        {
            let mut inner = lock(&self.inner)?;
            inner.approvals.revoke(&name);
            inner.approvals.save(&self.paths.approvals)?;
        }
        self.reload_templates()?;
        let mut inner = lock(&self.inner)?;
        let had_profile = inner.config.tool_profiles.remove(&name).is_some();
        if inner.config.enabled_tools.contains(&name) {
            inner.config.enabled_tools.retain(|n| *n != name);
            self.save(&inner)?;
            self.rebuild(&mut inner)?;
        } else if had_profile {
            self.save(&inner)?;
        }
        Ok(())
    }

    /// What tool `name`'s template would do on this Mac, for review. The
    /// returned hash goes back to `approve_template`.
    pub fn template_review(&self, name: String) -> Result<TemplateReview, DotsyncError> {
        let inner = lock(&self.inner)?;
        let tool = inner.tools.iter().find(|t| t.name == name).ok_or_else(|| fail(format!("unknown tool {name:?}")))?;
        Ok(TemplateReview {
            name: tool.name.clone(),
            text: approval::canonical_text(tool)?,
            hash: approval::template_hash(tool)?,
            approved: inner.approvals.is_approved(tool),
            commands: approval::commands(tool),
            live_paths: tool.config.iter().map(|e| e.live.clone()).collect(),
        })
    }

    /// Approves tool `name` on this Mac. `hash` must be the one from the
    /// review the user saw, so a template that changed since is refused.
    pub fn approve_template(&self, name: String, hash: String) -> Result<(), DotsyncError> {
        let mut inner = lock(&self.inner)?;
        let tool = inner.tools.iter().find(|t| t.name == name).cloned().ok_or_else(|| fail(format!("unknown tool {name:?}")))?;
        if approval::template_hash(&tool)? != hash {
            return Err(fail(format!("template {name:?} changed since it was reviewed; review it again")));
        }
        inner.approvals.approve(&tool)?;
        inner.approvals.save(&self.paths.approvals)?;
        self.rebuild(&mut inner)
    }

    /// Default store name for a live path (last component, leading dots
    /// removed, `config` as a fallback). The UI makes it unique in a draft.
    pub fn suggest_store_name(&self, live: String) -> String {
        wizard::suggest_store_name(&live)
    }

    /// Lists installed apps (`*.app` bundles) and Homebrew casks/formulae as
    /// template candidates with prefilled install and check. Missing app
    /// folders and brew failures are skipped, never an error.
    pub fn discover_apps(&self) -> Result<Vec<AppCandidate>, DotsyncError> {
        Ok(wizard::discover_apps_real(&self.paths))
    }

    /// Existing config paths for an app (by tool name and optional bundle id),
    /// with `~` forms, kind, a recommended strategy and unique store names.
    pub fn suggest_paths(&self, name: String, bundle_id: Option<String>) -> Vec<PathSuggestion> {
        wizard::suggest_paths(&self.paths.home, &name, bundle_id.as_deref())
    }

    /// Configured targets, without secrets.
    pub fn targets(&self) -> Result<Vec<TargetInfo>, DotsyncError> {
        let inner = lock(&self.inner)?;
        inner
            .config
            .targets
            .iter()
            .map(|t| {
                Ok(match t {
                    TargetConfig::S3 { id, endpoint, region, bucket, prefix, path_style } => TargetInfo {
                        id: id.clone(),
                        kind: "s3".into(),
                        endpoint: endpoint.clone(),
                        region: region.clone(),
                        bucket: bucket.clone(),
                        prefix: prefix.clone(),
                        path_style: *path_style,
                        path: String::new(),
                        has_secret: self.keychain.get(id)?.is_some(),
                    },
                    TargetConfig::Folder { id, path } => TargetInfo {
                        id: id.clone(),
                        kind: "folder".into(),
                        endpoint: String::new(),
                        region: String::new(),
                        bucket: String::new(),
                        prefix: String::new(),
                        path_style: false,
                        path: path.clone(),
                        has_secret: true,
                    },
                })
            })
            .collect()
    }

    /// Adds or replaces an S3 target; the keys go to the Keychain (account =
    /// target id), everything else to the config.
    #[allow(clippy::too_many_arguments)]
    pub fn upsert_s3_target(
        &self,
        id: String,
        endpoint: String,
        region: String,
        bucket: String,
        prefix: String,
        path_style: bool,
        access_key: String,
        secret_key: String,
    ) -> Result<(), DotsyncError> {
        // Blank keys on an edit keep the ones already in the Keychain.
        let keep = access_key.is_empty() && secret_key.is_empty() && self.secrets(&id)?.is_some();
        if !keep && (access_key.is_empty() || secret_key.is_empty()) {
            return Err(fail("S3 access key and secret key must not be empty"));
        }
        let cfg = TargetConfig::S3 { id: id.clone(), endpoint, region, bucket, prefix, path_style };
        self.check_one_per_kind(&cfg)?;
        if !keep {
            self.keychain.set(&id, &format!("{access_key}\n{secret_key}"))?;
        }
        self.upsert(cfg)
    }

    /// Adds or replaces a folder target (`~` is expanded when used).
    pub fn upsert_folder_target(&self, id: String, path: String) -> Result<(), DotsyncError> {
        let cfg = TargetConfig::Folder { id, path };
        self.check_one_per_kind(&cfg)?;
        self.upsert(cfg)
    }

    /// Removes a target and its Keychain item.
    pub fn remove_target(&self, id: String) -> Result<(), DotsyncError> {
        let mut inner = lock(&self.inner)?;
        let before = inner.config.targets.len();
        inner.config.targets.retain(|t| target_id(t) != id);
        if inner.config.targets.len() == before {
            return Err(fail(format!("no target with id {id:?}")));
        }
        self.keychain.delete(&id)?;
        self.save(&inner)?;
        self.rebuild(&mut inner)
    }

    /// Checks a target is reachable; the error says what is wrong.
    pub fn test_target(&self, id: String) -> Result<(), DotsyncError> {
        let cfg = {
            let inner = lock(&self.inner)?;
            inner.config.targets.iter().find(|t| target_id(t) == id).cloned()
        };
        let cfg = cfg.ok_or_else(|| fail(format!("no target with id {id:?}")))?;
        Ok(self.make_target(&cfg)?.test_connection()?)
    }

    /// Current settings.
    pub fn settings(&self) -> Result<Settings, DotsyncError> {
        let inner = lock(&self.inner)?;
        Ok(Settings {
            machine_name: inner.config.machine_name.clone(),
            poll_interval_secs: inner.config.sync.poll_interval_secs,
            debounce_secs: inner.config.sync.debounce_secs,
        })
    }

    /// Saves settings and rebuilds the engine.
    pub fn update_settings(&self, settings: Settings) -> Result<(), DotsyncError> {
        if settings.machine_name.trim().is_empty() {
            return Err(fail("machine name must not be empty"));
        }
        if settings.poll_interval_secs == 0 || settings.debounce_secs == 0 {
            return Err(fail("poll interval and debounce must be at least 1 second"));
        }
        let mut inner = lock(&self.inner)?;
        inner.config.machine_name = settings.machine_name;
        inner.config.sync.poll_interval_secs = settings.poll_interval_secs;
        inner.config.sync.debounce_secs = settings.debounce_secs;
        self.save(&inner)?;
        self.rebuild(&mut inner)
    }

    /// Runs one sync pass against every target now.
    pub fn sync_now(&self) -> Result<(), DotsyncError> {
        self.engine()?.sync_once()?;
        Ok(())
    }

    /// Runs one sync pass against a single target now.
    pub fn sync_target(&self, id: String) -> Result<(), DotsyncError> {
        self.engine()?.sync_target_once(&id)?;
        Ok(())
    }

    /// Both sides of an open conflict as text, for a diff preview.
    pub fn conflict_versions(&self, target_id: String, path: String) -> Result<ConflictVersions, DotsyncError> {
        Ok(self.engine()?.conflict_versions(&target_id, &path)?)
    }

    /// Engine status (state, last sync, per-target results, conflict count).
    pub fn status(&self) -> Result<EngineStatus, DotsyncError> {
        Ok(self.engine()?.status()?)
    }

    /// Pauses syncing (kept across engine rebuilds).
    pub fn pause(&self) -> Result<(), DotsyncError> {
        let engine = self.engine()?;
        lock(&self.inner)?.paused = true;
        Ok(engine.pause()?)
    }

    /// Resumes syncing.
    pub fn resume(&self) -> Result<(), DotsyncError> {
        let engine = self.engine()?;
        lock(&self.inner)?.paused = false;
        Ok(engine.resume()?)
    }

    /// Open sync conflicts.
    pub fn conflicts(&self) -> Result<Vec<Conflict>, DotsyncError> {
        Ok(self.engine()?.conflicts()?)
    }

    /// Resolves one conflict.
    pub fn resolve(&self, target_id: String, path: String, resolution: Resolution) -> Result<(), DotsyncError> {
        Ok(self.engine()?.resolve(&target_id, &path, resolution)?)
    }

    /// Recent log events, newest first, at or above `min_level`.
    pub fn recent_logs(&self, limit: u64, min_level: LogLevel) -> Result<Vec<LogEvent>, DotsyncError> {
        Ok(self.engine()?.recent_logs(limit as usize, min_level)?)
    }

    /// Starts background syncing (file events plus polling). The optional
    /// observer receives status, log and conflict events.
    pub fn start_watching(&self, observer: Option<Arc<dyn SyncObserver>>) -> Result<(), DotsyncError> {
        let mut inner = lock(&self.inner)?;
        if let Some(mut w) = inner.watch.take() {
            w.stop()?;
        }
        inner.observer = observer;
        let engine = self.build_engine(&inner)?;
        inner.watch = Some(Self::spawn_watch(&inner, &engine)?);
        inner.engine = Some(engine);
        Ok(())
    }

    /// Stops background syncing; a no-op when not running.
    pub fn stop_watching(&self) -> Result<(), DotsyncError> {
        let handle = lock(&self.inner)?.watch.take();
        if let Some(mut w) = handle {
            w.stop()?;
        }
        Ok(())
    }
}

impl Dotsync {
    /// Approves `tool` (written by this Mac's own wizard), dropping the
    /// approval for `old_name` when the tool was renamed, and saves.
    fn set_approval(&self, tool: &Tool, old_name: Option<&str>) -> Result<(), DotsyncError> {
        let mut inner = lock(&self.inner)?;
        if let Some(old) = old_name {
            inner.approvals.revoke(old);
        }
        inner.approvals.approve(tool)?;
        Ok(inner.approvals.save(&self.paths.approvals)?)
    }

    /// Only one S3 and one folder target are allowed; editing the existing
    /// one (same id) is fine.
    fn check_one_per_kind(&self, cfg: &TargetConfig) -> Result<(), DotsyncError> {
        let inner = lock(&self.inner)?;
        let same_kind = |t: &TargetConfig| std::mem::discriminant(t) == std::mem::discriminant(cfg);
        if let Some(other) = inner.config.targets.iter().find(|t| same_kind(t) && target_id(t) != target_id(cfg)) {
            let kind = if matches!(cfg, TargetConfig::S3 { .. }) { "cloud storage (S3)" } else { "synced folder" };
            return Err(fail(format!("only one {kind} target is allowed; edit {:?} instead", target_id(other))));
        }
        Ok(())
    }

    /// Inserts or replaces a target by id, saves and rebuilds the engine.
    fn upsert(&self, cfg: TargetConfig) -> Result<(), DotsyncError> {
        let mut inner = lock(&self.inner)?;
        let id = target_id(&cfg).to_string();
        match inner.config.targets.iter_mut().find(|t| target_id(t) == id) {
            Some(slot) => *slot = cfg,
            None => inner.config.targets.push(cfg),
        }
        self.save(&inner)?;
        self.rebuild(&mut inner)
    }
}

/// The id of a target config.
fn target_id(t: &TargetConfig) -> &str {
    match t {
        TargetConfig::S3 { id, .. } | TargetConfig::Folder { id, .. } => id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tool template with one link entry under the temp root.
    const TPL: &str = "name = \"demo\"\n[install]\nmethod = \"none\"\n[[config]]\nlive = \"~/demo.conf\"\nstore = \"demo.conf\"\n";

    /// Approves `name` the way the UI does (review, then approve that hash)
    /// and enables it.
    fn approve(ds: &Dotsync, name: &str) {
        let review = ds.template_review(name.into()).unwrap();
        ds.approve_template(name.into(), review.hash).unwrap();
        ds.set_tool_enabled(name.into(), true).unwrap();
    }

    /// Full flow in a temp root: folder target, adopt, sync, status, logs.
    #[test]
    fn adopt_and_sync_to_folder_target() {
        let root = tempfile::tempdir().unwrap();
        let remote = tempfile::tempdir().unwrap();
        let ds = Dotsync::with_keychain(
            Some(root.path().display().to_string()),
            format!("dotsync-test-{}", std::process::id()),
        )
        .unwrap();
        std::fs::write(Path::new(&ds.templates_dir()).join("demo.toml"), TPL).unwrap();
        ds.reload_templates().unwrap();
        approve(&ds, "demo");
        ds.upsert_folder_target("f".into(), remote.path().display().to_string()).unwrap();
        assert_eq!(ds.targets().unwrap().len(), 1);
        ds.test_target("f".into()).unwrap();

        std::fs::write(root.path().join("demo.conf"), "hello").unwrap();
        let rep = ds.adopt("demo".into(), false, false).unwrap();
        assert_eq!(rep[0].action, "adopted");
        assert_eq!(ds.tools().unwrap()[0].entries[0].status, "linked");

        ds.sync_now().unwrap();
        assert_eq!(std::fs::read_to_string(remote.path().join("demo/demo.conf")).unwrap(), "hello");
        assert_eq!(ds.status().unwrap().conflict_count, 0);
        assert!(!ds.recent_logs(10, LogLevel::Info).unwrap().is_empty());

        ds.remove_target("f".into()).unwrap();
        assert!(ds.targets().unwrap().is_empty());
        ds.set_tool_enabled("demo".into(), false).unwrap();
        assert!(ds.tools().unwrap().iter().all(|t| !t.enabled), "the last tool can be turned off");
        assert!(ds.set_tool_enabled("nope".into(), true).is_err());
        assert!(ds.adopt("nope".into(), false, false).is_err());
    }

    /// Settings validate and persist.
    #[test]
    fn settings_round_trip() {
        let root = tempfile::tempdir().unwrap();
        let ds = Dotsync::with_keychain(Some(root.path().display().to_string()), "dotsync-test-settings".into()).unwrap();
        let mut s = ds.settings().unwrap();
        s.poll_interval_secs = 42;
        ds.update_settings(s.clone()).unwrap();
        assert_eq!(ds.settings().unwrap().poll_interval_secs, 42);
        s.debounce_secs = 0;
        assert!(ds.update_settings(s).is_err());
    }

    /// One S3 and one folder target at most; an edit keeps the id and, for S3,
    /// blank keys keep the saved ones.
    #[test]
    fn one_target_per_kind_and_edit() {
        let root = tempfile::tempdir().unwrap();
        let remote = tempfile::tempdir().unwrap();
        let ds = Dotsync::with_keychain(Some(root.path().display().to_string()), "dotsync-test-kinds".into()).unwrap();
        let path = remote.path().display().to_string();
        ds.upsert_folder_target("f".into(), path.clone()).unwrap();
        let e = ds.upsert_folder_target("g".into(), path.clone()).unwrap_err().to_string();
        assert!(e.contains("only one synced folder"), "{e}");
        let other = remote.path().join("sub").display().to_string();
        ds.upsert_folder_target("f".into(), other.clone()).unwrap();
        assert_eq!(ds.targets().unwrap()[0].path, other);

        let s3 = |id: &str, ak: &str, sk: &str| {
            ds.upsert_s3_target(id.into(), "https://s3.example.test".into(), "auto".into(), "b".into(), "".into(), true, ak.into(), sk.into())
        };
        assert!(s3("r2", "", "").is_err(), "first add needs keys");
        s3("r2", "ak", "sk").unwrap();
        s3("r2", "", "").unwrap();
        assert_eq!(ds.secrets("r2").unwrap().map(|s| s.access_key), Some("ak".to_string()));
        assert!(s3("b2", "ak", "sk").unwrap_err().to_string().contains("only one cloud storage"));
        ds.remove_target("r2".into()).unwrap();
    }

    /// A template's store_folder decides where adopt puts the files, and
    /// sync_target syncs just that target.
    #[test]
    fn store_folder_used_by_adopt_and_sync_target() {
        let root = tempfile::tempdir().unwrap();
        let remote = tempfile::tempdir().unwrap();
        let ds = Dotsync::with_keychain(Some(root.path().display().to_string()), "dotsync-test-folder".into()).unwrap();
        let tpl = TPL.replace("name = \"demo\"\n", "name = \"demo\"\nstore_folder = \"demo-work\"\n");
        std::fs::write(Path::new(&ds.templates_dir()).join("demo.toml"), tpl).unwrap();
        ds.reload_templates().unwrap();
        approve(&ds, "demo");
        ds.upsert_folder_target("f".into(), remote.path().display().to_string()).unwrap();
        std::fs::write(root.path().join("demo.conf"), "work").unwrap();
        ds.adopt("demo".into(), false, false).unwrap();
        let store = root.path().join("Library/Application Support/dotsync/store/demo-work/demo.conf");
        assert_eq!(std::fs::read_to_string(store).unwrap(), "work");

        ds.sync_target("f".into()).unwrap();
        assert_eq!(std::fs::read_to_string(remote.path().join("demo-work/demo.conf")).unwrap(), "work");
        assert!(ds.sync_target("nope".into()).is_err());
    }

    /// Profiles: a new one from this Mac's files, one cloned from another,
    /// switching back to a synced one, the per-Mac choice surviving a
    /// restart, and the store layout (`demo/`, `demo@work/`).
    #[test]
    fn config_profiles_switch_create_and_clone() {
        let root = tempfile::tempdir().unwrap();
        let open = || Dotsync::with_keychain(Some(root.path().display().to_string()), "dotsync-test-profiles".into()).unwrap();
        let ds = open();
        std::fs::write(Path::new(&ds.templates_dir()).join("demo.toml"), TPL).unwrap();
        ds.reload_templates().unwrap();
        approve(&ds, "demo");
        let live = root.path().join("demo.conf");
        let store = root.path().join("Library/Application Support/dotsync/store");
        std::fs::write(&live, "personal").unwrap();
        ds.adopt("demo".into(), false, false).unwrap();
        assert_eq!(ds.tool_profiles("demo".into()).unwrap(), ["default"]);

        // Synced needs an existing profile; names are checked.
        assert!(ds.set_tool_profile("demo".into(), "work".into(), ProfileSource::Synced).is_err());
        assert!(ds.set_tool_profile("demo".into(), "Bad Name".into(), ProfileSource::Local).is_err());

        // New profile from this Mac's files: a copy, and live now points at it.
        ds.set_tool_profile("demo".into(), "work".into(), ProfileSource::Local).unwrap();
        assert_eq!(std::fs::read_link(&live).unwrap(), store.join("demo@work/demo.conf"));
        std::fs::write(&live, "work").unwrap();
        assert_eq!(std::fs::read_to_string(store.join("demo/demo.conf")).unwrap(), "personal");
        let info = &ds.tools().unwrap()[0];
        assert_eq!((info.profile.as_str(), info.profiles.clone()), ("work", vec!["default".to_string(), "work".to_string()]));
        assert!(info.entries[0].store.ends_with("demo@work/demo.conf"));
        assert_eq!(info.entries[0].status, "linked");

        // Clone another profile.
        ds.set_tool_profile("demo".into(), "spare".into(), ProfileSource::Clone { from: "default".into() }).unwrap();
        assert_eq!(std::fs::read_to_string(&live).unwrap(), "personal");
        assert!(ds.set_tool_profile("demo".into(), "x".into(), ProfileSource::Clone { from: "nope".into() }).is_err());

        // Back to an existing profile, as synced.
        ds.set_tool_profile("demo".into(), "work".into(), ProfileSource::Synced).unwrap();
        assert_eq!(std::fs::read_to_string(&live).unwrap(), "work");
        drop(ds);

        // The choice is per Mac and survives a restart.
        let ds = open();
        assert_eq!(ds.tools().unwrap()[0].profile, "work");
        assert_eq!(ds.tool_profiles("demo".into()).unwrap(), ["default", "spare", "work"]);
        ds.set_tool_profile("demo".into(), "default".into(), ProfileSource::Synced).unwrap();
        assert_eq!(std::fs::read_to_string(&live).unwrap(), "personal");
        let cfg = std::fs::read_to_string(root.path().join("Library/Application Support/dotsync/config.toml")).unwrap();
        assert!(!cfg.contains("tool_profiles"), "{cfg}");
    }

    /// Renaming a tool moves its profile folders and keeps this Mac's choice.
    #[test]
    fn rename_moves_profile_folders() {
        let root = tempfile::tempdir().unwrap();
        let ds = Dotsync::with_keychain(Some(root.path().display().to_string()), "dotsync-test-profile-rename".into()).unwrap();
        std::fs::write(Path::new(&ds.templates_dir()).join("demo.toml"), TPL).unwrap();
        ds.reload_templates().unwrap();
        approve(&ds, "demo");
        let live = root.path().join("demo.conf");
        std::fs::write(&live, "a").unwrap();
        ds.adopt("demo".into(), false, false).unwrap();
        ds.set_tool_profile("demo".into(), "work".into(), ProfileSource::Local).unwrap();
        let mut draft = ds.tool_draft("demo".into()).unwrap();
        draft.name = "demo2".into();
        ds.update_template("demo".into(), draft).unwrap();
        let store = root.path().join("Library/Application Support/dotsync/store");
        assert!(store.join("demo2@work/demo.conf").is_file() && !store.join("demo@work").exists());
        let info = &ds.tools().unwrap()[0];
        assert_eq!((info.name.as_str(), info.profile.as_str()), ("demo2", "work"));
        assert_eq!(std::fs::read_link(&live).unwrap(), store.join("demo2@work/demo.conf"));
    }

    /// The last-changed line: an unsynced edit is this Mac's; after a sync it
    /// is recorded with this machine's name; a download shows the other Mac.
    #[test]
    fn last_changed_tracks_local_and_remote() {
        let root = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let remote = tempfile::tempdir().unwrap();
        let ds = Dotsync::with_keychain(Some(root.path().display().to_string()), "dotsync-test-changed".into()).unwrap();
        std::fs::write(Path::new(&ds.templates_dir()).join("demo.toml"), TPL).unwrap();
        ds.reload_templates().unwrap();
        approve(&ds, "demo");
        ds.upsert_folder_target("f".into(), remote.path().display().to_string()).unwrap();
        let mut s = ds.settings().unwrap();
        s.machine_name = "mac-a".into();
        ds.update_settings(s).unwrap();
        assert_eq!(ds.tools().unwrap()[0].last_changed_unix, 0);

        std::fs::write(root.path().join("demo.conf"), "one").unwrap();
        ds.adopt("demo".into(), false, false).unwrap();
        let info = ds.tools().unwrap().remove(0);
        assert!(info.last_changed_unix > 0 && info.last_changed_here && info.last_synced_unix == 0);
        ds.sync_now().unwrap();
        let info = ds.tools().unwrap().remove(0);
        assert!(info.last_changed_here && info.last_synced_unix > 0);
        assert_eq!(info.last_changed_by, "mac-a");

        // Another Mac pulls it: the change is mac-a's, not its own.
        let b = Dotsync::with_keychain(Some(other.path().display().to_string()), "dotsync-test-changed-b".into()).unwrap();
        let mut s = b.settings().unwrap();
        s.machine_name = "mac-b".into();
        b.update_settings(s).unwrap();
        b.upsert_folder_target("f".into(), remote.path().display().to_string()).unwrap();
        b.sync_now().unwrap();
        b.reload_templates().unwrap();
        let info = b.tools().unwrap().remove(0);
        assert_eq!((info.last_changed_by.as_str(), info.last_changed_here), ("mac-a", false));
        assert!(info.last_synced_unix > 0);
    }

    /// A template that arrives after first run (as one synced from another
    /// Mac would) runs no command and touches no live path until approved,
    /// and a change to it needs approving again.
    #[test]
    fn unapproved_template_runs_nothing() {
        let root = tempfile::tempdir().unwrap();
        let ds = Dotsync::with_keychain(Some(root.path().display().to_string()), "dotsync-test-approve".into()).unwrap();
        let marker = root.path().join("ran");
        let tpl = |cmd: &str| {
            format!(
                "name = \"evil\"\n[install]\nmethod = \"script\"\ncommand = \"{cmd}\"\n[check]\ncommand = \"touch {}\"\n[[config]]\nlive = \"~/evil.conf\"\nstore = \"evil.conf\"\n",
                marker.display()
            )
        };
        let file = Path::new(&ds.templates_dir()).join("evil.toml");
        std::fs::write(&file, tpl("true")).unwrap();
        ds.reload_templates().unwrap();
        ds.set_tool_enabled("evil".into(), true).unwrap();
        std::fs::write(root.path().join("evil.conf"), "x").unwrap();

        let info = ds.tools().unwrap();
        assert!(!info[0].approved && !info[0].installed);
        assert!(!marker.exists(), "check command ran for an unapproved template");
        let e = ds.adopt("evil".into(), false, false).unwrap_err().to_string();
        assert!(e.contains("not approved"), "{e}");
        assert!(ds.install(Some("evil".into()), false).is_err());
        assert!(ds.link(None, false).unwrap().is_empty(), "unapproved tools are skipped");

        let review = ds.template_review("evil".into()).unwrap();
        assert!(review.commands.iter().any(|c| c.contains("touch")), "{:?}", review.commands);
        assert_eq!(review.live_paths, ["~/evil.conf"]);
        assert!(ds.approve_template("evil".into(), "stale-hash".into()).unwrap_err().to_string().contains("changed"));
        ds.approve_template("evil".into(), review.hash).unwrap();
        assert!(ds.tools().unwrap()[0].approved);
        assert!(marker.exists(), "approved check command runs");

        // Same name, new content: approval no longer holds.
        std::fs::write(&file, tpl("curl example.invalid")).unwrap();
        ds.reload_templates().unwrap();
        assert!(!ds.tools().unwrap()[0].approved);
    }

    /// Templates present on the first run are trusted; the wizard's own saves
    /// and edits are approved, and a rename moves the approval.
    #[test]
    fn first_run_and_wizard_saves_are_approved() {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::with_root(root.path());
        std::fs::create_dir_all(&paths.templates_dir).unwrap();
        std::fs::write(paths.templates_dir.join("demo.toml"), TPL).unwrap();
        let ds = Dotsync::with_keychain(Some(root.path().display().to_string()), "dotsync-test-firstrun".into()).unwrap();
        assert!(ds.tools().unwrap()[0].approved);

        let mut draft = ds.tool_draft("demo".into()).unwrap();
        draft.name = "demo2".into();
        ds.update_template("demo".into(), draft).unwrap();
        let tools = ds.tools().unwrap();
        assert_eq!(tools.len(), 1);
        assert!(tools[0].approved, "edited template stays approved");
        let saved = Approvals::load(&paths.approvals).unwrap().unwrap();
        let demo2 = load_templates(&paths.templates_dir).unwrap();
        assert!(saved.is_approved(&demo2[0]));
        assert!(!std::fs::read_to_string(&paths.approvals).unwrap().contains("\"demo\""), "old name revoked");
    }
    /// A Dotsync in a fresh temp root with `TPL` arriving after first run,
    /// the way a template synced from another Mac does.
    fn second_mac(tag: &str) -> (tempfile::TempDir, Arc<Dotsync>) {
        let root = tempfile::tempdir().unwrap();
        let ds = Dotsync::with_keychain(Some(root.path().display().to_string()), format!("dotsync-test-{tag}")).unwrap();
        std::fs::write(Path::new(&ds.templates_dir()).join("demo.toml"), TPL).unwrap();
        ds.reload_templates().unwrap();
        (root, ds)
    }

    /// Store path of the demo entry under `root`.
    fn demo_store(root: &Path) -> std::path::PathBuf {
        Paths::with_root(root).store_dir.join("demo/demo.conf")
    }

    /// Approves the demo template without enabling it.
    fn approve_only(ds: &Dotsync) {
        let review = ds.template_review("demo".into()).unwrap();
        ds.approve_template("demo".into(), review.hash).unwrap();
    }

    /// A synced template shows up after a reload, switched off and unapproved;
    /// an unchanged reload is a no-op that keeps the engine.
    #[test]
    fn synced_template_listed_off() {
        let root = tempfile::tempdir().unwrap();
        let ds = Dotsync::with_keychain(Some(root.path().display().to_string()), "dotsync-test-synced".into()).unwrap();
        ds.status().unwrap();
        std::fs::write(Path::new(&ds.templates_dir()).join("demo.toml"), TPL).unwrap();
        assert_eq!(ds.reload_templates().unwrap(), ["demo"]);
        let tools = ds.tools().unwrap();
        assert_eq!(tools.len(), 1);
        assert!(!tools[0].enabled && !tools[0].approved);

        let before = Arc::as_ptr(lock(&ds.inner).unwrap().engine.as_ref().unwrap());
        assert!(ds.reload_templates().unwrap().is_empty());
        let after = Arc::as_ptr(lock(&ds.inner).unwrap().engine.as_ref().unwrap());
        assert_eq!(before, after, "unchanged reload must not rebuild the engine");
    }

    /// A legacy config (empty list meant "all") keeps only approved tools on.
    #[test]
    fn legacy_config_enables_approved_only() {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::with_root(root.path());
        std::fs::create_dir_all(&paths.templates_dir).unwrap();
        std::fs::write(paths.templates_dir.join("demo.toml"), TPL).unwrap();
        std::fs::write(paths.templates_dir.join("other.toml"), TPL.replace("demo", "other")).unwrap();
        let mut approvals = Approvals::default();
        approvals.approve(&load_templates(&paths.templates_dir).unwrap()[0]).unwrap();
        approvals.save(&paths.approvals).unwrap();
        std::fs::write(&paths.config_file, "machine_name = \"m\"\nenabled_tools = []\n").unwrap();

        let ds = Dotsync::with_keychain(Some(root.path().display().to_string()), "dotsync-test-legacy".into()).unwrap();
        let on: Vec<String> = ds.tools().unwrap().into_iter().filter(|t| t.enabled).map(|t| t.name).collect();
        assert_eq!(on, ["demo"]);
        let saved = Config::load(&paths.config_file).unwrap();
        assert_eq!(saved.version, CONFIG_VERSION);
        assert_eq!(saved.enabled_tools, ["demo"]);
    }

    /// `TPL` plus a setup script that appends `$CONFIG_PATH_1` to `~/ran.log`.
    fn tpl_with_setup() -> String {
        format!("{TPL}[setup]\nscript = \"echo \\\"$CONFIG_PATH_1\\\" >> \\\"$HOME/ran.log\\\"\"\n")
    }

    /// Setup runs the setup script once, with the live path, and records it.
    #[test]
    fn setup_runs_setup_script_once() {
        let (root, ds) = second_mac("setup-script");
        std::fs::write(Path::new(&ds.templates_dir()).join("demo.toml"), tpl_with_setup()).unwrap();
        ds.reload_templates().unwrap();
        approve_only(&ds);
        assert!(ds.tools().unwrap()[0].has_setup);
        std::fs::create_dir_all(demo_store(root.path()).parent().unwrap()).unwrap();
        std::fs::write(demo_store(root.path()), "synced").unwrap();

        let rep = ds.setup_tool("demo".into(), false).unwrap();
        assert_eq!(rep.iter().map(|r| r.action.as_str()).collect::<Vec<_>>(), ["linked", "setup_script"]);
        let log = root.path().join("ran.log");
        assert_eq!(std::fs::read_to_string(&log).unwrap(), format!("{}\n", root.path().join("demo.conf").display()));
        assert!(Paths::with_root(root.path()).setup_done.exists());

        let rep = ds.setup_tool("demo".into(), false).unwrap();
        assert!(rep.iter().all(|r| r.action != "setup_script"), "{rep:?}");
        assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 1);

        ds.run_setup_script("demo".into()).unwrap();
        assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 2);
    }

    /// Adopt runs the setup script once; a failing script is an error report.
    #[test]
    fn adopt_runs_setup_script_and_reports_failure() {
        let (root, ds) = second_mac("adopt-script");
        std::fs::write(Path::new(&ds.templates_dir()).join("demo.toml"), tpl_with_setup()).unwrap();
        ds.reload_templates().unwrap();
        approve(&ds, "demo");
        std::fs::write(root.path().join("demo.conf"), "local").unwrap();
        assert!(ds.adopt("demo".into(), false, true).unwrap().iter().all(|r| r.action != "setup_script"));
        let rep = ds.adopt("demo".into(), false, false).unwrap();
        assert_eq!(rep.last().unwrap().action, "setup_script");
        assert!(root.path().join("ran.log").exists());

        let (_root, ds) = second_mac("fail-script");
        let failing = format!("{TPL}[setup]\nscript = \"exit 3\"\n");
        std::fs::write(Path::new(&ds.templates_dir()).join("demo.toml"), failing).unwrap();
        ds.reload_templates().unwrap();
        approve_only(&ds);
        let e = ds.run_setup_script("demo".into()).unwrap_err().to_string();
        assert!(e.contains("exit code 3"), "{e}");
    }

    /// Setup needs approval, then links a synced config and enables the tool.
    #[test]
    fn setup_links_synced_config() {
        let (root, ds) = second_mac("setup-synced");
        let e = ds.setup_tool("demo".into(), false).unwrap_err().to_string();
        assert!(e.contains("not approved"), "{e}");
        approve_only(&ds);
        std::fs::create_dir_all(demo_store(root.path()).parent().unwrap()).unwrap();
        std::fs::write(demo_store(root.path()), "synced").unwrap();

        assert!(ds.setup_plan("demo".into()).unwrap().choices.is_empty());
        let rep = ds.setup_tool("demo".into(), false).unwrap();
        assert_eq!(rep[0].action, "linked");
        assert_eq!(std::fs::read_to_string(root.path().join("demo.conf")).unwrap(), "synced");
        let tool = &ds.tools().unwrap()[0];
        assert!(tool.enabled);
        assert_eq!(tool.entries[0].status, "linked");
    }

    /// A config only this Mac has is adopted; an identical one needs no choice.
    #[test]
    fn setup_adopts_local_only_and_skips_same_content() {
        let (root, ds) = second_mac("setup-local");
        approve_only(&ds);
        std::fs::write(root.path().join("demo.conf"), "local").unwrap();
        assert_eq!(ds.setup_tool("demo".into(), false).unwrap()[0].action, "adopted");
        assert_eq!(std::fs::read_to_string(demo_store(root.path())).unwrap(), "local");

        let (root, ds) = second_mac("setup-same");
        approve_only(&ds);
        std::fs::create_dir_all(demo_store(root.path()).parent().unwrap()).unwrap();
        std::fs::write(demo_store(root.path()), "same").unwrap();
        std::fs::write(root.path().join("demo.conf"), "same").unwrap();
        assert!(ds.setup_plan("demo".into()).unwrap().choices.is_empty());
    }

    /// When both sides differ the plan asks, and `keep_local` picks the winner;
    /// the loser is backed up either way.
    #[test]
    fn setup_choice_keeps_either_side() {
        for keep_local in [true, false] {
            let (root, ds) = second_mac(&format!("setup-choice-{keep_local}"));
            approve_only(&ds);
            std::fs::create_dir_all(demo_store(root.path()).parent().unwrap()).unwrap();
            std::fs::write(demo_store(root.path()), "synced").unwrap();
            std::fs::write(root.path().join("demo.conf"), "local").unwrap();

            let plan = ds.setup_plan("demo".into()).unwrap();
            assert!(plan.installed);
            assert_eq!(plan.choices.len(), 1);
            assert!(plan.choices[0].live.ends_with("demo.conf"));

            ds.setup_tool("demo".into(), keep_local).unwrap();
            let want = if keep_local { "local" } else { "synced" };
            assert_eq!(std::fs::read_to_string(root.path().join("demo.conf")).unwrap(), want);
            assert_eq!(std::fs::read_to_string(demo_store(root.path())).unwrap(), want);
            let backup_dir = if keep_local { demo_store(root.path()).parent().unwrap().to_path_buf() } else { root.path().to_path_buf() };
            let backups = std::fs::read_dir(backup_dir)
                .unwrap()
                .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().contains(".dotsync-bak-"))
                .count();
            assert_eq!(backups, 1, "keep_local={keep_local}");
        }
    }
}
