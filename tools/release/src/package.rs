//! `package`: builds one platform in release mode and packages it as
//! `stash-<version>-<build>-<platform>.<ext>`, the file the manifest lists.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::{Opts, Result, parse};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    Windows,
    Linux,
    Android,
    Macos,
}

pub const TARGETS: [Target; 4] = [Target::Windows, Target::Linux, Target::Android, Target::Macos];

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
    pub fn key(self) -> &'static str {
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

    pub fn extension(self) -> &'static str {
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

pub fn file_name(version: &str, build: u64, target: Target) -> String {
    format!("stash-{version}-{build}-{}.{}", target.key(), target.extension())
}

/// The target a package is for, from its file name.
pub fn target_of(file_name: &str) -> Option<Target> {
    TARGETS
        .into_iter()
        .find(|t| file_name.starts_with("stash-") && file_name.ends_with(&format!("-{}.{}", t.key(), t.extension())))
}

/// `package <platform> --build <n> [--out <dir>]`
pub fn run(args: &[String]) -> Result<()> {
    let (platform, opts) = parse(args)?;
    let target = Target::parse(platform)?;
    if !target.builds_here() {
        return Err(format!("{platform} builds only on {platform}"));
    }
    let build: u64 = required(&opts, "build")?
        .parse()
        .map_err(|_| "--build must be a number")?;
    let update_url = env("STASH_UPDATE_URL")?;
    let update_key = env("STASH_UPDATE_KEY")?;
    crate::manifest::parse_public_key(&update_key).map_err(|e| format!("STASH_UPDATE_KEY: {e}"))?;
    // The macOS bundle is signed with our own certificate: the same one
    // every time, so updates keep their keychain access.
    let mac_identity = match target {
        Target::Macos => Some(env(MAC_IDENTITY_VAR)?),
        _ => None,
    };

    let root = PathBuf::from(output("git", &["rev-parse", "--show-toplevel"], None)?);
    let app = root.join("app");
    let version = pubspec_version(&std::fs::read_to_string(app.join("pubspec.yaml")).map_err(|e| e.to_string())?)?;
    if target == Target::Android && !app.join("android/key.properties").exists() {
        return Err(
            "app/android/key.properties is missing: Android updates must be signed with the release key".into(),
        );
    }
    let out = opts
        .get("out")
        .map_or_else(|| app.join("build/packages"), PathBuf::from);
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;

    eprintln!("building {platform} {version} (build {build})");
    let flutter = if cfg!(windows) { "flutter.bat" } else { "flutter" };
    let mut build_cmd = Command::new(flutter);
    build_cmd.current_dir(&app).args([
        "build",
        target.flutter_target(),
        "--release",
        "--build-number",
        &build.to_string(),
        &format!("--dart-define=STASH_UPDATE_URL={update_url}"),
        &format!("--dart-define=STASH_UPDATE_KEY={update_key}"),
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
    if matches!(target, Target::Macos | Target::Linux) {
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

    let package = out.join(file_name(&version, build, target));
    package_build(target, &root, build, mac_identity.as_deref(), &package)?;
    println!("{}", package.display());
    Ok(())
}

fn required<'a>(opts: &'a Opts, name: &str) -> Result<&'a str> {
    opts.get(name).ok_or(format!("missing --{name}"))
}

/// Names the code-signing certificate for the macOS bundle.
const MAC_IDENTITY_VAR: &str = "STASH_MACOS_SIGN_IDENTITY";

fn env(name: &str) -> Result<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .ok_or(format!("{name} isn't set: see .env.example"))
}

/// `version: 0.3.0 # x-release-please-version` → `0.3.0`.
pub fn pubspec_version(pubspec: &str) -> Result<String> {
    pubspec
        .lines()
        .find_map(|l| l.strip_prefix("version:"))
        .and_then(|v| v.split_whitespace().next())
        .map(|v| v.split('+').next().unwrap_or(v).to_string())
        .ok_or("app/pubspec.yaml has no version".into())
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
            // The version brings its launcher to installs that have an older one.
            zip_file(
                &mut zip,
                &format!("Stash/{version}/{}", stash_update::LAUNCHER_COPY),
                &launcher,
            )?;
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
        Target::Linux => {
            let release = app.join("build/linux/x64/release");
            let bundle = release.join("bundle");
            std::fs::copy(
                root.join("target/release").join(stash_update::HELPER),
                bundle.join(stash_update::HELPER),
            )
            .map_err(|e| format!("the update helper: {e}"))?;
            std::fs::write(
                bundle.join(stash_update::OWNED),
                "Made by Stash's updater, which may remove this folder.\n",
            )
            .map_err(|e| e.to_string())?;
            run_cmd(
                Command::new("tar")
                    .arg("czf")
                    .arg(package)
                    .arg("-C")
                    .arg(release)
                    .args(["--transform", "s,^bundle,stash,", "bundle"]),
            )
        }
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
pub fn output(program: &str, args: &[&str], dir: Option<&Path>) -> Result<String> {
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

    #[test]
    fn reads_the_pubspec_version() {
        let pubspec = "name: stash\nversion: 0.3.0 # x-release-please-version\n";
        assert_eq!(pubspec_version(pubspec).unwrap(), "0.3.0");
        assert_eq!(pubspec_version("version: 1.2.3+45").unwrap(), "1.2.3");
        assert!(pubspec_version("name: stash").is_err());
    }

    #[test]
    fn names_packages_and_reads_the_names_back() {
        for (target, name) in [
            (Target::Windows, "stash-0.3.0-1812-windows-x64.zip"),
            (Target::Linux, "stash-0.3.0-1812-linux-x64.tar.gz"),
            (Target::Android, "stash-0.3.0-1812-android.apk"),
            (Target::Macos, "stash-0.3.0-1812-macos.zip"),
        ] {
            assert_eq!(file_name("0.3.0", 1812, target), name);
            assert_eq!(target_of(name), Some(target));
        }
        assert_eq!(target_of("notes.md"), None);
        assert_eq!(target_of("stash-0.3.0-1812-android.zip"), None);
    }
}
