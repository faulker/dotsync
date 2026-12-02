//! File watcher plus poll loop that triggers sync passes on a std thread.
//!
//! File events (store and extra live paths) are debounced: a pass runs once
//! the paths have been quiet for `debounce`. Independently a pass runs every
//! `poll_interval` to pick up remote changes. Events caused by the engine's
//! own downloads and deletes are ignored, so a pass never triggers itself.

use super::engine::SyncEngine;
use super::scan;
use crate::log::LogLevel;
use crate::{Error, Result, SyncConfig};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Timing for the watcher.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WatchOptions {
    /// Quiet period after the last file event before a pass runs.
    pub debounce: Duration,
    /// Interval between remote polls.
    pub poll_interval: Duration,
    /// Run a pass immediately when the watcher starts.
    pub sync_on_start: bool,
}

impl WatchOptions {
    /// Options from the `[sync]` config, syncing on start.
    pub fn from_config(cfg: &SyncConfig) -> Self {
        WatchOptions {
            debounce: Duration::from_secs(cfg.debounce_secs),
            poll_interval: Duration::from_secs(cfg.poll_interval_secs.max(1)),
            sync_on_start: true,
        }
    }
}

/// Messages to the worker thread.
enum Msg {
    /// A raw file event from notify.
    Fs(notify::Result<Event>),
    /// Stop the worker.
    Stop,
}

/// A running watcher. Stops on [`WatchHandle::stop`] or drop.
pub struct WatchHandle {
    tx: Sender<Msg>,
    thread: Option<JoinHandle<()>>,
    _watcher: RecommendedWatcher,
}

impl WatchHandle {
    /// Stops the worker and waits for any running pass to finish.
    pub fn stop(&mut self) -> Result<()> {
        let _ = self.tx.send(Msg::Stop);
        if let Some(t) = self.thread.take() {
            t.join().map_err(|_| Error::Sync("watcher thread panicked".into()))?;
        }
        Ok(())
    }
}

impl Drop for WatchHandle {
    /// Stops the worker if it is still running.
    fn drop(&mut self) {
        if let Err(e) = self.stop() {
            eprintln!("dotsync: {e}");
        }
    }
}

/// Starts watching the engine's store and extra paths. Missing extra paths
/// are logged and skipped; the store directory is created if needed.
pub fn start_watching(engine: Arc<SyncEngine>, opts: WatchOptions) -> Result<WatchHandle> {
    let store = engine.paths().store_dir.clone();
    std::fs::create_dir_all(&store).map_err(|e| Error::Io { path: store.clone(), source: e })?;

    let (tx, rx) = mpsc::channel::<Msg>();
    let fs_tx = tx.clone();
    let mut watcher = notify::recommended_watcher(move |res| {
        let _ = fs_tx.send(Msg::Fs(res));
    })
    .map_err(|e| Error::Sync(format!("cannot start file watcher: {e}")))?;
    watcher
        .watch(&store, RecursiveMode::Recursive)
        .map_err(|e| Error::Sync(format!("cannot watch {}: {e}", store.display())))?;
    for p in engine.extra_watch_paths() {
        if !p.exists() {
            engine.log(LogLevel::Warn, None, None, format!("not watching missing path {}", p.display()));
            continue;
        }
        if let Err(e) = watcher.watch(p, RecursiveMode::Recursive) {
            engine.log(LogLevel::Warn, None, None, format!("cannot watch {}: {e}", p.display()));
        }
    }

    // Event paths may come back canonicalized (e.g. /private/var on macOS).
    let roots: Vec<PathBuf> = [store.clone(), store.canonicalize().unwrap_or_else(|_| store.clone())].into();
    let thread = std::thread::Builder::new()
        .name("dotsync-watch".into())
        .spawn(move || worker(engine, rx, roots, opts))
        .map_err(|e| Error::Sync(format!("cannot spawn watcher thread: {e}")))?;
    Ok(WatchHandle { tx, thread: Some(thread), _watcher: watcher })
}

/// Worker loop: waits for events or timers and runs passes.
fn worker(engine: Arc<SyncEngine>, rx: mpsc::Receiver<Msg>, store_roots: Vec<PathBuf>, opts: WatchOptions) {
    let mut pending_since: Option<Instant> = None;
    let mut next_poll = if opts.sync_on_start { Instant::now() } else { Instant::now() + opts.poll_interval };
    loop {
        let deadline = match pending_since {
            Some(t) => t + opts.debounce,
            None => next_poll,
        };
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(Msg::Fs(Ok(event))) => {
                if is_relevant(&engine, &event, &store_roots) {
                    // Trailing debounce: every new event restarts the quiet period.
                    pending_since = Some(Instant::now());
                }
            }
            Ok(Msg::Fs(Err(e))) => engine.log(LogLevel::Warn, None, None, format!("file watcher error: {e}")),
            Err(RecvTimeoutError::Timeout) => {
                if let Err(e) = engine.sync_once() {
                    engine.log(LogLevel::Error, None, None, format!("watcher sync failed: {e}"));
                }
                pending_since = None;
                next_poll = Instant::now() + opts.poll_interval;
            }
        }
    }
}

/// True when the event should trigger a pass: any path outside the store
/// (extra live paths), or a syncable store file the engine did not write.
fn is_relevant(engine: &SyncEngine, event: &Event, store_roots: &[PathBuf]) -> bool {
    if matches!(event.kind, EventKind::Access(_)) {
        return false;
    }
    event.paths.iter().any(|p| match store_key(p, store_roots) {
        None => true,
        Some(key) if key.is_empty() => false,
        Some(key) => scan::is_syncable_key(&key) && !p.is_dir() && !engine.is_own_write(&key),
    })
}

/// Forward-slash key of `path` under one of the store roots, or `None` if
/// it is outside the store. The store root itself maps to an empty key.
fn store_key(path: &Path, roots: &[PathBuf]) -> Option<String> {
    roots.iter().find_map(|root| path.strip_prefix(root).ok()).map(|rel| {
        rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
    })
}
