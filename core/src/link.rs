//! Link engine: connects live config paths to the dotsync store.
//!
//! Link-strategy entries make the live path a symlink into
//! `store/<tool>/<entry.store>`. Copy-strategy entries keep a real file or
//! dir at the live path and record a content hash (in `Paths::copy_hashes`)
//! so drift can be detected.
//!
//! Safety rules this module follows (it is the data-loss-sensitive part):
//! - Real live data is never deleted. It is renamed to
//!   `<live>.dotsync-bak-<unix_ts>` before anything takes its place.
//! - The only removal in this file is [`remove_symlink`], which re-checks
//!   with `symlink_metadata` that the path is a symlink right before removing
//!   it. Removing a symlink never touches the data it points at.
//! - Store data is never removed. `adopt --force` renames the old store entry
//!   to `<store>.dotsync-bak-<unix_ts>`.
//! - Copies are staged in a `.dotsync-tmp-*` sibling, verified by hash, and
//!   only then renamed into place.
//! - `dry_run` makes no filesystem changes at all, including the hash file.
//!
//! The entry `kind` is not enforced here; the engine works from what is
//! actually on disk.

use crate::paths::expand_tilde_with;
use crate::template::{ConfigEntry, Strategy, Tool};
use crate::{Error, Paths, Result};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

/// What a link-engine operation did (or would do in a dry run).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkAction {
    /// Live is already the correct symlink (or our symlink, for adopt). No change.
    AlreadyLinked,
    /// A new symlink was created at the live path.
    Linked,
    /// A symlink pointing elsewhere was replaced with one into the store.
    ReplacedSymlink,
    /// Copy strategy: the store content was copied to the live path.
    CopiedToLive,
    /// Copy strategy: live and store content are already identical. No copy.
    InSync,
    /// The store entry does not exist, so nothing was done.
    MissingStore,
    /// The live entry was moved (or, for copy strategy, copied) into the store.
    Adopted,
    /// Our symlink was replaced with a real copy of the store content.
    Unlinked,
    /// Unlink found no dotsync symlink at the live path. No change.
    NotLinked,
}

/// Report for one `link`, `adopt` or `unlink` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkOutcome {
    /// Tool name.
    pub tool: String,
    /// Expanded live path.
    pub live: PathBuf,
    /// Store path for the entry.
    pub store: PathBuf,
    /// What happened.
    pub action: LinkAction,
    /// Where a pre-existing real live entry was (or would be) moved.
    pub live_backup: Option<PathBuf>,
    /// Where a pre-existing store entry was (or would be) moved (adopt with force).
    pub store_backup: Option<PathBuf>,
    /// Target of a symlink that was (or would be) replaced.
    pub old_target: Option<PathBuf>,
    /// True when nothing was actually changed on disk.
    pub dry_run: bool,
}

/// State of one entry on disk.
///
/// Copy strategy reports `Copied` when live, store and the recorded hash all
/// agree, `Drifted` when the live content differs from the recorded hash,
/// and `Stale` when live still matches the recorded hash but the store has
/// changed since (re-run `link` to refresh live). A copy entry with no
/// recorded hash is `Copied` if live equals store, otherwise `Conflict`.
/// A symlink at a copy-strategy live path is `WrongTarget`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryStatus {
    /// Link strategy: live is a symlink to the store entry.
    Linked,
    /// Copy strategy: live is a real copy in sync with the store.
    Copied,
    /// The store entry does not exist.
    MissingStore,
    /// The store entry exists but nothing is at the live path.
    MissingLive,
    /// Live holds real data that is not managed (link strategy), or an
    /// untracked copy that differs from the store (copy strategy).
    Conflict,
    /// Live is a symlink, but not to the store entry.
    WrongTarget,
    /// Copy strategy: live was edited since the last recorded copy.
    Drifted,
    /// Copy strategy: the store changed since the last copy; live is unedited.
    Stale,
}

/// What `import_folder` did for one entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportAction {
    /// The source was copied into the store.
    Imported,
    /// The store entry already exists; it was left untouched.
    StoreExists,
    /// `folder/<import_from>` does not exist.
    SourceMissing,
}

/// Report for one entry of an `import_folder` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportOutcome {
    /// Tool name.
    pub tool: String,
    /// Source path inside the import folder.
    pub source: PathBuf,
    /// Destination store path.
    pub store: PathBuf,
    /// What happened.
    pub action: ImportAction,
    /// True when nothing was actually changed on disk.
    pub dry_run: bool,
}

/// What occupies a live path, examined without following symlinks.
enum Live {
    /// Nothing there.
    Missing,
    /// A symlink, with its raw target.
    Symlink(PathBuf),
    /// A real file or directory.
    Real,
}

/// Wraps an I/O error with the path it concerns.
fn io(path: &Path, source: std::io::Error) -> Error {
    Error::Io { path: path.to_path_buf(), source }
}

/// Builds a link-engine error for `path`.
fn refuse(path: &Path, message: impl Into<String>) -> Error {
    Error::Link { path: path.to_path_buf(), message: message.into() }
}

/// Resolves an entry to `(live, store)`. `~` expands against `paths.home`;
/// a live path that is still relative after expansion is rejected.
pub fn entry_paths(paths: &Paths, tool: &Tool, entry: &ConfigEntry) -> Result<(PathBuf, PathBuf)> {
    let live = expand_tilde_with(&entry.live, &paths.home);
    if !live.is_absolute() {
        return Err(refuse(&live, "live path must be absolute or start with ~ or $HOME"));
    }
    let store = paths.store_dir.join(tool.profile_store_folder()).join(&entry.store);
    Ok((live, store))
}

/// Examines `path` without following symlinks.
fn probe(path: &Path) -> Result<Live> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => {
            Ok(Live::Symlink(fs::read_link(path).map_err(|e| io(path, e))?))
        }
        Ok(_) => Ok(Live::Real),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Live::Missing),
        Err(e) => Err(io(path, e)),
    }
}

/// True if anything (including a dangling symlink) exists at `path`.
fn occupied(path: &Path) -> Result<bool> {
    Ok(!matches!(probe(path)?, Live::Missing))
}

/// True if `path` resolves (following symlinks) to an existing file or dir.
fn present(path: &Path) -> Result<bool> {
    match fs::metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(io(path, e)),
    }
}

/// True if the symlink at `live` with raw target `target` points at `store`.
/// Relative targets resolve against the live parent; canonical forms are
/// compared too so `/var` vs `/private/var` style aliases still match.
fn points_to(live: &Path, target: &Path, store: &Path) -> bool {
    let abs = match live.parent() {
        Some(parent) if target.is_relative() => parent.join(target),
        _ => target.to_path_buf(),
    };
    if abs == store {
        return true;
    }
    match (fs::canonicalize(&abs), fs::canonicalize(store)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Current Unix time in seconds.
fn unix_ts() -> Result<u64> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .map_err(|e| refuse(Path::new("."), format!("system clock is before 1970: {e}")))
}

/// Returns an unused sibling path `<path>.<tag>-<unix_ts>[-n]`.
fn unique_sibling(path: &Path, tag: &str) -> Result<PathBuf> {
    let name = path
        .file_name()
        .ok_or_else(|| refuse(path, "path has no file name"))?
        .to_string_lossy()
        .into_owned();
    let base = format!("{name}.{tag}-{}", unix_ts()?);
    let mut candidate = path.with_file_name(&base);
    let mut n = 1;
    while occupied(&candidate)? {
        candidate = path.with_file_name(format!("{base}-{n}"));
        n += 1;
    }
    Ok(candidate)
}

/// Picks a `.dotsync-bak-*` name for `path` and, unless `dry_run`, renames
/// `path` to it. Returns the backup path.
fn backup(path: &Path, dry_run: bool) -> Result<PathBuf> {
    let dest = unique_sibling(path, "dotsync-bak")?;
    if !dry_run {
        fs::rename(path, &dest).map_err(|e| io(path, e))?;
    }
    Ok(dest)
}

/// Removes `path` only if it is a symlink; anything else is an error.
/// This is the single removal site in the link engine.
fn remove_symlink(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path).map_err(|e| io(path, e))?;
    if !meta.file_type().is_symlink() {
        return Err(refuse(path, "refusing to remove: not a symlink"));
    }
    // Safe: verified just above to be a symlink. remove_file deletes the link
    // itself (even if it points at a dir) and never the data it points at.
    fs::remove_file(path).map_err(|e| io(path, e))
}

/// Creates the parent directory of `path` if needed.
fn ensure_parent(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| io(parent, e))?;
    }
    Ok(())
}

/// Creates a symlink at `live` pointing at `store`, creating parents first.
fn make_symlink(store: &Path, live: &Path) -> Result<()> {
    ensure_parent(live)?;
    std::os::unix::fs::symlink(store, live).map_err(|e| io(live, e))
}

/// SHA-256 over a file or a directory tree, as lowercase hex. The top level
/// follows symlinks; nested symlinks contribute their target, not content.
pub fn hash_path(path: &Path) -> Result<String> {
    let mut hasher = Sha256::new();
    hash_into(path, Path::new(""), &mut hasher, true)?;
    let mut hex = String::with_capacity(64);
    for b in hasher.finalize().iter() {
        let _ = write!(hex, "{b:02x}");
    }
    Ok(hex)
}

/// Feeds `path` (named `rel` within the tree) into `hasher`, recursing into
/// directories in sorted order.
fn hash_into(path: &Path, rel: &Path, hasher: &mut Sha256, follow: bool) -> Result<()> {
    let meta = if follow { fs::metadata(path) } else { fs::symlink_metadata(path) }.map_err(|e| io(path, e))?;
    let rel_bytes = rel.as_os_str().as_encoded_bytes();
    if meta.file_type().is_symlink() {
        let target = fs::read_link(path).map_err(|e| io(path, e))?;
        hasher.update(b"L\0");
        hasher.update(rel_bytes);
        hasher.update(b"\0");
        hasher.update(target.as_os_str().as_encoded_bytes());
        hasher.update(b"\0");
    } else if meta.is_dir() {
        hasher.update(b"D\0");
        hasher.update(rel_bytes);
        hasher.update(b"\0");
        let mut names: Vec<_> = fs::read_dir(path)
            .map_err(|e| io(path, e))?
            .map(|e| e.map(|e| e.file_name()))
            .collect::<std::io::Result<_>>()
            .map_err(|e| io(path, e))?;
        names.sort();
        for name in names {
            hash_into(&path.join(&name), &rel.join(&name), hasher, false)?;
        }
    } else {
        let data = fs::read(path).map_err(|e| io(path, e))?;
        hasher.update(b"F\0");
        hasher.update(rel_bytes);
        hasher.update(b"\0");
        hasher.update((data.len() as u64).to_le_bytes());
        hasher.update(&data);
    }
    Ok(())
}

/// Copies `src` to the new path `dst` (file, dir tree or symlink). The top
/// level follows symlinks; nested symlinks are recreated as symlinks.
fn copy_tree(src: &Path, dst: &Path, follow: bool) -> Result<()> {
    let meta = if follow { fs::metadata(src) } else { fs::symlink_metadata(src) }.map_err(|e| io(src, e))?;
    if meta.file_type().is_symlink() {
        let target = fs::read_link(src).map_err(|e| io(src, e))?;
        std::os::unix::fs::symlink(target, dst).map_err(|e| io(dst, e))?;
    } else if meta.is_dir() {
        fs::create_dir(dst).map_err(|e| io(dst, e))?;
        for item in fs::read_dir(src).map_err(|e| io(src, e))? {
            let item = item.map_err(|e| io(src, e))?;
            copy_tree(&item.path(), &dst.join(item.file_name()), false)?;
        }
        fs::set_permissions(dst, meta.permissions()).map_err(|e| io(dst, e))?;
    } else {
        fs::copy(src, dst).map_err(|e| io(src, e))?;
    }
    Ok(())
}

/// Copies `src` into a fresh `.dotsync-tmp-*` sibling of `beside` and checks
/// the copy hashes the same as `src`. Returns the staged path. On a failed
/// verification the staged copy is left in place for inspection.
fn stage_copy(src: &Path, beside: &Path) -> Result<PathBuf> {
    ensure_parent(beside)?;
    let tmp = unique_sibling(beside, "dotsync-tmp")?;
    copy_tree(src, &tmp, true)?;
    if hash_path(src)? != hash_path(&tmp)? {
        return Err(refuse(&tmp, format!("copy of {} failed verification; partial copy left here", src.display())));
    }
    Ok(tmp)
}

/// Replaces the symlink at `live` with a real, verified copy of `src`.
/// The copy is staged first, so the symlink is only removed once it exists.
fn replace_symlink_with_copy(src: &Path, live: &Path) -> Result<()> {
    let tmp = stage_copy(src, live)?;
    remove_symlink(live)?;
    fs::rename(&tmp, live).map_err(|e| io(&tmp, e))
}

/// Checks that a foreign symlink at `live` (raw target `target`) can be
/// followed by adopt: its target must exist and must not be inside the
/// dotsync store, where another entry may own it.
fn check_followable(paths: &Paths, live: &Path, target: &Path) -> Result<()> {
    let resolved = fs::canonicalize(live).map_err(|_| {
        refuse(live, format!("live is a symlink to {}, which does not exist; nothing to adopt", target.display()))
    })?;
    if let Ok(store_root) = fs::canonicalize(&paths.store_dir) {
        if resolved.starts_with(&store_root) {
            return Err(refuse(live, format!("live is a symlink into the dotsync store ({}); refusing to adopt it", resolved.display())));
        }
    }
    Ok(())
}

/// Copies `src` to `dst` (which must not exist) via a verified staged copy.
fn copy_into_place(src: &Path, dst: &Path) -> Result<()> {
    if occupied(dst)? {
        return Err(refuse(dst, "refusing to overwrite an existing path"));
    }
    let tmp = stage_copy(src, dst)?;
    fs::rename(&tmp, dst).map_err(|e| io(&tmp, e))
}

/// Loads the recorded copy-strategy hashes, keyed by live path.
fn load_hashes(paths: &Paths) -> Result<BTreeMap<String, String>> {
    let file = &paths.copy_hashes;
    match fs::read_to_string(file) {
        Ok(text) => serde_json::from_str(&text).map_err(|e| refuse(file, format!("invalid hash file: {e}"))),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(io(file, e)),
    }
}

/// Returns the recorded hash for `live`, if any.
fn recorded_hash(paths: &Paths, live: &Path) -> Result<Option<String>> {
    Ok(load_hashes(paths)?.remove(live.to_string_lossy().as_ref()))
}

/// Records `hash` for `live`, writing the hash file atomically. Skips the
/// write when the value is unchanged.
fn save_hash(paths: &Paths, live: &Path, hash: &str) -> Result<()> {
    let mut map = load_hashes(paths)?;
    let key = live.to_string_lossy().into_owned();
    if map.get(&key).map(String::as_str) == Some(hash) {
        return Ok(());
    }
    map.insert(key, hash.to_string());
    let file = &paths.copy_hashes;
    let text = serde_json::to_string_pretty(&map).map_err(|e| Error::Serialize(e.to_string()))?;
    ensure_parent(file)?;
    let tmp = file.with_extension("json.tmp");
    fs::write(&tmp, text).map_err(|e| io(&tmp, e))?;
    fs::rename(&tmp, file).map_err(|e| io(file, e))
}

impl LinkOutcome {
    /// Starts an outcome with no backups recorded.
    fn new(tool: &Tool, live: &Path, store: &Path, action: LinkAction, dry_run: bool) -> Self {
        LinkOutcome {
            tool: tool.name.clone(),
            live: live.to_path_buf(),
            store: store.to_path_buf(),
            action,
            live_backup: None,
            store_backup: None,
            old_target: None,
            dry_run,
        }
    }
}

/// Connects the live path to the store entry.
///
/// Link strategy: no-op if the correct symlink exists; replaces a symlink
/// that points elsewhere; renames real data to `<live>.dotsync-bak-<ts>`
/// first; then creates the symlink (and missing parent dirs).
/// Copy strategy: no-op if live content equals the store; otherwise backs up
/// real live data, copies the store to live and records the hash.
/// A missing store entry returns `MissingStore` and changes nothing.
pub fn link(paths: &Paths, tool: &Tool, entry: &ConfigEntry, dry_run: bool) -> Result<LinkOutcome> {
    let (live, store) = entry_paths(paths, tool, entry)?;
    let mut out = LinkOutcome::new(tool, &live, &store, LinkAction::MissingStore, dry_run);
    if !present(&store)? {
        return Ok(out);
    }
    match entry.strategy {
        Strategy::Link => link_symlink(&mut out)?,
        Strategy::Copy => link_copy(paths, &mut out)?,
    }
    Ok(out)
}

/// Link-strategy half of [`link`]; the store is known to exist.
fn link_symlink(out: &mut LinkOutcome) -> Result<()> {
    let (live, store, dry) = (out.live.clone(), out.store.clone(), out.dry_run);
    let action = match probe(&live)? {
        Live::Symlink(t) if points_to(&live, &t, &store) => {
            out.action = LinkAction::AlreadyLinked;
            return Ok(());
        }
        Live::Symlink(t) => {
            out.old_target = Some(t);
            if !dry {
                remove_symlink(&live)?;
            }
            LinkAction::ReplacedSymlink
        }
        Live::Real => {
            out.live_backup = Some(backup(&live, dry)?);
            LinkAction::Linked
        }
        Live::Missing => LinkAction::Linked,
    };
    out.action = action;
    if !dry {
        make_symlink(&store, &live)?;
    }
    Ok(())
}

/// Copy-strategy half of [`link`]; the store is known to exist.
fn link_copy(paths: &Paths, out: &mut LinkOutcome) -> Result<()> {
    let (live, store, dry) = (out.live.clone(), out.store.clone(), out.dry_run);
    let store_hash = hash_path(&store)?;
    match probe(&live)? {
        Live::Missing => {}
        Live::Symlink(t) => {
            out.old_target = Some(t);
            if !dry {
                remove_symlink(&live)?;
            }
        }
        Live::Real => {
            if hash_path(&live)? == store_hash {
                out.action = LinkAction::InSync;
                if !dry {
                    save_hash(paths, &live, &store_hash)?;
                }
                return Ok(());
            }
            out.live_backup = Some(backup(&live, dry)?);
        }
    }
    if !dry {
        copy_into_place(&store, &live)?;
        save_hash(paths, &live, &store_hash)?;
    }
    out.action = LinkAction::CopiedToLive;
    Ok(())
}

/// Takes an existing live file or dir under management.
///
/// The live path must be real data; our own symlink is a no-op and any other
/// symlink or a missing path is an error. An existing store entry is refused
/// unless `force`, which renames it to `<store>.dotsync-bak-<ts>` first.
/// Link strategy moves live into the store (rename; across devices it makes
/// a verified copy and keeps the original as `<live>.dotsync-bak-<ts>`
/// rather than deleting it) and then symlinks live to it. Copy strategy
/// copies live into the store, records the hash and leaves live in place.
pub fn adopt(paths: &Paths, tool: &Tool, entry: &ConfigEntry, force: bool, dry_run: bool) -> Result<LinkOutcome> {
    let (live, store) = entry_paths(paths, tool, entry)?;
    let mut out = LinkOutcome::new(tool, &live, &store, LinkAction::Adopted, dry_run);
    // A symlink pointing somewhere other than the store is followed: its
    // content is copied into the store and the original target is left alone.
    let followed = match probe(&live)? {
        Live::Missing => return Err(refuse(&live, "nothing to adopt: live path does not exist")),
        Live::Symlink(t) if entry.strategy == Strategy::Link && points_to(&live, &t, &store) => {
            out.action = LinkAction::AlreadyLinked;
            return Ok(out);
        }
        Live::Symlink(t) => {
            check_followable(paths, &live, &t)?;
            out.old_target = Some(t);
            true
        }
        Live::Real => false,
    };
    let store_taken = occupied(&store)?;
    let live_hash = match entry.strategy {
        Strategy::Copy => Some(hash_path(&live)?),
        Strategy::Link => None,
    };
    if let Some(h) = &live_hash {
        if store_taken && present(&store)? && hash_path(&store)? == *h {
            if !followed {
                out.action = LinkAction::InSync;
            }
            if !dry_run {
                if followed {
                    replace_symlink_with_copy(&store, &live)?;
                }
                save_hash(paths, &live, h)?;
            }
            return Ok(out);
        }
    }
    if store_taken {
        if !force {
            return Err(Error::StoreExists(store));
        }
        out.store_backup = Some(backup(&store, dry_run)?);
    }
    if dry_run {
        return Ok(out);
    }
    match live_hash {
        Some(h) => {
            copy_into_place(&live, &store)?;
            if followed {
                replace_symlink_with_copy(&store, &live)?;
            }
            save_hash(paths, &live, &h)?;
        }
        None if followed => {
            copy_into_place(&live, &store)?;
            remove_symlink(&live)?;
            make_symlink(&store, &live)?;
        }
        None => {
            ensure_parent(&store)?;
            match fs::rename(&live, &store) {
                Ok(()) => {}
                Err(e) if e.kind() == ErrorKind::CrossesDevices => {
                    copy_into_place(&live, &store)?;
                    // Verified copy is in the store; keep the original as a
                    // backup instead of deleting real live data.
                    out.live_backup = Some(backup(&live, false)?);
                }
                Err(e) => return Err(io(&live, e)),
            }
            make_symlink(&store, &live)?;
        }
    }
    Ok(out)
}

/// Replaces our symlink at the live path with a real copy of the store
/// content (staged and verified before the symlink is removed). Anything
/// else at the live path is left alone and reported as `NotLinked`.
pub fn unlink(paths: &Paths, tool: &Tool, entry: &ConfigEntry, dry_run: bool) -> Result<LinkOutcome> {
    let (live, store) = entry_paths(paths, tool, entry)?;
    let mut out = LinkOutcome::new(tool, &live, &store, LinkAction::NotLinked, dry_run);
    let Live::Symlink(t) = probe(&live)? else { return Ok(out) };
    if !points_to(&live, &t, &store) {
        return Ok(out);
    }
    if !present(&store)? {
        return Err(refuse(&store, "store entry is missing; nothing to copy back, symlink left in place"));
    }
    if !dry_run {
        replace_symlink_with_copy(&store, &live)?;
    }
    out.action = LinkAction::Unlinked;
    Ok(out)
}

/// Reports the on-disk state of one entry. See [`EntryStatus`] for how the
/// copy strategy maps onto the variants.
pub fn status(paths: &Paths, tool: &Tool, entry: &ConfigEntry) -> Result<EntryStatus> {
    let (live, store) = entry_paths(paths, tool, entry)?;
    if !present(&store)? {
        return Ok(EntryStatus::MissingStore);
    }
    let state = match probe(&live)? {
        Live::Missing => return Ok(EntryStatus::MissingLive),
        Live::Symlink(t) => {
            let ours = entry.strategy == Strategy::Link && points_to(&live, &t, &store);
            return Ok(if ours { EntryStatus::Linked } else { EntryStatus::WrongTarget });
        }
        Live::Real => entry.strategy,
    };
    if state == Strategy::Link {
        return Ok(EntryStatus::Conflict);
    }
    let live_hash = hash_path(&live)?;
    let store_hash = hash_path(&store)?;
    Ok(match recorded_hash(paths, &live)? {
        None if live_hash == store_hash => EntryStatus::Copied,
        None => EntryStatus::Conflict,
        Some(r) if live_hash != r => EntryStatus::Drifted,
        Some(r) if store_hash != r => EntryStatus::Stale,
        Some(_) => EntryStatus::Copied,
    })
}

/// Copy strategy only: when the live content was edited since the last
/// recorded copy (`Drifted`), copies live into the store and records the new
/// hash. The old store entry is renamed to `<store>.dotsync-bak-<ts>` (never
/// synced), and the live path is only read. Returns true if the store changed.
pub fn copy_back(paths: &Paths, tool: &Tool, entry: &ConfigEntry) -> Result<bool> {
    if entry.strategy != Strategy::Copy || status(paths, tool, entry)? != EntryStatus::Drifted {
        return Ok(false);
    }
    let (live, store) = entry_paths(paths, tool, entry)?;
    let hash = hash_path(&live)?;
    backup(&store, false)?;
    copy_into_place(&live, &store)?;
    save_hash(paths, &live, &hash)?;
    Ok(true)
}

/// Seeds `tool`'s store entry (a new or replaced profile) from what this
/// Mac has at the live path. A symlink is followed, so a live path linked to
/// another profile copies that profile's content. Returns false, changing
/// nothing, when nothing is at the live path. An existing store entry is
/// renamed to `<store>.dotsync-bak-<ts>` first; live is only read.
pub fn seed_from_live(paths: &Paths, tool: &Tool, entry: &ConfigEntry) -> Result<bool> {
    let (live, store) = entry_paths(paths, tool, entry)?;
    seed(&live, &store)
}

/// Seeds `to`'s store entry from `from`'s (cloning another profile of the
/// same tool). Returns false when `from` has no such entry. An existing
/// store entry is renamed to `<store>.dotsync-bak-<ts>` first.
pub fn seed_from_profile(paths: &Paths, from: &Tool, to: &Tool, entry: &ConfigEntry) -> Result<bool> {
    let (_, source) = entry_paths(paths, from, entry)?;
    let (_, store) = entry_paths(paths, to, entry)?;
    seed(&source, &store)
}

/// Copies `source` (followed if a symlink) to `store`, backing up anything
/// already at `store`. False when `source` does not exist.
fn seed(source: &Path, store: &Path) -> Result<bool> {
    if !present(source)? {
        return Ok(false);
    }
    // Live already links to this very store entry: it is its own seed.
    if let (Ok(a), Ok(b)) = (fs::canonicalize(source), fs::canonicalize(store)) {
        if a == b {
            return Ok(true);
        }
    }
    if occupied(store)? {
        backup(store, false)?;
    }
    copy_into_place(source, store)?;
    Ok(true)
}

/// One-time seed of the store from an existing backup folder. For every
/// entry with `import_from`, copies `folder/<import_from>` to the entry's
/// store path unless something is already there (never overwrites). The
/// source folder is only read.
pub fn import_folder(paths: &Paths, tools: &[Tool], folder: &Path, dry_run: bool) -> Result<Vec<ImportOutcome>> {
    let mut outcomes = Vec::new();
    for tool in tools {
        for entry in &tool.config {
            let Some(name) = &entry.import_from else { continue };
            let rel = Path::new(name);
            if name.is_empty() || !rel.components().all(|c| matches!(c, Component::Normal(_))) {
                return Err(refuse(rel, format!("import_from {name:?} in tool {:?} must be a relative path without '..'", tool.name)));
            }
            let source = folder.join(rel);
            let store = paths.store_dir.join(tool.profile_store_folder()).join(&entry.store);
            let action = if occupied(&store)? {
                ImportAction::StoreExists
            } else if !present(&source)? {
                ImportAction::SourceMissing
            } else {
                if !dry_run {
                    copy_into_place(&source, &store)?;
                }
                ImportAction::Imported
            };
            outcomes.push(ImportOutcome { tool: tool.name.clone(), source, store, action, dry_run });
        }
    }
    Ok(outcomes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::template::InstallSpec;
    use tempfile::TempDir;

    /// Makes a temp root and its Paths.
    fn setup() -> (TempDir, Paths) {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::with_root(dir.path());
        (dir, paths)
    }

    /// Builds a config entry.
    fn entry(live: &str, store: &str, strategy: Strategy) -> ConfigEntry {
        ConfigEntry { live: live.into(), store: store.into(), strategy, kind: None, import_from: None }
    }

    /// Builds a tool named `t` with the given entries.
    fn tool(config: Vec<ConfigEntry>) -> Tool {
        Tool { name: "t".into(), description: None, category: None, store_folder: None, install: InstallSpec::None, check: None, config, post_install: vec![], setup: None, profile: None }
    }

    /// Writes `content` to `path`, creating parents.
    fn write(path: &Path, content: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    /// Store path for `tool` entry `store`.
    fn store_of(paths: &Paths, store: &str) -> PathBuf {
        paths.store_dir.join("t").join(store)
    }

    /// Captures every path under `root` with its type and content, without
    /// following symlinks.
    fn snapshot(root: &Path) -> BTreeMap<PathBuf, String> {
        let mut out = BTreeMap::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(p) = stack.pop() {
            let m = fs::symlink_metadata(&p).unwrap();
            let rel = p.strip_prefix(root).unwrap().to_path_buf();
            if m.file_type().is_symlink() {
                out.insert(rel, format!("L:{}", fs::read_link(&p).unwrap().display()));
            } else if m.is_dir() {
                out.insert(rel, "D".into());
                for e in fs::read_dir(&p).unwrap() {
                    stack.push(e.unwrap().path());
                }
            } else {
                out.insert(rel, format!("F:{}", String::from_utf8_lossy(&fs::read(&p).unwrap())));
            }
        }
        out
    }

    /// Lists backup siblings of `path`.
    fn backups(path: &Path) -> Vec<PathBuf> {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with(&format!("{name}.dotsync-bak-")))
            .collect()
    }

    /// link creates the symlink (and parents); a second link is a no-op.
    #[test]
    fn link_creates_symlink_then_noop() {
        let (dir, paths) = setup();
        let e = entry("~/.config/app/conf", "conf", Strategy::Link);
        let t = tool(vec![e.clone()]);
        write(&store_of(&paths, "conf"), "hello");
        let out = link(&paths, &t, &e, false).unwrap();
        assert_eq!(out.action, LinkAction::Linked);
        let live = dir.path().join(".config/app/conf");
        assert_eq!(out.live, live);
        assert_eq!(fs::read_link(&live).unwrap(), store_of(&paths, "conf"));
        assert_eq!(fs::read_to_string(&live).unwrap(), "hello");
        let before = snapshot(dir.path());
        assert_eq!(link(&paths, &t, &e, false).unwrap().action, LinkAction::AlreadyLinked);
        assert_eq!(snapshot(dir.path()), before);
    }

    /// A real live file is renamed to *.dotsync-bak-* with content preserved.
    #[test]
    fn link_backs_up_real_file() {
        let (dir, paths) = setup();
        let e = entry("~/rc", "rc", Strategy::Link);
        let t = tool(vec![e.clone()]);
        write(&store_of(&paths, "rc"), "store");
        let live = dir.path().join("rc");
        write(&live, "mine");
        let out = link(&paths, &t, &e, false).unwrap();
        assert_eq!(out.action, LinkAction::Linked);
        let bak = out.live_backup.unwrap();
        assert!(bak.file_name().unwrap().to_string_lossy().starts_with("rc.dotsync-bak-"));
        assert_eq!(fs::read_to_string(&bak).unwrap(), "mine");
        assert_eq!(backups(&live), vec![bak]);
        assert!(fs::symlink_metadata(&live).unwrap().file_type().is_symlink());
    }

    /// Backup names stay unique when a backup with the same timestamp exists.
    #[test]
    fn backup_names_are_unique() {
        let (dir, _paths) = setup();
        let p = dir.path().join("f");
        write(&p, "1");
        let a = backup(&p, false).unwrap();
        write(&p, "2");
        let b = backup(&p, false).unwrap();
        assert_ne!(a, b);
        assert_eq!(fs::read_to_string(a).unwrap(), "1");
        assert_eq!(fs::read_to_string(b).unwrap(), "2");
    }

    /// A symlink pointing elsewhere is replaced; its old target is untouched.
    #[test]
    fn link_replaces_wrong_symlink() {
        let (dir, paths) = setup();
        let e = entry("~/rc", "rc", Strategy::Link);
        let t = tool(vec![e.clone()]);
        write(&store_of(&paths, "rc"), "store");
        let other = dir.path().join("other");
        write(&other, "other");
        let live = dir.path().join("rc");
        std::os::unix::fs::symlink(&other, &live).unwrap();
        assert_eq!(status(&paths, &t, &e).unwrap(), EntryStatus::WrongTarget);
        let out = link(&paths, &t, &e, false).unwrap();
        assert_eq!(out.action, LinkAction::ReplacedSymlink);
        assert_eq!(out.old_target, Some(other.clone()));
        assert_eq!(fs::read_link(&live).unwrap(), store_of(&paths, "rc"));
        assert_eq!(fs::read_to_string(&other).unwrap(), "other");
    }

    /// Missing store: link reports MissingStore and changes nothing.
    #[test]
    fn link_missing_store() {
        let (dir, paths) = setup();
        let e = entry("~/rc", "rc", Strategy::Link);
        let t = tool(vec![e.clone()]);
        let before = snapshot(dir.path());
        assert_eq!(link(&paths, &t, &e, false).unwrap().action, LinkAction::MissingStore);
        assert_eq!(snapshot(dir.path()), before);
    }

    /// adopt moves a live dir into the store and links it; repeat is a no-op.
    #[test]
    fn adopt_moves_and_links() {
        let (dir, paths) = setup();
        let e = entry("~/.config/app", "app", Strategy::Link);
        let t = tool(vec![e.clone()]);
        let live = dir.path().join(".config/app");
        write(&live.join("a.toml"), "a");
        write(&live.join("sub/b"), "b");
        let out = adopt(&paths, &t, &e, false, false).unwrap();
        assert_eq!(out.action, LinkAction::Adopted);
        let store = store_of(&paths, "app");
        assert_eq!(fs::read_to_string(store.join("sub/b")).unwrap(), "b");
        assert_eq!(fs::read_link(&live).unwrap(), store);
        assert_eq!(status(&paths, &t, &e).unwrap(), EntryStatus::Linked);
        assert_eq!(adopt(&paths, &t, &e, false, false).unwrap().action, LinkAction::AlreadyLinked);
    }

    /// adopt refuses an existing store entry without force and changes nothing.
    #[test]
    fn adopt_refuses_existing_store() {
        let (dir, paths) = setup();
        let e = entry("~/rc", "rc", Strategy::Link);
        let t = tool(vec![e.clone()]);
        write(&store_of(&paths, "rc"), "store");
        write(&dir.path().join("rc"), "live");
        assert_eq!(status(&paths, &t, &e).unwrap(), EntryStatus::Conflict);
        let before = snapshot(dir.path());
        let err = adopt(&paths, &t, &e, false, false).unwrap_err();
        assert!(matches!(err, Error::StoreExists(_)), "{err}");
        assert_eq!(snapshot(dir.path()), before);
    }

    /// adopt with force backs up the old store entry rather than deleting it.
    #[test]
    fn adopt_force_backs_up_store() {
        let (dir, paths) = setup();
        let e = entry("~/rc", "rc", Strategy::Link);
        let t = tool(vec![e.clone()]);
        let store = store_of(&paths, "rc");
        write(&store, "old store");
        write(&dir.path().join("rc"), "live");
        let out = adopt(&paths, &t, &e, true, false).unwrap();
        let bak = out.store_backup.unwrap();
        assert_eq!(fs::read_to_string(&bak).unwrap(), "old store");
        assert_eq!(fs::read_to_string(&store).unwrap(), "live");
        assert_eq!(fs::read_link(dir.path().join("rc")).unwrap(), store);
    }

    /// adopt errors on a missing live path, a dangling symlink, and a
    /// symlink into the store that is not this entry's.
    #[test]
    fn adopt_rejects_missing_dangling_and_store_symlinks() {
        let (dir, paths) = setup();
        let e = entry("~/rc", "rc", Strategy::Link);
        let t = tool(vec![e.clone()]);
        assert!(adopt(&paths, &t, &e, false, false).is_err());
        let rc = dir.path().join("rc");
        std::os::unix::fs::symlink(dir.path().join("gone"), &rc).unwrap();
        assert!(adopt(&paths, &t, &e, true, false).unwrap_err().to_string().contains("does not exist"));
        fs::remove_file(&rc).unwrap();
        write(&store_of(&paths, "other"), "x");
        std::os::unix::fs::symlink(store_of(&paths, "other"), &rc).unwrap();
        let before = snapshot(dir.path());
        assert!(adopt(&paths, &t, &e, true, false).unwrap_err().to_string().contains("dotsync store"));
        assert_eq!(snapshot(dir.path()), before);
    }

    /// adopt follows a foreign symlink to a dir: the content is copied into
    /// the store, live is relinked to the store, and the old target is kept.
    #[test]
    fn adopt_follows_foreign_dir_symlink() {
        let (dir, paths) = setup();
        let e = entry("~/.config/app", "app", Strategy::Link);
        let t = tool(vec![e.clone()]);
        let drive = dir.path().join("Drive/app");
        write(&drive.join("a.toml"), "a");
        write(&drive.join("sub/b"), "b");
        let live = dir.path().join(".config/app");
        fs::create_dir_all(live.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&drive, &live).unwrap();

        let before = snapshot(dir.path());
        let dry = adopt(&paths, &t, &e, false, true).unwrap();
        assert_eq!(dry.action, LinkAction::Adopted);
        assert_eq!(dry.old_target, Some(drive.clone()));
        assert_eq!(snapshot(dir.path()), before);

        let out = adopt(&paths, &t, &e, false, false).unwrap();
        assert_eq!(out.action, LinkAction::Adopted);
        let store = store_of(&paths, "app");
        assert_eq!(fs::read_to_string(store.join("sub/b")).unwrap(), "b");
        assert!(!fs::symlink_metadata(&store).unwrap().file_type().is_symlink());
        assert_eq!(fs::read_link(&live).unwrap(), store);
        assert_eq!(fs::read_to_string(drive.join("a.toml")).unwrap(), "a");
        assert_eq!(status(&paths, &t, &e).unwrap(), EntryStatus::Linked);
    }

    /// adopt follows a chain of symlinks to a file.
    #[test]
    fn adopt_follows_symlink_chain_to_file() {
        let (dir, paths) = setup();
        let e = entry("~/rc", "rc", Strategy::Link);
        let t = tool(vec![e.clone()]);
        let real = dir.path().join("backup/rc.real");
        write(&real, "data");
        let hop = dir.path().join("hop");
        std::os::unix::fs::symlink(&real, &hop).unwrap();
        std::os::unix::fs::symlink(&hop, dir.path().join("rc")).unwrap();
        adopt(&paths, &t, &e, false, false).unwrap();
        let store = store_of(&paths, "rc");
        assert_eq!(fs::read_to_string(&store).unwrap(), "data");
        assert_eq!(fs::read_link(dir.path().join("rc")).unwrap(), store);
        assert_eq!(fs::read_to_string(&real).unwrap(), "data");
    }

    /// Copy strategy: a followed symlink becomes a real copy at live.
    #[test]
    fn adopt_copy_strategy_replaces_symlink_with_copy() {
        let (dir, paths) = setup();
        let e = entry("~/prefs.plist", "prefs.plist", Strategy::Copy);
        let t = tool(vec![e.clone()]);
        let real = dir.path().join("Drive/prefs.plist");
        write(&real, "plist");
        let live = dir.path().join("prefs.plist");
        std::os::unix::fs::symlink(&real, &live).unwrap();
        let out = adopt(&paths, &t, &e, false, false).unwrap();
        assert_eq!(out.action, LinkAction::Adopted);
        assert!(!fs::symlink_metadata(&live).unwrap().file_type().is_symlink());
        assert_eq!(fs::read_to_string(&live).unwrap(), "plist");
        assert_eq!(fs::read_to_string(store_of(&paths, "prefs.plist")).unwrap(), "plist");
        assert_eq!(status(&paths, &t, &e).unwrap(), EntryStatus::Copied);
        assert_eq!(fs::read_to_string(&real).unwrap(), "plist");
    }

    /// unlink leaves a real copy of the store; second unlink is a no-op.
    #[test]
    fn unlink_leaves_real_copy() {
        let (dir, paths) = setup();
        let e = entry("~/.config/app", "app", Strategy::Link);
        let t = tool(vec![e.clone()]);
        let store = store_of(&paths, "app");
        write(&store.join("f"), "data");
        link(&paths, &t, &e, false).unwrap();
        let out = unlink(&paths, &t, &e, false).unwrap();
        assert_eq!(out.action, LinkAction::Unlinked);
        let live = dir.path().join(".config/app");
        assert!(!fs::symlink_metadata(&live).unwrap().file_type().is_symlink());
        assert_eq!(fs::read_to_string(live.join("f")).unwrap(), "data");
        assert_eq!(fs::read_to_string(store.join("f")).unwrap(), "data");
        assert_eq!(unlink(&paths, &t, &e, false).unwrap().action, LinkAction::NotLinked);
    }

    /// Copy strategy: link copies and records a hash, re-link is InSync, a
    /// live edit is Drifted, a store edit is Stale, and re-link backs up.
    #[test]
    fn copy_strategy_drift() {
        let (dir, paths) = setup();
        let e = entry("~/numi.json", "numi.json", Strategy::Copy);
        let t = tool(vec![e.clone()]);
        let store = store_of(&paths, "numi.json");
        let live = dir.path().join("numi.json");
        write(&store, "v1");
        assert_eq!(status(&paths, &t, &e).unwrap(), EntryStatus::MissingLive);
        assert_eq!(link(&paths, &t, &e, false).unwrap().action, LinkAction::CopiedToLive);
        assert!(!fs::symlink_metadata(&live).unwrap().file_type().is_symlink());
        assert_eq!(fs::read_to_string(&live).unwrap(), "v1");
        assert!(load_hashes(&paths).unwrap().contains_key(live.to_string_lossy().as_ref()));
        assert_eq!(status(&paths, &t, &e).unwrap(), EntryStatus::Copied);
        assert_eq!(link(&paths, &t, &e, false).unwrap().action, LinkAction::InSync);

        write(&store, "v2");
        assert_eq!(status(&paths, &t, &e).unwrap(), EntryStatus::Stale);
        write(&live, "edited");
        assert_eq!(status(&paths, &t, &e).unwrap(), EntryStatus::Drifted);
        let out = link(&paths, &t, &e, false).unwrap();
        assert_eq!(out.action, LinkAction::CopiedToLive);
        assert_eq!(fs::read_to_string(out.live_backup.unwrap()).unwrap(), "edited");
        assert_eq!(fs::read_to_string(&live).unwrap(), "v2");
        assert_eq!(status(&paths, &t, &e).unwrap(), EntryStatus::Copied);
    }

    /// copy_back pulls a drifted live edit into the store, keeps live intact,
    /// and does nothing when live is unchanged.
    #[test]
    fn copy_back_drifted() {
        let (dir, paths) = setup();
        let e = entry("~/n.json", "n.json", Strategy::Copy);
        let t = tool(vec![e.clone()]);
        let live = dir.path().join("n.json");
        write(&store_of(&paths, "n.json"), "v1");
        link(&paths, &t, &e, false).unwrap();
        assert!(!copy_back(&paths, &t, &e).unwrap());
        write(&live, "edited");
        assert!(copy_back(&paths, &t, &e).unwrap());
        assert_eq!(fs::read_to_string(store_of(&paths, "n.json")).unwrap(), "edited");
        assert_eq!(fs::read_to_string(&live).unwrap(), "edited");
        assert_eq!(status(&paths, &t, &e).unwrap(), EntryStatus::Copied);
    }

    /// Copy strategy over directories, and adopt copying live into the store.
    #[test]
    fn copy_strategy_dir_adopt() {
        let (dir, paths) = setup();
        let e = entry("~/cfg", "cfg", Strategy::Copy);
        let t = tool(vec![e.clone()]);
        let live = dir.path().join("cfg");
        write(&live.join("x/y"), "y");
        let out = adopt(&paths, &t, &e, false, false).unwrap();
        assert_eq!(out.action, LinkAction::Adopted);
        assert_eq!(fs::read_to_string(store_of(&paths, "cfg").join("x/y")).unwrap(), "y");
        assert_eq!(fs::read_to_string(live.join("x/y")).unwrap(), "y");
        assert_eq!(status(&paths, &t, &e).unwrap(), EntryStatus::Copied);
        assert_eq!(adopt(&paths, &t, &e, false, false).unwrap().action, LinkAction::InSync);
        write(&live.join("x/y"), "changed");
        assert_eq!(status(&paths, &t, &e).unwrap(), EntryStatus::Drifted);
    }

    /// Every EntryStatus variant not covered elsewhere: MissingStore, plus
    /// an untracked differing copy (Conflict) and a symlink on a copy entry.
    #[test]
    fn status_variants() {
        let (dir, paths) = setup();
        let e = entry("~/f", "f", Strategy::Copy);
        let t = tool(vec![e.clone()]);
        assert_eq!(status(&paths, &t, &e).unwrap(), EntryStatus::MissingStore);
        write(&store_of(&paths, "f"), "s");
        write(&dir.path().join("f"), "other");
        assert_eq!(status(&paths, &t, &e).unwrap(), EntryStatus::Conflict);
        fs::rename(dir.path().join("f"), dir.path().join("g")).unwrap();
        std::os::unix::fs::symlink(store_of(&paths, "f"), dir.path().join("f")).unwrap();
        assert_eq!(status(&paths, &t, &e).unwrap(), EntryStatus::WrongTarget);
        let out = link(&paths, &t, &e, false).unwrap();
        assert_eq!(out.action, LinkAction::CopiedToLive);
        assert_eq!(status(&paths, &t, &e).unwrap(), EntryStatus::Copied);
    }

    /// Relative live paths are rejected rather than resolved against cwd.
    #[test]
    fn relative_live_rejected() {
        let (_dir, paths) = setup();
        let e = entry("rel/path", "x", Strategy::Link);
        assert!(link(&paths, &tool(vec![e.clone()]), &e, false).is_err());
    }

    /// import_folder seeds missing store entries, never overwrites, reports a
    /// missing source, and leaves the source folder untouched.
    #[test]
    fn import_folder_seeds() {
        let (dir, paths) = setup();
        let src = dir.path().join("backup");
        write(&src.join("ghostty.cfg"), "g");
        write(&src.join("zed/settings.json"), "z");
        write(&src.join("zsh.zshrc"), "new rc");
        let mk = |store: &str, from: &str| ConfigEntry { import_from: Some(from.into()), ..entry("~/x", store, Strategy::Link) };
        let t = tool(vec![
            mk("config", "ghostty.cfg"),
            mk("zed", "zed"),
            mk("zshrc", "zsh.zshrc"),
            mk("gone", "missing"),
            entry("~/y", "noimport", Strategy::Link),
        ]);
        write(&store_of(&paths, "zshrc"), "existing rc");
        let src_before = snapshot(&src);
        let out = import_folder(&paths, std::slice::from_ref(&t), &src, false).unwrap();
        let actions: Vec<_> = out.iter().map(|o| o.action).collect();
        assert_eq!(
            actions,
            vec![ImportAction::Imported, ImportAction::Imported, ImportAction::StoreExists, ImportAction::SourceMissing]
        );
        assert_eq!(fs::read_to_string(store_of(&paths, "config")).unwrap(), "g");
        assert_eq!(fs::read_to_string(store_of(&paths, "zed/settings.json")).unwrap(), "z");
        assert_eq!(fs::read_to_string(store_of(&paths, "zshrc")).unwrap(), "existing rc");
        assert_eq!(snapshot(&src), src_before);
        let again = import_folder(&paths, std::slice::from_ref(&t), &src, false).unwrap();
        assert!(again.iter().all(|o| o.action != ImportAction::Imported));
    }

    /// Dry runs of link, adopt, unlink and import change nothing on disk,
    /// while still reporting the planned action.
    #[test]
    fn dry_runs_change_nothing() {
        let (dir, paths) = setup();
        let root = dir.path();
        let link_e = entry("~/rc", "rc", Strategy::Link);
        let wrong_e = entry("~/wrong", "wrong", Strategy::Link);
        let copy_e = entry("~/c", "c", Strategy::Copy);
        let adopt_e = entry("~/adopt", "adopt", Strategy::Link);
        let unlink_e = entry("~/un", "un", Strategy::Link);
        let import_e = ConfigEntry { import_from: Some("seed".into()), ..entry("~/i", "i", Strategy::Link) };
        let t = tool(vec![link_e.clone(), wrong_e.clone(), copy_e.clone(), adopt_e.clone(), unlink_e.clone(), import_e]);
        write(&store_of(&paths, "rc"), "s");
        write(&root.join("rc"), "real");
        write(&store_of(&paths, "wrong"), "w");
        std::os::unix::fs::symlink(root.join("rc"), root.join("wrong")).unwrap();
        write(&store_of(&paths, "c"), "c");
        write(&root.join("c"), "different");
        write(&store_of(&paths, "adopt"), "old");
        write(&root.join("adopt/f"), "a");
        write(&store_of(&paths, "un"), "u");
        link(&paths, &t, &unlink_e, false).unwrap();
        write(&root.join("backup/seed"), "seed");
        let before = snapshot(root);

        let o = link(&paths, &t, &link_e, true).unwrap();
        assert_eq!(o.action, LinkAction::Linked);
        assert!(o.live_backup.is_some() && o.dry_run);
        assert_eq!(link(&paths, &t, &wrong_e, true).unwrap().action, LinkAction::ReplacedSymlink);
        assert_eq!(link(&paths, &t, &copy_e, true).unwrap().action, LinkAction::CopiedToLive);
        let o = adopt(&paths, &t, &adopt_e, true, true).unwrap();
        assert_eq!(o.action, LinkAction::Adopted);
        assert!(o.store_backup.is_some());
        assert_eq!(adopt(&paths, &t, &copy_e, true, true).unwrap().action, LinkAction::Adopted);
        assert_eq!(unlink(&paths, &t, &unlink_e, true).unwrap().action, LinkAction::Unlinked);
        let imp = import_folder(&paths, std::slice::from_ref(&t), &root.join("backup"), true).unwrap();
        assert_eq!(imp[0].action, ImportAction::Imported);

        assert_eq!(snapshot(root), before);
        assert!(!paths.copy_hashes.exists());
    }

    /// Dry-run copy link of an identical file does not write the hash file.
    #[test]
    fn dry_run_in_sync_writes_no_hash() {
        let (dir, paths) = setup();
        let e = entry("~/c", "c", Strategy::Copy);
        let t = tool(vec![e.clone()]);
        write(&store_of(&paths, "c"), "same");
        write(&dir.path().join("c"), "same");
        let before = snapshot(dir.path());
        assert_eq!(link(&paths, &t, &e, true).unwrap().action, LinkAction::InSync);
        assert_eq!(snapshot(dir.path()), before);
    }
}
