//! Filesystem locations dotsync uses, resolvable from $HOME or a test root.

use crate::{Error, Result};
use std::path::{Path, PathBuf};

/// All directories and files dotsync owns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    /// Home directory used to expand `~` in live paths (the test root in tests).
    pub home: PathBuf,
    /// `<app_support>/dotsync/store`
    pub store_dir: PathBuf,
    /// `<store>/_templates`
    pub templates_dir: PathBuf,
    /// `<app_support>/dotsync/config.toml`
    pub config_file: PathBuf,
    /// `<app_support>/dotsync/state.db`
    pub state_db: PathBuf,
    /// `<app_support>/dotsync/copy-hashes.json` (copy-strategy hashes by live path)
    pub copy_hashes: PathBuf,
    /// `<app_support>/dotsync/approved-templates.json` (this Mac's template
    /// approvals; outside the store, so it never syncs)
    pub approvals: PathBuf,
    /// `<app_support>/dotsync/setup-done.json` (tools whose setup script ran
    /// on this Mac; never synced)
    pub setup_done: PathBuf,
    /// `<app_support>/dotsync/github-releases.json` (installed GitHub release
    /// tag and path by tool; never synced)
    pub github_releases: PathBuf,
    /// `<home>/Library/Logs/dotsync`
    pub log_dir: PathBuf,
    /// Folders scanned for `*.app` bundles (`/Applications` and `~/Applications`,
    /// or `<root>/Applications` under a test root).
    pub app_dirs: Vec<PathBuf>,
}

impl Paths {
    /// Resolves paths from the `HOME` environment variable.
    pub fn from_env() -> Result<Self> {
        let home = std::env::var_os("HOME").ok_or(Error::NoHome)?;
        let mut paths = Self::with_root(Path::new(&home));
        paths.app_dirs.insert(0, PathBuf::from("/Applications"));
        Ok(paths)
    }

    /// Resolves every path under `root`, mirroring a home directory layout.
    /// Used by tests and the CLI `--root` option.
    pub fn with_root(root: &Path) -> Self {
        let base = root.join("Library").join("Application Support").join("dotsync");
        let store_dir = base.join("store");
        Paths {
            home: root.to_path_buf(),
            templates_dir: store_dir.join("_templates"),
            store_dir,
            config_file: base.join("config.toml"),
            state_db: base.join("state.db"),
            copy_hashes: base.join("copy-hashes.json"),
            approvals: base.join("approved-templates.json"),
            setup_done: base.join("setup-done.json"),
            github_releases: base.join("github-releases.json"),
            log_dir: root.join("Library").join("Logs").join("dotsync"),
            app_dirs: vec![root.join("Applications")],
        }
    }
}

/// Expands a leading `~` or `$HOME` in `input` using `home`.
/// Only a bare `~`, `~/...`, `$HOME` or `$HOME/...` prefix is expanded.
pub fn expand_tilde_with(input: &str, home: &Path) -> PathBuf {
    for prefix in ["~", "$HOME"] {
        if let Some(rest) = input.strip_prefix(prefix) {
            if rest.is_empty() {
                return home.to_path_buf();
            }
            if let Some(rel) = rest.strip_prefix('/') {
                return home.join(rel);
            }
        }
    }
    PathBuf::from(input)
}

/// Expands a leading `~` or `$HOME` using the real `HOME` env var.
/// Errors if `HOME` is unset and the input needs expansion.
pub fn expand_tilde(input: &str) -> Result<PathBuf> {
    let needs = input == "~" || input.starts_with("~/") || input == "$HOME" || input.starts_with("$HOME/");
    if !needs {
        return Ok(PathBuf::from(input));
    }
    let home = std::env::var_os("HOME").ok_or(Error::NoHome)?;
    Ok(expand_tilde_with(input, Path::new(&home)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tilde and $HOME prefixes expand; other strings pass through.
    #[test]
    fn tilde_expansion() {
        let home = Path::new("/h");
        assert_eq!(expand_tilde_with("~", home), PathBuf::from("/h"));
        assert_eq!(expand_tilde_with("~/a/b", home), PathBuf::from("/h/a/b"));
        assert_eq!(expand_tilde_with("$HOME/a", home), PathBuf::from("/h/a"));
        assert_eq!(expand_tilde_with("$HOME", home), PathBuf::from("/h"));
        assert_eq!(expand_tilde_with("~user/a", home), PathBuf::from("~user/a"));
        assert_eq!(expand_tilde_with("/abs/~", home), PathBuf::from("/abs/~"));
    }

    /// with_root places everything under the given root.
    #[test]
    fn with_root_layout() {
        let p = Paths::with_root(Path::new("/r"));
        assert_eq!(p.store_dir, PathBuf::from("/r/Library/Application Support/dotsync/store"));
        assert_eq!(p.templates_dir, p.store_dir.join("_templates"));
        assert_eq!(p.config_file, PathBuf::from("/r/Library/Application Support/dotsync/config.toml"));
        assert_eq!(p.state_db, PathBuf::from("/r/Library/Application Support/dotsync/state.db"));
        assert_eq!(p.log_dir, PathBuf::from("/r/Library/Logs/dotsync"));
        assert_eq!(p.home, PathBuf::from("/r"));
        assert_eq!(p.app_dirs, vec![PathBuf::from("/r/Applications")]);
        assert_eq!(p.copy_hashes, PathBuf::from("/r/Library/Application Support/dotsync/copy-hashes.json"));
        assert_eq!(p.approvals, PathBuf::from("/r/Library/Application Support/dotsync/approved-templates.json"));
        assert_eq!(p.setup_done, PathBuf::from("/r/Library/Application Support/dotsync/setup-done.json"));
        assert_eq!(p.github_releases, PathBuf::from("/r/Library/Application Support/dotsync/github-releases.json"));
    }
}
