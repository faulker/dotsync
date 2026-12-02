//! Local store scanning, hashing, ignore rules and atomic writes.

use crate::{Error, Result};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Infix of temp files written by [`write_atomic`].
pub const TMP_INFIX: &str = ".dotsync-tmp";

/// A file found in the local store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalFile {
    /// SHA-256 of the content, lowercase hex.
    pub hash: String,
    /// Size in bytes.
    pub size: u64,
    /// Modification time, Unix seconds.
    pub modified_unix: i64,
}

/// Wraps an I/O error with its path.
fn io_err(path: &Path, source: std::io::Error) -> Error {
    Error::Io { path: path.to_path_buf(), source }
}

/// True for file names that never sync: Finder metadata, link-engine
/// backups, our own temp files and common editor swap/backup files.
pub fn is_ignored_name(name: &str) -> bool {
    name == ".DS_Store"
        || name.contains(".dotsync-bak-")
        || name.contains(TMP_INFIX)
        || name.ends_with(".swp")
        || name.ends_with(".swx")
        || name.ends_with('~')
        || name.starts_with(".#")
}

/// True for keys reserved for dotsync metadata on the target (the manifest).
pub fn is_reserved_key(key: &str) -> bool {
    key == ".dotsync" || key.starts_with(".dotsync/")
}

/// True when every segment of `key` passes the ignore rules and the key is
/// not reserved. Used to filter both local and remote keys.
pub fn is_syncable_key(key: &str) -> bool {
    !is_reserved_key(key) && key.split('/').all(|seg| !is_ignored_name(seg))
}

/// SHA-256 of `bytes` as lowercase hex.
pub fn hash_bytes(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest.iter() {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Hashes a file; `None` if it does not exist.
pub fn hash_file(path: &Path) -> Result<Option<String>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(hash_bytes(&bytes))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_err(path, e)),
    }
}

/// Maps a forward-slash key to a path under `store`.
pub fn key_to_path(store: &Path, key: &str) -> PathBuf {
    key.split('/').fold(store.to_path_buf(), |p, seg| p.join(seg))
}

/// Walks `store` and returns every syncable regular file keyed by its
/// forward-slash relative path. Symlinks are skipped. A missing store is
/// treated as empty.
pub fn scan_store(store: &Path) -> Result<BTreeMap<String, LocalFile>> {
    let mut out = BTreeMap::new();
    if !store.exists() {
        return Ok(out);
    }
    walk(store, "", &mut out)?;
    Ok(out)
}

/// Recursive helper for [`scan_store`]; `prefix` is the key of `dir`.
fn walk(dir: &Path, prefix: &str, out: &mut BTreeMap<String, LocalFile>) -> Result<()> {
    for entry in fs::read_dir(dir).map_err(|e| io_err(dir, e))? {
        let entry = entry.map_err(|e| io_err(dir, e))?;
        let path = entry.path();
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            // Non-UTF-8 names cannot be expressed as keys.
            continue;
        };
        let key = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
        if is_ignored_name(&name) || is_reserved_key(&key) {
            continue;
        }
        let ft = entry.file_type().map_err(|e| io_err(&path, e))?;
        if ft.is_dir() {
            walk(&path, &key, out)?;
        } else if ft.is_file() {
            let bytes = match fs::read(&path) {
                Ok(b) => b,
                // Deleted between listing and reading.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(io_err(&path, e)),
            };
            let modified_unix = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            out.insert(key, LocalFile { hash: hash_bytes(&bytes), size: bytes.len() as u64, modified_unix });
        }
    }
    Ok(())
}

/// Writes `bytes` to `path` atomically (temp file in the same directory,
/// then rename), creating parent directories.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().ok_or_else(|| Error::Sync(format!("no parent directory for {}", path.display())))?;
    fs::create_dir_all(parent).map_err(|e| io_err(parent, e))?;
    let mut tmp_name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    tmp_name.push(format!("{TMP_INFIX}-{}", std::process::id()));
    let tmp = path.with_file_name(tmp_name);
    fs::write(&tmp, bytes).map_err(|e| io_err(&tmp, e))?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        io_err(path, e)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The scan finds nested files with forward-slash keys and skips ignored names.
    #[test]
    fn scan_skips_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let s = dir.path();
        write_atomic(&s.join("zed").join("settings.json"), b"{}").unwrap();
        write_atomic(&s.join("_templates").join("zed.toml"), b"x").unwrap();
        write_atomic(&s.join(".DS_Store"), b"x").unwrap();
        write_atomic(&s.join("zsh.zshrc.dotsync-bak-123"), b"x").unwrap();
        write_atomic(&s.join("a.dotsync-tmp-1"), b"x").unwrap();
        write_atomic(&s.join(".dotsync").join("manifest.json"), b"x").unwrap();
        write_atomic(&s.join("x.swp"), b"x").unwrap();
        let found = scan_store(s).unwrap();
        let keys: Vec<_> = found.keys().cloned().collect();
        assert_eq!(keys, ["_templates/zed.toml", "zed/settings.json"]);
        assert_eq!(found["zed/settings.json"].hash, hash_bytes(b"{}"));
        assert_eq!(found["zed/settings.json"].size, 2);
        assert!(scan_store(&s.join("missing")).unwrap().is_empty());
    }

    /// Known SHA-256 vector.
    #[test]
    fn sha256_hex() {
        assert_eq!(hash_bytes(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    /// Key filtering mirrors the scan rules.
    #[test]
    fn syncable_keys() {
        assert!(is_syncable_key("zed/settings.json"));
        assert!(!is_syncable_key(".dotsync/manifest.json"));
        assert!(!is_syncable_key("zed/.DS_Store"));
        assert!(!is_syncable_key("a.dotsync-bak-1/x"));
    }
}
