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
                // The launcher sits outside the folder with the runtime DLLs.
                .env("RUSTFLAGS", "-C target-feature=+crt-static")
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
            let bundle = app.join("build/windows/x64/runner/Release");
            check_runtime(&launcher, &bundle)?;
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
            zip_dir(&mut zip, &bundle, &format!("Stash/{version}"))?;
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

/// Fails if a PC without the Visual C++ Redistributable couldn't start the
/// app: `bundle` must hold every runtime DLL its files import, and the
/// launcher must import none.
fn check_runtime(launcher: &[u8], bundle: &Path) -> Result<()> {
    let mut missing: Vec<String> = runtime_imports(launcher)
        .map_err(|e| format!("the launcher: {e}"))?
        .into_iter()
        .map(|dll| format!("the launcher needs {dll}"))
        .collect();
    let mut files = std::collections::BTreeMap::new();
    for item in std::fs::read_dir(bundle).map_err(|e| format!("{}: {e}", bundle.display()))? {
        let path = item.map_err(|e| e.to_string())?.path();
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        if name.ends_with(".exe") || name.ends_with(".dll") {
            files.insert(name, path);
        }
    }
    for (name, path) in &files {
        let bytes = std::fs::read(path).map_err(|e| format!("{name}: {e}"))?;
        for dll in runtime_imports(&bytes).map_err(|e| format!("{name}: {e}"))? {
            if !files.contains_key(&dll) {
                missing.push(format!("{name} needs {dll}"));
            }
        }
    }
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the package lacks Visual C++ runtime DLLs:\n  {}",
            missing.join("\n  ")
        ))
    }
}

/// The Visual C++ runtime DLLs a 64-bit exe or DLL imports, in lowercase.
fn runtime_imports(bytes: &[u8]) -> object::Result<Vec<String>> {
    let Some(table) = object::read::pe::PeFile64::parse(bytes)?.import_table()? else {
        return Ok(Vec::new());
    };
    let mut found = Vec::new();
    let mut descriptors = table.descriptors()?;
    while let Some(descriptor) = descriptors.next()? {
        let name = table.name(descriptor.name.get(object::LittleEndian))?;
        let name = String::from_utf8_lossy(name).to_ascii_lowercase();
        if ["vcruntime", "msvcp", "concrt", "ucrtbased"]
            .iter()
            .any(|p| name.starts_with(p))
        {
            found.push(name);
        }
    }
    Ok(found)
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

    /// A minimal 64-bit DLL that imports `dll`.
    fn pe_importing(dll: &str) -> Vec<u8> {
        let mut pe = vec![0; 0x400];
        let mut put = |at: usize, bytes: &[u8]| pe[at..at + bytes.len()].copy_from_slice(bytes);
        put(0, b"MZ");
        put(0x3c, &0x40u32.to_le_bytes());
        put(0x40, b"PE\0\0");
        put(0x44, &0x8664u16.to_le_bytes()); // machine: x64
        put(0x46, &1u16.to_le_bytes()); // sections
        put(0x54, &0xf0u16.to_le_bytes()); // optional header size
        put(0x58, &0x20bu16.to_le_bytes()); // PE32+
        put(0xc4, &16u32.to_le_bytes()); // data directories
        put(0xd0, &0x1000u32.to_le_bytes()); // import table address
        put(0xd4, &40u32.to_le_bytes());
        // One section: 0x200 bytes at 0x1000 in memory, 0x200 in the file.
        for (at, value) in [(0x150, 0x200u32), (0x154, 0x1000), (0x158, 0x200), (0x15c, 0x200)] {
            put(at, &value.to_le_bytes());
        }
        put(0x20c, &0x1100u32.to_le_bytes()); // the import's name
        put(0x210, &0x1180u32.to_le_bytes()); // its address table
        put(0x300, dll.as_bytes());
        pe
    }

    #[test]
    fn windows_packages_need_the_runtime() {
        let dir = tempfile::tempdir().unwrap();
        let launcher = pe_importing("KERNEL32.dll");
        let app = pe_importing("VCRUNTIME140.dll");
        std::fs::write(dir.path().join("stash.exe"), &app).unwrap();
        let error = check_runtime(&launcher, dir.path()).unwrap_err();
        assert!(error.contains("stash.exe needs vcruntime140.dll"), "{error}");

        std::fs::write(dir.path().join("vcruntime140.dll"), &launcher).unwrap();
        check_runtime(&launcher, dir.path()).unwrap();
        let error = check_runtime(&app, dir.path()).unwrap_err();
        assert!(error.contains("the launcher needs vcruntime140.dll"), "{error}");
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
