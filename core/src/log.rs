//! JSON-lines sync log at `<log_dir>/sync.log` with size-based rotation
//! (`sync.log.1`, `sync.log.2`, ...). Every line is one [`LogEvent`].

use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Default size at which `sync.log` is rotated.
pub const DEFAULT_MAX_BYTES: u64 = 1024 * 1024;
/// Default number of log files kept, counting `sync.log` itself.
pub const DEFAULT_KEEP_FILES: u32 = 3;
/// File name of the active log.
const LOG_FILE: &str = "sync.log";

/// Severity of a log event. Ordered: Info < Warn < Error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum LogLevel {
    /// Normal activity (uploads, downloads, deletes).
    Info,
    /// Something needs attention but syncing continues (conflicts, retries).
    Warn,
    /// An operation failed.
    Error,
}

/// One line of the sync log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct LogEvent {
    /// Seconds since the Unix epoch.
    pub ts_unix: i64,
    /// Severity.
    pub level: LogLevel,
    /// Target id the event concerns, if any.
    pub target: Option<String>,
    /// Human-readable message.
    pub message: String,
    /// Store-relative path the event concerns, if any.
    pub path: Option<String>,
}

impl LogEvent {
    /// Builds an event stamped with the current time.
    pub fn now(level: LogLevel, target: Option<&str>, path: Option<&str>, message: impl Into<String>) -> Self {
        LogEvent {
            ts_unix: crate::sync::now_unix(),
            level,
            target: target.map(str::to_string),
            message: message.into(),
            path: path.map(str::to_string),
        }
    }
}

/// Appends events to `sync.log` and rotates it by size. Thread safe.
pub struct Logger {
    dir: PathBuf,
    max_bytes: u64,
    keep_files: u32,
    write_lock: Mutex<()>,
}

impl Logger {
    /// A logger in `dir` with the default limits (1 MB, 3 files).
    pub fn new(dir: &Path) -> Self {
        Self::with_limits(dir, DEFAULT_MAX_BYTES, DEFAULT_KEEP_FILES)
    }

    /// A logger with custom rotation limits. `keep_files` counts `sync.log`
    /// itself and is clamped to at least 1.
    pub fn with_limits(dir: &Path, max_bytes: u64, keep_files: u32) -> Self {
        Logger { dir: dir.to_path_buf(), max_bytes, keep_files: keep_files.max(1), write_lock: Mutex::new(()) }
    }

    /// Path of the active log file.
    pub fn file(&self) -> PathBuf {
        self.dir.join(LOG_FILE)
    }

    /// Path of the `n`th log file: 0 is `sync.log`, n > 0 is `sync.log.n`.
    fn nth_file(&self, n: u32) -> PathBuf {
        if n == 0 {
            self.file()
        } else {
            self.dir.join(format!("{LOG_FILE}.{n}"))
        }
    }

    /// Appends one event, rotating first if the line would push the active
    /// file past the size limit.
    pub fn log(&self, event: &LogEvent) -> Result<()> {
        let _guard = self.write_lock.lock().map_err(|_| Error::Sync("log lock poisoned".into()))?;
        fs::create_dir_all(&self.dir).map_err(|e| io_err(&self.dir, e))?;
        let mut line = serde_json::to_string(event).map_err(|e| Error::Serialize(e.to_string()))?;
        line.push('\n');

        let active = self.file();
        let current = match fs::metadata(&active) {
            Ok(m) => m.len(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
            Err(e) => return Err(io_err(&active, e)),
        };
        if current > 0 && current + line.len() as u64 > self.max_bytes {
            self.rotate()?;
        }

        let mut f = OpenOptions::new().create(true).append(true).open(&active).map_err(|e| io_err(&active, e))?;
        f.write_all(line.as_bytes()).map_err(|e| io_err(&active, e))
    }

    /// Shifts `sync.log.(n-1)` to `sync.log.n` down the chain, dropping the
    /// oldest, then moves `sync.log` to `sync.log.1`.
    fn rotate(&self) -> Result<()> {
        let oldest = self.nth_file(self.keep_files - 1);
        if self.keep_files == 1 {
            return fs::remove_file(&oldest).map_err(|e| io_err(&oldest, e));
        }
        match fs::remove_file(&oldest) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(io_err(&oldest, e)),
        }
        for n in (0..self.keep_files - 1).rev() {
            let from = self.nth_file(n);
            if from.exists() {
                let to = self.nth_file(n + 1);
                fs::rename(&from, &to).map_err(|e| io_err(&from, e))?;
            }
        }
        Ok(())
    }

    /// Returns up to `limit` most recent events at or above `min_level`,
    /// newest first. Unparseable lines are skipped.
    pub fn recent(&self, limit: usize, min_level: LogLevel) -> Result<Vec<LogEvent>> {
        let mut out = Vec::new();
        for n in 0..self.keep_files {
            let file = self.nth_file(n);
            let text = match fs::read_to_string(&file) {
                Ok(t) => t,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(io_err(&file, e)),
            };
            for line in text.lines().rev() {
                if out.len() >= limit {
                    return Ok(out);
                }
                if let Ok(ev) = serde_json::from_str::<LogEvent>(line) {
                    if ev.level >= min_level {
                        out.push(ev);
                    }
                }
            }
        }
        Ok(out)
    }
}

/// Wraps an I/O error with its path.
fn io_err(path: &Path, source: std::io::Error) -> Error {
    Error::Io { path: path.to_path_buf(), source }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds an event with a fixed timestamp.
    fn ev(level: LogLevel, msg: &str) -> LogEvent {
        LogEvent { ts_unix: 1, level, target: Some("t".into()), message: msg.into(), path: None }
    }

    /// The log rotates by size and keeps at most `keep_files` files.
    #[test]
    fn rotation_keeps_limited_files() {
        let dir = tempfile::tempdir().unwrap();
        let logger = Logger::with_limits(dir.path(), 300, 3);
        for i in 0..40 {
            logger.log(&ev(LogLevel::Info, &format!("message number {i:03}"))).unwrap();
        }
        assert!(logger.file().exists());
        assert!(dir.path().join("sync.log.1").exists());
        assert!(dir.path().join("sync.log.2").exists());
        assert!(!dir.path().join("sync.log.3").exists());
        for n in ["sync.log", "sync.log.1", "sync.log.2"] {
            let len = fs::metadata(dir.path().join(n)).unwrap().len();
            assert!(len <= 300, "{n} is {len} bytes");
        }
        // Newest event survives, the very first one was rotated away.
        let all = logger.recent(1000, LogLevel::Info).unwrap();
        assert_eq!(all[0].message, "message number 039");
        assert!(all.iter().all(|e| e.message != "message number 000"));
        // Newest first ordering across files.
        let nums: Vec<String> = all.iter().map(|e| e.message.clone()).collect();
        let mut sorted = nums.clone();
        sorted.sort_by(|a, b| b.cmp(a));
        assert_eq!(nums, sorted);
    }

    /// `recent` honours the limit and the minimum level.
    #[test]
    fn recent_filters_by_level_and_limit() {
        let dir = tempfile::tempdir().unwrap();
        let logger = Logger::new(dir.path());
        logger.log(&ev(LogLevel::Info, "i1")).unwrap();
        logger.log(&ev(LogLevel::Warn, "w1")).unwrap();
        logger.log(&ev(LogLevel::Error, "e1")).unwrap();
        logger.log(&ev(LogLevel::Info, "i2")).unwrap();

        let msgs = |v: Vec<LogEvent>| v.into_iter().map(|e| e.message).collect::<Vec<_>>();
        assert_eq!(msgs(logger.recent(10, LogLevel::Info).unwrap()), ["i2", "e1", "w1", "i1"]);
        assert_eq!(msgs(logger.recent(10, LogLevel::Warn).unwrap()), ["e1", "w1"]);
        assert_eq!(msgs(logger.recent(10, LogLevel::Error).unwrap()), ["e1"]);
        assert_eq!(msgs(logger.recent(2, LogLevel::Info).unwrap()), ["i2", "e1"]);
        assert!(Logger::new(&dir.path().join("none")).recent(5, LogLevel::Info).unwrap().is_empty());
    }
}
