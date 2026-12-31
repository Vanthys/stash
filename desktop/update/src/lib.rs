//! Updates the desktop builds install themselves. The macOS bundle and the
//! Linux folder have their own module, [`bundle`]; the rest of this file is
//! the portable Windows build.
//!
//! The portable Windows build has no installer. Its zip
//! holds one folder laid out as:
//!
//! ```text
//! Stash/stash.exe     the launcher (`stash-launcher`), which updates never replace
//! Stash/current       the name of the version folder to start, like `app-812`
//! Stash/app-812/      the Flutter build, its exe also named stash.exe
//! ```
//!
//! [`install`] extracts a new version into a fresh temporary folder, flushes
//! it to disk, renames it to `app-<build>` and then points `current` at it
//! with one atomic rename, keeping the old version as `previous`. An
//! interrupted update leaves the old version current and complete.
//!
//! The old version stays until the new one has started properly and calls
//! [`confirm_started`]. Until then the launcher counts its starts of the new
//! version, and from the second one goes back to the previous version
//! ([`version_to_start`]).
//!
//! The updater only ever deletes folders carrying its [`OWNED`] marker:
//! versions it shipped or installed and its own temporary folders.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

use sha2::{Digest, Sha256};

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub mod bundle;

pub type Result<T> = std::result::Result<T, String>;

/// The file in the root naming the version folder to start.
pub const CURRENT: &str = "current";
/// The file in the root naming the version that ran before `current`.
pub const PREVIOUS: &str = "previous";
/// The update helper of the macOS and Linux builds, next to the app's exe
/// (see [`bundle`]).
pub const HELPER: &str = "stash-update-helper";
/// In each version folder: the launcher that version was built with, which
/// replaces the one in the root once that version starts properly.
/// Updates otherwise never touch the root's launcher.
pub const LAUNCHER_COPY: &str = "stash-launcher.exe";
/// The exe name, of both the launcher and each version's Flutter build.
pub const EXE: &str = "stash.exe";
/// In each folder the updater made, shipped in each version folder of the
/// Windows zip and in the Linux folder. Nothing without it is ever removed.
pub const OWNED: &str = ".stash-owned";
/// In a version folder once that version started properly.
const STARTED: &str = ".stash-started";
/// In a version folder: one byte per launcher start before [`STARTED`].
const ATTEMPTS: &str = ".stash-attempts";
const VERSION_PREFIX: &str = "app-";
pub(crate) const TEMP_PREFIX: &str = ".stash-update-";

/// Where a running build sits, when it sits in the portable layout.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    /// The folder with the launcher and `current`.
    pub root: PathBuf,
    /// The running version's folder name, like `app-812`.
    pub running: String,
}

impl Layout {
    /// The layout around `exe`, or none for a build outside it, like one
    /// from `flutter run`.
    pub fn of(exe: &Path) -> Option<Self> {
        let version = exe.parent()?;
        let running = version.file_name()?.to_str()?.to_string();
        build_of(&running)?;
        if !version.join(OWNED).is_file() {
            return None;
        }
        let root = version.parent()?.to_path_buf();
        if !root.join(CURRENT).is_file() || !root.join(EXE).is_file() {
            return None;
        }
        Some(Self { root, running })
    }

    /// Whether updates can be installed here: not where Windows wants an
    /// administrator, like `Program Files`.
    pub fn is_writable(&self) -> bool {
        tempfile::Builder::new()
            .prefix(TEMP_PREFIX)
            .tempfile_in(&self.root)
            .is_ok()
    }
}

/// The build number in a version folder's name: `app-812` → 812.
fn build_of(name: &str) -> Option<u64> {
    let digits = name.strip_prefix(VERSION_PREFIX)?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// A version folder the updater owns, with an exe to start.
fn is_version(root: &Path, name: &str) -> bool {
    let dir = root.join(name);
    build_of(name).is_some() && dir.join(OWNED).is_file() && dir.join(EXE).is_file()
}

fn read_name(root: &Path, file: &str) -> Option<String> {
    let name = fs::read_to_string(root.join(file)).ok()?.trim().to_string();
    is_version(root, &name).then_some(name)
}

/// The version folder the launcher starts, for the launcher. Usually the
/// one `current` names. A current version that hasn't confirmed a start is
/// given one launcher start; on the next the previous version takes over
/// again. Without a usable `current`, the newest version that started.
pub fn version_to_start(root: &Path) -> Option<PathBuf> {
    if let Some(current) = read_name(root, CURRENT) {
        let dir = root.join(&current);
        if dir.join(STARTED).is_file() {
            return Some(dir);
        }
        let attempts = fs::metadata(dir.join(ATTEMPTS)).map_or(0, |m| m.len());
        if attempts >= 1
            && let Some(previous) = read_name(root, PREVIOUS)
            && previous != current
            && root.join(&previous).join(STARTED).is_file()
        {
            // The new version never got going: back to the one that did.
            let _ = write_atomically(root, CURRENT, &previous);
            return Some(root.join(previous));
        }
        if let Ok(mut file) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(ATTEMPTS))
        {
            let _ = file.write_all(b".");
        }
        return Some(dir);
    }
    let mut versions = version_folders(root);
    versions.retain(|(name, _)| is_version(root, name));
    versions.sort_by_key(|(name, build)| (root.join(name).join(STARTED).is_file(), *build));
    versions.pop().map(|(name, _)| root.join(name))
}

/// Checks the downloaded zip against the manifest, extracts its version
/// folder next to the running one and makes it current. Returns the new
/// version's exe.
pub fn install(package: &Path, sha256: &str, size: u64, layout: &Layout) -> Result<PathBuf> {
    verify(package, sha256, size)?;
    let root = &layout.root;
    let temp = tempfile::Builder::new()
        .prefix(TEMP_PREFIX)
        .tempdir_in(root)
        .map_err(|e| format!("can't write to {}: {e}", root.display()))?;
    mark_owned(temp.path())?;
    let name = extract_version(package, temp.path())?;
    let current = fs::read_to_string(root.join(CURRENT)).unwrap_or_default();
    let previous = fs::read_to_string(root.join(PREVIOUS)).unwrap_or_default();
    if name == layout.running || name == current.trim() {
        return Err(format!("{name} is already installed; restart Stash to use it"));
    }
    let target = root.join(&name);
    if target.exists() {
        // Only one of ours that never became current, from an earlier try.
        if !target.join(OWNED).is_file() || name == previous.trim() {
            return Err(format!("{} already exists; move it away to update", target.display()));
        }
        fs::remove_dir_all(&target).map_err(|e| format!("removing the old {name}: {e}"))?;
    }
    fs::rename(temp.keep(), &target).map_err(|e| format!("moving {name} in: {e}"))?;
    write_atomically(root, PREVIOUS, &layout.running)?;
    write_atomically(root, CURRENT, &name)?;
    Ok(target.join(EXE))
}

/// Records that the running version started properly. If it is current,
/// removes the versions it replaced and temporary folders of updates that
/// never finished. Best effort: a version still in use goes later.
pub fn confirm_started(layout: &Layout) {
    let root = &layout.root;
    let running = root.join(&layout.running);
    let _ = File::create(running.join(STARTED));
    let _ = fs::remove_file(running.join(ATTEMPTS));
    if read_name(root, CURRENT).as_deref() != Some(&layout.running) {
        return;
    }
    for (name, _) in version_folders(root) {
        let dir = root.join(&name);
        if name != layout.running && dir.join(OWNED).is_file() {
            let _ = fs::remove_dir_all(dir);
        }
    }
    let _ = fs::remove_file(root.join(PREVIOUS));
    refresh_launcher(root, &running);
    let Ok(entries) = fs::read_dir(root) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if entry.file_name().to_string_lossy().starts_with(TEMP_PREFIX) && path.join(OWNED).is_file() {
            let _ = fs::remove_dir_all(path);
        }
    }
}

/// Puts the running version's launcher in the root if it differs, with one
/// rename, so shortcuts and pins to it keep their path. Best effort: the
/// launcher only runs for a moment when Stash starts.
fn refresh_launcher(root: &Path, running: &Path) {
    let Ok(new) = fs::read(running.join(LAUNCHER_COPY)) else {
        return;
    };
    if fs::read(root.join(EXE)).is_ok_and(|old| old == new) {
        return;
    }
    let _ = write_atomically(root, EXE, new);
}

/// The package must have the size and SHA-256 the signed manifest gives.
pub fn verify(package: &Path, sha256: &str, size: u64) -> Result<()> {
    let actual = fs::metadata(package)
        .map_err(|e| format!("reading the download: {e}"))?
        .len();
    if actual != size {
        return Err(format!("the download is {actual} bytes, the update server said {size}"));
    }
    let mut hasher = Sha256::new();
    let mut file = File::open(package).map_err(|e| format!("reading the download: {e}"))?;
    let mut buffer = vec![0; 1 << 16];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|e| format!("reading the download: {e}"))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let hex: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if !hex.eq_ignore_ascii_case(sha256.trim()) {
        return Err("the download doesn't match the update's checksum".into());
    }
    Ok(())
}

pub(crate) fn mark_owned(dir: &Path) -> Result<()> {
    let mut file = File::create(dir.join(OWNED)).map_err(|e| format!("{}: {e}", dir.display()))?;
    file.write_all(b"Made by Stash's updater, which may remove this folder.\n")
        .and_then(|()| file.sync_all())
        .map_err(|e| format!("{}: {e}", dir.display()))
}

/// Extracts the zip's one `<top>/app-<build>/` folder into `out`, flushed
/// to disk, and returns its name. The launcher and `current` in the zip are
/// for fresh installs and are skipped.
fn extract_version(package: &Path, out: &Path) -> Result<String> {
    let file = File::open(package).map_err(|e| format!("reading the download: {e}"))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("the download is not a zip: {e}"))?;
    let mut version: Option<String> = None;
    let mut has_exe = false;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        let name = entry.name().map_err(|e| e.to_string())?.into_owned();
        let parts = safe_parts(&name).ok_or("the zip has a path outside its folder")?;
        // <top>/<version>/<rest...>
        let [_top, folder, rest @ ..] = parts.as_slice() else {
            continue;
        };
        if build_of(folder).is_none() {
            continue;
        }
        match &version {
            None => version = Some(folder.clone()),
            Some(v) if v != folder => return Err("the zip has more than one version".into()),
            Some(_) => {}
        }
        if rest.is_empty() {
            continue;
        }
        let path: PathBuf = rest.iter().collect();
        let target = out.join(&path);
        if entry.is_dir() {
            fs::create_dir_all(&target).map_err(|e| format!("{}: {e}", target.display()))?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let mut written = File::create(&target).map_err(|e| format!("{}: {e}", target.display()))?;
        io::copy(&mut entry, &mut written).map_err(|e| format!("extracting {}: {e}", path.display()))?;
        written
            .sync_all()
            .map_err(|e| format!("extracting {}: {e}", path.display()))?;
        has_exe |= matches!(rest, [only] if only == EXE);
    }
    let version = version.ok_or("the zip has no app-<build> folder")?;
    if !has_exe {
        return Err(format!("the zip's {version} has no {EXE}"));
    }
    Ok(version)
}

/// A zip entry's path as plain folder and file names, or none if it has
/// `..`, a root, a drive or a backslash that could be read as either.
pub(crate) fn safe_parts(name: &str) -> Option<Vec<String>> {
    if name.contains('\\') || name.contains(':') {
        return None;
    }
    let parts: Vec<String> = Path::new(name)
        .components()
        .map(|c| match c {
            Component::Normal(part) => part.to_str().map(str::to_string),
            _ => None,
        })
        .collect::<Option<_>>()?;
    (!parts.is_empty()).then_some(parts)
}

/// Writes a file in `root` through a flushed temporary file and one rename,
/// so it holds either the old text or the new, never neither.
fn write_atomically(root: &Path, file_name: &str, text: impl AsRef<[u8]>) -> Result<()> {
    let mut file = tempfile::Builder::new()
        .prefix(TEMP_PREFIX)
        .tempfile_in(root)
        .map_err(|e| format!("writing {file_name}: {e}"))?;
    file.write_all(text.as_ref())
        .and_then(|()| file.as_file().sync_all())
        .map_err(|e| format!("writing {file_name}: {e}"))?;
    file.persist(root.join(file_name))
        .map_err(|e| format!("writing {file_name}: {}", e.error))?;
    Ok(())
}

/// The `app-<build>` folders in `root`, with their builds.
fn version_folders(root: &Path) -> Vec<(String, u64)> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_string();
            let build = build_of(&name)?;
            Some((name, build))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zip_of(files: &[(&str, &str)]) -> tempfile::NamedTempFile {
        let out = tempfile::NamedTempFile::new().unwrap();
        let mut zip = zip::ZipWriter::new(out.reopen().unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for (name, body) in files {
            zip.start_file(*name, options).unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        out
    }

    fn hash(path: &Path) -> (String, u64) {
        let bytes = fs::read(path).unwrap();
        let hex = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
        (hex, bytes.len() as u64)
    }

    fn write(dir: &Path, name: &str, body: &str) {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    }

    fn read(dir: &Path, name: &str) -> String {
        fs::read_to_string(dir.join(name)).unwrap()
    }

    fn exists(dir: &Path, name: &str) -> bool {
        dir.join(name).exists()
    }

    /// A portable install of build 10 that has started before.
    fn installed() -> (tempfile::TempDir, Layout) {
        let root = tempfile::tempdir().unwrap();
        write(root.path(), "stash.exe", "launcher");
        write(root.path(), "current", "app-10");
        write(root.path(), "app-10/stash.exe", "old exe");
        write(root.path(), "app-10/data/app.so", "old aot");
        write(root.path(), "app-10/.stash-owned", "");
        write(root.path(), "app-10/.stash-started", "");
        let layout = Layout::of(&root.path().join("app-10/stash.exe")).unwrap();
        (root, layout)
    }

    fn package(build: u32) -> tempfile::NamedTempFile {
        zip_of(&[
            ("Stash/stash.exe", "new launcher"),
            ("Stash/current", &format!("app-{build}")),
            (&format!("Stash/app-{build}/.stash-owned"), ""),
            (&format!("Stash/app-{build}/stash.exe"), "new exe"),
            (&format!("Stash/app-{build}/data/app.so"), "new aot"),
        ])
    }

    fn install_build(build: u32, layout: &Layout) -> Result<PathBuf> {
        let pkg = package(build);
        let (sha, size) = hash(pkg.path());
        install(pkg.path(), &sha, size, layout)
    }

    #[test]
    fn finds_the_layout_around_an_owned_version() {
        let (root, layout) = installed();
        assert_eq!(layout.root, root.path());
        assert_eq!(layout.running, "app-10");
        assert!(layout.is_writable());
        // A build from `flutter run`, or one moved out of its folder.
        assert!(Layout::of(&root.path().join("stash.exe")).is_none());
        write(root.path(), "Release/stash.exe", "dev build");
        assert!(Layout::of(&root.path().join("Release/stash.exe")).is_none());
        // A folder that only looks like a version.
        write(root.path(), "app-2025/stash.exe", "not ours");
        assert!(Layout::of(&root.path().join("app-2025/stash.exe")).is_none());
    }

    #[test]
    fn installs_next_to_the_running_version_and_switches() {
        let (root, layout) = installed();
        let exe = install_build(20, &layout).unwrap();

        assert_eq!(exe, root.path().join("app-20/stash.exe"));
        assert_eq!(read(root.path(), "current"), "app-20");
        assert_eq!(read(root.path(), "previous"), "app-10");
        assert_eq!(read(root.path(), "app-20/data/app.so"), "new aot");
        assert_eq!(read(root.path(), "stash.exe"), "launcher");
        assert!(exists(root.path(), "app-10/stash.exe"));
    }

    #[test]
    fn keeps_the_old_version_until_the_new_one_has_started() {
        let (root, layout) = installed();
        let exe = install_build(20, &layout).unwrap();
        let new = Layout::of(&exe).unwrap();

        // The old version, still running, confirms nothing about the new.
        confirm_started(&layout);
        assert!(exists(root.path(), "app-10"));

        confirm_started(&new);
        assert!(!exists(root.path(), "app-10"));
        assert!(!exists(root.path(), "previous"));
        assert_eq!(version_to_start(root.path()).unwrap(), root.path().join("app-20"));
    }

    #[test]
    fn a_new_version_brings_its_launcher_once_it_has_started() {
        let (root, layout) = installed();
        install_build(20, &layout).unwrap();
        write(root.path(), "app-20/stash-launcher.exe", "new launcher");

        // Not while the old version runs, which may still go back to.
        confirm_started(&layout);
        assert_eq!(read(root.path(), "stash.exe"), "launcher");

        confirm_started(&Layout::of(&root.path().join("app-20/stash.exe")).unwrap());
        assert_eq!(read(root.path(), "stash.exe"), "new launcher");
        assert_eq!(read(root.path(), "current"), "app-20");
    }

    #[test]
    fn a_version_without_a_launcher_copy_keeps_the_launcher() {
        let (root, layout) = installed();
        confirm_started(&layout);
        assert_eq!(read(root.path(), "stash.exe"), "launcher");
    }

    #[test]
    fn the_launcher_goes_back_when_the_new_version_never_starts() {
        let (root, layout) = installed();
        install_build(20, &layout).unwrap();

        // The first launcher start tries the new version; it crashes.
        assert_eq!(version_to_start(root.path()).unwrap(), root.path().join("app-20"));
        // The second goes back to the version that worked.
        assert_eq!(version_to_start(root.path()).unwrap(), root.path().join("app-10"));
        assert_eq!(read(root.path(), "current"), "app-10");
        assert_eq!(version_to_start(root.path()).unwrap(), root.path().join("app-10"));
    }

    #[test]
    fn a_failed_install_leaves_the_old_version_current() {
        let (root, layout) = installed();
        let pkg = package(20);
        let (sha, size) = hash(pkg.path());

        assert!(install(pkg.path(), &sha, size + 1, &layout).is_err());
        assert!(install(pkg.path(), &"0".repeat(64), size, &layout).is_err());
        let no_exe = zip_of(&[("Stash/app-20/data/app.so", "new aot")]);
        let (sha, size) = hash(no_exe.path());
        assert!(install(no_exe.path(), &sha, size, &layout).is_err());

        assert_eq!(read(root.path(), "current"), "app-10");
        assert!(!exists(root.path(), "app-20"));
    }

    #[test]
    fn never_replaces_a_folder_it_does_not_own() {
        let (root, layout) = installed();
        write(root.path(), "app-20/notes.txt", "the user's");
        assert!(install_build(20, &layout).is_err());
        assert_eq!(read(root.path(), "app-20/notes.txt"), "the user's");
        assert_eq!(read(root.path(), "current"), "app-10");

        // One of ours from an earlier try is replaced.
        fs::remove_dir_all(root.path().join("app-20")).unwrap();
        write(root.path(), "app-20/.stash-owned", "");
        write(root.path(), "app-20/stash.exe", "half");
        install_build(20, &layout).unwrap();
        assert_eq!(read(root.path(), "app-20/stash.exe"), "new exe");
    }

    #[test]
    fn cleans_up_only_what_it_owns() {
        let (root, layout) = installed();
        write(root.path(), "app-9/stash.exe", "older");
        write(root.path(), "app-9/.stash-owned", "");
        write(root.path(), ".stash-update-abc/.stash-owned", "");
        write(root.path(), ".stash-update-mine/notes.txt", "the user's");
        write(root.path(), "app-2025/photo.jpg", "the user's");

        confirm_started(&layout);

        assert!(!exists(root.path(), "app-9"));
        assert!(!exists(root.path(), ".stash-update-abc"));
        assert!(exists(root.path(), "app-10"));
        assert!(exists(root.path(), ".stash-update-mine/notes.txt"));
        assert!(exists(root.path(), "app-2025/photo.jpg"));
    }

    #[test]
    fn without_current_starts_the_newest_version_that_worked() {
        let (root, _) = installed();
        write(root.path(), "app-11/stash.exe", "never started");
        write(root.path(), "app-11/.stash-owned", "");
        write(root.path(), "app-12/stash.exe", "not ours");
        write(root.path(), "current", "../elsewhere");
        assert_eq!(version_to_start(root.path()).unwrap(), root.path().join("app-10"));
    }

    #[test]
    fn rejects_paths_outside_the_folder() {
        for name in [
            "Stash/../app-20/stash.exe",
            "Stash/app-20/../../x",
            "/abs/app-20/stash.exe",
            "Stash\\..\\x",
            "C:/x",
        ] {
            assert!(safe_parts(name).is_none(), "{name}");
        }
        assert_eq!(safe_parts("Stash/app-20/data/").unwrap(), ["Stash", "app-20", "data"]);

        let (root, layout) = installed();
        let pkg = zip_of(&[("Stash/../app-20/stash.exe", "x")]);
        let (sha, size) = hash(pkg.path());
        assert!(install(pkg.path(), &sha, size, &layout).is_err());
        assert_eq!(read(root.path(), "current"), "app-10");
    }

    #[test]
    fn reads_build_numbers_from_folder_names() {
        assert_eq!(build_of("app-812"), Some(812));
        assert_eq!(build_of("app-"), None);
        assert_eq!(build_of("app-8x"), None);
        assert_eq!(build_of("Release"), None);
    }
}
