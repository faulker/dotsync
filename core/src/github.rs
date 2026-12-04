//! GitHub release installs: look up a repo's latest release, pick the asset
//! for this Mac, download and extract it, then install what it contains
//! (an .app into `~/Applications`, a .pkg via Installer, or a binary into
//! `~/.local/bin`). The installed tag is recorded in a local, never-synced
//! file so updates can be offered. Network and archive tools run through a
//! [`CommandRunner`] (curl, tar, ditto, hdiutil), so tests can stub them.

use crate::install::{fresh_temp_dir, CommandRunner};
use crate::template::{InstallSpec, Tool};
use crate::{Error, Paths, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// A release and its downloadable assets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// Release tag, e.g. `v1.2.3`.
    pub tag: String,
    /// Uploaded assets.
    pub assets: Vec<Asset>,
}

/// One release asset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    /// File name.
    pub name: String,
    /// Direct download URL.
    pub url: String,
}

/// What dotsync installed from a release, by tool name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseRecord {
    /// Installed tag.
    pub tag: String,
    /// Where it went; `None` for a .pkg (Installer decides).
    #[serde(default)]
    pub installed_path: Option<String>,
}

/// What a release contained that can be installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Installable {
    /// An app bundle.
    App(PathBuf),
    /// An installer package.
    Pkg(PathBuf),
    /// An executable file.
    Binary(PathBuf),
}

/// How a downloaded asset is unpacked, from its file name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Archive {
    Tar,
    Zip,
    Dmg,
    Pkg,
    Raw,
}

/// Classifies an asset name by extension.
fn archive_kind(name: &str) -> Archive {
    let n = name.to_ascii_lowercase();
    if [".tar.gz", ".tgz", ".tar.xz", ".txz", ".tar.bz2", ".tbz", ".tar"].iter().any(|e| n.ends_with(e)) {
        Archive::Tar
    } else if n.ends_with(".zip") {
        Archive::Zip
    } else if n.ends_with(".dmg") {
        Archive::Dmg
    } else if n.ends_with(".pkg") {
        Archive::Pkg
    } else {
        Archive::Raw
    }
}

/// Parses the GitHub "latest release" API response.
pub fn parse_release(json: &str) -> Result<Release> {
    #[derive(Deserialize)]
    struct RawAsset {
        name: String,
        browser_download_url: String,
    }
    #[derive(Deserialize)]
    struct RawRelease {
        tag_name: String,
        #[serde(default)]
        assets: Vec<RawAsset>,
    }
    let raw: RawRelease =
        serde_json::from_str(json).map_err(|e| Error::Install(format!("unexpected GitHub API response: {e}")))?;
    Ok(Release {
        tag: raw.tag_name,
        assets: raw.assets.into_iter().map(|a| Asset { name: a.name, url: a.browser_download_url }).collect(),
    })
}

/// Fetches the latest release of `repo` (`owner/name`) with curl.
pub fn latest_release(repo: &str, runner: &dyn CommandRunner) -> Result<Release> {
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let args: Vec<String> =
        ["-fsSL", "-H", "Accept: application/vnd.github+json", &url].iter().map(|s| s.to_string()).collect();
    let out = runner.run("/usr/bin/curl", &args, &BTreeMap::new())?;
    if out.status_code != 0 {
        return Err(Error::Install(format!("could not fetch latest release of {repo}: {}", out.stderr.trim())));
    }
    parse_release(&out.stdout)
}

/// Shell-style glob match supporting `*` and `?`, case-insensitive.
pub fn glob_match(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let n: Vec<char> = name.to_lowercase().chars().collect();
    let (mut pi, mut ni) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ni;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ni = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// Architecture keywords for `arch` (as in `std::env::consts::ARCH`).
fn arch_words(arch: &str) -> &'static [&'static str] {
    match arch {
        "aarch64" => &["arm64", "aarch64", "apple-silicon"],
        "x86_64" => &["x86_64", "x86-64", "amd64", "x64", "intel"],
        _ => &[],
    }
}

/// True for checksum, signature and metadata files that are never installs.
fn is_sidecar(lower: &str) -> bool {
    const EXT: [&str; 12] =
        [".sha256", ".sha512", ".sha256sum", ".md5", ".sig", ".asc", ".minisig", ".pem", ".txt", ".sbom", ".json", ".intoto.jsonl"];
    EXT.iter().any(|e| lower.ends_with(e)) || lower.contains("checksums")
}

/// Preference among formats when scores tie (higher wins).
fn format_rank(name: &str) -> u8 {
    match archive_kind(name) {
        Archive::Tar | Archive::Zip => 3,
        Archive::Dmg => 2,
        Archive::Pkg => 1,
        Archive::Raw => 0,
    }
}

/// Picks the asset to install. With `pattern`, exactly one asset must match
/// it. Otherwise assets for macOS are scored by `arch` (own arch beats
/// universal beats unmarked; another arch is excluded), ties broken by
/// format (archives, then dmg, then pkg, then bare files). Errors list the
/// candidates and suggest setting `asset`.
pub fn pick_asset<'a>(assets: &'a [Asset], pattern: Option<&str>, arch: &str) -> Result<&'a Asset> {
    let names = |list: &[&Asset]| list.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ");
    if let Some(p) = pattern {
        let hits: Vec<&Asset> = assets.iter().filter(|a| glob_match(p, &a.name)).collect();
        return match hits.as_slice() {
            [one] => Ok(one),
            [] => Err(Error::Install(format!(
                "no release asset matches {p:?}; assets: {}",
                names(&assets.iter().collect::<Vec<_>>())
            ))),
            many => Err(Error::Install(format!("asset pattern {p:?} matches several assets: {}", names(many)))),
        };
    }
    let own = arch_words(arch);
    let other: Vec<&str> =
        ["aarch64", "x86_64"].iter().filter(|a| **a != arch).flat_map(|a| arch_words(a).iter().copied()).collect();
    let mut scored: Vec<(u8, u8, &Asset)> = Vec::new();
    for a in assets {
        let l = a.name.to_ascii_lowercase();
        if is_sidecar(&l) {
            continue;
        }
        let mac = ["darwin", "macos", "apple", "mac", "osx"].iter().any(|w| l.contains(w))
            || matches!(archive_kind(&l), Archive::Dmg | Archive::Pkg);
        if !mac {
            continue;
        }
        let score = if own.iter().any(|w| l.contains(w)) {
            2
        } else if l.contains("universal") {
            1
        } else if other.iter().any(|w| l.contains(w)) {
            continue;
        } else {
            0
        };
        scored.push((score, format_rank(&l), a));
    }
    let Some(best) = scored.iter().map(|(s, f, _)| (*s, *f)).max() else {
        return Err(Error::Install(format!(
            "no macOS asset found for {arch}; set `asset` to choose one of: {}",
            names(&assets.iter().collect::<Vec<_>>())
        )));
    };
    let top: Vec<&Asset> = scored.iter().filter(|(s, f, _)| (*s, *f) == best).map(|(_, _, a)| *a).collect();
    match top.as_slice() {
        [one] => Ok(one),
        many => Err(Error::Install(format!("several assets fit this Mac ({}); set `asset` to choose one", names(many)))),
    }
}

/// True when `p` has any execute bit set.
fn is_executable(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

/// Collects apps, pkgs and executables under `dir`, at most `depth` levels
/// down. Symlinks are skipped and app bundles are not entered.
fn scan(dir: &Path, depth: usize, apps: &mut Vec<PathBuf>, pkgs: &mut Vec<PathBuf>, exes: &mut Vec<PathBuf>) -> Result<()> {
    let io = |source| Error::Io { path: dir.to_path_buf(), source };
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir).map_err(io)?.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort();
    for p in entries {
        let Ok(meta) = std::fs::symlink_metadata(&p) else { continue };
        let lower = p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        if meta.file_type().is_symlink() || lower.starts_with('.') {
            continue;
        }
        if meta.is_dir() {
            if lower.ends_with(".app") {
                apps.push(p);
            } else if depth > 0 {
                scan(&p, depth - 1, apps, pkgs, exes)?;
            }
        } else if lower.ends_with(".pkg") {
            pkgs.push(p);
        } else if is_executable(&meta) {
            exes.push(p);
        }
    }
    Ok(())
}

/// Finds what to install in an extracted release: the executable named
/// `bin` when given, else a single app, else a single pkg, else a single
/// executable. Several of a kind (or nothing) is an error naming them.
pub fn find_installable(dir: &Path, bin: Option<&str>) -> Result<Installable> {
    let (mut apps, mut pkgs, mut exes) = (vec![], vec![], vec![]);
    scan(dir, 3, &mut apps, &mut pkgs, &mut exes)?;
    let file_names = |l: &[PathBuf]| {
        l.iter().map(|p| p.file_name().unwrap_or_default().to_string_lossy().into_owned()).collect::<Vec<_>>().join(", ")
    };
    if let Some(b) = bin {
        return exes
            .iter()
            .find(|p| p.file_name().is_some_and(|n| n == b))
            .map(|p| Installable::Binary(p.clone()))
            .ok_or_else(|| Error::Install(format!("no executable named {b:?} in the release (found: {})", file_names(&exes))));
    }
    match (apps.as_slice(), pkgs.as_slice(), exes.as_slice()) {
        ([app], _, _) => Ok(Installable::App(app.clone())),
        ([_, _, ..], _, _) => Err(Error::Install(format!("release holds several apps: {}", file_names(&apps)))),
        ([], [pkg], _) => Ok(Installable::Pkg(pkg.clone())),
        ([], [_, _, ..], _) => Err(Error::Install(format!("release holds several packages: {}", file_names(&pkgs)))),
        ([], [], [exe]) => Ok(Installable::Binary(exe.clone())),
        ([], [], []) => Err(Error::Install("release holds no app, package or executable".into())),
        ([], [], many) => Err(Error::Install(format!(
            "release holds several executables ({}); set `bin` to choose one",
            file_names(many)
        ))),
    }
}

/// Runs one command, turning a non-zero exit into an error.
fn run_ok(runner: &dyn CommandRunner, program: &str, args: &[String]) -> Result<()> {
    let out = runner.run(program, args, &BTreeMap::new())?;
    if out.status_code != 0 {
        return Err(Error::Install(format!("{program} exited with {}: {}", out.status_code, out.stderr.trim())));
    }
    Ok(())
}

/// Turns path-like values into owned strings for command arguments.
fn args(parts: &[&dyn AsRef<std::ffi::OsStr>]) -> Vec<String> {
    parts.iter().map(|p| p.as_ref().to_string_lossy().into_owned()).collect()
}

/// Installs one thing found in a release and returns where it went.
fn place(item: &Installable, bin_name: &str, runner: &dyn CommandRunner, paths: &Paths) -> Result<Option<String>> {
    let io = |path: &Path| {
        let path = path.to_path_buf();
        move |source| Error::Io { path, source }
    };
    match item {
        Installable::App(app) => {
            let apps = paths.home.join("Applications");
            std::fs::create_dir_all(&apps).map_err(io(&apps))?;
            let dest = apps.join(app.file_name().unwrap_or_default());
            if dest.exists() {
                std::fs::remove_dir_all(&dest).map_err(io(&dest))?;
            }
            run_ok(runner, "/usr/bin/ditto", &args(&[app, &dest]))?;
            Ok(Some(dest.display().to_string()))
        }
        Installable::Pkg(pkg) => {
            run_ok(runner, "/usr/bin/open", &args(&[&"-W", pkg]))?;
            Ok(None)
        }
        Installable::Binary(exe) => {
            use std::os::unix::fs::PermissionsExt;
            let bin_dir = paths.home.join(".local").join("bin");
            std::fs::create_dir_all(&bin_dir).map_err(io(&bin_dir))?;
            let dest = bin_dir.join(bin_name);
            std::fs::copy(exe, &dest).map_err(io(&dest))?;
            std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755)).map_err(io(&dest))?;
            Ok(Some(dest.display().to_string()))
        }
    }
}

/// Downloads `asset` into `tmp`, unpacks it and installs its contents.
fn install_asset(
    asset: &Asset,
    bin: Option<&str>,
    default_bin: &str,
    tmp: &Path,
    runner: &dyn CommandRunner,
    paths: &Paths,
) -> Result<Option<String>> {
    let file = tmp.join(&asset.name);
    run_ok(runner, "/usr/bin/curl", &args(&[&"-fsSL", &"-o", &file, &asset.url]))?;
    let out = tmp.join("x");
    let name_of = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    match archive_kind(&asset.name) {
        Archive::Tar | Archive::Zip => {
            std::fs::create_dir_all(&out).map_err(|source| Error::Io { path: out.clone(), source })?;
            if archive_kind(&asset.name) == Archive::Tar {
                run_ok(runner, "/usr/bin/tar", &args(&[&"-xf", &file, &"-C", &out]))?;
            } else {
                run_ok(runner, "/usr/bin/ditto", &args(&[&"-x", &"-k", &file, &out]))?;
            }
            let item = find_installable(&out, bin)?;
            let name = match &item {
                Installable::Binary(p) => name_of(p),
                _ => default_bin.to_string(),
            };
            place(&item, &name, runner, paths)
        }
        Archive::Dmg => {
            let mnt = tmp.join("mnt");
            run_ok(runner, "/usr/bin/hdiutil", &args(&[&"attach", &"-nobrowse", &"-readonly", &"-mountpoint", &mnt, &file]))?;
            let placed = find_installable(&mnt, bin).and_then(|item| {
                let name = match &item {
                    Installable::Binary(p) => name_of(p),
                    _ => default_bin.to_string(),
                };
                place(&item, &name, runner, paths)
            });
            let _ = runner.run("/usr/bin/hdiutil", &args(&[&"detach", &mnt]), &BTreeMap::new());
            placed
        }
        Archive::Pkg => place(&Installable::Pkg(file), default_bin, runner, paths),
        Archive::Raw => place(&Installable::Binary(file), bin.unwrap_or(default_bin), runner, paths),
    }
}

/// The repo, asset pattern and bin of a GitHub release tool.
fn spec(tool: &Tool) -> Result<(&str, Option<&str>, Option<&str>)> {
    match &tool.install {
        InstallSpec::GithubRelease { repo, asset, bin } => Ok((repo, asset.as_deref(), bin.as_deref())),
        _ => Err(Error::Install(format!("tool {:?} does not install from a GitHub release", tool.name))),
    }
}

/// Dry-run description of a GitHub release install (no network).
pub fn describe(tool: &Tool) -> String {
    match spec(tool) {
        Ok((repo, asset, _)) => format!("download latest release of {repo} (asset: {})", asset.unwrap_or("auto")),
        Err(e) => e.to_string(),
    }
}

/// Installs the latest release of a GitHub release tool for this Mac and
/// records its tag. Used for first installs and updates alike.
pub fn install(tool: &Tool, runner: &dyn CommandRunner, paths: &Paths) -> Result<ReleaseRecord> {
    let (repo, pattern, bin) = spec(tool)?;
    let release = latest_release(repo, runner)?;
    let asset = pick_asset(&release.assets, pattern, std::env::consts::ARCH)?;
    let default_bin = bin.unwrap_or_else(|| repo.rsplit('/').next().unwrap_or(repo));
    let tmp = fresh_temp_dir("dotsync-gh")?;
    let placed = install_asset(asset, bin, default_bin, &tmp, runner, paths);
    let _ = std::fs::remove_dir_all(&tmp);
    let record = ReleaseRecord { tag: release.tag, installed_path: placed? };
    let mut all = load_records(paths)?;
    all.insert(tool.name.clone(), record.clone());
    save_records(paths, &all)?;
    Ok(record)
}

/// Reads `github-releases.json`; empty when it does not exist yet.
pub fn load_records(paths: &Paths) -> Result<BTreeMap<String, ReleaseRecord>> {
    let file = &paths.github_releases;
    match std::fs::read_to_string(file) {
        Ok(text) => serde_json::from_str(&text).map_err(|e| Error::Install(format!("{}: {e}", file.display()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(source) => Err(Error::Io { path: file.clone(), source }),
    }
}

/// Writes `github-releases.json` atomically (temp file then rename).
fn save_records(paths: &Paths, records: &BTreeMap<String, ReleaseRecord>) -> Result<()> {
    let file = &paths.github_releases;
    let io = |source| Error::Io { path: file.clone(), source };
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(io)?;
    }
    let text = serde_json::to_string_pretty(records).map_err(|e| Error::Serialize(e.to_string()))?;
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(io)?;
    std::fs::rename(&tmp, file).map_err(io)
}

/// True when a release of `tool` was recorded and its installed path (if
/// any) still exists.
pub fn recorded_install_exists(paths: &Paths, tool: &str) -> Result<bool> {
    Ok(load_records(paths)?
        .get(tool)
        .is_some_and(|r| r.installed_path.as_deref().is_none_or(|p| Path::new(p).exists())))
}

/// `Some((installed, latest))` when a newer tag than the recorded one is
/// out. Tools with no recorded release report nothing.
pub fn check_update(tool: &Tool, runner: &dyn CommandRunner, paths: &Paths) -> Result<Option<(String, String)>> {
    let (repo, _, _) = spec(tool)?;
    let Some(rec) = load_records(paths)?.remove(&tool.name) else { return Ok(None) };
    let latest = latest_release(repo, runner)?.tag;
    Ok((latest != rec.tag).then_some((rec.tag, latest)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::{CommandOutput, RealRunner};

    /// Builds assets from names.
    fn assets(names: &[&str]) -> Vec<Asset> {
        names.iter().map(|n| Asset { name: n.to_string(), url: format!("https://x/{n}") }).collect()
    }

    /// Release JSON as GitHub returns it (trimmed).
    fn release_json(tag: &str, names: &[&str]) -> String {
        let a: Vec<String> = names
            .iter()
            .map(|n| format!(r#"{{"name":"{n}","browser_download_url":"https://dl/{n}","size":1}}"#))
            .collect();
        format!(r#"{{"tag_name":"{tag}","name":"x","assets":[{}]}}"#, a.join(","))
    }

    #[test]
    fn parses_release() {
        let r = parse_release(&release_json("v1", &["a.tar.gz"])).unwrap();
        assert_eq!(r.tag, "v1");
        assert_eq!(r.assets, vec![Asset { name: "a.tar.gz".into(), url: "https://dl/a.tar.gz".into() }]);
        assert!(parse_release("{}").is_err());
    }

    #[test]
    fn glob_matching() {
        assert!(glob_match("*-aarch64-apple-darwin.tar.gz", "rg-14-aarch64-apple-darwin.tar.gz"));
        assert!(glob_match("rg-??-*", "RG-14-x"));
        assert!(!glob_match("*.zip", "a.tar.gz"));
        assert!(glob_match("*", ""));
    }

    /// Own arch wins; the other arch, Linux and checksums are skipped.
    #[test]
    fn picks_by_arch() {
        let list = assets(&[
            "rg-aarch64-apple-darwin.tar.gz",
            "rg-aarch64-apple-darwin.tar.gz.sha256",
            "rg-x86_64-apple-darwin.tar.gz",
            "rg-x86_64-unknown-linux-musl.tar.gz",
        ]);
        assert_eq!(pick_asset(&list, None, "aarch64").unwrap().name, "rg-aarch64-apple-darwin.tar.gz");
        assert_eq!(pick_asset(&list, None, "x86_64").unwrap().name, "rg-x86_64-apple-darwin.tar.gz");
    }

    /// Universal builds and dmg/pkg files count as macOS.
    #[test]
    fn picks_universal_and_prefers_archives() {
        let list = assets(&["app-universal.dmg", "app-linux.tar.gz", "app-x86_64-linux.zip"]);
        assert_eq!(pick_asset(&list, None, "aarch64").unwrap().name, "app-universal.dmg");
        let list = assets(&["app-macos.zip", "app-macos.dmg"]);
        assert_eq!(pick_asset(&list, None, "aarch64").unwrap().name, "app-macos.zip");
    }

    #[test]
    fn tie_and_none_error() {
        let list = assets(&["a-macos-arm64.tar.gz", "b-macos-arm64.tar.gz"]);
        assert!(pick_asset(&list, None, "aarch64").unwrap_err().to_string().contains("set `asset`"));
        let list = assets(&["a-linux.tar.gz"]);
        assert!(pick_asset(&list, None, "aarch64").unwrap_err().to_string().contains("no macOS asset"));
    }

    #[test]
    fn pattern_overrides() {
        let list = assets(&["a-macos-arm64.tar.gz", "b-macos-arm64.tar.gz"]);
        assert_eq!(pick_asset(&list, Some("b-*"), "aarch64").unwrap().name, "b-macos-arm64.tar.gz");
        assert!(pick_asset(&list, Some("*.tar.gz"), "aarch64").unwrap_err().to_string().contains("several"));
        assert!(pick_asset(&list, Some("*.zip"), "aarch64").unwrap_err().to_string().contains("no release asset"));
    }

    /// Writes an executable (or plain, when `exec` is false) file.
    fn file(path: &Path, exec: bool) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "#!/bin/sh\necho hi\n").unwrap();
        let mode = if exec { 0o755 } else { 0o644 };
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn finds_installables() {
        let d = tempfile::tempdir().unwrap();
        file(&d.path().join("rg-14/rg"), true);
        file(&d.path().join("rg-14/README.md"), false);
        assert_eq!(find_installable(d.path(), None).unwrap(), Installable::Binary(d.path().join("rg-14/rg")));

        file(&d.path().join("rg-14/complete/helper"), true);
        assert!(find_installable(d.path(), None).unwrap_err().to_string().contains("set `bin`"));
        assert_eq!(find_installable(d.path(), Some("rg")).unwrap(), Installable::Binary(d.path().join("rg-14/rg")));
        assert!(find_installable(d.path(), Some("nope")).is_err());

        file(&d.path().join("Foo.app/Contents/MacOS/Foo"), true);
        assert_eq!(find_installable(d.path(), None).unwrap(), Installable::App(d.path().join("Foo.app")));

        let empty = tempfile::tempdir().unwrap();
        assert!(find_installable(empty.path(), None).unwrap_err().to_string().contains("no app"));
    }

    /// Real runner, except curl: API calls return `json`, downloads copy `fixture`.
    struct StubCurl {
        json: String,
        fixture: PathBuf,
    }

    impl CommandRunner for StubCurl {
        fn run(&self, program: &str, args: &[String], env: &BTreeMap<String, String>) -> Result<CommandOutput> {
            if program != "/usr/bin/curl" {
                return RealRunner.run(program, args, env);
            }
            if let Some(i) = args.iter().position(|a| a == "-o") {
                std::fs::copy(&self.fixture, &args[i + 1]).unwrap();
                return Ok(CommandOutput { status_code: 0, stdout: String::new(), stderr: String::new() });
            }
            Ok(CommandOutput { status_code: 0, stdout: self.json.clone(), stderr: String::new() })
        }
    }

    /// End to end with a real tar.gz: binary lands in ~/.local/bin, the tag
    /// is recorded, and update checks compare tags.
    #[test]
    fn installs_tarball_and_tracks_version() {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::with_root(root.path());
        let src = root.path().join("src/mytool-1.0");
        file(&src.join("mytool"), true);
        file(&src.join("LICENSE"), false);
        let fixture = root.path().join("fixture.tar.gz");
        let st = std::process::Command::new("/usr/bin/tar")
            .args(["-czf", &fixture.display().to_string(), "-C", &root.path().join("src").display().to_string(), "mytool-1.0"])
            .status()
            .unwrap();
        assert!(st.success());
        let names = ["mytool-aarch64-apple-darwin.tar.gz", "mytool-x86_64-apple-darwin.tar.gz", "mytool.sha256"];
        let runner = StubCurl { json: release_json("v1.0", &names), fixture };
        let tool: Tool =
            toml::from_str("name = \"mytool\"\n[install]\nmethod = \"github_release\"\nrepo = \"me/mytool\"\n").unwrap();

        assert!(!recorded_install_exists(&paths, "mytool").unwrap());
        let rec = install(&tool, &runner, &paths).unwrap();
        let dest = root.path().join(".local/bin/mytool");
        assert_eq!(rec, ReleaseRecord { tag: "v1.0".into(), installed_path: Some(dest.display().to_string()) });
        assert!(dest.exists());
        assert!(recorded_install_exists(&paths, "mytool").unwrap());

        assert_eq!(check_update(&tool, &runner, &paths).unwrap(), None);
        let newer = StubCurl { json: release_json("v2.0", &names), fixture: runner.fixture.clone() };
        assert_eq!(check_update(&tool, &newer, &paths).unwrap(), Some(("v1.0".into(), "v2.0".into())));

        std::fs::remove_file(&dest).unwrap();
        assert!(!recorded_install_exists(&paths, "mytool").unwrap());
    }

    #[test]
    fn describes_without_network() {
        let tool: Tool = toml::from_str(
            "name = \"g\"\n[install]\nmethod = \"github_release\"\nrepo = \"o/r\"\nasset = \"*.zip\"\n",
        )
        .unwrap();
        assert_eq!(describe(&tool), "download latest release of o/r (asset: *.zip)");
    }
}
