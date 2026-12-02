//! Sync targets: where the store is mirrored to. Every target (S3, folder,
//! in-memory test double) implements the same blocking [`Target`] trait.

pub mod folder;
pub mod memory;
pub mod s3;

use crate::{config::TargetConfig, Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub use folder::FolderTarget;
pub use memory::MemoryTarget;
pub use s3::S3Target;

/// Key under which the manifest is stored on every target.
pub const MANIFEST_KEY: &str = ".dotsync/manifest.json";

/// An object on a target: forward-slash relative key plus size in bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteObject {
    /// Relative key, e.g. `zed/settings.json`.
    pub key: String,
    /// Size in bytes.
    pub size: u64,
}

/// One file's record in the manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestEntry {
    /// SHA-256 of the content, lowercase hex.
    pub hash: String,
    /// Size in bytes.
    pub size: u64,
    /// Modification time, seconds since the Unix epoch.
    pub modified_unix: i64,
    /// Machine that last wrote this entry.
    pub machine: String,
    /// True when the file was deleted (tombstone).
    #[serde(default)]
    pub deleted: bool,
}

/// The remote index of every synced file, stored at [`MANIFEST_KEY`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// Manifest format version.
    pub version: u32,
    /// Machine that last wrote the manifest.
    pub updated_by: String,
    /// Relative path to entry.
    pub entries: BTreeMap<String, ManifestEntry>,
}

impl Manifest {
    /// Current manifest format version.
    pub const VERSION: u32 = 1;

    /// An empty manifest written by `machine`.
    pub fn new(machine: &str) -> Self {
        Manifest { version: Self::VERSION, updated_by: machine.to_string(), entries: BTreeMap::new() }
    }
}

/// Credentials for an S3 target, read from the Keychain by the caller.
#[derive(Clone)]
pub struct S3Secrets {
    /// Access key id.
    pub access_key: String,
    /// Secret access key.
    pub secret_key: String,
}

/// A place the store can be synced to. Keys are forward-slash relative paths.
pub trait Target: Send + Sync {
    /// The target id from the config.
    fn id(&self) -> &str;
    /// Lists every object whose key starts with `prefix` (empty = all).
    fn list(&self, prefix: &str) -> Result<Vec<RemoteObject>>;
    /// Reads an object; `None` when it does not exist.
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>>;
    /// Writes (or replaces) an object.
    fn put(&self, key: &str, bytes: &[u8]) -> Result<()>;
    /// Deletes an object; deleting a missing key is not an error.
    fn delete(&self, key: &str) -> Result<()>;
    /// Checks the target is reachable and usable, with a clear error if not.
    fn test_connection(&self) -> Result<()>;

    /// Reads the manifest; `None` when the target has none yet.
    fn read_manifest(&self) -> Result<Option<Manifest>> {
        match self.get(MANIFEST_KEY)? {
            None => Ok(None),
            Some(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|e| Error::Target { id: self.id().to_string(), message: format!("corrupt manifest: {e}") }),
        }
    }

    /// Writes the manifest.
    fn write_manifest(&self, manifest: &Manifest) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(manifest)
            .map_err(|e| Error::Target { id: self.id().to_string(), message: format!("cannot serialize manifest: {e}") })?;
        self.put(MANIFEST_KEY, &bytes)
    }
}

/// Rejects keys that are empty, absolute, contain `..`/empty segments,
/// backslashes or NUL bytes. `id` is only used in the error message.
pub fn validate_key(id: &str, key: &str) -> Result<()> {
    let bad = key.is_empty()
        || key.starts_with('/')
        || key.contains('\\')
        || key.contains('\0')
        || key.split('/').any(|seg| seg.is_empty() || seg == "..");
    if bad {
        return Err(Error::Target { id: id.to_string(), message: format!("invalid key {key:?}") });
    }
    Ok(())
}

/// Builds a target from its config. `secrets` is required for S3 and
/// ignored for folders.
pub fn from_config(cfg: &TargetConfig, secrets: Option<&S3Secrets>) -> Result<Box<dyn Target>> {
    match cfg {
        TargetConfig::Folder { id, path } => {
            Ok(Box::new(FolderTarget::new(id, crate::expand_tilde(path)?)))
        }
        TargetConfig::S3 { id, endpoint, region, bucket, prefix, path_style } => {
            let secrets = secrets.ok_or_else(|| Error::Target {
                id: id.clone(),
                message: "no S3 credentials; save the access key and secret first".into(),
            })?;
            Ok(Box::new(S3Target::new(id, endpoint, region, bucket, prefix, *path_style, secrets)?))
        }
    }
}

#[cfg(test)]
pub(crate) mod suite {
    use super::*;

    /// Shared conformance suite run against every non-network target.
    pub fn run(t: &dyn Target) {
        assert_eq!(t.get("a.txt").unwrap(), None);
        t.put("a.txt", b"one").unwrap();
        t.put("zed/nested/deep/settings.json", b"{}").unwrap();
        t.put("zed/keymap.json", b"[]").unwrap();
        assert_eq!(t.get("a.txt").unwrap().as_deref(), Some(&b"one"[..]));
        t.put("a.txt", b"two!").unwrap();
        assert_eq!(t.get("a.txt").unwrap().as_deref(), Some(&b"two!"[..]));

        let all: Vec<_> = t.list("").unwrap().into_iter().map(|o| (o.key, o.size)).collect();
        assert!(all.contains(&("a.txt".to_string(), 4)));
        assert!(all.contains(&("zed/nested/deep/settings.json".to_string(), 2)));
        let zed: Vec<_> = t.list("zed/").unwrap().into_iter().map(|o| o.key).collect();
        assert_eq!(zed.len(), 2, "{zed:?}");
        assert!(zed.iter().all(|k| k.starts_with("zed/")));

        t.delete("a.txt").unwrap();
        assert_eq!(t.get("a.txt").unwrap(), None);
        t.delete("a.txt").unwrap();

        for bad in ["../x", "/abs", "a/../b", "", "a//b", "a\\b"] {
            assert!(t.put(bad, b"x").is_err(), "put {bad:?}");
            assert!(t.get(bad).is_err(), "get {bad:?}");
            assert!(t.delete(bad).is_err(), "delete {bad:?}");
        }

        assert_eq!(t.read_manifest().unwrap(), None);
        let mut m = Manifest::new("mac-a");
        m.entries.insert(
            "zed/keymap.json".into(),
            ManifestEntry { hash: "ab".repeat(32), size: 2, modified_unix: 1700000000, machine: "mac-a".into(), deleted: false },
        );
        t.write_manifest(&m).unwrap();
        assert_eq!(t.read_manifest().unwrap(), Some(m));
        t.test_connection().unwrap();
    }
}
