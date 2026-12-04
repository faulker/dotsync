//! End-to-end CLI test: two temp roots share a folder target, edit the same
//! file, hit a conflict and resolve it. Never touches the real home,
//! keychain or network.

use dotsync_core::Paths;
use std::path::Path;
use std::process::{Command, Output};

/// Template for a single link-strategy tool.
const TPL: &str = "name = \"demo\"\n[install]\nmethod = \"none\"\n[[config]]\nlive = \"~/demo.conf\"\nstore = \"demo.conf\"\n";

/// Runs the dotsync binary against `root` and returns its output.
fn run(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_dotsync"))
        .arg("--root")
        .arg(root)
        .args(["--keychain-service", "dotsync-e2e-test"])
        .args(args)
        .env("HOME", root)
        .output()
        .expect("spawn dotsync")
}

/// Runs a command that must succeed; returns stdout.
fn ok(root: &Path, args: &[&str]) -> String {
    let out = run(root, args);
    assert!(
        out.status.success(),
        "dotsync {args:?} failed: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Writes the demo template into a root's templates dir.
fn put_template(root: &Path) {
    let dir = Paths::with_root(root).templates_dir;
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("demo.toml"), TPL).unwrap();
}

/// Two machines, one folder target: sync, conflict, resolve.
#[test]
fn two_roots_conflict_and_resolve() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let remote = tempfile::tempdir().unwrap();
    let remote_path = remote.path().to_str().unwrap();
    for r in [a.path(), b.path()] {
        put_template(r);
        ok(r, &["target", "add", "folder", "shared", remote_path]);
        assert!(ok(r, &["target", "list"]).contains("shared"));
        ok(r, &["target", "test", "shared"]);
    }

    std::fs::write(a.path().join("demo.conf"), "v1").unwrap();
    assert!(ok(a.path(), &["adopt", "demo"]).contains("adopted"));
    ok(a.path(), &["sync"]);

    ok(b.path(), &["sync"]);
    ok(b.path(), &["link"]);
    assert_eq!(std::fs::read_to_string(b.path().join("demo.conf")).unwrap(), "v1");

    std::fs::write(a.path().join("demo.conf"), "from A").unwrap();
    std::fs::write(b.path().join("demo.conf"), "from B").unwrap();
    ok(a.path(), &["sync"]);
    ok(b.path(), &["sync"]);

    let conflicts = ok(b.path(), &["conflicts"]);
    assert_eq!(conflicts.lines().count(), 1, "{conflicts}");
    assert!(conflicts.contains("demo/demo.conf"));
    ok(b.path(), &["resolve", "shared", "demo/demo.conf", "--keep", "local"]);
    assert!(ok(b.path(), &["conflicts"]).trim().is_empty());

    assert!(ok(b.path(), &["status"]).contains("0 conflict"));
    ok(b.path(), &["link"]);
    assert!(ok(b.path(), &["logs", "--limit", "5"]).lines().count() > 0);
    ok(b.path(), &["target", "remove", "shared"]);
}

/// Errors exit non-zero with a message (unknown tool).
#[test]
fn unknown_tool_fails() {
    let a = tempfile::tempdir().unwrap();
    let out = run(a.path(), &["adopt", "nope"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("nope"));
}

/// A template added after the first run must be reviewed and approved
/// before adopt works; `approve` needs the hash `review` printed.
#[test]
fn review_then_approve_new_template() {
    let r = tempfile::tempdir().unwrap();
    ok(r.path(), &["status"]);
    put_template(r.path());
    std::fs::write(r.path().join("demo.conf"), "v1").unwrap();

    assert!(ok(r.path(), &["status"]).contains("needs review"));
    assert!(!run(r.path(), &["adopt", "demo"]).status.success());

    let review = ok(r.path(), &["review", "demo"]);
    assert!(review.contains("~/demo.conf"), "{review}");
    let hash = review.split_whitespace().last().unwrap().to_string();
    assert!(!run(r.path(), &["approve", "demo", "wrong"]).status.success());
    ok(r.path(), &["approve", "demo", &hash]);
    assert!(ok(r.path(), &["status"]).contains("available"), "approved but not set up yet");
    assert!(ok(r.path(), &["setup", "demo"]).contains("adopted"));
}

/// Reviews and approves `demo` on `root` using the hash `review` prints.
fn approve_demo(root: &Path) {
    let review = ok(root, &["review", "demo"]);
    let hash = review.split_whitespace().last().unwrap().to_string();
    ok(root, &["approve", "demo", &hash]);
}

/// A second Mac pulls a tool from the first: it is listed as available,
/// `setup` links the synced config, and a differing local config needs an
/// explicit choice.
#[test]
fn second_mac_sets_up_synced_tool() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let c = tempfile::tempdir().unwrap();
    let remote = tempfile::tempdir().unwrap();
    let remote_path = remote.path().to_str().unwrap();

    put_template(a.path());
    ok(a.path(), &["target", "add", "folder", "shared", remote_path]);
    std::fs::write(a.path().join("demo.conf"), "from A").unwrap();
    ok(a.path(), &["adopt", "demo"]);
    ok(a.path(), &["sync"]);

    // B: empty Mac, nothing local.
    ok(b.path(), &["target", "add", "folder", "shared", remote_path]);
    assert!(ok(b.path(), &["sync"]).contains("new tools available: demo"));
    let status = ok(b.path(), &["status"]);
    assert!(status.contains("available") && status.contains("needs review"), "{status}");
    assert!(!run(b.path(), &["setup", "demo"]).status.success(), "setup needs approval first");
    approve_demo(b.path());
    assert!(ok(b.path(), &["setup", "demo"]).contains("linked"));
    assert_eq!(std::fs::read_to_string(b.path().join("demo.conf")).unwrap(), "from A");

    // C: already has its own, different config.
    ok(c.path(), &["target", "add", "folder", "shared", remote_path]);
    std::fs::write(c.path().join("demo.conf"), "from C").unwrap();
    ok(c.path(), &["sync"]);
    approve_demo(c.path());
    let out = run(c.path(), &["setup", "demo"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--keep-local"));
    ok(c.path(), &["setup", "demo", "--keep-local"]);
    assert_eq!(std::fs::read_to_string(c.path().join("demo.conf")).unwrap(), "from C");
}

/// A setup script runs once on `adopt`, sees `$CONFIG_PATH`, and `run-setup`
/// runs it again. `update --check` with no GitHub tools reports nothing.
#[test]
fn setup_script_runs_once_then_on_demand() {
    let a = tempfile::tempdir().unwrap();
    let dir = Paths::with_root(a.path()).templates_dir;
    std::fs::create_dir_all(&dir).unwrap();
    let tpl = format!("{TPL}[setup]\nscript = \"echo \\\"$CONFIG_PATH\\\" >> \\\"$HOME/ran.log\\\"\"\n");
    std::fs::write(dir.join("demo.toml"), tpl).unwrap();
    std::fs::write(a.path().join("demo.conf"), "x").unwrap();

    assert!(ok(a.path(), &["adopt", "demo"]).contains("demo: setup_script"));
    let log = a.path().join("ran.log");
    assert_eq!(std::fs::read_to_string(&log).unwrap(), format!("{}\n", a.path().join("demo.conf").display()));
    ok(a.path(), &["adopt", "demo", "--force"]);
    assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 1, "runs once per Mac");
    ok(a.path(), &["run-setup", "demo"]);
    assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 2);
    assert!(ok(a.path(), &["update", "--check"]).contains("up to date"));
}
