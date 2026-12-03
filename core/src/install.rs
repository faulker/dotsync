//! Installer: detects whether each tool is installed and installs the
//! missing ones via Homebrew or a script, then runs the template's
//! `post_install` commands. Commands go through a
//! [`CommandRunner`] so tests never touch the real system. PATH is never
//! relied on (GUI apps lack the shell PATH), so brew is found by absolute path.

use crate::paths::expand_tilde_with;
use crate::template::{Check, InstallSpec, Tool};
use crate::{Error, Result};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Result of running one command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    /// Exit code (-1 when killed by a signal).
    pub status_code: i32,
    /// Captured standard output.
    pub stdout: String,
    /// Captured standard error.
    pub stderr: String,
}

/// Runs external programs; faked in tests.
pub trait CommandRunner {
    /// Runs `program` with `args` and extra `env`, waiting for it to exit.
    fn run(&self, program: &str, args: &[String], env: &BTreeMap<String, String>) -> Result<CommandOutput>;
}

/// Runner backed by `std::process::Command`.
pub struct RealRunner;

impl CommandRunner for RealRunner {
    /// Spawns the process and captures its output.
    fn run(&self, program: &str, args: &[String], env: &BTreeMap<String, String>) -> Result<CommandOutput> {
        let out = Command::new(program)
            .args(args)
            .envs(env)
            .output()
            .map_err(|source| Error::Io { path: PathBuf::from(program), source })?;
        Ok(CommandOutput {
            status_code: out.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        })
    }
}

/// Finds Homebrew at its two standard locations (Apple Silicon, then Intel).
/// `exists` is injectable for tests.
pub fn find_brew(exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    ["/opt/homebrew/bin/brew", "/usr/local/bin/brew"]
        .iter()
        .map(PathBuf::from)
        .find(|p| exists(p))
}

/// Finds Homebrew on the real filesystem.
pub fn find_brew_real() -> Option<PathBuf> {
    find_brew(|p| p.exists())
}

/// The official Homebrew install one-liner from https://brew.sh. The app
/// opens Terminal with it; dotsync never runs it itself.
pub fn install_homebrew_command() -> String {
    r#"/bin/bash -c "$(curl -fsSL https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh)""#.to_string()
}

/// Whether the tool needs Homebrew to install or check.
fn needs_brew(tool: &Tool) -> bool {
    matches!(tool.install, InstallSpec::BrewCask { .. } | InstallSpec::BrewFormula { .. })
}

/// Returns true when the tool is already installed. Uses `check` when
/// present, else `brew list` for brew methods; `none` counts as installed.
/// A brew method without brew present counts as not installed.
pub fn is_installed(tool: &Tool, runner: &dyn CommandRunner, brew: Option<&Path>, home: &Path) -> Result<bool> {
    if let Some(check) = &tool.check {
        return match check {
            Check::App { app: p } | Check::Path { path: p } => Ok(expand_tilde_with(p, home).exists()),
            Check::Command { command } => {
                let args = vec!["-c".to_string(), command.clone()];
                Ok(runner.run("/bin/sh", &args, &BTreeMap::new())?.status_code == 0)
            }
        };
    }
    let (kind_flag, name) = match &tool.install {
        InstallSpec::BrewCask { name } => ("--cask", name),
        InstallSpec::BrewFormula { name } => ("--formula", name),
        InstallSpec::Script { .. } => return Ok(false),
        InstallSpec::None => return Ok(true),
    };
    let Some(brew) = brew else { return Ok(false) };
    let args = vec!["list".to_string(), kind_flag.to_string(), name.clone()];
    let out = runner.run(&brew.to_string_lossy(), &args, &BTreeMap::new())?;
    Ok(out.status_code == 0)
}

/// One tool's install command, for dry-run printing and execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedInstall {
    /// Tool name.
    pub tool: String,
    /// Program to run (empty when there is nothing to run).
    pub program: String,
    /// Program arguments.
    pub args: Vec<String>,
    /// Extra environment.
    pub env: BTreeMap<String, String>,
    /// True when no install is needed.
    pub already_installed: bool,
}

impl PlannedInstall {
    /// Human-readable command line, with env assignments first.
    pub fn command_string(&self) -> String {
        let mut parts: Vec<String> = self.env.iter().map(|(k, v)| format!("{k}={v}")).collect();
        parts.push(self.program.clone());
        parts.extend(self.args.iter().map(|a| if a.contains(' ') { format!("'{a}'") } else { a.clone() }));
        parts.join(" ")
    }
}

/// The program, args and env that install `tool`, or None for `none`.
/// Brew methods use `brew` (callers must have checked it exists).
fn install_command(tool: &Tool, brew: Option<&Path>) -> Option<(String, Vec<String>, BTreeMap<String, String>)> {
    let brew_prog = brew.map(|b| b.to_string_lossy().into_owned()).unwrap_or_else(|| "brew".to_string());
    match &tool.install {
        InstallSpec::BrewCask { name } => {
            Some((brew_prog, vec!["install".into(), "--cask".into(), name.clone()], BTreeMap::new()))
        }
        InstallSpec::BrewFormula { name } => Some((brew_prog, vec!["install".into(), name.clone()], BTreeMap::new())),
        InstallSpec::Script { command, env } => {
            Some(("/bin/sh".to_string(), vec!["-c".into(), command.clone()], env.clone()))
        }
        InstallSpec::None => None,
    }
}

/// Builds the install plan for each tool, running read-only installed checks.
pub fn plan_install(
    tools: &[&Tool],
    runner: &dyn CommandRunner,
    brew: Option<&Path>,
    home: &Path,
) -> Result<Vec<PlannedInstall>> {
    let mut plans = Vec::new();
    for tool in tools {
        let already_installed = is_installed(tool, runner, brew, home)?;
        let (program, args, env) = install_command(tool, brew).unwrap_or_default();
        plans.push(PlannedInstall { tool: tool.name.clone(), program, args, env, already_installed });
    }
    Ok(plans)
}

/// What happened for one tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallOutcome {
    /// Nothing to do.
    AlreadyInstalled,
    /// Installed successfully.
    Installed,
    /// Dry run: this command would be executed.
    WouldInstall(String),
    /// The install command failed; carries a message.
    Failed(String),
    /// A brew tool but Homebrew is not installed.
    BrewMissing,
}

/// Outcome for one tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallResult {
    /// Tool name.
    pub tool: String,
    /// What happened.
    pub outcome: InstallOutcome,
}

/// Installs every missing tool. One failure never stops the rest. With
/// `dry_run` only read-only checks run and no install command executes.
pub fn install_all(
    tools: &[&Tool],
    runner: &dyn CommandRunner,
    brew: Option<&Path>,
    home: &Path,
    dry_run: bool,
) -> Vec<InstallResult> {
    tools
        .iter()
        .map(|tool| InstallResult { tool: tool.name.clone(), outcome: install_one(tool, runner, brew, home, dry_run) })
        .collect()
}

/// Installs a single tool, folding errors into `Failed`.
fn install_one(tool: &Tool, runner: &dyn CommandRunner, brew: Option<&Path>, home: &Path, dry_run: bool) -> InstallOutcome {
    match is_installed(tool, runner, brew, home) {
        Ok(true) => return InstallOutcome::AlreadyInstalled,
        Ok(false) => {}
        Err(e) => return InstallOutcome::Failed(e.to_string()),
    }
    if needs_brew(tool) && brew.is_none() {
        return InstallOutcome::BrewMissing;
    }
    let Some((program, args, env)) = install_command(tool, brew) else {
        return InstallOutcome::AlreadyInstalled;
    };
    if dry_run {
        let plan = PlannedInstall { tool: tool.name.clone(), program, args, env, already_installed: false };
        let mut line = plan.command_string();
        for p in &tool.post_install {
            line.push_str(&format!(" && /bin/sh -c '{}'", p.command));
        }
        return InstallOutcome::WouldInstall(line);
    }
    if let Err(msg) = run_checked(runner, &program, &args, &env) {
        return InstallOutcome::Failed(msg);
    }
    match run_post_install(tool, runner) {
        Ok(()) => InstallOutcome::Installed,
        Err(msg) => InstallOutcome::Failed(msg),
    }
}

/// Runs one command, turning a non-zero exit or spawn error into a message.
fn run_checked(runner: &dyn CommandRunner, program: &str, args: &[String], env: &BTreeMap<String, String>) -> std::result::Result<(), String> {
    match runner.run(program, args, env) {
        Ok(out) if out.status_code == 0 => Ok(()),
        Ok(out) => Err(format!("exit code {}: {}", out.status_code, out.stderr.trim())),
        Err(e) => Err(e.to_string()),
    }
}

/// Runs the tool's `post_install` commands in order with `sh -c`, stopping
/// at the first failure. Only called right after a successful install.
pub fn run_post_install(tool: &Tool, runner: &dyn CommandRunner) -> std::result::Result<(), String> {
    for (i, p) in tool.post_install.iter().enumerate() {
        let args = vec!["-c".to_string(), p.command.clone()];
        run_checked(runner, "/bin/sh", &args, &BTreeMap::new()).map_err(|e| {
            format!("installed, but post-install command {} of {} ({:?}) failed: {e}", i + 1, tool.post_install.len(), p.command)
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    type Call = (String, Vec<String>, BTreeMap<String, String>);

    /// Records calls; exit codes are scripted by matching a substring of the joined command.
    struct FakeRunner {
        calls: RefCell<Vec<Call>>,
        failing: Vec<&'static str>,
    }

    impl FakeRunner {
        /// Runner where commands containing any `failing` substring exit 1.
        fn new(failing: Vec<&'static str>) -> Self {
            FakeRunner { calls: RefCell::new(vec![]), failing }
        }
        /// Joined command lines seen so far.
        fn lines(&self) -> Vec<String> {
            self.calls.borrow().iter().map(|(p, a, _)| format!("{p} {}", a.join(" "))).collect()
        }
    }

    impl CommandRunner for FakeRunner {
        fn run(&self, program: &str, args: &[String], env: &BTreeMap<String, String>) -> Result<CommandOutput> {
            self.calls.borrow_mut().push((program.to_string(), args.to_vec(), env.clone()));
            let line = format!("{program} {}", args.join(" "));
            let code = if self.failing.iter().any(|f| line.contains(f)) { 1 } else { 0 };
            Ok(CommandOutput { status_code: code, stdout: String::new(), stderr: "boom".into() })
        }
    }

    fn tool(name: &str, install: InstallSpec, check: Option<Check>) -> Tool {
        Tool { name: name.into(), description: None, category: None, store_folder: None, install, check, config: vec![], post_install: vec![] }
    }

    fn brew() -> PathBuf {
        PathBuf::from("/opt/homebrew/bin/brew")
    }

    /// find_brew prefers Apple Silicon, falls back to Intel, else None.
    #[test]
    fn find_brew_locations() {
        assert_eq!(find_brew(|_| true), Some(PathBuf::from("/opt/homebrew/bin/brew")));
        assert_eq!(find_brew(|p| p.starts_with("/usr/local")), Some(PathBuf::from("/usr/local/bin/brew")));
        assert_eq!(find_brew(|_| false), None);
    }

    /// A tool whose check path exists is skipped without running anything.
    #[test]
    fn already_installed_skipped() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir(home.path().join(".oh-my-zsh")).unwrap();
        let t = tool("zsh", InstallSpec::Script { command: "x".into(), env: BTreeMap::new() }, Some(Check::Path { path: "~/.oh-my-zsh".into() }));
        let r = FakeRunner::new(vec![]);
        let res = install_all(&[&t], &r, Some(&brew()), home.path(), false);
        assert_eq!(res[0].outcome, InstallOutcome::AlreadyInstalled);
        assert!(r.lines().is_empty());
    }

    /// Cask install runs `brew install --cask` after a failing `brew list`.
    #[test]
    fn cask_install() {
        let t = tool("zed", InstallSpec::BrewCask { name: "zed".into() }, None);
        let r = FakeRunner::new(vec!["list"]);
        let res = install_all(&[&t], &r, Some(&brew()), Path::new("/h"), false);
        assert_eq!(res[0].outcome, InstallOutcome::Installed);
        assert_eq!(r.lines(), vec![
            "/opt/homebrew/bin/brew list --cask zed",
            "/opt/homebrew/bin/brew install --cask zed",
        ]);
    }

    /// Formula install uses `brew install <name>`.
    #[test]
    fn formula_install() {
        let t = tool("jq", InstallSpec::BrewFormula { name: "jq".into() }, None);
        let r = FakeRunner::new(vec!["list"]);
        install_all(&[&t], &r, Some(&brew()), Path::new("/h"), false);
        assert_eq!(r.lines()[0], "/opt/homebrew/bin/brew list --formula jq");
        assert_eq!(r.lines()[1], "/opt/homebrew/bin/brew install jq");
    }

    /// Script install goes through /bin/sh -c with its env.
    #[test]
    fn script_install_passes_env() {
        let env = BTreeMap::from([("RUNZSH".to_string(), "no".to_string())]);
        let t = tool("zsh", InstallSpec::Script { command: "echo hi".into(), env: env.clone() }, None);
        let r = FakeRunner::new(vec![]);
        let res = install_all(&[&t], &r, None, Path::new("/h"), false);
        assert_eq!(res[0].outcome, InstallOutcome::Installed);
        let calls = r.calls.borrow();
        assert_eq!(calls[0].0, "/bin/sh");
        assert_eq!(calls[0].1, vec!["-c", "echo hi"]);
        assert_eq!(calls[0].2, env);
    }

    /// A failing install is reported and the next tool still installs.
    #[test]
    fn failure_does_not_stop_next() {
        let a = tool("a", InstallSpec::Script { command: "fail-me".into(), env: BTreeMap::new() }, None);
        let b = tool("b", InstallSpec::Script { command: "ok".into(), env: BTreeMap::new() }, None);
        let r = FakeRunner::new(vec!["fail-me"]);
        let res = install_all(&[&a, &b], &r, None, Path::new("/h"), false);
        assert!(matches!(&res[0].outcome, InstallOutcome::Failed(m) if m.contains("boom")));
        assert_eq!(res[1].outcome, InstallOutcome::Installed);
    }

    /// Without brew, brew tools report BrewMissing while scripts still run.
    #[test]
    fn brew_missing() {
        let a = tool("zed", InstallSpec::BrewCask { name: "zed".into() }, None);
        let b = tool("s", InstallSpec::Script { command: "ok".into(), env: BTreeMap::new() }, None);
        let r = FakeRunner::new(vec![]);
        let res = install_all(&[&a, &b], &r, None, Path::new("/h"), false);
        assert_eq!(res[0].outcome, InstallOutcome::BrewMissing);
        assert_eq!(res[1].outcome, InstallOutcome::Installed);
    }

    /// Dry run yields WouldInstall and runs no install commands.
    #[test]
    fn dry_run_runs_nothing() {
        let a = tool("zed", InstallSpec::BrewCask { name: "zed".into() }, Some(Check::App { app: "/nonexistent/Zed.app".into() }));
        let b = tool("s", InstallSpec::Script { command: "ok".into(), env: BTreeMap::from([("K".into(), "v".into())]) }, None);
        let r = FakeRunner::new(vec![]);
        let res = install_all(&[&a, &b], &r, Some(&brew()), Path::new("/h"), true);
        assert_eq!(res[0].outcome, InstallOutcome::WouldInstall("/opt/homebrew/bin/brew install --cask zed".into()));
        assert_eq!(res[1].outcome, InstallOutcome::WouldInstall("K=v /bin/sh -c ok".into()));
        assert!(r.lines().is_empty());
    }

    /// plan_install reports the already-installed flag and command.
    #[test]
    fn plan_reports_state() {
        let t = tool("jq", InstallSpec::BrewFormula { name: "jq".into() }, None);
        let r = FakeRunner::new(vec![]);
        let plans = plan_install(&[&t], &r, Some(&brew()), Path::new("/h")).unwrap();
        assert!(plans[0].already_installed);
        assert_eq!(plans[0].args, vec!["install", "jq"]);
    }

    fn with_post(mut t: Tool, cmds: &[&str]) -> Tool {
        t.post_install = cmds.iter().map(|c| crate::template::PostInstall { command: c.to_string() }).collect();
        t
    }

    /// Post-install commands run in order after a successful install.
    #[test]
    fn post_install_runs_after_install() {
        let t = with_post(tool("jq", InstallSpec::BrewFormula { name: "jq".into() }, None), &["echo one", "echo two"]);
        let r = FakeRunner::new(vec!["list"]);
        let res = install_all(&[&t], &r, Some(&brew()), Path::new("/h"), false);
        assert_eq!(res[0].outcome, InstallOutcome::Installed);
        assert_eq!(r.lines()[1..], [
            "/opt/homebrew/bin/brew install jq".to_string(),
            "/bin/sh -c echo one".to_string(),
            "/bin/sh -c echo two".to_string(),
        ]);
    }

    /// Already installed tools skip post-install; a failed install never runs it.
    #[test]
    fn post_install_skipped_when_not_installing() {
        let t = with_post(tool("jq", InstallSpec::BrewFormula { name: "jq".into() }, None), &["echo hi"]);
        let r = FakeRunner::new(vec![]);
        install_all(&[&t], &r, Some(&brew()), Path::new("/h"), false);
        assert_eq!(r.lines(), vec!["/opt/homebrew/bin/brew list --formula jq"]);

        let r = FakeRunner::new(vec!["list", "install jq"]);
        let res = install_all(&[&t], &r, Some(&brew()), Path::new("/h"), false);
        assert!(matches!(res[0].outcome, InstallOutcome::Failed(_)));
        assert!(!r.lines().iter().any(|l| l.contains("echo hi")));
    }

    /// A failing post-install command stops the rest and is reported.
    #[test]
    fn post_install_failure_reported() {
        let t = with_post(tool("s", InstallSpec::Script { command: "ok".into(), env: BTreeMap::new() }, None), &["bad-cmd", "echo later"]);
        let r = FakeRunner::new(vec!["bad-cmd"]);
        let res = install_all(&[&t], &r, None, Path::new("/h"), false);
        assert!(matches!(&res[0].outcome, InstallOutcome::Failed(m) if m.contains("post-install command 1 of 2")), "{:?}", res[0]);
        assert!(!r.lines().iter().any(|l| l.contains("echo later")));
    }

    /// Dry run lists post-install commands without running them.
    #[test]
    fn post_install_dry_run() {
        let t = with_post(tool("s", InstallSpec::Script { command: "ok".into(), env: BTreeMap::new() }, None), &["echo hi"]);
        let r = FakeRunner::new(vec![]);
        let res = install_all(&[&t], &r, None, Path::new("/h"), true);
        assert_eq!(res[0].outcome, InstallOutcome::WouldInstall("/bin/sh -c ok && /bin/sh -c 'echo hi'".into()));
        assert!(r.lines().is_empty());
    }

    /// The Homebrew one-liner matches brew.sh.
    #[test]
    fn homebrew_command() {
        assert!(install_homebrew_command().contains("Homebrew/install/HEAD/install.sh"));
    }
}
