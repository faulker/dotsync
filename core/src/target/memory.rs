//! In-memory target for tests (sync engine, CLI e2e). Clones share storage.

use super::{validate_key, RemoteObject, Target};
use crate::{Error, Result};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// A target backed by a shared `BTreeMap`; cloning shares the same storage,
/// which lets tests simulate several machines against one remote.
#[derive(Clone)]
pub struct MemoryTarget {
    id: String,
    objects: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
}

impl MemoryTarget {
    /// An empty in-memory target.
    pub fn new(id: &str) -> Self {
        MemoryTarget { id: id.to_string(), objects: Arc::new(Mutex::new(BTreeMap::new())) }
    }

    /// Locks the map, turning a poisoned lock into an error.
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, BTreeMap<String, Vec<u8>>>> {
        self.objects
            .lock()
            .map_err(|_| Error::Target { id: self.id.clone(), message: "memory target lock poisoned".into() })
    }
}

impl Target for MemoryTarget {
    /// The target id.
    fn id(&self) -> &str {
        &self.id
    }

    /// Lists keys starting with `prefix`.
    fn list(&self, prefix: &str) -> Result<Vec<RemoteObject>> {
        Ok(self
            .lock()?
            .iter()
            .filter(|(k, _)| k.starts_with(prefix))
            .map(|(k, v)| RemoteObject { key: k.clone(), size: v.len() as u64 })
            .collect())
    }

    /// Reads a key.
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        validate_key(&self.id, key)?;
        Ok(self.lock()?.get(key).cloned())
    }

    /// Stores bytes at a key.
    fn put(&self, key: &str, bytes: &[u8]) -> Result<()> {
        validate_key(&self.id, key)?;
        self.lock()?.insert(key.to_string(), bytes.to_vec());
        Ok(())
    }

    /// Removes a key if present.
    fn delete(&self, key: &str) -> Result<()> {
        validate_key(&self.id, key)?;
        self.lock()?.remove(key);
        Ok(())
    }

    /// Always reachable.
    fn test_connection(&self) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Memory target passes the shared suite.
    #[test]
    fn conformance() {
        super::super::suite::run(&MemoryTarget::new("mem"));
    }

    /// Clones see each other's writes.
    #[test]
    fn clones_share_storage() {
        let a = MemoryTarget::new("m");
        let b = a.clone();
        a.put("x", b"1").unwrap();
        assert_eq!(b.get("x").unwrap().as_deref(), Some(&b"1"[..]));
    }
}
