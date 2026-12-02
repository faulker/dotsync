//! Folder target: a plain directory, e.g. a cloud-drive mount.

use super::{validate_key, RemoteObject, Target};
use crate::{Error, Result};
use std::path::{Path, PathBuf};

/// Suffix of in-flight temp files; hidden from `list`.
const TMP_SUFFIX: &str = ".dotsync-tmp";

/// A target rooted at a directory.
pub struct FolderTarget {
    id: String,
    root: PathBuf,
}

impl FolderTarget {
    /// A target rooted at `root` (created lazily on first put).
    pub fn new(id: &str, root: PathBuf) -> Self {
        FolderTarget { id: id.to_string(), root }
    }

    /// Wraps an I/O error with its path.
    fn io(path: &Path, source: std::io::Error) -> Error {
        Error::Io { path: path.to_path_buf(), source }
    }

    /// Recursively collects files under `dir` as relative keys.
    fn walk(&self, dir: &Path, out: &mut Vec<RemoteObject>) -> Result<()> {
        let entries = match std::fs::read_dir(dir) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(Self::io(dir, e)),
        };
        for entry in entries {
            let entry = entry.map_err(|e| Self::io(dir, e))?;
            let path = entry.path();
            let meta = entry.metadata().map_err(|e| Self::io(&path, e))?;
            if meta.is_dir() {
                self.walk(&path, out)?;
            } else if !entry.file_name().to_string_lossy().ends_with(TMP_SUFFIX) {
                if let Ok(rel) = path.strip_prefix(&self.root) {
                    let key = rel.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/");
                    out.push(RemoteObject { key, size: meta.len() });
                }
            }
        }
        Ok(())
    }
}

impl Target for FolderTarget {
    /// The target id.
    fn id(&self) -> &str {
        &self.id
    }

    /// Lists files under the root whose key starts with `prefix`.
    fn list(&self, prefix: &str) -> Result<Vec<RemoteObject>> {
        let mut out = Vec::new();
        self.walk(&self.root, &mut out)?;
        out.retain(|o| o.key.starts_with(prefix));
        out.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(out)
    }

    /// Reads a file; missing is `None`.
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        validate_key(&self.id, key)?;
        let path = self.root.join(key);
        match std::fs::read(&path) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(Self::io(&path, e)),
        }
    }

    /// Writes atomically: temp file in the same directory, then rename.
    fn put(&self, key: &str, bytes: &[u8]) -> Result<()> {
        validate_key(&self.id, key)?;
        let path = self.root.join(key);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Self::io(parent, e))?;
        }
        let mut tmp_name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
        tmp_name.push(TMP_SUFFIX);
        let tmp = path.with_file_name(tmp_name);
        std::fs::write(&tmp, bytes).map_err(|e| Self::io(&tmp, e))?;
        std::fs::rename(&tmp, &path).map_err(|e| Self::io(&path, e))
    }

    /// Removes a file; missing is fine.
    fn delete(&self, key: &str) -> Result<()> {
        validate_key(&self.id, key)?;
        let path = self.root.join(key);
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(Self::io(&path, e)),
        }
    }

    /// Checks the root exists as a directory, or can be created.
    fn test_connection(&self) -> Result<()> {
        std::fs::create_dir_all(&self.root).map_err(|e| Self::io(&self.root, e))?;
        if self.root.is_dir() {
            Ok(())
        } else {
            Err(Error::Target { id: self.id.clone(), message: format!("{} is not a directory", self.root.display()) })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Folder target passes the shared suite.
    #[test]
    fn conformance() {
        let dir = tempfile::tempdir().unwrap();
        super::super::suite::run(&FolderTarget::new("f", dir.path().join("root")));
    }

    /// A put leaves no temp files behind.
    #[test]
    fn no_temp_leftovers() {
        let dir = tempfile::tempdir().unwrap();
        let t = FolderTarget::new("f", dir.path().to_path_buf());
        t.put("a/b.txt", b"x").unwrap();
        let names: Vec<_> = std::fs::read_dir(dir.path().join("a")).unwrap().collect();
        assert_eq!(names.len(), 1);
    }
}
