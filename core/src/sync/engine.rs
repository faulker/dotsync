//! The sync engine: runs passes against every target and resolves conflicts.
//!
//! Ordering rules that keep the three-way compare safe:
//! - Objects are uploaded before the manifest that references them.
//! - Base state is committed only after the manifest write succeeded, so a
//!   failed pass is simply re-evaluated next time (never mistaken for a
//!   remote change that would overwrite local edits).
//! - Downloads verify the content hash against the manifest and re-check the
//!   local file right before the atomic write.

use super::decide::{decide, Action};
use super::scan::{self, hash_bytes, hash_file, key_to_path, write_atomic, LocalFile};
use super::state::{BaseState, StateDb};
use super::{now_unix, Conflict, ConflictVersions, EngineState, EngineStatus, Resolution, SyncObserver, TargetStatus};
use crate::log::{LogEvent, LogLevel, Logger};
use crate::target::{validate_key, Manifest, ManifestEntry, Target};
use crate::{Config, Error, Paths, Result, SyncConfig};
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::UNIX_EPOCH;

/// Hook run before every pass (step 8 wires copy-strategy copy-back here).
pub type PreSyncHook = Box<dyn Fn() -> Result<()> + Send + Sync>;

/// Changes collected during one pass against one target, committed at the end.
struct PassChanges {
    /// Manifest entries to write.
    entries: Vec<(String, ManifestEntry)>,
    /// Base records to commit after the manifest write.
    bases: Vec<(String, BaseState)>,
    /// Counters for the status.
    stats: TargetStatus,
    /// Per-path failures.
    errors: Vec<String>,
}

/// Two-way sync of the store with a set of targets.
pub struct SyncEngine {
    paths: Paths,
    machine: String,
    sync_config: SyncConfig,
    targets: Vec<Box<dyn Target>>,
    observer: Option<Arc<dyn SyncObserver>>,
    db: Mutex<StateDb>,
    logger: Logger,
    status: Mutex<EngineStatus>,
    paused: AtomicBool,
    /// Serializes passes and resolutions.
    sync_lock: Mutex<()>,
    /// Content the engine itself last wrote per key (`None` = deleted), so
    /// the watcher can ignore those events.
    own_writes: Mutex<HashMap<String, Option<String>>>,
    extra_watch_paths: Vec<PathBuf>,
    pre_sync: Option<PreSyncHook>,
}

/// Locks a mutex, turning poisoning into an explicit error.
fn lock<'a, T>(m: &'a Mutex<T>, what: &str) -> Result<MutexGuard<'a, T>> {
    m.lock().map_err(|_| Error::Sync(format!("{what} lock poisoned")))
}

/// Wraps an I/O error with its path.
fn io_err(path: &Path, source: std::io::Error) -> Error {
    Error::Io { path: path.to_path_buf(), source }
}

/// A live base record.
fn live_base(hash: &str) -> BaseState {
    BaseState { hash: hash.to_string(), deleted: false }
}

/// A deleted base record, keeping the last known hash for reference.
fn deleted_base(base: Option<&BaseState>, remote: Option<&ManifestEntry>) -> BaseState {
    let hash = remote.map(|r| r.hash.clone()).or_else(|| base.map(|b| b.hash.clone())).unwrap_or_default();
    BaseState { hash, deleted: true }
}

/// File modification time in Unix seconds (0 if unavailable).
fn mtime_unix(path: &Path) -> i64 {
    fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Makes a machine name safe for use inside a file name.
fn sanitize_for_filename(s: &str) -> String {
    let cleaned: String =
        s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
    if cleaned.is_empty() {
        "remote".to_string()
    } else {
        cleaned
    }
}

impl SyncEngine {
    /// Builds an engine for `targets`, opening the state DB under `paths`.
    pub fn new(
        paths: Paths,
        config: &Config,
        targets: Vec<Box<dyn Target>>,
        observer: Option<Arc<dyn SyncObserver>>,
    ) -> Result<Self> {
        let db = StateDb::open(&paths.state_db)?;
        let conflict_count = db.conflict_count()?;
        let per_target = targets.iter().map(|t| TargetStatus::new(t.id())).collect();
        Ok(SyncEngine {
            logger: Logger::new(&paths.log_dir),
            paths,
            machine: config.machine_name.clone(),
            sync_config: config.sync.clone(),
            targets,
            observer,
            db: Mutex::new(db),
            status: Mutex::new(EngineStatus {
                state: EngineState::Idle,
                last_sync_unix: 0,
                per_target,
                conflict_count,
            }),
            paused: AtomicBool::new(false),
            sync_lock: Mutex::new(()),
            own_writes: Mutex::new(HashMap::new()),
            extra_watch_paths: Vec::new(),
            pre_sync: None,
        })
    }

    /// Adds live paths outside the store (copy-strategy entries) to watch.
    pub fn with_extra_watch_paths(mut self, paths: Vec<PathBuf>) -> Self {
        self.extra_watch_paths = paths;
        self
    }

    /// Sets a hook run at the start of every pass (e.g. copy-back).
    pub fn with_pre_sync(mut self, hook: PreSyncHook) -> Self {
        self.pre_sync = Some(hook);
        self
    }

    /// The paths this engine works on.
    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    /// Sync timing from the config.
    pub fn sync_config(&self) -> &SyncConfig {
        &self.sync_config
    }

    /// Extra live paths the watcher should watch.
    pub fn extra_watch_paths(&self) -> &[PathBuf] {
        &self.extra_watch_paths
    }

    /// Recent log events, newest first.
    pub fn recent_logs(&self, limit: usize, min_level: LogLevel) -> Result<Vec<LogEvent>> {
        self.logger.recent(limit, min_level)
    }

    /// Locks the state DB.
    fn db(&self) -> Result<MutexGuard<'_, StateDb>> {
        lock(&self.db, "state db")
    }

    /// Writes a log event to the file and the observer. A failing log file
    /// is reported on stderr since it cannot be logged itself.
    pub(crate) fn log(&self, level: LogLevel, target: Option<&str>, path: Option<&str>, message: impl Into<String>) {
        let event = LogEvent::now(level, target, path, message);
        if let Err(e) = self.logger.log(&event) {
            eprintln!("dotsync: cannot write sync log: {e}");
        }
        if let Some(obs) = &self.observer {
            obs.on_log(event);
        }
    }

    /// Sends the current status to the observer.
    fn notify_status(&self) {
        if let (Some(obs), Ok(status)) = (&self.observer, self.status()) {
            obs.on_status(status);
        }
    }

    /// Sets the engine state and notifies the observer.
    fn set_state(&self, state: EngineState) -> Result<()> {
        lock(&self.status, "status")?.state = state;
        self.notify_status();
        Ok(())
    }

    /// Current status with a fresh conflict count.
    pub fn status(&self) -> Result<EngineStatus> {
        let count = self.db()?.conflict_count()?;
        let mut st = lock(&self.status, "status")?;
        st.conflict_count = count;
        Ok(st.clone())
    }

    /// All open conflicts.
    pub fn conflicts(&self) -> Result<Vec<Conflict>> {
        self.db()?.conflicts()
    }

    /// Pauses syncing; passes become no-ops until [`Self::resume`].
    pub fn pause(&self) -> Result<()> {
        self.paused.store(true, Ordering::SeqCst);
        self.log(LogLevel::Info, None, None, "sync paused");
        self.set_state(EngineState::Paused)
    }

    /// Resumes syncing.
    pub fn resume(&self) -> Result<()> {
        self.paused.store(false, Ordering::SeqCst);
        self.log(LogLevel::Info, None, None, "sync resumed");
        self.set_state(EngineState::Idle)
    }

    /// True while paused.
    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    /// Remembers what the engine just wrote at `key` (`None` = deleted).
    fn record_own_write(&self, key: &str, hash: Option<String>) {
        match self.own_writes.lock() {
            Ok(mut m) => {
                m.insert(key.to_string(), hash);
            }
            Err(_) => self.log(LogLevel::Warn, None, Some(key), "own-write lock poisoned; watcher may resync"),
        }
    }

    /// True when the store file at `key` is exactly what the engine last
    /// wrote there, so a file event for it was caused by the engine.
    pub fn is_own_write(&self, key: &str) -> bool {
        let recorded = match self.own_writes.lock() {
            Ok(m) => match m.get(key) {
                Some(h) => h.clone(),
                None => return false,
            },
            Err(_) => return false,
        };
        match hash_file(&key_to_path(&self.paths.store_dir, key)) {
            Ok(current) => current == recorded,
            Err(_) => false,
        }
    }

    /// Runs one pass against every target (after the pre-sync hook). Returns
    /// the resulting status; per-target failures are reported in it rather
    /// than as an error. Does nothing while paused.
    pub fn sync_once(&self) -> Result<EngineStatus> {
        self.sync_pass(None)
    }

    /// Like [`Self::sync_once`], but only against target `id`. Other targets
    /// keep their last results. Does nothing while paused.
    pub fn sync_target_once(&self, id: &str) -> Result<EngineStatus> {
        if !self.targets.iter().any(|t| t.id() == id) {
            return Err(Error::Sync(format!("unknown target {id:?}")));
        }
        self.sync_pass(Some(id))
    }

    /// Shared body of the two sync entry points: all targets, or just `only`.
    fn sync_pass(&self, only: Option<&str>) -> Result<EngineStatus> {
        if self.is_paused() {
            return self.status();
        }
        let _guard = lock(&self.sync_lock, "sync")?;
        self.set_state(EngineState::Syncing)?;
        if let Err(e) = self.run_pass(only) {
            self.log(LogLevel::Error, None, None, format!("sync pass failed: {e}"));
            self.set_state(EngineState::Error { message: e.to_string() })?;
            return Err(e);
        }
        self.notify_status();
        self.status()
    }

    /// Body of [`Self::sync_pass`], run with the sync lock held.
    fn run_pass(&self, only: Option<&str>) -> Result<()> {
        if let Some(hook) = &self.pre_sync {
            if let Err(e) = hook() {
                self.log(LogLevel::Error, None, None, format!("pre-sync hook failed: {e}"));
            }
        }
        let mut results = Vec::new();
        for target in self.targets.iter().filter(|t| only.is_none_or(|o| t.id() == o)) {
            let id = target.id();
            let mut ts = match self.sync_target(target.as_ref()) {
                Ok(ts) => ts,
                Err(e) => {
                    self.log(LogLevel::Error, Some(id), None, format!("sync failed: {e}"));
                    let mut ts = TargetStatus::new(id);
                    ts.last_error = Some(e.to_string());
                    ts
                }
            };
            ts.last_sync_unix = now_unix();
            results.push(ts);
        }
        let mut st = lock(&self.status, "status")?;
        if only.is_some() {
            for ts in results {
                match st.per_target.iter_mut().find(|p| p.target_id == ts.target_id) {
                    Some(slot) => *slot = ts,
                    None => st.per_target.push(ts),
                }
            }
        } else {
            st.per_target = results;
        }
        let errors: Vec<String> = st
            .per_target
            .iter()
            .filter_map(|t| t.last_error.as_ref().map(|e| format!("{}: {e}", t.target_id)))
            .collect();
        st.last_sync_unix = now_unix();
        st.state = if self.is_paused() {
            EngineState::Paused
        } else if errors.is_empty() {
            EngineState::Idle
        } else {
            EngineState::Error { message: errors.join("; ") }
        };
        Ok(())
    }

    /// One pass against one target: compare, execute, then commit the
    /// manifest and base state.
    fn sync_target(&self, target: &dyn Target) -> Result<TargetStatus> {
        let id = target.id();
        let remote = target.read_manifest()?.unwrap_or_else(|| Manifest::new(&self.machine));
        let local = scan::scan_store(&self.paths.store_dir)?;
        let (bases, open) = {
            let db = self.db()?;
            (db.bases(id)?, db.conflict_paths(id)?)
        };

        let mut keys: BTreeSet<String> = local.keys().cloned().collect();
        keys.extend(bases.keys().cloned());
        for key in remote.entries.keys() {
            if !scan::is_syncable_key(key) || validate_key(id, key).is_err() {
                self.log(LogLevel::Warn, Some(id), Some(key), "ignoring unsyncable remote key");
                continue;
            }
            keys.insert(key.clone());
        }

        let mut ch = PassChanges { entries: Vec::new(), bases: Vec::new(), stats: TargetStatus::new(id), errors: Vec::new() };
        for key in &keys {
            let l = local.get(key);
            let b = bases.get(key);
            let r = remote.entries.get(key);
            if open.contains(key) {
                self.check_open_conflict(id, key, l, r, &mut ch)?;
                continue;
            }
            let action = decide(l.map(|f| f.hash.as_str()), b, r);
            if let Err(e) = self.execute(target, key, action, l, b, r, &mut ch) {
                self.log(LogLevel::Error, Some(id), Some(key), format!("{action:?} failed: {e}"));
                ch.errors.push(format!("{key}: {e}"));
            }
        }
        self.commit(target, ch)
    }

    /// A paused path stays paused unless both sides now agree, in which case
    /// the conflict clears itself.
    fn check_open_conflict(
        &self,
        id: &str,
        key: &str,
        local: Option<&LocalFile>,
        remote: Option<&ManifestEntry>,
        ch: &mut PassChanges,
    ) -> Result<()> {
        let lh = local.map(|f| f.hash.as_str());
        let rh = remote.filter(|r| !r.deleted).map(|r| r.hash.as_str());
        if lh == rh {
            self.db()?.clear_conflict(id, key)?;
            let base = match lh {
                Some(h) => live_base(h),
                None => deleted_base(None, remote),
            };
            ch.bases.push((key.to_string(), base));
            self.log(LogLevel::Info, Some(id), Some(key), "conflict cleared: both sides now match");
        }
        Ok(())
    }

    /// Carries out one action, recording manifest and base changes in `ch`.
    #[allow(clippy::too_many_arguments)]
    fn execute(
        &self,
        target: &dyn Target,
        key: &str,
        action: Action,
        local: Option<&LocalFile>,
        base: Option<&BaseState>,
        remote: Option<&ManifestEntry>,
        ch: &mut PassChanges,
    ) -> Result<()> {
        let id = target.id();
        let path = key_to_path(&self.paths.store_dir, key);
        match (action, local, remote) {
            (Action::NoOp, _, _) => {}
            (Action::AdoptBase, Some(l), _) => ch.bases.push((key.to_string(), live_base(&l.hash))),
            (Action::AdoptBase, None, _) => ch.bases.push((key.to_string(), deleted_base(base, remote))),
            (Action::Upload, Some(_), _) => {
                let entry = self.upload(target, key, &path)?;
                ch.bases.push((key.to_string(), live_base(&entry.hash)));
                ch.entries.push((key.to_string(), entry));
                ch.stats.uploaded += 1;
                self.log(LogLevel::Info, Some(id), Some(key), "uploaded");
            }
            (Action::Download, l, Some(r)) => {
                self.download(target, key, &path, l.map(|f| f.hash.as_str()), r)?;
                ch.bases.push((key.to_string(), live_base(&r.hash)));
                ch.stats.downloaded += 1;
                self.log(LogLevel::Info, Some(id), Some(key), format!("downloaded (from {})", r.machine));
            }
            (Action::DeleteLocal, Some(l), _) => {
                self.delete_local(key, &path, &l.hash)?;
                ch.bases.push((key.to_string(), deleted_base(base, remote)));
                ch.stats.deleted += 1;
                self.log(LogLevel::Info, Some(id), Some(key), "deleted locally (deleted remotely)");
            }
            (Action::DeleteRemote, None, _) => {
                target.delete(key)?;
                let tomb = self.tombstone(base.map(|b| b.hash.clone()).unwrap_or_default());
                ch.bases.push((key.to_string(), BaseState { hash: tomb.hash.clone(), deleted: true }));
                ch.entries.push((key.to_string(), tomb));
                ch.stats.deleted += 1;
                self.log(LogLevel::Info, Some(id), Some(key), "deleted remotely (deleted locally)");
            }
            (Action::Conflict, l, r) => {
                self.record_conflict(id, key, l, r)?;
                ch.stats.conflicts += 1;
            }
            (a, _, _) => return Err(Error::Sync(format!("internal: {a:?} does not fit the state of {key}"))),
        }
        Ok(())
    }

    /// Writes the manifest (if anything changed) and then the base state.
    fn commit(&self, target: &dyn Target, ch: PassChanges) -> Result<TargetStatus> {
        if !ch.entries.is_empty() {
            // Re-read to keep entries another machine wrote during this pass.
            let mut m = target.read_manifest()?.unwrap_or_else(|| Manifest::new(&self.machine));
            for (k, e) in ch.entries {
                m.entries.insert(k, e);
            }
            m.updated_by = self.machine.clone();
            target.write_manifest(&m)?;
        }
        self.db()?.apply_bases(target.id(), &ch.bases, now_unix())?;
        let mut stats = ch.stats;
        if let Some(first) = ch.errors.first() {
            stats.last_error = Some(format!("{} file(s) failed; first: {first}", ch.errors.len()));
        }
        Ok(stats)
    }

    /// A tombstone entry written by this machine.
    fn tombstone(&self, last_hash: String) -> ManifestEntry {
        ManifestEntry { hash: last_hash, size: 0, modified_unix: now_unix(), machine: self.machine.clone(), deleted: true }
    }

    /// Uploads the file at `path` and returns its manifest entry. The hash
    /// is taken from the bytes actually uploaded.
    fn upload(&self, target: &dyn Target, key: &str, path: &Path) -> Result<ManifestEntry> {
        let bytes = fs::read(path).map_err(|e| io_err(path, e))?;
        target.put(key, &bytes)?;
        let modified = mtime_unix(path);
        self.note_change(key, modified, &self.machine, path);
        Ok(ManifestEntry {
            hash: hash_bytes(&bytes),
            size: bytes.len() as u64,
            modified_unix: modified,
            machine: self.machine.clone(),
            deleted: false,
        })
    }

    /// Records who last changed `key` and when, for the tool's "last changed"
    /// line. Best effort: a failure here never fails the sync.
    fn note_change(&self, key: &str, changed_at: i64, machine: &str, path: &Path) {
        if let Ok(db) = self.db() {
            let _ = db.record_change(key, changed_at, machine, mtime_unix(path));
        }
    }

    /// Fetches `key` and verifies it against the manifest entry.
    fn fetch_verified(&self, target: &dyn Target, key: &str, remote: &ManifestEntry) -> Result<Vec<u8>> {
        let bytes = target.get(key)?.ok_or_else(|| Error::Target {
            id: target.id().to_string(),
            message: format!("{key} is in the manifest but missing; will retry"),
        })?;
        if hash_bytes(&bytes) != remote.hash {
            return Err(Error::Target {
                id: target.id().to_string(),
                message: format!("{key} does not match the manifest hash (changed mid-sync); will retry"),
            });
        }
        Ok(bytes)
    }

    /// Downloads `key` into the store atomically, refusing if the local file
    /// changed since it was scanned (`expected_local`).
    fn download(
        &self,
        target: &dyn Target,
        key: &str,
        path: &Path,
        expected_local: Option<&str>,
        remote: &ManifestEntry,
    ) -> Result<()> {
        let bytes = self.fetch_verified(target, key, remote)?;
        if hash_file(path)?.as_deref() != expected_local {
            return Err(Error::Sync(format!("{key} changed locally during sync; will retry")));
        }
        self.record_own_write(key, Some(remote.hash.clone()));
        write_atomic(path, &bytes)?;
        self.note_change(key, remote.modified_unix, &remote.machine, path);
        Ok(())
    }

    /// Deletes a store file, refusing if it changed since it was scanned.
    fn delete_local(&self, key: &str, path: &Path, expected: &str) -> Result<()> {
        if hash_file(path)?.as_deref() != Some(expected) {
            return Err(Error::Sync(format!("{key} changed locally during sync; will retry")));
        }
        self.record_own_write(key, None);
        fs::remove_file(path).map_err(|e| io_err(path, e))
    }

    /// Stores a new conflict, logs it and tells the observer.
    fn record_conflict(&self, id: &str, key: &str, local: Option<&LocalFile>, remote: Option<&ManifestEntry>) -> Result<()> {
        let live_remote = remote.filter(|r| !r.deleted);
        let conflict = Conflict {
            target_id: id.to_string(),
            path: key.to_string(),
            local_hash: local.map(|l| l.hash.clone()),
            remote_hash: live_remote.map(|r| r.hash.clone()),
            local_size: local.map(|l| l.size).unwrap_or(0),
            remote_size: live_remote.map(|r| r.size).unwrap_or(0),
            remote_machine: remote.map(|r| r.machine.clone()).unwrap_or_default(),
            remote_modified: remote.map(|r| r.modified_unix).unwrap_or(0),
            local_modified: local.map(|l| l.modified_unix).unwrap_or(0),
            detected_at: now_unix(),
        };
        self.db()?.insert_conflict(&conflict)?;
        self.log(
            LogLevel::Warn,
            Some(id),
            Some(key),
            format!("conflict with {}: file paused until resolved", conflict.remote_machine),
        );
        if let Some(obs) = &self.observer {
            obs.on_conflict(conflict);
        }
        Ok(())
    }

    /// Both sides of an open conflict as text for a diff preview. Text is
    /// left out (and `binary` set) when either side is not UTF-8 or is
    /// larger than [`DIFF_LIMIT`]. A missing side means it was deleted.
    pub fn conflict_versions(&self, target_id: &str, path: &str) -> Result<ConflictVersions> {
        let target = self
            .targets
            .iter()
            .find(|t| t.id() == target_id)
            .ok_or_else(|| Error::Sync(format!("unknown target {target_id:?}")))?;
        let file = key_to_path(&self.paths.store_dir, path);
        let local = match fs::read(&file) {
            Ok(b) => Some(b),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(io_err(&file, e)),
        };
        let manifest = target.read_manifest()?;
        let remote_deleted = manifest.and_then(|m| m.entries.get(path).cloned()).is_none_or(|e| e.deleted);
        let remote = if remote_deleted { None } else { target.get(path)? };
        Ok(versions_from_bytes(local, remote))
    }

    /// Resolves an open conflict, updates the target, the base state and
    /// clears the conflict. KeepBoth falls back to KeepRemote when the local
    /// file is deleted and to KeepLocal when the remote one is.
    pub fn resolve(&self, target_id: &str, path: &str, resolution: Resolution) -> Result<()> {
        let _guard = lock(&self.sync_lock, "sync")?;
        let target = self
            .targets
            .iter()
            .find(|t| t.id() == target_id)
            .ok_or_else(|| Error::Sync(format!("unknown target {target_id:?}")))?;
        let target = target.as_ref();
        let conflict = self
            .db()?
            .conflict(target_id, path)?
            .ok_or_else(|| Error::Sync(format!("no open conflict for {path} on {target_id}")))?;

        let file = key_to_path(&self.paths.store_dir, path);
        let local_bytes = match fs::read(&file) {
            Ok(b) => Some(b),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(io_err(&file, e)),
        };
        let mut manifest = target.read_manifest()?.unwrap_or_else(|| Manifest::new(&self.machine));
        let remote_entry = manifest.entries.get(path).cloned();
        let remote = remote_entry.clone().filter(|e| !e.deleted);

        let effective = match (resolution, &local_bytes, &remote) {
            (Resolution::KeepBoth, Some(_), Some(r)) => {
                self.save_conflict_copy(target, path, &conflict, r)?;
                Resolution::KeepLocal
            }
            (Resolution::KeepBoth, None, _) => Resolution::KeepRemote,
            (Resolution::KeepBoth, Some(_), None) => Resolution::KeepLocal,
            (other, _, _) => other,
        };

        let mut new_entry = None;
        let base = match (effective, &local_bytes, &remote) {
            (Resolution::KeepLocal, Some(bytes), _) => {
                target.put(path, bytes)?;
                self.note_change(path, mtime_unix(&file), &self.machine, &file);
                let entry = ManifestEntry {
                    hash: hash_bytes(bytes),
                    size: bytes.len() as u64,
                    modified_unix: mtime_unix(&file),
                    machine: self.machine.clone(),
                    deleted: false,
                };
                let base = live_base(&entry.hash);
                new_entry = Some(entry);
                base
            }
            (Resolution::KeepLocal, None, _) => {
                target.delete(path)?;
                let last = remote_entry.as_ref().map(|e| e.hash.clone()).unwrap_or_default();
                let tomb = self.tombstone(last);
                let base = BaseState { hash: tomb.hash.clone(), deleted: true };
                new_entry = Some(tomb);
                base
            }
            (_, local, Some(r)) => {
                let local_hash = local.as_ref().map(|b| hash_bytes(b));
                self.download(target, path, &file, local_hash.as_deref(), r)?;
                live_base(&r.hash)
            }
            (_, local, None) => {
                if local.is_some() {
                    self.record_own_write(path, None);
                    fs::remove_file(&file).map_err(|e| io_err(&file, e))?;
                }
                deleted_base(None, remote_entry.as_ref())
            }
        };

        if let Some(entry) = new_entry {
            manifest.entries.insert(path.to_string(), entry);
            manifest.updated_by = self.machine.clone();
            target.write_manifest(&manifest)?;
        }
        {
            let mut db = self.db()?;
            db.apply_bases(target_id, &[(path.to_string(), base)], now_unix())?;
            db.clear_conflict(target_id, path)?;
        }
        self.log(LogLevel::Info, Some(target_id), Some(path), format!("conflict resolved: {resolution:?}"));
        self.notify_status();
        Ok(())
    }

    /// Saves the remote version next to the local one as
    /// `<path>.conflict-<machine>-<ts>`; it syncs as a new file next pass.
    fn save_conflict_copy(&self, target: &dyn Target, path: &str, conflict: &Conflict, remote: &ManifestEntry) -> Result<()> {
        let bytes = self.fetch_verified(target, path, remote)?;
        let machine = sanitize_for_filename(if remote.machine.is_empty() { &conflict.remote_machine } else { &remote.machine });
        let copy_key = format!("{path}.conflict-{machine}-{}", now_unix());
        write_atomic(&key_to_path(&self.paths.store_dir, &copy_key), &bytes)?;
        self.log(LogLevel::Info, Some(target.id()), Some(&copy_key), format!("saved remote version of {path}"));
        Ok(())
    }
}

/// Largest file (bytes) shown in a conflict diff preview.
pub const DIFF_LIMIT: usize = 256 * 1024;

/// Turns both sides' bytes into a diff preview, dropping the text when either
/// side is binary or too large.
fn versions_from_bytes(local: Option<Vec<u8>>, remote: Option<Vec<u8>>) -> ConflictVersions {
    let text = |b: &Option<Vec<u8>>| -> std::result::Result<Option<String>, ()> {
        match b {
            None => Ok(None),
            Some(b) if b.len() > DIFF_LIMIT => Err(()),
            Some(b) => String::from_utf8(b.clone()).map(Some).map_err(|_| ()),
        }
    };
    let local_missing = local.is_none();
    let remote_missing = remote.is_none();
    match (text(&local), text(&remote)) {
        (Ok(l), Ok(r)) => ConflictVersions { local: l, remote: r, local_missing, remote_missing, binary: false },
        _ => ConflictVersions { local: None, remote: None, local_missing, remote_missing, binary: true },
    }
}

/// Test access to [`versions_from_bytes`].
#[cfg(test)]
pub(crate) fn versions_for_test(local: Option<Vec<u8>>, remote: Option<Vec<u8>>) -> ConflictVersions {
    versions_from_bytes(local, remote)
}
