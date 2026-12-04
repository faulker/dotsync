//! dotsync configuration: machine name, enabled tools, sync timing, targets.

use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// Top-level `config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    /// Format version. 1 (files written before versions existed): an empty
    /// `enabled_tools` means "all". 2 and later: the list is literal.
    #[serde(default = "legacy_version")]
    pub version: u32,
    /// Name of this machine; required.
    pub machine_name: String,
    /// Template names the user has enabled.
    #[serde(default)]
    pub enabled_tools: Vec<String>,
    /// Config profile this Mac uses per tool (tool name to profile name).
    /// Tools not listed use the default profile. Per Mac, never synced.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tool_profiles: BTreeMap<String, String>,
    /// Sync timing.
    #[serde(default)]
    pub sync: SyncConfig,
    /// Where the store is synced to.
    #[serde(default)]
    pub targets: Vec<TargetConfig>,
}

/// The `[sync]` table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncConfig {
    /// Seconds between remote polls.
    #[serde(default = "default_poll")]
    pub poll_interval_secs: u64,
    /// Seconds of quiet after a local change before syncing.
    #[serde(default = "default_debounce")]
    pub debounce_secs: u64,
}

/// Current config format version.
pub const CONFIG_VERSION: u32 = 2;

/// Version assumed for a file with no `version` key.
fn legacy_version() -> u32 {
    1
}

/// Default poll interval.
fn default_poll() -> u64 {
    300
}

/// Default debounce.
fn default_debounce() -> u64 {
    10
}

impl Default for SyncConfig {
    /// Defaults: poll every 300s, debounce 10s.
    fn default() -> Self {
        SyncConfig { poll_interval_secs: default_poll(), debounce_secs: default_debounce() }
    }
}

/// A sync target, tagged by `type` in TOML.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum TargetConfig {
    /// S3-compatible bucket.
    S3 {
        /// Target id.
        id: String,
        /// Endpoint URL.
        endpoint: String,
        /// Region.
        region: String,
        /// Bucket name.
        bucket: String,
        /// Key prefix.
        prefix: String,
        /// Use path-style addressing.
        path_style: bool,
    },
    /// A plain folder (e.g. a cloud-drive mount).
    Folder {
        /// Target id.
        id: String,
        /// Folder path (may start with `~`).
        path: String,
    },
}

impl Config {
    /// A fresh config for first run with the given machine name.
    pub fn new(machine_name: String) -> Self {
        Config {
            version: CONFIG_VERSION,
            machine_name,
            enabled_tools: vec![],
            tool_profiles: BTreeMap::new(),
            sync: SyncConfig::default(),
            targets: vec![],
        }
    }

    /// A fresh config named after this host (read at runtime via `hostname`).
    pub fn default_for_host() -> Result<Self> {
        let out = std::process::Command::new("hostname").output().map_err(|_| Error::HostName)?;
        let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !out.status.success() || name.is_empty() {
            return Err(Error::HostName);
        }
        Ok(Self::new(name))
    }

    /// Parses TOML text. `origin` is only used in error messages. Errors name
    /// the missing key (e.g. "missing field `machine_name`").
    pub fn parse(text: &str, origin: &Path) -> Result<Self> {
        toml::from_str(text).map_err(|e| Error::ConfigInvalid {
            path: origin.to_path_buf(),
            message: e.message().to_string(),
        })
    }

    /// Loads the config at `path`; a missing file is `Error::ConfigNotFound`.
    pub fn load(path: &Path) -> Result<Self> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(Error::ConfigNotFound(path.to_path_buf()))
            }
            Err(source) => return Err(Error::Io { path: path.to_path_buf(), source }),
        };
        Self::parse(&text, path)
    }

    /// Loads the config, or returns a host-named default (not saved) when the
    /// file does not exist. Other errors still propagate.
    pub fn load_or_default(path: &Path) -> Result<Self> {
        match Self::load(path) {
            Err(Error::ConfigNotFound(_)) => Self::default_for_host(),
            other => other,
        }
    }

    /// Writes the config to `path`, creating parent directories.
    pub fn save(&self, path: &Path) -> Result<()> {
        let text = toml::to_string_pretty(self).map_err(|e| Error::Serialize(e.to_string()))?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|source| Error::Io { path: parent.to_path_buf(), source })?;
        }
        std::fs::write(path, text).map_err(|source| Error::Io { path: path.to_path_buf(), source })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A full config survives save then load.
    #[test]
    fn round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/config.toml");
        let mut cfg = Config::new("test-box".into());
        cfg.enabled_tools = vec!["zsh".into()];
        cfg.tool_profiles.insert("zsh".into(), "work".into());
        cfg.targets = vec![
            TargetConfig::S3 {
                id: "b".into(),
                endpoint: "https://s3.example.test".into(),
                region: "r".into(),
                bucket: "bk".into(),
                prefix: "p/".into(),
                path_style: true,
            },
            TargetConfig::Folder { id: "f".into(), path: "~/x".into() },
        ];
        cfg.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), cfg);
    }

    /// Sync defaults apply when the table is absent.
    #[test]
    fn defaults() {
        let cfg = Config::parse("machine_name = \"m\"", Path::new("c.toml")).unwrap();
        assert_eq!(cfg.sync.poll_interval_secs, 300);
        assert_eq!(cfg.sync.debounce_secs, 10);
    }

    /// A file without `version` is a legacy (v1) config; new configs are current.
    #[test]
    fn version_defaults() {
        let cfg = Config::parse("machine_name = \"m\"", Path::new("c.toml")).unwrap();
        assert_eq!(cfg.version, 1);
        assert_eq!(Config::new("m".into()).version, CONFIG_VERSION);
    }

    /// A missing required key is named in the error.
    #[test]
    fn missing_key_named() {
        let err = Config::parse("enabled_tools = []", Path::new("c.toml")).unwrap_err();
        assert!(err.to_string().contains("machine_name"), "{err}");
        let bad = "machine_name=\"m\"\n[[targets]]\ntype=\"folder\"\nid=\"f\"\n";
        let err = Config::parse(bad, Path::new("c.toml")).unwrap_err();
        assert!(err.to_string().contains("path"), "{err}");
    }

    /// A missing file gives a clear not-found error.
    #[test]
    fn missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let err = Config::load(&dir.path().join("nope.toml")).unwrap_err();
        assert!(matches!(err, Error::ConfigNotFound(_)));
        assert!(err.to_string().contains("machine_name"));
    }
}
