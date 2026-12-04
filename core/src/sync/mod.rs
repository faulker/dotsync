//! Two-way sync engine: a three-way compare of the local store, the last
//! synced (base) state in a SQLite DB, and each target's remote manifest.
//!
//! - [`decide`] is the pure decision table.
//! - [`scan`] hashes the local store.
//! - [`state`] persists base hashes and open conflicts.
//! - [`engine`] runs passes and resolutions.
//! - [`watch`] triggers passes from file events and a poll timer.

pub mod decide;
pub mod engine;
pub mod scan;
pub mod state;
pub mod watch;

#[cfg(test)]
mod tests;

pub use crate::log::{LogEvent, LogLevel};
pub use decide::{decide, Action};
pub use engine::{PreSyncHook, SyncEngine};
pub use state::{BaseState, ChangeRecord, FolderActivity, StateDb};
pub use watch::{start_watching, WatchHandle, WatchOptions};

/// A file whose local and remote versions both changed since the last sync.
/// The file is paused (not synced) until it is resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct Conflict {
    /// Target the conflict is against.
    pub target_id: String,
    /// Store-relative path, forward slashes.
    pub path: String,
    /// Local content hash; `None` when deleted locally.
    pub local_hash: Option<String>,
    /// Remote content hash; `None` when deleted remotely.
    pub remote_hash: Option<String>,
    /// Local size in bytes (0 when deleted).
    pub local_size: u64,
    /// Remote size in bytes (0 when deleted).
    pub remote_size: u64,
    /// Machine that wrote the remote version.
    pub remote_machine: String,
    /// Remote modification time, Unix seconds.
    pub remote_modified: i64,
    /// Local modification time, Unix seconds (0 when deleted).
    pub local_modified: i64,
    /// When the conflict was detected, Unix seconds.
    pub detected_at: i64,
}

/// Both sides of a conflict as text, for a diff preview.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct ConflictVersions {
    /// This Mac's text; `None` when deleted or not previewable.
    pub local: Option<String>,
    /// The target's text; `None` when deleted or not previewable.
    pub remote: Option<String>,
    /// The local side was deleted.
    pub local_missing: bool,
    /// The remote side was deleted.
    pub remote_missing: bool,
    /// Either side is binary or too large to preview.
    pub binary: bool,
}

/// How to resolve a conflict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum Resolution {
    /// Push the local version (or local delete) to the target.
    KeepLocal,
    /// Pull the remote version (or remote delete) into the store.
    KeepRemote,
    /// Keep local at the path, save remote as `<path>.conflict-<machine>-<ts>`.
    KeepBoth,
}

/// Overall engine state.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum EngineState {
    /// Waiting for the next trigger.
    Idle,
    /// A pass is running.
    Syncing,
    /// The last pass had at least one failing target.
    Error {
        /// Combined error message.
        message: String,
    },
    /// Syncing is paused by the user.
    Paused,
}

/// Result of the last pass against one target.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct TargetStatus {
    /// Target id.
    pub target_id: String,
    /// End of the last pass against this target, Unix seconds (0 = never).
    pub last_sync_unix: i64,
    /// Error from the last pass, if any.
    pub last_error: Option<String>,
    /// Files uploaded in the last pass.
    pub uploaded: u32,
    /// Files downloaded in the last pass.
    pub downloaded: u32,
    /// Files deleted (either side) in the last pass.
    pub deleted: u32,
    /// New conflicts found in the last pass.
    pub conflicts: u32,
}

impl TargetStatus {
    /// A status for a target that has not been synced yet.
    pub fn new(target_id: &str) -> Self {
        TargetStatus {
            target_id: target_id.to_string(),
            last_sync_unix: 0,
            last_error: None,
            uploaded: 0,
            downloaded: 0,
            deleted: 0,
            conflicts: 0,
        }
    }
}

/// Snapshot of the engine for UIs.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct EngineStatus {
    /// Current state.
    pub state: EngineState,
    /// End of the last pass, Unix seconds (0 = never).
    pub last_sync_unix: i64,
    /// Per-target results of the last pass.
    pub per_target: Vec<TargetStatus>,
    /// Open conflicts across all targets.
    pub conflict_count: u64,
}

/// Receives engine events. Implemented by the app (over UniFFI) and tests.
#[cfg_attr(feature = "ffi", uniffi::export(with_foreign))]
pub trait SyncObserver: Send + Sync {
    /// Called whenever the engine status changes.
    fn on_status(&self, status: EngineStatus);
    /// Called for every log event the engine writes.
    fn on_log(&self, event: LogEvent);
    /// Called when a new conflict is detected.
    fn on_conflict(&self, conflict: Conflict);
}

/// Current time in Unix seconds (0 if the clock is before the epoch).
pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
