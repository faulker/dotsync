//! Installer: detects whether each tool is installed and installs the
//! missing ones via Homebrew, a script, a download or a GitHub release,
//! then runs the template's `post_install` commands. Commands go through a
//! [`CommandRunner`] so tests never touch the real system. PATH is never
//! relied on (GUI apps lack the shell PATH), so brew is found by absolute path.

use crate::github;
use crate::paths::expand_tilde_with;
use crate::template::{Check, InstallSpec, Tool};
use crate::{Error, Paths, Result};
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

/// Built-in variables every shell-run script sees: `CONFIG_PATH` (first
/// entry's live path), `CONFIG_PATH_1`..`CONFIG_PATH_N` (live paths in
/// `[[config]]` order), `TOOL_NAME` and `HOME`.
pub fn template_env(tool: &Tool, home: &Path) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    for (i, e) in tool.config.iter().enumerate() {
        let live = expand_tilde_with(&e.live, home).display().to_string();
        if i == 0 {
            env.insert("CONFIG_PATH".to_string(), live.clone());
        }
        env.insert(format!("CONFIG_PATH_{}", i + 1), live);
    }
    env.insert("TOOL_NAME".to_string(), tool.name.clone());
    env.insert("HOME".to_string(), home.display().to_string());
    env
}

/// The template's own `env` with the built-in variables applied on top.
fn script_env(user: &BTreeMap<String, String>, tool: &Tool, home: &Path) -> BTreeMap<String, String> {
    let mut env = user.clone();
    env.extend(template_env(tool, home));
    env
}

/// Creates a fresh, empty temp directory named `<prefix>-<pid>-<nanos>`.
pub(crate) fn fresh_temp_dir(prefix: &str) -> Result<PathBuf> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let dir = std::env::temp_dir().join(format!("{prefix}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|source| Error::Io { path: dir.clone(), source })?;
    Ok(dir)
}

/// File name a download is saved as: the URL's last path segment, or
/// `download` when there is none.
fn download_file_name(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    let after_host = path.strip_prefix("https://").and_then(|r| r.split_once('/')).map(|(_, p)| p).unwrap_or("");
    match after_host.rsplit('/').next() {
        Some(n) if !n.is_empty() && n != "." && n != ".." => n.to_string(),
        _ => "download".to_string(),
    }
}

/// Returns true when the tool is already installed. Uses `check` when
/// present, else `brew list` for brew methods and the recorded release for
/// GitHub releases; `none` counts as installed. Script, multi-step and
/// download installs count as not installed without a check. A brew method
/// without brew present counts as not installed.
pub fn is_installed(tool: &Tool, runner: &dyn CommandRunner, brew: Option<&Path>, paths: &Paths) -> Result<bool> {
    if let Some(check) = &tool.check {
        return match check {
            Check::App { app: p } | Check::Path { path: p } => Ok(expand_tilde_with(p, &paths.home).exists()),
            Check::Command { command } => {
                let args = vec!["-c".to_string(), command.clone()];
                Ok(runner.run("/bin/sh", &args, &BTreeMap::new())?.status_code == 0)
            }
        };
    }
    let (kind_flag, name) = match &tool.install {
        InstallSpec::BrewCask { name } => ("--cask", name),
        InstallSpec::BrewFormula { name } => ("--formula", name),
        InstallSpec::GithubRelease { .. } => return github::recorded_install_exists(paths, &tool.name),
        InstallSpec::Script { .. } | InstallSpec::MultiStep { .. } | InstallSpec::Download { .. } => return Ok(false),
        InstallSpec::None => return Ok(true),
    };
    let Some(brew) = brew else { return Ok(false) };
    let args = vec!["list".to_string(), kind_flag.to_string(), name.clone()];
    let out = runner.run(&brew.to_string_lossy(), &args, &BTreeMap::new())?;
    Ok(out.status_code == 0)
}

/// One command: program, arguments and extra environment.
pub type Step = (String, Vec<String>, BTreeMap<String, String>);

/// One tool's install commands, for dry-run printing and execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedInstall {
    /// Tool name.
    pub tool: String,
    /// Commands run in order (empty when there is nothing to run).
    pub steps: Vec<Step>,
    /// True when no install is needed.
    pub already_installed: bool,
}

/// Human-readable form of one step, with env assignments first.
fn step_string((program, args, env): &Step) -> String {
    let mut parts: Vec<String> = env.iter().map(|(k, v)| format!("{k}={v}")).collect();
    parts.push(program.clone());
    parts.extend(args.iter().map(|a| if a.contains(' ') || a.contains('\n') { format!("'{a}'") } else { a.clone() }));
    parts.join(" ")
}

impl PlannedInstall {
    /// Human-readable command line; several steps are joined with ` && `.
    pub fn command_string(&self) -> String {
        self.steps.iter().map(step_string).collect::<Vec<_>>().join(" && ")
    }
}

/// The commands that install `tool`, empty for `none` and GitHub releases
/// (those go through [`github::install`]). Brew methods use `brew` (callers
/// must have checked it exists). Downloads are saved inside `dl_dir`. Each
/// step carries only the template's own env; [`run_steps`] adds the built-ins.
fn install_steps(tool: &Tool, brew: Option<&Path>, dl_dir: &Path) -> Vec<Step> {
    let brew_prog = brew.map(|b| b.to_string_lossy().into_owned()).unwrap_or_else(|| "brew".to_string());
    match &tool.install {
        InstallSpec::BrewCask { name } => {
            vec![(brew_prog, vec!["install".into(), "--cask".into(), name.clone()], BTreeMap::new())]
        }
        InstallSpec::BrewFormula { name } => vec![(brew_prog, vec!["install".into(), name.clone()], BTreeMap::new())],
        InstallSpec::Script { command, env } => {
            vec![("/bin/sh".to_string(), vec!["-c".into(), command.clone()], env.clone())]
        }
        InstallSpec::MultiStep { script, env } => {
            vec![("/bin/sh".to_string(), vec!["-e".into(), "-c".into(), script.clone()], env.clone())]
        }
        InstallSpec::Download { url, args, env } => {
            let name = download_file_name(url);
            let file = dl_dir.join(&name).display().to_string();
            let fetch = ("/usr/bin/curl".to_string(), vec!["-fsSL".into(), "-o".into(), file.clone(), url.clone()], BTreeMap::new());
            let lower = name.to_ascii_lowercase();
            let mut steps = vec![fetch];
            if lower.ends_with(".pkg") {
                steps.push(("/usr/bin/open".to_string(), vec!["-W".into(), file], BTreeMap::new()));
            } else if lower.ends_with(".sh") {
                let mut a = vec![file];
                a.extend(args.iter().cloned());
                steps.push(("/bin/sh".to_string(), a, env.clone()));
            } else {
                steps.push(("/bin/chmod".to_string(), vec!["+x".into(), file.clone()], BTreeMap::new()));
                steps.push((file, args.clone(), env.clone()));
            }
            steps
        }
        InstallSpec::GithubRelease { .. } | InstallSpec::None => vec![],
    }
}

/// Placeholder download dir shown in plans and dry runs.
fn plan_dl_dir() -> PathBuf {
    PathBuf::from("$TMPDIR/dotsync-dl")
}

/// Builds the install plan for each tool, running read-only installed checks.
pub fn plan_install(
    tools: &[&Tool],
    runner: &dyn CommandRunner,
    brew: Option<&Path>,
    paths: &Paths,
) -> Result<Vec<PlannedInstall>> {
    let mut plans = Vec::new();
    for tool in tools {
        let already_installed = is_installed(tool, runner, brew, paths)?;
        let steps = install_steps(tool, brew, &plan_dl_dir());
        plans.push(PlannedInstall { tool: tool.name.clone(), steps, already_installed });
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
    paths: &Paths,
    dry_run: bool,
) -> Vec<InstallResult> {
    tools
        .iter()
        .map(|tool| InstallResult { tool: tool.name.clone(), outcome: install_one(tool, runner, brew, paths, dry_run) })
        .collect()
}

/// Installs a single tool, then runs its `post_install` commands, folding
/// errors into `Failed`.
fn install_one(tool: &Tool, runner: &dyn CommandRunner, brew: Option<&Path>, paths: &Paths, dry_run: bool) -> InstallOutcome {
    match is_installed(tool, runner, brew, paths) {
        Ok(true) => return InstallOutcome::AlreadyInstalled,
        Ok(false) => {}
        Err(e) => return InstallOutcome::Failed(e.to_string()),
    }
    if needs_brew(tool) && brew.is_none() {
        return InstallOutcome::BrewMissing;
    }
    if dry_run {
        let mut line = match &tool.install {
            InstallSpec::GithubRelease { .. } => github::describe(tool),
            _ => {
                let steps = install_steps(tool, brew, &plan_dl_dir());
                if steps.is_empty() {
                    return InstallOutcome::AlreadyInstalled;
                }
                PlannedInstall { tool: tool.name.clone(), steps, already_installed: false }.command_string()
            }
        };
        for p in &tool.post_install {
            line.push_str(&format!(" && /bin/sh -c '{}'", p.command));
        }
        return InstallOutcome::WouldInstall(line);
    }
    let installed = match &tool.install {
        InstallSpec::GithubRelease { .. } => match github::install(tool, runner, paths) {
            Ok(_) => InstallOutcome::Installed,
            Err(e) => InstallOutcome::Failed(e.to_string()),
        },
        _ => {
            let dl_dir = match &tool.install {
                InstallSpec::Download { .. } => match fresh_temp_dir("dotsync-dl") {
                    Ok(d) => Some(d),
                    Err(e) => return InstallOutcome::Failed(e.to_string()),
                },
                _ => None,
            };
            let steps = install_steps(tool, brew, dl_dir.as_deref().unwrap_or(Path::new("")));
            if steps.is_empty() {
                return InstallOutcome::AlreadyInstalled;
            }
            let outcome = run_steps(&steps, runner, &template_env(tool, &paths.home));
            if let Some(d) = dl_dir {
                let _ = std::fs::remove_dir_all(d);
            }
            outcome
        }
    };
    if installed != InstallOutcome::Installed {
        return installed;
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

/// Runs steps in order with `vars` added to each step's env, stopping at
/// the first failure.
fn run_steps(steps: &[Step], runner: &dyn CommandRunner, vars: &BTreeMap<String, String>) -> InstallOutcome {
    for (program, args, env) in steps {
        let mut env = env.clone();
        env.extend(vars.clone());
        if let Err(msg) = run_checked(runner, program, args, &env) {
            return InstallOutcome::Failed(format!("{program}: {msg}"));
        }
    }
    InstallOutcome::Installed
}

/// Runs the tool's `[setup]` script with `sh -e` and the template variables.
/// Errors when the tool has no setup script or the script fails.
pub fn run_setup(tool: &Tool, runner: &dyn CommandRunner, home: &Path) -> Result<CommandOutput> {
    let Some(setup) = &tool.setup else {
        return Err(Error::Install(format!("tool {:?} has no setup script", tool.name)));
    };
    let args = vec!["-e".to_string(), "-c".to_string(), setup.script.clone()];
    let out = runner.run("/bin/sh", &args, &script_env(&setup.env, tool, home))?;
    if out.status_code != 0 {
        return Err(Error::Install(format!(
            "setup script for {:?} failed with exit code {}: {}",
            tool.name,
            out.status_code,
            out.stderr.trim()
        )));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::template::{ConfigEntry, SetupSpec};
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
        Tool { name: name.into(), description: None, category: None, store_folder: None, install, check, config: vec![], post_install: vec![], setup: None, profile: None }
    }

    fn h() -> Paths {
        Paths::with_root(Path::new("/h"))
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
        let res = install_all(&[&t], &r, Some(&brew()), &Paths::with_root(home.path()), false);
        assert_eq!(res[0].outcome, InstallOutcome::AlreadyInstalled);
        assert!(r.lines().is_empty());
    }

    /// Cask install runs `brew install --cask` after a failing `brew list`.
    #[test]
    fn cask_install() {
        let t = tool("zed", InstallSpec::BrewCask { name: "zed".into() }, None);
        let r = FakeRunner::new(vec!["list"]);
        let res = install_all(&[&t], &r, Some(&brew()), &h(), false);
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
        install_all(&[&t], &r, Some(&brew()), &h(), false);
        assert_eq!(r.lines()[0], "/opt/homebrew/bin/brew list --formula jq");
        assert_eq!(r.lines()[1], "/opt/homebrew/bin/brew install jq");
    }

    /// Script install goes through /bin/sh -c with its env.
    #[test]
    fn script_install_passes_env() {
        let env = BTreeMap::from([("RUNZSH".to_string(), "no".to_string())]);
        let t = tool("zsh", InstallSpec::Script { command: "echo hi".into(), env: env.clone() }, None);
        let r = FakeRunner::new(vec![]);
        let res = install_all(&[&t], &r, None, &h(), false);
        assert_eq!(res[0].outcome, InstallOutcome::Installed);
        let calls = r.calls.borrow();
        assert_eq!(calls[0].0, "/bin/sh");
        assert_eq!(calls[0].1, vec!["-c", "echo hi"]);
        assert_eq!(calls[0].2["RUNZSH"], "no");
        assert_eq!(calls[0].2["TOOL_NAME"], "zsh");
    }

    /// A failing install is reported and the next tool still installs.
    #[test]
    fn failure_does_not_stop_next() {
        let a = tool("a", InstallSpec::Script { command: "fail-me".into(), env: BTreeMap::new() }, None);
        let b = tool("b", InstallSpec::Script { command: "ok".into(), env: BTreeMap::new() }, None);
        let r = FakeRunner::new(vec!["fail-me"]);
        let res = install_all(&[&a, &b], &r, None, &h(), false);
        assert!(matches!(&res[0].outcome, InstallOutcome::Failed(m) if m.contains("boom")));
        assert_eq!(res[1].outcome, InstallOutcome::Installed);
    }

    /// Without brew, brew tools report BrewMissing while scripts still run.
    #[test]
    fn brew_missing() {
        let a = tool("zed", InstallSpec::BrewCask { name: "zed".into() }, None);
        let b = tool("s", InstallSpec::Script { command: "ok".into(), env: BTreeMap::new() }, None);
        let r = FakeRunner::new(vec![]);
        let res = install_all(&[&a, &b], &r, None, &h(), false);
        assert_eq!(res[0].outcome, InstallOutcome::BrewMissing);
        assert_eq!(res[1].outcome, InstallOutcome::Installed);
    }

    /// Dry run yields WouldInstall and runs no install commands.
    #[test]
    fn dry_run_runs_nothing() {
        let a = tool("zed", InstallSpec::BrewCask { name: "zed".into() }, Some(Check::App { app: "/nonexistent/Zed.app".into() }));
        let b = tool("s", InstallSpec::Script { command: "ok".into(), env: BTreeMap::from([("K".into(), "v".into())]) }, None);
        let r = FakeRunner::new(vec![]);
        let res = install_all(&[&a, &b], &r, Some(&brew()), &h(), true);
        assert_eq!(res[0].outcome, InstallOutcome::WouldInstall("/opt/homebrew/bin/brew install --cask zed".into()));
        assert_eq!(res[1].outcome, InstallOutcome::WouldInstall("K=v /bin/sh -c ok".into()));
        assert!(r.lines().is_empty());
    }

    /// plan_install reports the already-installed flag and command.
    #[test]
    fn plan_reports_state() {
        let t = tool("jq", InstallSpec::BrewFormula { name: "jq".into() }, None);
        let r = FakeRunner::new(vec![]);
        let plans = plan_install(&[&t], &r, Some(&brew()), &h()).unwrap();
        assert!(plans[0].already_installed);
        assert_eq!(plans[0].steps[0].1, vec!["install", "jq"]);
    }

    /// A tool with config entries at the given live paths.
    fn with_config(mut t: Tool, lives: &[&str]) -> Tool {
        t.config = lives
            .iter()
            .enumerate()
            .map(|(i, l)| ConfigEntry { live: l.to_string(), store: format!("s{i}"), strategy: Default::default(), kind: None, import_from: None })
            .collect();
        t
    }

    /// CONFIG_PATH is the first live path; CONFIG_PATH_n follow config order.
    #[test]
    fn template_env_numbers_config_paths() {
        let t = with_config(tool("zed", InstallSpec::None, None), &["~/.config/zed/settings.json", "/abs/keymap.json"]);
        let env = template_env(&t, Path::new("/h"));
        assert_eq!(env["CONFIG_PATH"], "/h/.config/zed/settings.json");
        assert_eq!(env["CONFIG_PATH_1"], "/h/.config/zed/settings.json");
        assert_eq!(env["CONFIG_PATH_2"], "/abs/keymap.json");
        assert_eq!(env["TOOL_NAME"], "zed");
        assert_eq!(env["HOME"], "/h");
        assert!(!env.contains_key("CONFIG_PATH_3"));
    }

    /// Multi-step runs one `sh -e -c` with the template vars on top of its env.
    #[test]
    fn multi_step_uses_sh_e() {
        let env = BTreeMap::from([("CONFIG_PATH".to_string(), "mine".to_string()), ("K".to_string(), "v".to_string())]);
        let t = with_config(tool("m", InstallSpec::MultiStep { script: "a\nb".into(), env }, None), &["~/c"]);
        let r = FakeRunner::new(vec![]);
        assert_eq!(install_all(&[&t], &r, None, &h(), false)[0].outcome, InstallOutcome::Installed);
        let calls = r.calls.borrow();
        assert_eq!(calls[0].1, vec!["-e", "-c", "a\nb"]);
        assert_eq!(calls[0].2["K"], "v");
        assert_eq!(calls[0].2["CONFIG_PATH"], "/h/c");
    }

    /// Download steps for the given URL, run through a FakeRunner.
    fn download(url: &str, failing: Vec<&'static str>) -> (InstallOutcome, Vec<String>) {
        let t = tool("d", InstallSpec::Download { url: url.into(), args: vec!["-y".into()], env: BTreeMap::new() }, None);
        let r = FakeRunner::new(failing);
        let out = install_all(&[&t], &r, None, &h(), false).remove(0).outcome;
        (out, r.lines())
    }

    #[test]
    fn download_sh_runs_curl_then_sh() {
        let (out, lines) = download("https://x.dev/get/install.sh?v=1", vec![]);
        assert_eq!(out, InstallOutcome::Installed);
        assert!(lines[0].starts_with("/usr/bin/curl -fsSL -o ") && lines[0].ends_with("/install.sh https://x.dev/get/install.sh?v=1"), "{lines:?}");
        assert!(lines[1].starts_with("/bin/sh ") && lines[1].ends_with("/install.sh -y"), "{lines:?}");
        assert_eq!(lines.len(), 2);
    }

    #[test]
    fn download_pkg_opens_installer() {
        let (_, lines) = download("https://x.dev/App.pkg", vec![]);
        assert!(lines[1].starts_with("/usr/bin/open -W ") && lines[1].ends_with("/App.pkg"), "{lines:?}");
        assert_eq!(lines.len(), 2);
    }

    #[test]
    fn download_binary_chmods_and_execs() {
        let (_, lines) = download("https://x.dev/", vec![]);
        assert!(lines[1].starts_with("/bin/chmod +x ") && lines[1].ends_with("/download"), "{lines:?}");
        assert!(lines[2].ends_with("/download -y"), "{lines:?}");
    }

    #[test]
    fn download_curl_failure_stops() {
        let (out, lines) = download("https://x.dev/install.sh", vec!["curl"]);
        assert!(matches!(out, InstallOutcome::Failed(m) if m.contains("curl")));
        assert_eq!(lines.len(), 1);
    }

    #[test]
    fn download_dry_run_shows_steps() {
        let t = tool("d", InstallSpec::Download { url: "https://x.dev/a.sh".into(), args: vec![], env: BTreeMap::new() }, None);
        let r = FakeRunner::new(vec![]);
        let res = install_all(&[&t], &r, None, &h(), true);
        assert_eq!(
            res[0].outcome,
            InstallOutcome::WouldInstall("/usr/bin/curl -fsSL -o $TMPDIR/dotsync-dl/a.sh https://x.dev/a.sh && /bin/sh $TMPDIR/dotsync-dl/a.sh".into())
        );
        assert!(r.lines().is_empty());
    }

    /// The setup script runs with sh -e and the template vars; failure errors.
    #[test]
    fn setup_runs_with_vars() {
        let mut t = with_config(tool("s", InstallSpec::None, None), &["~/c"]);
        assert!(run_setup(&t, &FakeRunner::new(vec![]), Path::new("/h")).is_err());
        t.setup = Some(SetupSpec { script: "echo $CONFIG_PATH".into(), env: BTreeMap::new() });
        let r = FakeRunner::new(vec![]);
        run_setup(&t, &r, Path::new("/h")).unwrap();
        let calls = r.calls.borrow();
        assert_eq!(calls[0].1, vec!["-e", "-c", "echo $CONFIG_PATH"]);
        assert_eq!(calls[0].2["CONFIG_PATH_1"], "/h/c");
        assert!(run_setup(&t, &FakeRunner::new(vec!["echo"]), Path::new("/h")).is_err());
    }

    /// GitHub release tools count as installed only with a recorded release.
    #[test]
    fn github_installed_follows_record() {
        let t = tool("g", InstallSpec::GithubRelease { repo: "o/r".into(), asset: None, bin: None }, None);
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::with_root(root.path());
        let r = FakeRunner::new(vec![]);
        assert!(!is_installed(&t, &r, None, &paths).unwrap());
        assert_eq!(install_all(&[&t], &r, None, &paths, true)[0].outcome, InstallOutcome::WouldInstall("download latest release of o/r (asset: auto)".into()));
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
        let res = install_all(&[&t], &r, Some(&brew()), &h(), false);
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
        install_all(&[&t], &r, Some(&brew()), &h(), false);
        assert_eq!(r.lines(), vec!["/opt/homebrew/bin/brew list --formula jq"]);

        let r = FakeRunner::new(vec!["list", "install jq"]);
        let res = install_all(&[&t], &r, Some(&brew()), &h(), false);
        assert!(matches!(res[0].outcome, InstallOutcome::Failed(_)));
        assert!(!r.lines().iter().any(|l| l.contains("echo hi")));
    }

    /// A failing post-install command stops the rest and is reported.
    #[test]
    fn post_install_failure_reported() {
        let t = with_post(tool("s", InstallSpec::Script { command: "ok".into(), env: BTreeMap::new() }, None), &["bad-cmd", "echo later"]);
        let r = FakeRunner::new(vec!["bad-cmd"]);
        let res = install_all(&[&t], &r, None, &h(), false);
        assert!(matches!(&res[0].outcome, InstallOutcome::Failed(m) if m.contains("post-install command 1 of 2")), "{:?}", res[0]);
        assert!(!r.lines().iter().any(|l| l.contains("echo later")));
    }

    /// Post-install commands also follow the new install methods, in dry runs too.
    #[test]
    fn post_install_follows_new_methods() {
        let t = with_post(tool("m", InstallSpec::MultiStep { script: "a\nb".into(), env: BTreeMap::new() }, None), &["echo after"]);
        let r = FakeRunner::new(vec![]);
        assert_eq!(install_all(&[&t], &r, None, &h(), false)[0].outcome, InstallOutcome::Installed);
        assert_eq!(r.lines().last().unwrap(), "/bin/sh -c echo after");
        let g = with_post(tool("g", InstallSpec::GithubRelease { repo: "o/r".into(), asset: None, bin: None }, None), &["echo after"]);
        let root = tempfile::tempdir().unwrap();
        let res = install_all(&[&g], &r, None, &Paths::with_root(root.path()), true);
        assert_eq!(res[0].outcome, InstallOutcome::WouldInstall("download latest release of o/r (asset: auto) && /bin/sh -c 'echo after'".into()));
    }

    /// Dry run lists post-install commands without running them.
    #[test]
    fn post_install_dry_run() {
        let t = with_post(tool("s", InstallSpec::Script { command: "ok".into(), env: BTreeMap::new() }, None), &["echo hi"]);
        let r = FakeRunner::new(vec![]);
        let res = install_all(&[&t], &r, None, &h(), true);
        assert_eq!(res[0].outcome, InstallOutcome::WouldInstall("/bin/sh -c ok && /bin/sh -c 'echo hi'".into()));
        assert!(r.lines().is_empty());
    }

    /// The Homebrew one-liner matches brew.sh.
    #[test]
    fn homebrew_command() {
        assert!(install_homebrew_command().contains("Homebrew/install/HEAD/install.sh"));
    }
}
