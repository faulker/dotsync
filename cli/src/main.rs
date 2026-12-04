//! dotsync CLI: a thin shell over `dotsync_core::Dotsync`. All logic lives
//! in the core; this file only parses arguments and prints results.

use clap::{Parser, Subcommand, ValueEnum};
use dotsync_core::sync::{EngineState, LogLevel, Resolution};
use dotsync_core::{Dotsync, DotsyncError, ProfileSource};
use std::process::ExitCode;

/// dotsync: keep dotfiles and app settings in sync across Macs.
#[derive(Parser, Debug)]
#[command(name = "dotsync", version, about)]
struct Cli {
    /// Put all dotsync files under this directory instead of $HOME (for tests).
    #[arg(long, global = true, value_name = "DIR")]
    root: Option<String>,
    /// Keychain service name for target secrets (default: dotsync).
    #[arg(long, global = true, value_name = "NAME", hide = true)]
    keychain_service: Option<String>,
    #[command(subcommand)]
    command: Command,
}

/// Conflict resolution choices.
#[derive(ValueEnum, Clone, Copy, Debug)]
enum Keep {
    /// Push the local version.
    Local,
    /// Pull the remote version.
    Remote,
    /// Keep local and save the remote beside it.
    Both,
}

/// Log level filter.
#[derive(ValueEnum, Clone, Copy, Debug)]
enum Level {
    /// Everything.
    Info,
    /// Warnings and errors.
    Warn,
    /// Errors only.
    Error,
}

/// Top-level subcommands.
#[derive(Subcommand, Debug)]
enum Command {
    /// Install tools for the enabled templates.
    Install {
        /// Show what would happen without changing anything.
        #[arg(long)]
        dry_run: bool,
        /// Install only this tool.
        tool: Option<String>,
    },
    /// Link store entries into place.
    Link {
        /// Show what would happen without changing anything.
        #[arg(long)]
        dry_run: bool,
        /// Only this tool.
        tool: Option<String>,
    },
    /// Move a tool's existing live files into the store and link them back.
    Adopt {
        /// Tool name.
        tool: String,
        /// Back up and replace an existing store entry.
        #[arg(long)]
        force: bool,
        /// Show what would happen without changing anything.
        #[arg(long)]
        dry_run: bool,
    },
    /// Replace links with real copies of their content.
    Unlink {
        /// Show what would happen without changing anything.
        #[arg(long)]
        dry_run: bool,
        /// Only this tool.
        tool: Option<String>,
    },
    /// Seed the store from an existing backup folder.
    Import {
        /// Backup folder to read from.
        folder: String,
        /// Show what would happen without changing anything.
        #[arg(long)]
        dry_run: bool,
    },
    /// Show tools, entry statuses and sync status.
    Status,
    /// Show what a tool's template would run and link, before approving it.
    Review {
        /// Tool name.
        tool: String,
    },
    /// Approve a reviewed template on this Mac (the hash comes from `review`).
    Approve {
        /// Tool name.
        tool: String,
        /// Hash printed by `dotsync review`.
        hash: String,
    },
    /// Set up an approved tool on this Mac: enable, install, then link its
    /// synced config (or adopt this Mac's config when nothing is synced yet).
    Setup {
        /// Tool name.
        tool: String,
        /// Where this Mac's config differs from the synced one, keep this Mac's.
        #[arg(long, conflicts_with = "use_synced")]
        keep_local: bool,
        /// Where this Mac's config differs from the synced one, use the synced one.
        #[arg(long)]
        use_synced: bool,
    },
    /// List a tool's config profiles, or switch this Mac to one.
    Profile {
        /// Tool name.
        tool: String,
        /// Profile to use (omit to list the profiles).
        profile: Option<String>,
        /// Create or replace the profile from this Mac's current files.
        #[arg(long, conflicts_with = "from")]
        local: bool,
        /// Create or replace the profile as a copy of another profile.
        #[arg(long, value_name = "PROFILE")]
        from: Option<String>,
    },
    /// Run a tool's setup script now (again, if it already ran on this Mac).
    RunSetup {
        /// Tool name.
        tool: String,
    },
    /// Update tools installed from GitHub releases to their latest release.
    Update {
        /// Only this tool (default: every tool with a newer release).
        tool: Option<String>,
        /// Only list available updates; install nothing.
        #[arg(long)]
        check: bool,
    },
    /// Run one sync pass against all targets.
    Sync,
    /// List unresolved sync conflicts.
    Conflicts,
    /// Resolve a sync conflict.
    Resolve {
        /// Target id.
        target: String,
        /// Conflicted store-relative path.
        path: String,
        /// Which version to keep.
        #[arg(long, value_enum)]
        keep: Keep,
    },
    /// Show recent log output.
    Logs {
        /// Maximum number of events.
        #[arg(long, default_value_t = 50)]
        limit: u64,
        /// Minimum level.
        #[arg(long, value_enum, default_value = "info")]
        level: Level,
    },
    /// Manage sync targets.
    #[command(subcommand)]
    Target(TargetCommand),
}

/// `dotsync target` subcommands.
#[derive(Subcommand, Debug)]
enum TargetCommand {
    /// Add or replace a sync target.
    #[command(subcommand)]
    Add(AddCommand),
    /// Test connectivity to a target.
    Test {
        /// Target id.
        id: String,
    },
    /// List targets.
    List,
    /// Remove a target and its saved credentials.
    Remove {
        /// Target id.
        id: String,
    },
}

/// `dotsync target add` kinds.
#[derive(Subcommand, Debug)]
enum AddCommand {
    /// An S3-compatible bucket. The secret key is read from DOTSYNC_SECRET_KEY.
    S3 {
        /// Target id.
        id: String,
        /// Endpoint URL, e.g. https://s3.example.com
        #[arg(long)]
        endpoint: String,
        /// Region.
        #[arg(long)]
        region: String,
        /// Bucket name.
        #[arg(long)]
        bucket: String,
        /// Key prefix inside the bucket.
        #[arg(long, default_value = "")]
        prefix: String,
        /// Use path-style addressing.
        #[arg(long)]
        path_style: bool,
        /// Access key id.
        #[arg(long)]
        access_key: String,
    },
    /// A local or synced folder (e.g. a cloud drive folder).
    Folder {
        /// Target id.
        id: String,
        /// Folder path (`~` allowed).
        path: String,
    },
}

/// Prints link reports and returns whether any entry failed.
fn print_links(reports: &[dotsync_core::app::LinkReport]) -> bool {
    let mut failed = false;
    for r in reports {
        failed |= r.action == "error";
        let detail = if r.detail.is_empty() { String::new() } else { format!(" ({})", r.detail) };
        let live = if r.live.is_empty() { String::new() } else { format!("{} ", r.live) };
        println!("{}: {live}{}{detail}", r.tool, r.action);
    }
    failed
}

/// Prints tools with entry statuses and the engine status.
fn run_status(ds: &Dotsync) -> Result<bool, DotsyncError> {
    for t in ds.tools()? {
        let mut state = String::new();
        if !t.enabled {
            state.push_str(&format!(" [available: dotsync setup {}]", t.name));
        }
        if !t.approved {
            state.push_str(&format!(" [needs review: dotsync review {}]", t.name));
        }
        if !t.category.is_empty() {
            state.push_str(&format!(" [{}]", t.category));
        }
        if t.profiles.len() > 1 {
            state.push_str(&format!(" [profile: {}]", t.profile));
        }
        println!("{} ({}, {}){state}", t.name, t.install_method, if t.installed { "installed" } else { "not installed" });
        for e in t.entries {
            println!("  {} [{}] {}", e.live, e.strategy, e.status);
        }
    }
    let st = ds.status()?;
    let state = match &st.state {
        EngineState::Idle => "idle".to_string(),
        EngineState::Syncing => "syncing".to_string(),
        EngineState::Paused => "paused".to_string(),
        EngineState::Error { message } => format!("error: {message}"),
    };
    println!("sync: {state}, last sync {}, {} conflict(s)", st.last_sync_unix, st.conflict_count);
    for t in st.per_target {
        let err = t.last_error.map(|e| format!(", error: {e}")).unwrap_or_default();
        println!("  {}: up {} down {} del {} conflicts {}{err}", t.target_id, t.uploaded, t.downloaded, t.deleted, t.conflicts);
    }
    Ok(true)
}

/// Executes one command; returns false when something reported a failure.
fn run(ds: &Dotsync, command: Command) -> Result<bool, DotsyncError> {
    match command {
        Command::Install { dry_run, tool } => {
            let mut ok = true;
            for r in ds.install(tool, dry_run)? {
                match r.outcome.as_str() {
                    "already_installed" => println!("{}: already installed", r.tool),
                    "installed" => println!("{}: installed", r.tool),
                    "would_install" => println!("{}: would run: {}", r.tool, r.detail),
                    "brew_missing" => {
                        ok = false;
                        println!("{}: Homebrew missing; install it with: {}", r.tool, r.detail);
                    }
                    _ => {
                        ok = false;
                        println!("{}: FAILED: {}", r.tool, r.detail);
                    }
                }
            }
            Ok(ok)
        }
        Command::Review { tool } => {
            let r = ds.template_review(tool)?;
            println!("{}", r.text.trim_end());
            println!();
            println!("Runs:");
            if r.commands.is_empty() {
                println!("  nothing");
            }
            for c in &r.commands {
                println!("  {c}");
            }
            println!("Links or copies:");
            for p in &r.live_paths {
                println!("  {p}");
            }
            if r.approved {
                println!("\nAlready approved on this Mac.");
            } else {
                println!("\nIf this looks right: dotsync approve {} {}", r.name, r.hash);
            }
            Ok(true)
        }
        Command::Approve { tool, hash } => {
            ds.approve_template(tool.clone(), hash)?;
            println!("approved {tool}");
            Ok(true)
        }
        Command::Link { dry_run, tool } => Ok(!print_links(&ds.link(tool, dry_run)?)),
        Command::Adopt { tool, force, dry_run } => Ok(!print_links(&ds.adopt(tool, force, dry_run)?)),
        Command::Unlink { dry_run, tool } => Ok(!print_links(&ds.unlink(tool, dry_run)?)),
        Command::Import { folder, dry_run } => Ok(!print_links(&ds.import_folder(folder, dry_run)?)),
        Command::Status => run_status(ds),
        Command::Setup { tool, keep_local, use_synced } => {
            let plan = ds.setup_plan(tool.clone())?;
            if !plan.choices.is_empty() && !keep_local && !use_synced {
                eprintln!("{tool} already has its own config on this Mac that differs from the synced one:");
                for c in &plan.choices {
                    eprintln!("  {}", c.live);
                }
                eprintln!("run again with --keep-local (keep this Mac's) or --use-synced (use the synced one); the other side is backed up");
                return Ok(false);
            }
            Ok(!print_links(&ds.setup_tool(tool, keep_local)?))
        }
        Command::Profile { tool, profile, local, from } => {
            let Some(profile) = profile else {
                let active = ds.tools()?.into_iter().find(|t| t.name == tool).map(|t| t.profile).unwrap_or_default();
                for p in ds.tool_profiles(tool)? {
                    println!("{} {p}", if p == active { "*" } else { " " });
                }
                return Ok(true);
            };
            let source = match (local, from) {
                (true, _) => ProfileSource::Local,
                (_, Some(from)) => ProfileSource::Clone { from },
                _ => ProfileSource::Synced,
            };
            Ok(!print_links(&ds.set_tool_profile(tool, profile, source)?))
        }
        Command::RunSetup { tool } => Ok(!print_links(&[ds.run_setup_script(tool)?])),
        Command::Update { tool, check } => run_update(ds, tool, check),
        Command::Sync => {
            ds.sync_now()?;
            let st = ds.status()?;
            println!("synced; {} conflict(s)", st.conflict_count);
            let added = ds.reload_templates()?;
            if !added.is_empty() {
                println!("new tools available: {}; run `dotsync setup <tool>`", added.join(", "));
            }
            Ok(true)
        }
        Command::Conflicts => {
            for c in ds.conflicts()? {
                println!("{} {} (remote from {})", c.target_id, c.path, c.remote_machine);
            }
            Ok(true)
        }
        Command::Resolve { target, path, keep } => {
            let r = match keep {
                Keep::Local => Resolution::KeepLocal,
                Keep::Remote => Resolution::KeepRemote,
                Keep::Both => Resolution::KeepBoth,
            };
            ds.resolve(target, path, r)?;
            println!("resolved");
            Ok(true)
        }
        Command::Logs { limit, level } => {
            let min = match level {
                Level::Info => LogLevel::Info,
                Level::Warn => LogLevel::Warn,
                Level::Error => LogLevel::Error,
            };
            for e in ds.recent_logs(limit, min)? {
                println!("{} {:?} {}", e.ts_unix, e.level, e.message);
            }
            Ok(true)
        }
        Command::Target(t) => run_target(ds, t),
    }
}

/// Executes a `target` subcommand.
/// Lists or installs newer GitHub releases (one tool, or every outdated one).
fn run_update(ds: &Dotsync, tool: Option<String>, check: bool) -> Result<bool, DotsyncError> {
    let mut ok = true;
    let names: Vec<String> = if check || tool.is_none() {
        let mut names = Vec::new();
        for u in ds.check_updates()? {
            if !u.error.is_empty() {
                ok = false;
                println!("{}: update check FAILED: {}", u.tool, u.error);
            } else if tool.as_deref().is_none_or(|t| t == u.tool) {
                println!("{}: {} -> {}", u.tool, u.installed, u.latest);
                names.push(u.tool);
            }
        }
        if names.is_empty() && ok {
            println!("everything is up to date");
        }
        names
    } else {
        tool.into_iter().collect()
    };
    if check {
        return Ok(ok);
    }
    for name in names {
        let r = ds.update_tool(name)?;
        if r.outcome == "installed" {
            println!("{}: updated to {}", r.tool, r.detail);
        } else {
            ok = false;
            println!("{}: update FAILED: {}", r.tool, r.detail);
        }
    }
    Ok(ok)
}

/// Runs a `target` subcommand.
fn run_target(ds: &Dotsync, command: TargetCommand) -> Result<bool, DotsyncError> {
    match command {
        TargetCommand::Add(AddCommand::Folder { id, path }) => ds.upsert_folder_target(id, path)?,
        TargetCommand::Add(AddCommand::S3 { id, endpoint, region, bucket, prefix, path_style, access_key }) => {
            let secret = std::env::var("DOTSYNC_SECRET_KEY").map_err(|_| DotsyncError::Message {
                message: "set DOTSYNC_SECRET_KEY to the S3 secret key (prompts are not supported)".into(),
            })?;
            ds.upsert_s3_target(id, endpoint, region, bucket, prefix, path_style, access_key, secret)?;
        }
        TargetCommand::Test { id } => {
            ds.test_target(id.clone())?;
            println!("{id}: ok");
            return Ok(true);
        }
        TargetCommand::List => {
            for t in ds.targets()? {
                let place = if t.kind == "s3" { format!("{}/{}/{}", t.endpoint, t.bucket, t.prefix) } else { t.path };
                println!("{} [{}] {place}", t.id, t.kind);
            }
            return Ok(true);
        }
        TargetCommand::Remove { id } => ds.remove_target(id)?,
    }
    println!("ok");
    Ok(true)
}

/// Parses arguments, opens `Dotsync` and dispatches.
fn main() -> ExitCode {
    let cli = Cli::parse();
    let ds = match cli.keychain_service {
        Some(svc) => Dotsync::with_keychain(cli.root, svc),
        None => Dotsync::new(cli.root),
    };
    match ds.and_then(|ds| run(&ds, cli.command)) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    /// The clap definition is internally consistent.
    #[test]
    fn cli_definition_valid() {
        Cli::command().debug_assert();
    }

    /// Every command parses, including global --root and --dry-run.
    #[test]
    fn commands_parse() {
        for args in [
            vec!["dotsync", "--root", "/t", "install", "--dry-run"],
            vec!["dotsync", "link"],
            vec!["dotsync", "adopt", "zsh", "--force", "--dry-run"],
            vec!["dotsync", "unlink", "zsh"],
            vec!["dotsync", "import", "/b"],
            vec!["dotsync", "status"],
            vec!["dotsync", "sync"],
            vec!["dotsync", "conflicts"],
            vec!["dotsync", "resolve", "t", "a", "--keep", "local"],
            vec!["dotsync", "logs", "--limit", "5", "--level", "warn"],
            vec!["dotsync", "target", "add", "folder", "f", "/p"],
            vec!["dotsync", "target", "add", "s3", "s", "--endpoint", "e", "--region", "r", "--bucket", "b", "--access-key", "k"],
            vec!["dotsync", "target", "test", "x"],
            vec!["dotsync", "target", "list"],
            vec!["dotsync", "target", "remove", "x"],
        ] {
            Cli::try_parse_from(&args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
        }
    }
}
