//! `publish`: checks, builds and packages one platform, uploads it to the
//! update server over SSH, and adds it to the channel's signed manifest.
//!
//! A publish holds the server's lock from start to end, through one shell
//! on the server running under `flock`, and makes every change on the server
//! through that shell. Two machines publishing at once take turns, and the
//! lock goes with the shell, however the publish ends.
//!
//! Build numbers only go up. So that a higher number never brings older
//! code, the server keeps the history of published builds: a publish whose
//! code is behind a build already published on its channel is refused
//! without `--rollback`, and each entry lists the builds, on any channel,
//! that it is behind (`older_than`), which apps then don't replace with it.

use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::manifest::{self, Entry};
use crate::{Result, SEED_VAR, parse};

const VARS: [&str; 5] = [
    "STASH_UPDATE_URL",
    "STASH_UPDATE_KEY",
    SEED_VAR,
    "STASH_PUBLISH_SSH",
    "STASH_PUBLISH_DIR",
];

const DOWNLOAD_PAGE: &str = include_str!("../download.html");

#[derive(Clone, Copy, Debug, PartialEq)]
enum Target {
    Windows,
    Linux,
    Android,
    Macos,
}

impl Target {
    fn parse(name: &str) -> Result<Self> {
        match name {
            "windows" => Ok(Self::Windows),
            "linux" => Ok(Self::Linux),
            "android" => Ok(Self::Android),
            "macos" => Ok(Self::Macos),
            _ => Err(format!("unknown platform {name:?}: windows, linux, android or macos")),
        }
    }

    /// The platform's key in the manifest.
    fn key(self) -> &'static str {
        match self {
            Self::Windows => "windows-x64",
            Self::Linux => "linux-x64",
            Self::Android => "android",
            Self::Macos => "macos",
        }
    }

    fn flutter_target(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Linux => "linux",
            Self::Android => "apk",
            Self::Macos => "macos",
        }
    }

    fn extension(self) -> &'static str {
        match self {
            Self::Windows => "zip",
            Self::Linux => "tar.gz",
            Self::Android => "apk",
            Self::Macos => "zip",
        }
    }

    fn builds_here(self) -> bool {
        match self {
            Self::Windows => cfg!(windows),
            Self::Linux => cfg!(target_os = "linux"),
            Self::Android => true,
            Self::Macos => cfg!(target_os = "macos"),
        }
    }
}

/// The `.env` settings `publish` needs.
struct Settings {
    update_url: String,
    update_key: String,
    seed: [u8; 32],
    ssh: String,
    dir: String,
}

impl Settings {
    fn from(vars: &HashMap<String, String>) -> Result<Self> {
        let get = |name: &str| -> Result<String> {
            vars.get(name)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .ok_or(format!("{name} isn't set: copy .env.example to .env and fill it in"))
        };
        for name in VARS {
            get(name)?;
        }
        let seed = manifest::parse_seed(&get(SEED_VAR)?).map_err(|e| format!("{SEED_VAR}: {e}"))?;
        let update_key = get("STASH_UPDATE_KEY")?;
        if manifest::public_key(&seed) != update_key {
            return Err(format!(
                "{SEED_VAR} doesn't belong to STASH_UPDATE_KEY: builds would reject their own updates"
            ));
        }
        let dir = get("STASH_PUBLISH_DIR")?.trim_end_matches('/').to_string();
        // It goes into shell commands on the server unquoted.
        if dir.is_empty() || !dir.chars().all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c)) {
            return Err("STASH_PUBLISH_DIR may only have letters, digits and / . _ -".into());
        }
        Ok(Self {
            update_url: get("STASH_UPDATE_URL")?.trim_end_matches('/').to_string(),
            update_key,
            seed,
            ssh: get("STASH_PUBLISH_SSH")?,
            dir,
        })
    }
}

pub fn run(args: &[String]) -> Result<()> {
    let (platform, opts) = parse(args)?;
    let target = Target::parse(platform)?;
    let channel = opts.get("channel").unwrap_or("dev");
    let rollback = opts.get("rollback").is_some();
    if !manifest::CHANNELS.contains(&channel) {
        return Err(format!("unknown channel {channel:?}: dev or stable"));
    }
    if !target.builds_here() {
        return Err(format!("{platform} builds only on {platform}"));
    }
    // The macOS bundle is signed with our own certificate: the same one
    // every time, so updates keep their keychain access.
    let mac_identity = if target == Target::Macos {
        Some(
            std::env::var(MAC_IDENTITY_VAR)
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .ok_or(format!(
                    "{MAC_IDENTITY_VAR} isn't set: the name of the code-signing certificate in this Mac's keychain"
                ))?,
        )
    } else {
        None
    };
    let settings = Settings::from(&std::env::vars().collect())?;

    let root = PathBuf::from(output("git", &["rev-parse", "--show-toplevel"], None)?);
    let app = root.join("app");
    if !output("git", &["status", "--porcelain", "--untracked-files=no"], Some(&root))?.is_empty() {
        return Err("the working tree has uncommitted changes: commit or stash them first".into());
    }
    let version = pubspec_version(&std::fs::read_to_string(app.join("pubspec.yaml")).map_err(|e| e.to_string())?)?;
    let commits: u64 = output("git", &["rev-list", "--count", "HEAD"], Some(&root))?
        .parse()
        .map_err(|_| "git rev-list --count gave no number")?;
    let notes = if channel == "stable" {
        let tag = format!("app-v{version}");
        let tags = output("git", &["tag", "--points-at", "HEAD"], Some(&root))?;
        if !tags.lines().any(|t| t == tag) {
            return Err(format!("stable builds come from the release tag, and HEAD isn't {tag}"));
        }
        let changelog = std::fs::read_to_string(app.join("assets/CHANGELOG.md")).map_err(|e| e.to_string())?;
        changelog_section(&changelog, &version).ok_or(format!("CHANGELOG.md has no section for {version}"))?
    } else {
        let since = output(
            "git",
            &["describe", "--tags", "--match", "app-v*", "--abbrev=0"],
            Some(&root),
        )
        .ok();
        let range = since.map_or("HEAD".to_string(), |tag| format!("{tag}..HEAD"));
        let titles = output("git", &["log", "--format=%s", &range], Some(&root))?;
        dev_notes(titles.lines())
    };
    if target == Target::Android && !app.join("android/key.properties").exists() {
        return Err(
            "app/android/key.properties is missing: Android updates must be signed with the release key".into(),
        );
    }
    let public = manifest::parse_public_key(&settings.update_key)?;
    let out_dir = out_dir(&app)?;
    let server = Server::new(&settings);
    eprintln!("taking the publish lock on the server (waits while another publish runs)");
    let mut session = server.lock()?;
    let manifests: Vec<(&str, Option<serde_json::Value>)> = manifest::CHANNELS
        .iter()
        .map(|c| Ok((*c, session.manifest(c, &public)?)))
        .collect::<Result<_>>()?;
    let head = output("git", &["rev-parse", "HEAD"], Some(&root))?;
    let history = History::parse(&session.read(HISTORY)?);
    let mut ahead = Vec::new();
    for published in history.for_platform(target.key()) {
        match is_behind(&root, &published.commit)? {
            Some(true) => ahead.push(published),
            Some(false) => {}
            None => eprintln!(
                "note: git doesn't know {}, published as build {}; fetch it to compare",
                published.commit, published.build
            ),
        }
    }
    if let Some(newer) = ahead.iter().find(|p| p.channel == channel) {
        if !rollback {
            return Err(format!(
                "HEAD is behind {}, published for {platform} on {channel} as build {}: \
                 apps would take older code for an update. Pass --rollback if that's what you want",
                newer.commit, newer.build
            ));
        }
        eprintln!("rolling {platform} on {channel} back from build {}", newer.build);
    }
    // A rollback is meant for everyone; otherwise apps on a build with newer
    // code, say from dev, don't take this one for an update.
    let older_than: Vec<u64> = if rollback {
        Vec::new()
    } else {
        ahead.iter().map(|p| p.build).collect()
    };
    let counter = session.read("build-number")?.trim().parse::<u64>().unwrap_or(0);
    let published = manifests
        .iter()
        .filter_map(|(_, m)| m.as_ref())
        .map(manifest::highest_build)
        .max()
        .unwrap_or(0)
        .max(history.highest_build());
    let build = next_build(counter, published, commits);
    // Taken even if this publish fails, so no two builds share a number.
    session.write("build-number", format!("{build}\n").as_bytes(), &out_dir)?;

    let shown_version = if channel == "stable" {
        version.clone()
    } else {
        format!("{version}+dev.{build}")
    };

    eprintln!("building {platform} {shown_version} (build {build}) for {channel}");
    let flutter = if cfg!(windows) { "flutter.bat" } else { "flutter" };
    let mut build_cmd = Command::new(flutter);
    build_cmd.current_dir(&app).args([
        "build",
        target.flutter_target(),
        "--release",
        "--build-number",
        &build.to_string(),
        &format!("--dart-define=STASH_UPDATE_URL={}", settings.update_url),
        &format!("--dart-define=STASH_UPDATE_KEY={}", settings.update_key),
    ]);
    if target == Target::Android {
        // 64-bit ARM only: every phone of the last years, at a third of the
        // size. The Gradle build compiles the Rust bridge for the same ABI.
        build_cmd.args(["--target-platform", "android-arm64"]);
    }
    run_cmd(&mut build_cmd)?;
    if target == Target::Windows {
        run_cmd(
            Command::new("cargo")
                .current_dir(&root)
                .args(["build", "--release", "-q", "-p", "stash-launcher"]),
        )?;
    }
    if target == Target::Macos {
        run_cmd(Command::new("cargo").current_dir(&root).args([
            "build",
            "--release",
            "-q",
            "-p",
            "stash-update",
            "--bin",
            stash_update::HELPER,
        ]))?;
    }

    let unnamed = out_dir.join(format!("package.{}", target.extension()));
    package_build(target, &root, build, mac_identity.as_deref(), &unnamed)?;
    let bytes = std::fs::read(&unnamed).map_err(|e| e.to_string())?;
    // Named by content too: a package, once listed in a signed manifest,
    // is never replaced by different bytes.
    let name = file_name(&version, build, target, &manifest::sha256_hex(&bytes));

    eprintln!("uploading {name} ({} MB)", bytes.len() / 1_000_000);
    session.upload_new(&unnamed, &format!("files/{name}"))?;

    let existing = manifests.into_iter().find(|(c, _)| *c == channel).and_then(|(_, m)| m);
    let entry = Entry {
        version: &shown_version,
        build,
        protocol: stash_schema::PROTOCOL_VERSION,
        notes: &notes,
        url: &format!("files/{name}"),
        commit: Some(&head),
        older_than: &older_than,
        file: &bytes,
    };
    let signed = manifest::update(existing, channel, target.key(), &entry, &settings.seed)?;
    session.write(&format!("{channel}/latest.json"), signed.as_bytes(), &out_dir)?;
    session.run(&format!(
        "printf '%s\\n' '{}' >> {}/{HISTORY}",
        Published {
            build,
            platform: target.key().to_string(),
            channel: channel.to_string(),
            commit: head.clone(),
        }
        .line(),
        settings.dir
    ))?;

    // The download page reads and verifies the manifests itself; uploading
    // it each time keeps it in step with this tool's manifest format.
    session.write("index.html", download_page(&settings.update_key).as_bytes(), &out_dir)?;
    eprintln!("published {shown_version} for {platform} on {channel}:");
    eprintln!("  {}/files/{name}", settings.update_url);
    Ok(())
}

/// `version: 0.3.0 # x-release-please-version` → `0.3.0`.
fn pubspec_version(pubspec: &str) -> Result<String> {
    pubspec
        .lines()
        .find_map(|l| l.strip_prefix("version:"))
        .and_then(|v| v.split_whitespace().next())
        .map(|v| v.split('+').next().unwrap_or(v).to_string())
        .ok_or("app/pubspec.yaml has no version".into())
}

/// The release's section of a release-please changelog, heading included.
fn changelog_section(changelog: &str, version: &str) -> Option<String> {
    let mut lines = changelog
        .lines()
        .skip_while(|l| !(l.starts_with(&format!("## [{version}]")) || l.starts_with(&format!("## {version} "))));
    let heading = lines.next()?;
    let body: Vec<&str> = lines.take_while(|l| !l.starts_with("## ")).collect();
    Some(format!("{heading}\n{}", body.join("\n")).trim().to_string())
}

/// Commit titles since the last release, as changelog sections the app
/// renders. Only the kinds release-please lists in release notes.
fn dev_notes<'a>(titles: impl Iterator<Item = &'a str>) -> String {
    let mut breaking = Vec::new();
    let mut sections: [(&str, &str, Vec<String>); 3] = [
        ("feat", "Features", Vec::new()),
        ("fix", "Fixes", Vec::new()),
        ("perf", "Performance", Vec::new()),
    ];
    for title in titles {
        let Some((kind, text)) = title.split_once(": ") else {
            continue;
        };
        let bang = kind.ends_with('!');
        let kind = kind.trim_end_matches('!');
        let kind = kind.split('(').next().unwrap_or(kind);
        // "(#123)" links to the private repo.
        let text = match text.rsplit_once(" (#") {
            Some((t, rest)) if rest.ends_with(')') => t,
            _ => text,
        };
        if let Some((_, _, entries)) = sections.iter_mut().find(|(k, _, _)| *k == kind) {
            entries.push(text.to_string());
            if bang {
                breaking.push(text.to_string());
            }
        }
    }
    let mut out = String::new();
    let mut section = |title: &str, entries: &[String]| {
        if entries.is_empty() {
            return;
        }
        out.push_str(&format!("### {title}\n\n"));
        for e in entries {
            out.push_str(&format!("* {e}\n"));
        }
        out.push('\n');
    };
    section("⚠ BREAKING CHANGES", &breaking);
    for (_, title, entries) in &sections {
        section(title, entries);
    }
    out.trim_end().to_string()
}

fn out_dir(app: &Path) -> Result<PathBuf> {
    let dir = app.join("build/publish");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// Above every build number handed out or published so far, and above the
/// commit count that numbered builds before the counter existed.
fn next_build(counter: u64, published: u64, commits: u64) -> u64 {
    counter.max(published).max(commits) + 1
}

fn file_name(version: &str, build: u64, target: Target, sha256: &str) -> String {
    format!(
        "stash-{version}-{build}-{}-{}.{}",
        target.key(),
        &sha256[..12],
        target.extension()
    )
}

/// The server's record of every build published, one per line.
const HISTORY: &str = "history";

#[derive(Debug, Clone, PartialEq)]
struct Published {
    build: u64,
    platform: String,
    channel: String,
    commit: String,
}

impl Published {
    /// `<build> <platform> <channel> <commit>`
    fn line(&self) -> String {
        format!("{} {} {} {}", self.build, self.platform, self.channel, self.commit)
    }
}

struct History(Vec<Published>);

impl History {
    /// Skips lines it can't read rather than failing every publish on one.
    fn parse(text: &str) -> Self {
        let read = |line: &str| {
            let mut parts = line.split_whitespace();
            let build = parts.next()?.parse().ok()?;
            let platform = parts.next()?;
            let channel = parts.next()?;
            let commit = parts.next()?;
            let plain = |s: &str| s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
            (plain(platform) && plain(channel) && is_commit_id(commit)).then(|| Published {
                build,
                platform: platform.into(),
                channel: channel.into(),
                commit: commit.into(),
            })
        };
        Self(text.lines().filter_map(read).collect())
    }

    fn for_platform(&self, platform: &str) -> Vec<Published> {
        self.0.iter().filter(|p| p.platform == platform).cloned().collect()
    }

    fn highest_build(&self) -> u64 {
        self.0.iter().map(|p| p.build).max().unwrap_or(0)
    }
}

fn is_commit_id(s: &str) -> bool {
    s.len() >= 7 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Whether HEAD is strictly behind `commit`: an ancestor of it, not it. None
/// when git doesn't know the commit, like one of a branch deleted since.
fn is_behind(root: &Path, commit: &str) -> Result<Option<bool>> {
    if !is_commit_id(commit) {
        return Err(format!("{commit:?} isn't a commit id"));
    }
    let status = |args: &[&str]| {
        Command::new("git")
            .current_dir(root)
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|e| format!("git: {e}"))
    };
    if !status(&["cat-file", "-e", &format!("{commit}^{{commit}}")])?.success() {
        return Ok(None);
    }
    match status(&["merge-base", "--is-ancestor", "HEAD", commit])?.code() {
        Some(0) => {
            let head = output("git", &["rev-parse", "HEAD"], Some(root))?;
            let full = output("git", &["rev-parse", commit], Some(root))?;
            Ok(Some(head != full))
        }
        Some(1) => Ok(Some(false)),
        _ => Err(format!("git merge-base failed on {commit}")),
    }
}

/// The page, with the release key it verifies manifests against.
fn download_page(public_key: &str) -> String {
    DOWNLOAD_PAGE.replace("STASH_UPDATE_KEY_PLACEHOLDER", public_key)
}

/// The update server's folder, over SSH.
struct Server<'a> {
    /// None runs the same commands on this machine, for tests.
    ssh: Option<&'a str>,
    dir: &'a str,
}

/// A shell command on the server, or locally without `ssh`.
fn shell(ssh: Option<&str>, script: &str) -> Command {
    match ssh {
        Some(host) => {
            let mut cmd = Command::new("ssh");
            // Notices a dead connection, which also ends the shell holding
            // the lock on the server.
            cmd.args(["-o", "ServerAliveInterval=30", host, script]);
            cmd
        }
        None => {
            let mut cmd = Command::new("sh");
            cmd.args(["-c", script]);
            cmd
        }
    }
}

/// Marks the end of a command's output in [`Session::run`].
const DONE: &str = "__stash_publish_done__";

/// A shell on the server that holds the publish lock while it runs. All
/// changes on the server go through it, so none happens without the lock,
/// and the lock is released when the shell ends: when this is dropped, or
/// when the publish or its connection dies.
struct Session<'a> {
    server: &'a Server<'a>,
    child: std::process::Child,
    stdin: Option<std::process::ChildStdin>,
    stdout: std::io::BufReader<std::process::ChildStdout>,
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        // End of input ends the shell, and with it the lock.
        self.stdin.take();
        let _ = self.child.wait();
    }
}

impl Session<'_> {
    /// Runs `script` in the locked shell and returns its output.
    fn run(&mut self, script: &str) -> Result<String> {
        use std::io::BufRead as _;
        let lost = || "lost the shell holding the publish lock on the server".to_string();
        let stdin = self.stdin.as_mut().ok_or_else(lost)?;
        writeln!(stdin, "( {script} ); printf '\\n{DONE} %s\\n' \"$?\"")
            .and_then(|()| stdin.flush())
            .map_err(|_| lost())?;
        let mut lines = Vec::new();
        loop {
            let mut line = String::new();
            if self.stdout.read_line(&mut line).map_err(|_| lost())? == 0 {
                return Err(lost());
            }
            let line = line.trim_end_matches(['\r', '\n']);
            if let Some(status) = line.strip_prefix(DONE) {
                if status.trim() != "0" {
                    return Err(format!("a command on the server failed: {script}"));
                }
                return Ok(lines.join("\n"));
            }
            lines.push(line.to_string());
        }
    }

    fn read(&mut self, path: &str) -> Result<String> {
        let path = format!("{}/{path}", self.server.dir);
        self.run(&format!("if [ -f {path} ]; then cat {path}; fi"))
    }

    fn manifest(&mut self, channel: &str, public: &[u8; 32]) -> Result<Option<serde_json::Value>> {
        let text = self.read(&format!("{channel}/latest.json"))?;
        if text.trim().is_empty() {
            return Ok(None);
        }
        manifest::open(&text, public)
            .map(Some)
            .map_err(|e| format!("the server's {channel}/latest.json: {e}"))
    }

    /// Uploads under a temporary name and renames, so nobody reads a
    /// half-written file.
    fn write(&mut self, path: &str, bytes: &[u8], scratch: &Path) -> Result<()> {
        let local = scratch.join("upload.tmp");
        std::fs::write(&local, bytes).map_err(|e| e.to_string())?;
        let temp = self.server.upload_temp(&local, path)?;
        self.run(&format!("mv -f {temp} {}/{path}", self.server.dir))?;
        Ok(())
    }

    /// Like [`Self::write`], but keeps a file already there: names are by
    /// content, so it has the same bytes.
    fn upload_new(&mut self, local: &Path, path: &str) -> Result<()> {
        let temp = self.server.upload_temp(local, path)?;
        let target = format!("{}/{path}", self.server.dir);
        self.run(&format!(
            "if [ -e {target} ]; then rm -f {temp}; else mv {temp} {target}; fi"
        ))?;
        Ok(())
    }
}

impl<'a> Server<'a> {
    fn new(settings: &'a Settings) -> Self {
        Self {
            ssh: Some(&settings.ssh),
            dir: &settings.dir,
        }
    }

    /// Starts the shell holding the lock, waiting as long as another publish
    /// holds it. Ctrl+C stops waiting.
    fn lock(&self) -> Result<Session<'_>> {
        let dir = self.dir;
        let script = format!(
            "mkdir -p {dir}/files {dir}/stable {dir}/dev || exit 1; \
             command -v flock >/dev/null || {{ echo 'the update server needs flock (util-linux)' >&2; exit 1; }}; \
             exec flock {dir}/.publish-lock sh"
        );
        let mut child = shell(self.ssh, &script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| format!("ssh: {e}"))?;
        let stdin = child.stdin.take();
        let stdout = std::io::BufReader::new(child.stdout.take().ok_or("ssh has no output")?);
        let mut session = Session {
            server: self,
            child,
            stdin,
            stdout,
        };
        // Answers once flock has the lock and started the shell.
        session
            .run("true")
            .map_err(|_| format!("couldn't take {dir}/.publish-lock"))?;
        Ok(session)
    }

    fn upload_temp(&self, local: &Path, path: &str) -> Result<String> {
        let (folder, name) = path.rsplit_once('/').unwrap_or((".", path));
        let temp = format!("{}/{folder}/.{name}.{}.part", self.dir, std::process::id());
        match self.ssh {
            Some(host) => run_cmd(Command::new("scp").arg("-q").arg(local).arg(format!("{host}:{temp}")))?,
            None => {
                std::fs::copy(local, &temp).map_err(|e| e.to_string())?;
            }
        }
        Ok(temp)
    }
}

/// The Windows zip has the layout `stash_update` installs from: the
/// launcher, `current`, and the build in `app-<build>/`. The macOS zip holds
/// the signed bundle with the update helper in it.
fn package_build(target: Target, root: &Path, build: u64, mac_identity: Option<&str>, package: &Path) -> Result<()> {
    let app = root.join("app");
    match target {
        Target::Windows => {
            let version = format!("app-{build}");
            let file = std::fs::File::create(package).map_err(|e| e.to_string())?;
            let mut zip = zip::ZipWriter::new(file);
            let launcher = std::fs::read(root.join("target/release/stash-launcher.exe"))
                .map_err(|e| format!("the launcher: {e}"))?;
            zip_file(&mut zip, "Stash/stash.exe", &launcher)?;
            zip_file(&mut zip, "Stash/current", version.as_bytes())?;
            zip_file(
                &mut zip,
                &format!("Stash/{version}/{}", stash_update::OWNED),
                b"Made by Stash's updater, which may remove this folder.\n",
            )?;
            zip_dir(
                &mut zip,
                &app.join("build/windows/x64/runner/Release"),
                &format!("Stash/{version}"),
            )?;
            zip.finish().map_err(|e| e.to_string())?;
            Ok(())
        }
        Target::Linux => run_cmd(
            Command::new("tar")
                .arg("czf")
                .arg(package)
                .arg("-C")
                .arg(app.join("build/linux/x64/release"))
                .args(["--transform", "s,^bundle,stash,", "bundle"]),
        ),
        Target::Android => std::fs::copy(app.join("build/app/outputs/flutter-apk/app-release.apk"), package)
            .map(|_| ())
            .map_err(|e| format!("copying the APK: {e}")),
        Target::Macos => {
            let bundle = app.join("build/macos/Build/Products/Release/stash.app");
            let helper = bundle.join("Contents/MacOS").join(stash_update::HELPER);
            std::fs::copy(root.join("target/release").join(stash_update::HELPER), &helper)
                .map_err(|e| format!("the update helper: {e}"))?;
            let identity = mac_identity.ok_or("no signing identity")?;
            sign_bundle(
                &bundle,
                &helper,
                identity,
                &app.join("macos/Runner/Release.entitlements"),
            )?;
            // ditto keeps the frameworks' symlinks and the permissions.
            run_cmd(
                Command::new("ditto")
                    .args(["-c", "-k", "--keepParent"])
                    .arg(&bundle)
                    .arg(package),
            )
        }
    }
}

/// Names the code-signing certificate for the macOS bundle.
const MAC_IDENTITY_VAR: &str = "STASH_MACOS_SIGN_IDENTITY";

/// Signs the nested code first, then the bundle with its entitlements. No
/// hardened runtime and no notarization: those need an Apple Developer ID.
fn sign_bundle(bundle: &Path, helper: &Path, identity: &str, entitlements: &Path) -> Result<()> {
    let sign = |path: &Path, extra: &[&std::ffi::OsStr]| {
        run_cmd(
            Command::new("codesign")
                .args(["--force", "--timestamp=none", "--sign", identity])
                .args(extra)
                .arg(path),
        )
    };
    let frameworks = bundle.join("Contents/Frameworks");
    if let Ok(entries) = std::fs::read_dir(&frameworks) {
        for entry in entries.flatten() {
            let path = entry.path();
            let name = path.to_string_lossy();
            if name.ends_with(".framework") || name.ends_with(".dylib") {
                sign(&path, &[])?;
            }
        }
    }
    sign(helper, &[])?;
    sign(bundle, &["--entitlements".as_ref(), entitlements.as_os_str()])?;
    run_cmd(
        Command::new("codesign")
            .args(["--verify", "--strict", "--deep"])
            .arg(bundle),
    )
}

fn zip_options() -> zip::write::SimpleFileOptions {
    zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)
}

fn zip_file(zip: &mut zip::ZipWriter<std::fs::File>, name: &str, bytes: &[u8]) -> Result<()> {
    zip.start_file(name, zip_options()).map_err(|e| e.to_string())?;
    zip.write_all(bytes).map_err(|e| e.to_string())
}

/// Zips `dir`'s contents under the folder `top`.
fn zip_dir(zip: &mut zip::ZipWriter<std::fs::File>, dir: &Path, top: &str) -> Result<()> {
    let options = zip_options();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        for item in std::fs::read_dir(&current).map_err(|e| format!("{}: {e}", current.display()))? {
            let path = item.map_err(|e| e.to_string())?.path();
            let relative = path.strip_prefix(dir).map_err(|e| e.to_string())?;
            let name = format!("{top}/{}", relative.to_string_lossy().replace('\\', "/"));
            if path.is_dir() {
                zip.add_directory(&name, options).map_err(|e| e.to_string())?;
                stack.push(path);
            } else {
                zip.start_file(&name, options).map_err(|e| e.to_string())?;
                zip.write_all(&std::fs::read(&path).map_err(|e| e.to_string())?)
                    .map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

/// Runs a command with its output shown, failing on a non-zero exit.
fn run_cmd(cmd: &mut Command) -> Result<()> {
    let program = cmd.get_program().to_string_lossy().to_string();
    let status = cmd.status().map_err(|e| format!("{program}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} failed ({status})"))
    }
}

/// Runs a command and returns its trimmed stdout.
fn output(program: &str, args: &[&str], dir: Option<&Path>) -> Result<String> {
    let mut cmd = Command::new(program);
    cmd.args(args).stderr(Stdio::inherit());
    if let Some(dir) = dir {
        cmd.current_dir(dir);
    }
    let out = cmd.output().map_err(|e| format!("{program}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{program} {} failed", args.join(" ")));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD as BASE64;

    #[test]
    fn reads_the_pubspec_version() {
        let pubspec = "name: stash\nversion: 0.3.0 # x-release-please-version\n";
        assert_eq!(pubspec_version(pubspec).unwrap(), "0.3.0");
        assert_eq!(pubspec_version("version: 1.2.3+45").unwrap(), "1.2.3");
        assert!(pubspec_version("name: stash").is_err());
    }

    #[test]
    fn takes_one_section_from_the_changelog() {
        let changelog = "# Changelog\n\n## [0.3.0](https://x/compare) (2026-11-26)\n\n### Features\n\n* new\n\n## [0.2.0](https://x) (2026-10-31)\n\n### Fixes\n\n* old\n";
        let section = changelog_section(changelog, "0.3.0").unwrap();
        assert!(section.starts_with("## [0.3.0]"));
        assert!(section.contains("* new"));
        assert!(!section.contains("old"));
        assert!(changelog_section(changelog, "0.2.0").unwrap().ends_with("* old"));
        assert!(changelog_section(changelog, "0.4.0").is_none());
    }

    #[test]
    fn dev_notes_list_features_fixes_and_breaking_changes() {
        let titles = [
            "feat!: retime edits (#179)",
            "fix(ui): keep pairing secrets (#176)",
            "refactor: split files (#180)",
            "chore: release dev",
            "perf: faster sync",
            "not conventional",
        ];
        assert_eq!(
            dev_notes(titles.into_iter()),
            "### ⚠ BREAKING CHANGES\n\n* retime edits\n\n\
             ### Features\n\n* retime edits\n\n\
             ### Fixes\n\n* keep pairing secrets\n\n\
             ### Performance\n\n* faster sync"
        );
        assert_eq!(dev_notes(["chore: x"].into_iter()), "");
    }

    #[test]
    fn names_packages_by_version_build_platform_and_content() {
        let sha = "0123456789abcdef0123";
        assert_eq!(
            file_name("0.3.0", 812, Target::Windows, sha),
            "stash-0.3.0-812-windows-x64-0123456789ab.zip"
        );
        assert_eq!(
            file_name("0.3.0", 812, Target::Linux, sha),
            "stash-0.3.0-812-linux-x64-0123456789ab.tar.gz"
        );
        assert_eq!(
            file_name("0.3.0", 812, Target::Android, sha),
            "stash-0.3.0-812-android-0123456789ab.apk"
        );
    }

    #[test]
    fn build_numbers_only_go_up() {
        // Before the counter: above the commit count builds had.
        assert_eq!(next_build(0, 0, 900), 901);
        // A squash, or a branch with fewer commits.
        assert_eq!(next_build(901, 901, 850), 902);
        // A manifest edited by hand with `add`.
        assert_eq!(next_build(902, 950, 850), 951);
    }

    #[test]
    fn tells_older_code_from_newer() {
        let repo = tempfile::tempdir().unwrap();
        let root = repo.path();
        let git = |args: &[&str]| output("git", args, Some(root)).unwrap();
        git(&["init", "-q"]);
        let commit = |message: &str| {
            git(&[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                message,
            ]);
            git(&["rev-parse", "HEAD"])
        };
        let old = commit("old");
        let new = commit("new");

        assert_eq!(is_behind(root, &old).unwrap(), Some(false));
        assert_eq!(is_behind(root, &new).unwrap(), Some(false));
        git(&["checkout", "-q", &old]);
        assert_eq!(is_behind(root, &new).unwrap(), Some(true));
        // A branch next to it, like one squash-merged since: not behind.
        let side = commit("side");
        git(&["checkout", "-q", &new]);
        assert_eq!(is_behind(root, &side).unwrap(), Some(false));
        assert_eq!(is_behind(root, &"f".repeat(40)).unwrap(), None);
        assert!(is_behind(root, "not; a commit").is_err());
    }

    #[test]
    fn reads_the_history_and_skips_what_it_cannot() {
        let history = History::parse(
            "900 windows-x64 dev 0123abcd\n\
             901 android stable 4567abcd\n\
             garbage\n\
             902 windows-x64 dev $(rm -rf)\n",
        );
        assert_eq!(history.highest_build(), 901);
        let windows = history.for_platform("windows-x64");
        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0].line(), "900 windows-x64 dev 0123abcd");
    }

    /// Needs `flock`, as the server does, so runs on Linux.
    #[cfg(target_os = "linux")]
    #[test]
    fn one_publish_at_a_time_and_none_after_the_lock_is_gone() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path().to_str().unwrap();
        let server = Server { ssh: None, dir };
        let scratch = tempfile::tempdir().unwrap();

        let mut first = server.lock().unwrap();
        first.write("build-number", b"1", scratch.path()).unwrap();
        assert_eq!(first.read("build-number").unwrap(), "1");
        // Someone else can't take the lock meanwhile.
        let busy = Command::new("flock")
            .args(["-n", &format!("{dir}/.publish-lock"), "true"])
            .status()
            .unwrap();
        assert!(!busy.success());
        assert!(first.run("exit 3").is_err());

        // The connection drops: the shell on the server reads the end of its
        // input and exits, taking the lock with it, and nothing more can be
        // written through it.
        first.stdin.take();
        let _ = first.child.wait();
        assert!(first.write("build-number", b"2", scratch.path()).is_err());
        let mut second = server.lock().unwrap();
        second.write("build-number", b"3", scratch.path()).unwrap();
        drop(second);
        let free = Command::new("flock")
            .args(["-n", &format!("{dir}/.publish-lock"), "true"])
            .status()
            .unwrap();
        assert!(free.success());
        assert_eq!(
            std::fs::read_to_string(folder.path().join("build-number")).unwrap(),
            "3"
        );
    }

    #[test]
    fn pins_the_key_in_the_download_page() {
        let page = download_page("KEY=");
        assert!(page.contains(r#"const releaseKey = "KEY=";"#));
        assert!(!page.contains("PLACEHOLDER"));
    }

    fn vars(seed: &[u8; 32], key: &str) -> HashMap<String, String> {
        [
            ("STASH_UPDATE_URL", "https://updates.example.com/"),
            ("STASH_UPDATE_KEY", key),
            (SEED_VAR, &BASE64.encode(seed)),
            ("STASH_PUBLISH_SSH", "server"),
            ("STASH_PUBLISH_DIR", "/srv/updates/"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
    }

    #[test]
    fn settings_need_every_variable_and_a_matching_key() {
        let seed = [7u8; 32];
        let good = vars(&seed, &manifest::public_key(&seed));
        let settings = Settings::from(&good).unwrap();
        assert_eq!(settings.update_url, "https://updates.example.com");
        assert_eq!(settings.dir, "/srv/updates");

        let mut missing = good.clone();
        missing.insert("STASH_PUBLISH_SSH".into(), "  ".into());
        assert!(Settings::from(&missing).err().unwrap().contains("STASH_PUBLISH_SSH"));

        let mismatched = vars(&seed, &manifest::public_key(&[8u8; 32]));
        assert!(Settings::from(&mismatched).err().unwrap().contains("doesn't belong"));

        for bad in ["/srv/my updates", "/srv/stash(updates)", "/srv/$HOME", "/srv/a;b"] {
            let mut unsafe_dir = good.clone();
            unsafe_dir.insert("STASH_PUBLISH_DIR".into(), bad.into());
            assert!(Settings::from(&unsafe_dir).is_err(), "{bad}");
        }
    }
}
