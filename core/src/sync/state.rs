//! SQLite state DB: the base (last synced) state per target and path, and
//! the open conflicts.

use super::Conflict;
use crate::{Error, Result};
use rusqlite::{params, Connection, OptionalExtension, Row};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Duration;

/// The state of a path after the last successful sync with a target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseState {
    /// Content hash at the last sync (the last known hash for deletes).
    pub hash: String,
    /// True when the last sync left the file deleted on both sides.
    pub deleted: bool,
}

/// Schema; idempotent.
const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS base (
    target_id TEXT NOT NULL,
    path TEXT NOT NULL,
    base_hash TEXT NOT NULL,
    base_deleted INTEGER NOT NULL,
    synced_at INTEGER NOT NULL,
    PRIMARY KEY (target_id, path)
);
CREATE TABLE IF NOT EXISTS conflicts (
    target_id TEXT NOT NULL,
    path TEXT NOT NULL,
    local_hash TEXT,
    remote_hash TEXT,
    local_size INTEGER NOT NULL,
    remote_size INTEGER NOT NULL,
    remote_machine TEXT NOT NULL,
    remote_modified INTEGER NOT NULL,
    local_modified INTEGER NOT NULL,
    detected_at INTEGER NOT NULL,
    PRIMARY KEY (target_id, path)
);
";

/// Columns selected for a [`Conflict`], in [`conflict_from_row`] order.
const CONFLICT_COLS: &str = "target_id, path, local_hash, remote_hash, local_size, remote_size, \
    remote_machine, remote_modified, local_modified, detected_at";

/// Handle to the state DB.
pub struct StateDb {
    conn: Connection,
}

/// Maps a SQLite error to the crate error.
fn db_err(e: rusqlite::Error) -> Error {
    Error::State(e.to_string())
}

/// Builds a [`Conflict`] from a row selected with [`CONFLICT_COLS`].
fn conflict_from_row(row: &Row<'_>) -> rusqlite::Result<Conflict> {
    Ok(Conflict {
        target_id: row.get(0)?,
        path: row.get(1)?,
        local_hash: row.get(2)?,
        remote_hash: row.get(3)?,
        local_size: row.get::<_, i64>(4)?.max(0) as u64,
        remote_size: row.get::<_, i64>(5)?.max(0) as u64,
        remote_machine: row.get(6)?,
        remote_modified: row.get(7)?,
        local_modified: row.get(8)?,
        detected_at: row.get(9)?,
    })
}

impl StateDb {
    /// Opens (creating if needed) the DB at `path` and applies the schema.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::Io { path: parent.to_path_buf(), source: e })?;
        }
        let conn = Connection::open(path).map_err(db_err)?;
        // The CLI and the app may open the DB at the same time.
        conn.busy_timeout(Duration::from_secs(5)).map_err(db_err)?;
        conn.execute_batch(SCHEMA).map_err(db_err)?;
        Ok(StateDb { conn })
    }

    /// Every base record for `target_id`, keyed by path.
    pub fn bases(&self, target_id: &str) -> Result<HashMap<String, BaseState>> {
        let mut stmt = self
            .conn
            .prepare("SELECT path, base_hash, base_deleted FROM base WHERE target_id = ?1")
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![target_id], |r| {
                Ok((r.get::<_, String>(0)?, BaseState { hash: r.get(1)?, deleted: r.get::<_, i64>(2)? != 0 }))
            })
            .map_err(db_err)?;
        rows.collect::<rusqlite::Result<HashMap<_, _>>>().map_err(db_err)
    }

    /// Writes base records for `target_id` in one transaction.
    pub fn apply_bases(&mut self, target_id: &str, updates: &[(String, BaseState)], now: i64) -> Result<()> {
        let tx = self.conn.transaction().map_err(db_err)?;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT OR REPLACE INTO base (target_id, path, base_hash, base_deleted, synced_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                )
                .map_err(db_err)?;
            for (path, b) in updates {
                stmt.execute(params![target_id, path, b.hash, b.deleted as i64, now]).map_err(db_err)?;
            }
        }
        tx.commit().map_err(db_err)
    }

    /// Records (or replaces) an open conflict.
    pub fn insert_conflict(&self, c: &Conflict) -> Result<()> {
        self.conn
            .execute(
                &format!("INSERT OR REPLACE INTO conflicts ({CONFLICT_COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)"),
                params![
                    c.target_id,
                    c.path,
                    c.local_hash,
                    c.remote_hash,
                    c.local_size as i64,
                    c.remote_size as i64,
                    c.remote_machine,
                    c.remote_modified,
                    c.local_modified,
                    c.detected_at
                ],
            )
            .map(|_| ())
            .map_err(db_err)
    }

    /// Removes an open conflict; removing a missing one is not an error.
    pub fn clear_conflict(&self, target_id: &str, path: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM conflicts WHERE target_id = ?1 AND path = ?2", params![target_id, path])
            .map(|_| ())
            .map_err(db_err)
    }

    /// The open conflict for one path, if any.
    pub fn conflict(&self, target_id: &str, path: &str) -> Result<Option<Conflict>> {
        self.conn
            .query_row(
                &format!("SELECT {CONFLICT_COLS} FROM conflicts WHERE target_id = ?1 AND path = ?2"),
                params![target_id, path],
                conflict_from_row,
            )
            .optional()
            .map_err(db_err)
    }

    /// All open conflicts, ordered by target and path.
    pub fn conflicts(&self) -> Result<Vec<Conflict>> {
        let mut stmt = self
            .conn
            .prepare(&format!("SELECT {CONFLICT_COLS} FROM conflicts ORDER BY target_id, path"))
            .map_err(db_err)?;
        let rows = stmt.query_map([], conflict_from_row).map_err(db_err)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)
    }

    /// Paths with an open conflict for `target_id`.
    pub fn conflict_paths(&self, target_id: &str) -> Result<HashSet<String>> {
        let mut stmt = self.conn.prepare("SELECT path FROM conflicts WHERE target_id = ?1").map_err(db_err)?;
        let rows = stmt.query_map(params![target_id], |r| r.get::<_, String>(0)).map_err(db_err)?;
        rows.collect::<rusqlite::Result<HashSet<_>>>().map_err(db_err)
    }

    /// Number of open conflicts across all targets.
    pub fn conflict_count(&self) -> Result<u64> {
        self.conn
            .query_row("SELECT COUNT(*) FROM conflicts", [], |r| r.get::<_, i64>(0))
            .map(|n| n.max(0) as u64)
            .map_err(db_err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bases and conflicts round-trip and persist across reopen.
    #[test]
    fn round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("state.db");
        let mut db = StateDb::open(&path).unwrap();
        db.apply_bases(
            "t",
            &[("a".into(), BaseState { hash: "h1".into(), deleted: false }), ("b".into(), BaseState { hash: "h2".into(), deleted: true })],
            10,
        )
        .unwrap();
        let c = Conflict {
            target_id: "t".into(),
            path: "a".into(),
            local_hash: Some("x".into()),
            remote_hash: None,
            local_size: 3,
            remote_size: 0,
            remote_machine: "B".into(),
            remote_modified: 5,
            local_modified: 6,
            detected_at: 7,
        };
        db.insert_conflict(&c).unwrap();
        drop(db);

        let db = StateDb::open(&path).unwrap();
        let bases = db.bases("t").unwrap();
        assert_eq!(bases["a"], BaseState { hash: "h1".into(), deleted: false });
        assert!(bases["b"].deleted);
        assert!(db.bases("other").unwrap().is_empty());
        assert_eq!(db.conflict("t", "a").unwrap(), Some(c.clone()));
        assert_eq!(db.conflicts().unwrap(), vec![c]);
        assert_eq!(db.conflict_count().unwrap(), 1);
        assert!(db.conflict_paths("t").unwrap().contains("a"));
        db.clear_conflict("t", "a").unwrap();
        assert_eq!(db.conflict_count().unwrap(), 0);
    }
}
