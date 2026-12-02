//! Engine tests: two machines sharing one in-memory target, conflicts and
//! their resolutions, and the watcher debounce.

use super::*;
use crate::target::{MemoryTarget, Target};
use crate::{Config, Paths};
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::TempDir;

/// Observer that counts passes and conflicts.
#[derive(Default)]
struct Counter {
    passes: AtomicUsize,
    conflicts: AtomicUsize,
    logs: Mutex<Vec<LogEvent>>,
}

impl SyncObserver for Counter {
    /// Counts transitions into Syncing (one per pass).
    fn on_status(&self, status: EngineStatus) {
        if status.state == EngineState::Syncing {
            self.passes.fetch_add(1, Ordering::SeqCst);
        }
    }
    /// Keeps every log event.
    fn on_log(&self, event: LogEvent) {
        self.logs.lock().unwrap().push(event);
    }
    /// Counts conflicts.
    fn on_conflict(&self, _conflict: Conflict) {
        self.conflicts.fetch_add(1, Ordering::SeqCst);
    }
}

/// One simulated Mac with its own temp root.
struct Machine {
    _dir: TempDir,
    paths: Paths,
    engine: Arc<SyncEngine>,
    counter: Arc<Counter>,
}

impl Machine {
    /// A machine named `name` syncing to `target`.
    fn new(name: &str, target: &MemoryTarget) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::with_root(dir.path());
        let counter = Arc::new(Counter::default());
        let obs: Arc<dyn SyncObserver> = counter.clone();
        let engine =
            SyncEngine::new(paths.clone(), &Config::new(name.into()), vec![Box::new(target.clone())], Some(obs)).unwrap();
        Machine { _dir: dir, paths, engine: Arc::new(engine), counter }
    }

    /// Writes a store file.
    fn write(&self, key: &str, text: &str) {
        let p = scan::key_to_path(&self.paths.store_dir, key);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    /// Reads a store file, `None` if absent.
    fn read(&self, key: &str) -> Option<String> {
        fs::read_to_string(scan::key_to_path(&self.paths.store_dir, key)).ok()
    }

    /// Deletes a store file.
    fn remove(&self, key: &str) {
        fs::remove_file(scan::key_to_path(&self.paths.store_dir, key)).unwrap();
    }

    /// Runs a pass and asserts no target failed.
    fn sync(&self) -> EngineStatus {
        let st = self.engine.sync_once().unwrap();
        for t in &st.per_target {
            assert_eq!(t.last_error, None, "target {} failed", t.target_id);
        }
        st
    }

    /// Sorted keys in the store.
    fn keys(&self) -> Vec<String> {
        scan::scan_store(&self.paths.store_dir).unwrap().into_keys().collect()
    }
}

/// Edits, additions and deletes on either machine reach the other and the
/// two stores converge to the same content.
#[test]
fn two_machines_converge() {
    let remote = MemoryTarget::new("mem");
    let a = Machine::new("A", &remote);
    let b = Machine::new("B", &remote);

    a.write("zed/settings.json", "{\"a\":1}");
    a.write("ghostty/config", "font-size = 14");
    a.write("_templates/zed.toml", "name = \"zed\"");
    assert_eq!(a.sync().per_target[0].uploaded, 3);
    let st = b.sync();
    assert_eq!(st.per_target[0].downloaded, 3);
    assert_eq!(b.read("zed/settings.json").as_deref(), Some("{\"a\":1}"));
    assert_eq!(b.read("_templates/zed.toml").as_deref(), Some("name = \"zed\""));

    b.write("zed/settings.json", "{\"a\":2}");
    b.write("zsh/zshrc", "export X=1");
    b.sync();
    a.sync();
    assert_eq!(a.read("zed/settings.json").as_deref(), Some("{\"a\":2}"));
    assert_eq!(a.read("zsh/zshrc").as_deref(), Some("export X=1"));

    a.remove("ghostty/config");
    let st = a.sync();
    assert_eq!(st.per_target[0].deleted, 1);
    let m = remote.read_manifest().unwrap().unwrap();
    let tomb = &m.entries["ghostty/config"];
    assert!(tomb.deleted);
    assert_eq!(tomb.machine, "A");
    assert_eq!(remote.get("ghostty/config").unwrap(), None);
    b.sync();
    assert_eq!(b.read("ghostty/config"), None);

    // Remote delete propagates back the other way too.
    b.remove("zsh/zshrc");
    b.sync();
    a.sync();
    assert_eq!(a.read("zsh/zshrc"), None);

    // Converged: identical stores and quiet passes on both sides.
    assert_eq!(a.keys(), b.keys());
    for k in a.keys() {
        assert_eq!(a.read(&k), b.read(&k), "{k}");
    }
    for m in [&a, &b] {
        let t = &m.sync().per_target[0];
        assert_eq!((t.uploaded, t.downloaded, t.deleted, t.conflicts), (0, 0, 0, 0));
        assert!(m.engine.conflicts().unwrap().is_empty());
    }
    let logs = a.engine.recent_logs(100, LogLevel::Info).unwrap();
    assert!(logs.iter().any(|e| e.message == "uploaded"));
    assert!(logs.iter().any(|e| e.message.starts_with("downloaded")));
}

/// Builds two synced machines, then edits `f.txt` differently on each and
/// syncs A then B. Returns them with B holding exactly one conflict.
fn conflicted() -> (MemoryTarget, Machine, Machine) {
    let remote = MemoryTarget::new("mem");
    let a = Machine::new("A", &remote);
    let b = Machine::new("B", &remote);
    a.write("f.txt", "base");
    a.write("other.txt", "o1");
    a.sync();
    b.sync();

    a.write("f.txt", "from A");
    a.write("a_new.txt", "new on A");
    b.write("f.txt", "from B");
    b.write("other.txt", "o2");
    b.write("b_new.txt", "new on B");
    a.sync();
    let st = b.sync();

    let t = &st.per_target[0];
    assert_eq!(t.conflicts, 1);
    assert_eq!(st.conflict_count, 1);
    assert_eq!(b.counter.conflicts.load(Ordering::SeqCst), 1);
    let cs = b.engine.conflicts().unwrap();
    assert_eq!(cs.len(), 1);
    assert_eq!(cs[0].path, "f.txt");
    assert_eq!(cs[0].remote_machine, "A");
    assert_eq!(cs[0].local_hash.as_deref(), Some(scan::hash_bytes(b"from B").as_str()));
    // Other files still synced in the same pass.
    assert_eq!(b.read("a_new.txt").as_deref(), Some("new on A"));
    assert_eq!(t.uploaded, 2, "other.txt and b_new.txt");
    assert_eq!(b.read("f.txt").as_deref(), Some("from B"));

    // The conflicted file stays paused on later passes.
    let st = b.sync();
    assert_eq!(st.per_target[0].conflicts, 0);
    assert_eq!(st.conflict_count, 1);
    assert_eq!(b.read("f.txt").as_deref(), Some("from B"));
    a.sync();
    assert_eq!(a.read("other.txt").as_deref(), Some("o2"));
    assert_eq!(a.read("b_new.txt").as_deref(), Some("new on B"));
    assert_eq!(a.read("f.txt").as_deref(), Some("from A"));
    assert!(a.engine.conflicts().unwrap().is_empty());
    (remote, a, b)
}

/// Runs a round (B, A, B) and asserts nobody has conflicts left.
fn settle(a: &Machine, b: &Machine) {
    b.sync();
    a.sync();
    b.sync();
    assert!(a.engine.conflicts().unwrap().is_empty());
    assert!(b.engine.conflicts().unwrap().is_empty());
    assert_eq!(b.engine.status().unwrap().conflict_count, 0);
}

/// KeepLocal pushes B's version everywhere.
#[test]
fn resolve_keep_local() {
    let (_r, a, b) = conflicted();
    b.engine.resolve("mem", "f.txt", Resolution::KeepLocal).unwrap();
    assert!(b.engine.conflicts().unwrap().is_empty());
    settle(&a, &b);
    assert_eq!(a.read("f.txt").as_deref(), Some("from B"));
    assert_eq!(b.read("f.txt").as_deref(), Some("from B"));
}

/// KeepRemote pulls A's version onto B.
#[test]
fn resolve_keep_remote() {
    let (_r, a, b) = conflicted();
    b.engine.resolve("mem", "f.txt", Resolution::KeepRemote).unwrap();
    assert_eq!(b.read("f.txt").as_deref(), Some("from A"));
    settle(&a, &b);
    assert_eq!(a.read("f.txt").as_deref(), Some("from A"));
    assert_eq!(b.read("f.txt").as_deref(), Some("from A"));
}

/// KeepBoth keeps B's version at the path and A's as a conflict copy,
/// which then syncs to A like any new file.
#[test]
fn resolve_keep_both() {
    let (_r, a, b) = conflicted();
    b.engine.resolve("mem", "f.txt", Resolution::KeepBoth).unwrap();
    settle(&a, &b);
    for m in [&a, &b] {
        assert_eq!(m.read("f.txt").as_deref(), Some("from B"));
        let copies: Vec<String> = m.keys().into_iter().filter(|k| k.starts_with("f.txt.conflict-A-")).collect();
        assert_eq!(copies.len(), 1, "{:?}", m.keys());
        assert_eq!(m.read(&copies[0]).as_deref(), Some("from A"));
    }
    assert_eq!(a.keys(), b.keys());
}

/// Delete vs edit is a conflict; KeepRemote restores the edited file.
#[test]
fn delete_vs_edit_conflict() {
    let remote = MemoryTarget::new("mem");
    let a = Machine::new("A", &remote);
    let b = Machine::new("B", &remote);
    a.write("f.txt", "v1");
    a.sync();
    b.sync();
    a.write("f.txt", "v2");
    a.sync();
    b.remove("f.txt");
    let st = b.sync();
    assert_eq!(st.per_target[0].conflicts, 1);
    let c = &b.engine.conflicts().unwrap()[0];
    assert_eq!(c.local_hash, None);
    b.engine.resolve("mem", "f.txt", Resolution::KeepRemote).unwrap();
    assert_eq!(b.read("f.txt").as_deref(), Some("v2"));
    settle(&a, &b);
}

/// Resolving a missing conflict or unknown target is an explicit error.
#[test]
fn resolve_errors() {
    let remote = MemoryTarget::new("mem");
    let a = Machine::new("A", &remote);
    assert!(a.engine.resolve("mem", "nope", Resolution::KeepLocal).is_err());
    assert!(a.engine.resolve("other", "nope", Resolution::KeepLocal).is_err());
}

/// Paused engines do nothing until resumed.
#[test]
fn pause_and_resume() {
    let remote = MemoryTarget::new("mem");
    let a = Machine::new("A", &remote);
    a.write("x", "1");
    a.engine.pause().unwrap();
    assert!(a.engine.is_paused());
    assert_eq!(a.engine.sync_once().unwrap().state, EngineState::Paused);
    assert_eq!(remote.get("x").unwrap(), None);
    a.engine.resume().unwrap();
    assert_eq!(a.sync().state, EngineState::Idle);
    assert_eq!(remote.get("x").unwrap().as_deref(), Some(&b"1"[..]));
}

/// A failing pre-sync hook is logged but the pass still runs.
#[test]
fn pre_sync_hook_runs() {
    let remote = MemoryTarget::new("mem");
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(dir.path());
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    let engine = SyncEngine::new(paths, &Config::new("A".into()), vec![Box::new(remote.clone())], None)
        .unwrap()
        .with_pre_sync(Box::new(move || {
            c.fetch_add(1, Ordering::SeqCst);
            Err(crate::Error::Sync("boom".into()))
        }));
    engine.sync_once().unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let errs = engine.recent_logs(10, LogLevel::Error).unwrap();
    assert!(errs.iter().any(|e| e.message.contains("pre-sync hook failed")));
}

/// Waits up to `limit` for `cond`, polling every 50 ms.
fn wait_for(limit: Duration, cond: impl Fn() -> bool) -> bool {
    let start = std::time::Instant::now();
    while start.elapsed() < limit {
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    cond()
}

/// Several rapid writes trigger exactly one debounced pass, and the
/// engine's own downloads do not trigger another.
#[test]
fn watcher_debounces_rapid_writes() {
    let remote = MemoryTarget::new("mem");
    let a = Machine::new("A", &remote);
    let b = Machine::new("B", &remote);
    let opts = WatchOptions {
        debounce: Duration::from_millis(200),
        poll_interval: Duration::from_secs(3600),
        sync_on_start: false,
    };
    let mut handle = start_watching(a.engine.clone(), opts).unwrap();
    std::thread::sleep(Duration::from_millis(300));

    for i in 0..5 {
        a.write(&format!("f{i}.txt"), &format!("v{i}"));
        std::thread::sleep(Duration::from_millis(30));
    }
    assert!(wait_for(Duration::from_secs(5), || remote.get("f4.txt").ok().flatten().is_some()));
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(a.counter.passes.load(Ordering::SeqCst), 1);
    for i in 0..5 {
        assert!(remote.get(&format!("f{i}.txt")).unwrap().is_some());
    }

    // A download by a manual pass must not re-trigger the watcher.
    b.sync();
    b.write("from_b.txt", "hello");
    b.sync();
    a.engine.sync_once().unwrap();
    assert_eq!(a.read("from_b.txt").as_deref(), Some("hello"));
    std::thread::sleep(Duration::from_millis(1000));
    assert_eq!(a.counter.passes.load(Ordering::SeqCst), 2, "own download triggered a pass");
    handle.stop().unwrap();
}

/// The diff preview returns both texts, and flags binary content.
#[test]
fn conflict_versions_text_and_binary() {
    let (_remote, _a, b) = conflicted();
    let v = b.engine.conflict_versions("mem", "f.txt").unwrap();
    assert_eq!(v.local.as_deref(), Some("from B"));
    assert_eq!(v.remote.as_deref(), Some("from A"));
    assert!(!v.binary && !v.local_missing && !v.remote_missing);
    assert!(b.engine.conflict_versions("nope", "f.txt").is_err());

    let bin = engine::versions_for_test(Some(vec![0xff, 0xfe]), Some(b"x".to_vec()));
    assert!(bin.binary && bin.local.is_none() && bin.remote.is_none());
    let gone = engine::versions_for_test(None, Some(b"x".to_vec()));
    assert!(gone.local_missing && !gone.binary);
}

/// Syncing one target leaves the other target's last result in place.
#[test]
fn sync_target_once_only_touches_that_target() {
    let one = MemoryTarget::new("one");
    let two = MemoryTarget::new("two");
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(dir.path());
    let engine =
        SyncEngine::new(paths.clone(), &Config::new("A".into()), vec![Box::new(one.clone()), Box::new(two.clone())], None)
            .unwrap();
    let p = scan::key_to_path(&paths.store_dir, "f.txt");
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(&p, "hi").unwrap();

    let st = engine.sync_target_once("one").unwrap();
    let last = |st: &EngineStatus, id: &str| st.per_target.iter().find(|t| t.target_id == id).unwrap().last_sync_unix;
    assert!(last(&st, "one") > 0);
    assert_eq!(last(&st, "two"), 0);
    assert_eq!(one.get("f.txt").unwrap().as_deref(), Some(&b"hi"[..]));
    assert_eq!(two.get("f.txt").unwrap(), None);

    let st = engine.sync_target_once("two").unwrap();
    assert!(last(&st, "two") > 0);
    assert_eq!(two.get("f.txt").unwrap().as_deref(), Some(&b"hi"[..]));
    assert!(engine.sync_target_once("three").is_err());
}
