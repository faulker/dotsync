//! dotsync-core: dotfile store, config, paths, and (later) link engine,
//! installer, sync targets and sync engine. Platform front ends (CLI and
//! the macOS app) stay thin and call into this crate.

// UniFFI's derives expect the scaffolding (UniFfiTag) at the crate root.
#[cfg(feature = "ffi")]
uniffi::setup_scaffolding!();

pub mod app;
pub mod approval;
pub mod config;
pub mod github;
pub mod install;
pub mod keychain;
pub mod link;
pub mod log;
pub mod paths;
pub mod sync;
pub mod target;
pub mod template;
pub mod wizard;

pub use app::{Dotsync, DotsyncError, ProfileSource};
pub use config::{Config, SyncConfig, TargetConfig};
pub use paths::{expand_tilde, Paths};

use std::path::PathBuf;

/// Errors surfaced by dotsync-core. Library paths never panic; every
/// fallible operation returns one of these.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The config file does not exist yet.
    #[error("config file not found at {0}; run `dotsync install` (or create it with at least `machine_name = \"...\"`)")]
    ConfigNotFound(PathBuf),
    /// The config file could not be parsed or is missing a required key.
    #[error("invalid config {path}: {message}")]
    ConfigInvalid {
        /// File that failed to parse.
        path: PathBuf,
        /// Parser message, which names the offending key.
        message: String,
    },
    /// The config could not be serialized.
    #[error("could not serialize config: {0}")]
    Serialize(String),
    /// The host name could not be determined for a first-run default.
    #[error("could not determine host name; set `machine_name` in the config manually")]
    HostName,
    /// $HOME is not set, so default paths cannot be resolved.
    #[error("HOME is not set; pass --root or set HOME")]
    NoHome,
    /// A sync target operation failed.
    #[error("target {id}: {message}")]
    Target {
        /// Target id.
        id: String,
        /// What went wrong.
        message: String,
    },
    /// A Keychain operation failed.
    #[error("keychain error: {0}")]
    Keychain(String),
    /// A tool template failed to parse or validate.
    #[error("invalid template {path}: {message}")]
    TemplateInvalid {
        /// Template file at fault.
        path: PathBuf,
        /// What is wrong.
        message: String,
    },
    /// The link engine refused an unsafe or impossible operation.
    #[error("{path}: {message}")]
    Link {
        /// Path involved.
        path: PathBuf,
        /// Why the operation was refused.
        message: String,
    },
    /// `adopt` found an existing store entry and `force` was not set.
    #[error("store entry {0} already exists; pass --force to back it up and replace it")]
    StoreExists(PathBuf),
    /// The sync state DB failed.
    #[error("sync state DB error: {0}")]
    State(String),
    /// A sync pass or conflict resolution failed.
    #[error("sync error: {0}")]
    Sync(String),
    /// Installing a tool failed (download, GitHub release lookup, extraction).
    #[error("install error: {0}")]
    Install(String),
    /// An I/O operation failed.
    #[error("I/O error at {path}: {source}")]
    Io {
        /// Path involved.
        path: PathBuf,
        /// Underlying error.
        source: std::io::Error,
    },
}

/// Convenience result alias for the core crate.
pub type Result<T> = std::result::Result<T, Error>;
