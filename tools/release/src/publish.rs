//! `publish`: checks, builds and packages one platform, uploads it to the
//! update server over SSH, and adds it to the channel's signed manifest.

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
}

impl Target {
    fn parse(name: &str) -> Result<Self> {
        match name {
            "windows" => Ok(Self::Windows),
            "linux" => Ok(Self::Linux),
            "android" => Ok(Self::Android),
            _ => Err(format!("unknown platform {name:?}: windows, linux or android")),
        }
    }

    /// The platform's key in the manifest.
    fn key(self) -> &'static str {
        match self {
            Self::Windows => "windows-x64",
            Self::Linux => "linux-x64",
            Self::Android => "android",
        }
    }

    fn flutter_target(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Linux => "linux",
            Self::Android => "apk",
        }
    }

    fn extension(self) -> &'static str {
        match self {
            Self::Windows => "zip",
            Self::Linux => "tar.gz",
            Self::Android => "apk",
        }
    }

    fn builds_here(self) -> bool {
        match self {
            Self::Windows => cfg!(windows),
            Self::Linux => cfg!(target_os = "linux"),
            Self::Android => true,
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
        if dir.contains(|c: char| c.is_whitespace() || "'\"$`\\".contains(c)) {
            return Err("STASH_PUBLISH_DIR must be a plain path without spaces or quotes".into());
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
    if !manifest::CHANNELS.contains(&channel) {
        return Err(format!("unknown channel {channel:?}: dev or stable"));
    }
    if !target.builds_here() {
        return Err(format!("{platform} builds only on {platform}"));
    }
    let settings = Settings::from(&std::env::vars().collect())?;

    let root = PathBuf::from(output("git", &["rev-parse", "--show-toplevel"], None)?);
    let app = root.join("app");
    if !output("git", &["status", "--porcelain", "--untracked-files=no"], Some(&root))?.is_empty() {
        return Err("the working tree has uncommitted changes: commit or stash them first".into());
    }
    let version = pubspec_version(&std::fs::read_to_string(app.join("pubspec.yaml")).map_err(|e| e.to_string())?)?;
    let build: u64 = output("git", &["rev-list", "--count", "HEAD"], Some(&root))?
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

    let out_dir = app.join("build/publish");
    std::fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
    let name = file_name(&version, build, target);
    let package = out_dir.join(&name);
    package_build(target, &app, &package)?;
    let bytes = std::fs::read(&package).map_err(|e| e.to_string())?;

    let remote = |path: &str| format!("{}:{}/{path}", settings.ssh, settings.dir);
    eprintln!("uploading {name} ({} MB)", bytes.len() / 1_000_000);
    run_cmd(Command::new("ssh").args([
        &settings.ssh,
        &format!("mkdir -p {0}/files {0}/{channel}", settings.dir),
    ]))?;
    run_cmd(
        Command::new("scp")
            .arg("-q")
            .arg(&package)
            .arg(remote(&format!("files/{name}"))),
    )?;

    let manifest_path = format!("{}/{channel}/latest.json", settings.dir);
    let current = output(
        "ssh",
        &[
            &settings.ssh,
            &format!("if [ -f {manifest_path} ]; then cat {manifest_path}; fi"),
        ],
        None,
    )?;
    let public = manifest::parse_public_key(&settings.update_key)?;
    let existing = if current.is_empty() {
        None
    } else {
        Some(manifest::open(&current, &public).map_err(|e| format!("the server's {channel}/latest.json: {e}"))?)
    };
    let entry = Entry {
        version: &shown_version,
        build,
        protocol: stash_schema::PROTOCOL_VERSION,
        notes: &notes,
        url: &format!("files/{name}"),
        file: &bytes,
    };
    let signed = manifest::update(existing, channel, target.key(), &entry, &settings.seed)?;
    let local = out_dir.join(format!("{channel}-latest.json"));
    std::fs::write(&local, signed).map_err(|e| e.to_string())?;
    // Swapped in with one rename, so apps never read a half-written file.
    run_cmd(
        Command::new("scp")
            .arg("-q")
            .arg(&local)
            .arg(remote(&format!("{channel}/latest.json.tmp"))),
    )?;
    run_cmd(Command::new("ssh").args([&settings.ssh, &format!("mv -f {manifest_path}.tmp {manifest_path}")]))?;

    // The download page reads the manifests itself; uploading it each time
    // keeps it in step with this tool's manifest format.
    let page = out_dir.join("index.html");
    std::fs::write(&page, DOWNLOAD_PAGE).map_err(|e| e.to_string())?;
    run_cmd(Command::new("scp").arg("-q").arg(&page).arg(remote("index.html.tmp")))?;
    run_cmd(Command::new("ssh").args([
        &settings.ssh,
        &format!("mv -f {0}/index.html.tmp {0}/index.html", settings.dir),
    ]))?;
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

fn file_name(version: &str, build: u64, target: Target) -> String {
    format!("stash-{version}-{build}-{}.{}", target.key(), target.extension())
}

fn package_build(target: Target, app: &Path, package: &Path) -> Result<()> {
    match target {
        Target::Windows => zip_dir(&app.join("build/windows/x64/runner/Release"), "Stash", package),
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
    }
}

/// Zips `dir`'s contents under a `top` folder.
fn zip_dir(dir: &Path, top: &str, out: &Path) -> Result<()> {
    let file = std::fs::File::create(out).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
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
    zip.finish().map_err(|e| e.to_string())?;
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
    fn names_packages_by_version_build_and_platform() {
        assert_eq!(
            file_name("0.3.0", 812, Target::Windows),
            "stash-0.3.0-812-windows-x64.zip"
        );
        assert_eq!(
            file_name("0.3.0", 812, Target::Linux),
            "stash-0.3.0-812-linux-x64.tar.gz"
        );
        assert_eq!(file_name("0.3.0", 812, Target::Android), "stash-0.3.0-812-android.apk");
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

        let mut spaced = good;
        spaced.insert("STASH_PUBLISH_DIR".into(), "/srv/my updates".into());
        assert!(Settings::from(&spaced).is_err());
    }
}
