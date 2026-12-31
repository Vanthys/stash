//! Updates for the macOS build, which is one app bundle, `stash.app`, and
//! the Linux one, which is one folder, `stash`. Unlike Windows, both let a
//! running app's files be replaced, so there is no launcher: [`install`] extracts the new bundle into a fresh temporary
//! folder next to the installed one, flushed to disk, and swaps the two with
//! one atomic rename. The old bundle stays in that folder.
//!
//! The restart goes through `stash-update-helper`, run from the old bundle,
//! which is known to start: it waits for the running app to quit, starts the
//! new one, and swaps the old one back if the new one crashes before it
//! confirms a start ([`confirm_started`]). Once confirmed, it removes the old
//! bundle.
//!
//! Like the Windows layout, it only removes folders carrying [`OWNED`]. On
//! Linux, where people see into the app's folder, it also has to hold nothing
//! but what a download brings, as an update replaces all of it.

use std::fs::{self, File};
use std::io;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::{HELPER, OWNED, Result, TEMP_PREFIX, mark_owned, safe_parts, verify};

/// In the folder holding the old bundle, once the new one started properly.
const CONFIRMED: &str = "confirmed";

/// The folder of a macOS bundle with its exe and the helper.
const MAC_BIN: &str = "Contents/MacOS";

/// In the Linux folder when a package manager installed it.
const PACKAGED: &str = "data/packaged";

/// The running app bundle, when it can update itself.
#[derive(Debug, Clone, PartialEq)]
pub struct Bundle {
    /// The bundle, like `/Applications/stash.app` or `~/.local/opt/stash`.
    pub app: PathBuf,
    /// The exe in it, like `Contents/MacOS/stash` or `stash`.
    pub exe: String,
}

impl Bundle {
    /// The bundle around `exe`, or none for a build without the helper,
    /// like one from `flutter run`.
    pub fn of(exe: &Path) -> Option<Self> {
        let bin = exe.parent()?;
        let name = exe.file_name()?.to_str()?;
        if !bin.join(HELPER).is_file() {
            return None;
        }
        if bin.ends_with(MAC_BIN) {
            let app = bin.parent()?.parent()?;
            return (app.extension()? == "app").then(|| Self {
                app: app.to_path_buf(),
                exe: format!("{MAC_BIN}/{name}"),
            });
        }
        let bundle = Self {
            app: bin.to_path_buf(),
            exe: name.to_string(),
        };
        (bin.join(OWNED).is_file() && !bin.join(PACKAGED).exists() && bundle.holds_only_the_app()).then_some(bundle)
    }

    fn is_mac(&self) -> bool {
        self.exe.starts_with(MAC_BIN)
    }

    /// Whether the Linux folder has nothing of the user's in it.
    fn holds_only_the_app(&self) -> bool {
        fs::read_dir(&self.app).is_ok_and(|entries| {
            entries.into_iter().all(|e| {
                e.is_ok_and(|e| {
                    let name = e.file_name();
                    [self.exe.as_str(), "data", "lib", HELPER, OWNED]
                        .iter()
                        .any(|ours| name == *ours)
                })
            })
        })
    }

    /// The helper, for this bundle moved to `app`.
    fn helper_in(&self, app: &Path) -> PathBuf {
        app.join(&self.exe).with_file_name(HELPER)
    }

    fn parent(&self) -> &Path {
        self.app.parent().unwrap_or(Path::new("/"))
    }

    /// Whether updates can be installed here. Not when macOS runs the app
    /// from a read-only copy (App Translocation, for an app started where
    /// it was downloaded), nor in a folder the user can't write to.
    pub fn is_writable(&self) -> bool {
        !self.app.to_string_lossy().contains("/AppTranslocation/")
            && tempfile::Builder::new()
                .prefix(TEMP_PREFIX)
                .tempfile_in(self.parent())
                .is_ok()
    }
}

/// What to run, in place of the app that quits after an install.
#[derive(Debug, Clone, PartialEq)]
pub struct Restart {
    pub program: PathBuf,
    pub args: Vec<String>,
}

/// Checks the download against the manifest, extracts its bundle and
/// swaps it in for `bundle`. Returns the helper to start before quitting;
/// `pid` is the running app's, which the helper waits for.
pub fn install(package: &Path, sha256: &str, size: u64, bundle: &Bundle, pid: u32) -> Result<Restart> {
    verify(package, sha256, size)?;
    let temp = tempfile::Builder::new()
        .prefix(TEMP_PREFIX)
        .tempdir_in(bundle.parent())
        .map_err(|e| format!("can't write to {}: {e}", bundle.parent().display()))?;
    mark_owned(temp.path())?;
    let extracted = if bundle.is_mac() {
        extract_bundle(package, temp.path())?
    } else {
        extract_folder(package, temp.path())?
    };
    if !extracted.join(&bundle.exe).is_file() {
        return Err(format!("the update has no {}", bundle.exe));
    }
    // The helper looks for the old one under the name it has now.
    let new_app = temp.path().join(bundle.app.file_name().ok_or("the app has no name")?);
    if new_app != extracted {
        fs::rename(&extracted, &new_app).map_err(|e| format!("{}: {e}", new_app.display()))?;
    }
    exchange(&new_app, &bundle.app).map_err(|e| format!("swapping in the new version: {e}"))?;
    // From here on the old bundle is in the temporary folder.
    let previous = temp.keep();
    let old_app = new_app;
    Ok(Restart {
        program: bundle.helper_in(&old_app),
        args: vec![
            "--wait".into(),
            pid.to_string(),
            "--app".into(),
            bundle.app.to_string_lossy().into_owned(),
            "--exe".into(),
            bundle.exe.clone(),
            "--previous".into(),
            previous.to_string_lossy().into_owned(),
        ],
    })
}

/// Records that the running version started properly, which tells a waiting
/// helper to remove the old bundle. Folders confirmed on an earlier start,
/// whose helper is gone, are removed here.
pub fn confirm_started(bundle: &Bundle) {
    for dir in owned_temp_dirs(bundle.parent()) {
        if dir.join(CONFIRMED).exists() {
            let _ = fs::remove_dir_all(&dir);
        } else {
            let _ = File::create(dir.join(CONFIRMED));
        }
    }
}

fn owned_temp_dirs(parent: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(parent) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(TEMP_PREFIX))
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.join(OWNED).is_file())
        .collect()
}

/// What the helper ended with.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// The new version confirmed its start; the old bundle is gone.
    Confirmed,
    /// The new version crashed first; the old one is back and started.
    RolledBack,
    /// Neither within the time: everything stays for the app to clean up.
    Undecided,
}

/// The helper's work, from the old bundle: waits for `pid` to exit, starts
/// the new version and watches it until it confirms a start or crashes.
pub fn supervise(pid: u32, app: &Path, exe: &str, previous: &Path, wait: Duration) -> Result<Outcome> {
    let started = Instant::now();
    while process_exists(pid) {
        if started.elapsed() > wait {
            return Err(format!("process {pid} didn't quit"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // One that can't even be started is rolled back like one that crashes.
    let mut child = start(&app.join(exe)).ok();
    let started = Instant::now();
    while started.elapsed() < wait {
        if previous.join(CONFIRMED).exists() {
            let _ = fs::remove_dir_all(previous);
            return Ok(Outcome::Confirmed);
        }
        let ended = match &mut child {
            Some(child) => child.try_wait().ok().flatten().map(|status| status.success()),
            None => Some(false),
        };
        if let Some(success) = ended {
            // Quitting normally before the confirmation is no crash.
            if success {
                return Ok(Outcome::Undecided);
            }
            let old_app = previous.join(app.file_name().ok_or("the app has no name")?);
            exchange(&old_app, app).map_err(|e| format!("swapping the old version back: {e}"))?;
            let _ = fs::remove_dir_all(previous);
            start(&app.join(exe))?;
            return Ok(Outcome::RolledBack);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Ok(Outcome::Undecided)
}

fn start(exe: &Path) -> Result<Child> {
    Command::new(exe)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("starting {}: {e}", exe.display()))
}

fn process_exists(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    // SAFETY: signal 0 only checks that the process exists.
    unsafe { libc::kill(pid, 0) == 0 || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM) }
}

/// Swaps two paths in one step.
fn exchange(a: &Path, b: &Path) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let a = CString::new(a.as_os_str().as_bytes())?;
    let b = CString::new(b.as_os_str().as_bytes())?;
    // SAFETY: both are valid NUL-terminated paths for the call's duration.
    #[cfg(target_os = "macos")]
    let result = unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) };
    #[cfg(target_os = "linux")]
    let result = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            a.as_ptr(),
            libc::AT_FDCWD,
            b.as_ptr(),
            libc::RENAME_EXCHANGE,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Extracts the zip's one `<name>.app` folder into `out`, as `ditto` packs
/// it: with permissions and the symlinks of its frameworks, flushed to disk.
/// Symlinks come last and may only point inside the bundle, so no file is
/// ever written through one. Returns the bundle's path.
fn extract_bundle(package: &Path, out: &Path) -> Result<PathBuf> {
    let file = File::open(package).map_err(|e| format!("reading the download: {e}"))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("the download is not a zip: {e}"))?;
    let mut top: Option<String> = None;
    let mut links = Vec::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        let name = entry.name().map_err(|e| e.to_string())?.into_owned();
        let parts = safe_parts(&name).ok_or("the zip has a path outside its folder")?;
        // ditto adds resource forks under __MACOSX; the bundle doesn't need them.
        if parts[0] == "__MACOSX" {
            continue;
        }
        match &top {
            None if parts[0].ends_with(".app") => top = Some(parts[0].clone()),
            None => return Err("the zip doesn't hold an app bundle".into()),
            Some(t) if *t != parts[0] => return Err("the zip holds more than one folder".into()),
            Some(_) => {}
        }
        let target = out.join(parts.iter().collect::<PathBuf>());
        if entry.is_symlink() {
            let mut link = String::new();
            io::Read::read_to_string(&mut entry, &mut link).map_err(|e| format!("{name}: {e}"))?;
            links.push((parts, link));
            continue;
        }
        if entry.is_dir() {
            fs::create_dir_all(&target).map_err(|e| format!("{}: {e}", target.display()))?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let mut written = File::create(&target).map_err(|e| format!("{}: {e}", target.display()))?;
        io::copy(&mut entry, &mut written).map_err(|e| format!("extracting {name}: {e}"))?;
        if let Some(mode) = entry.unix_mode() {
            written
                .set_permissions(fs::Permissions::from_mode(mode & 0o777))
                .map_err(|e| format!("{name}: {e}"))?;
        }
        written.sync_all().map_err(|e| format!("extracting {name}: {e}"))?;
    }
    let top = top.ok_or("the zip is empty")?;
    for (parts, link) in links {
        if !link_stays_inside(&parts, &link) {
            return Err(format!("the zip has a link out of the bundle: {}", parts.join("/")));
        }
        let target = out.join(parts.iter().collect::<PathBuf>());
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        symlink(&link, &target).map_err(|e| format!("{}: {e}", target.display()))?;
    }
    Ok(out.join(top))
}

/// Extracts the Linux build's one folder from a `.tar.gz` into `out`, with
/// permissions, flushed to disk. It holds plain files and folders only.
/// Returns the folder's path.
fn extract_folder(package: &Path, out: &Path) -> Result<PathBuf> {
    let file = File::open(package).map_err(|e| format!("reading the download: {e}"))?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(io::BufReader::new(file)));
    let mut top: Option<String> = None;
    for entry in tar.entries().map_err(|e| format!("reading the download: {e}"))? {
        let mut entry = entry.map_err(|e| format!("the download is not a tar.gz: {e}"))?;
        let path = entry.path().map_err(|e| e.to_string())?.into_owned();
        let name = path.to_str().ok_or("the download has a name that isn't UTF-8")?;
        let parts = safe_parts(name).ok_or("the download has a path outside its folder")?;
        if *top.get_or_insert_with(|| parts[0].clone()) != parts[0] {
            return Err("the download holds more than one folder".into());
        }
        let target = out.join(parts.iter().collect::<PathBuf>());
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            fs::create_dir_all(&target).map_err(|e| format!("{}: {e}", target.display()))?;
            continue;
        }
        if !kind.is_file() || parts.len() < 2 {
            return Err(format!("the download has something other than files: {name}"));
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let mode = entry.header().mode().map_err(|e| format!("{name}: {e}"))?;
        let mut written = File::create(&target).map_err(|e| format!("{}: {e}", target.display()))?;
        io::copy(&mut entry, &mut written).map_err(|e| format!("extracting {name}: {e}"))?;
        written
            .set_permissions(fs::Permissions::from_mode(mode & 0o777))
            .and_then(|()| written.sync_all())
            .map_err(|e| format!("extracting {name}: {e}"))?;
    }
    Ok(out.join(top.ok_or("the download is empty")?))
}

/// Whether a symlink at `parts` (the bundle's folder first) pointing at
/// `link` resolves to somewhere inside the bundle, without touching disk.
fn link_stays_inside(parts: &[String], link: &str) -> bool {
    if link.is_empty() || link.contains('\0') {
        return false;
    }
    // The folders the link sits in, below the bundle's own.
    let mut at: Vec<&str> = parts[1..parts.len().saturating_sub(1)]
        .iter()
        .map(String::as_str)
        .collect();
    for component in Path::new(link).components() {
        match component {
            Component::Normal(part) => match part.to_str() {
                Some(part) => at.push(part),
                None => return false,
            },
            Component::CurDir => {}
            Component::ParentDir => {
                if at.pop().is_none() {
                    return false;
                }
            }
            Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::io::Write;

    enum Item<'a> {
        File(&'a str, &'a str, u32),
        Link(&'a str, &'a str),
    }

    fn zip_of(items: &[Item]) -> tempfile::NamedTempFile {
        let out = tempfile::NamedTempFile::new().unwrap();
        let mut zip = zip::ZipWriter::new(out.reopen().unwrap());
        for item in items {
            match item {
                Item::File(name, body, mode) => {
                    let options = zip::write::SimpleFileOptions::default().unix_permissions(*mode);
                    zip.start_file(*name, options).unwrap();
                    zip.write_all(body.as_bytes()).unwrap();
                }
                Item::Link(name, target) => {
                    zip.add_symlink(*name, *target, zip::write::SimpleFileOptions::default())
                        .unwrap();
                }
            }
        }
        zip.finish().unwrap();
        out
    }

    fn hash(path: &Path) -> (String, u64) {
        let bytes = fs::read(path).unwrap();
        let hex = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
        (hex, bytes.len() as u64)
    }

    fn write(path: &Path, body: &str, mode: u32) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    /// An installed bundle whose exe is a shell script, so tests can start it.
    fn installed(exe_script: &str) -> (tempfile::TempDir, Bundle) {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("stash.app");
        write(&app.join("Contents/MacOS/stash"), exe_script, 0o755);
        write(&app.join("Contents/MacOS").join(HELPER), "helper", 0o755);
        write(&app.join("Contents/Info.plist"), "old", 0o644);
        let bundle = Bundle::of(&app.join("Contents/MacOS/stash")).unwrap();
        (dir, bundle)
    }

    fn package(exe_script: &str) -> tempfile::NamedTempFile {
        zip_of(&[
            Item::File("stash.app/Contents/MacOS/stash", exe_script, 0o755),
            Item::File("stash.app/Contents/MacOS/stash-update-helper", "helper", 0o755),
            Item::File("stash.app/Contents/Info.plist", "new", 0o644),
            Item::File(
                "stash.app/Contents/Frameworks/F.framework/Versions/A/F",
                "framework",
                0o755,
            ),
            Item::Link("stash.app/Contents/Frameworks/F.framework/Versions/Current", "A"),
            Item::Link("stash.app/Contents/Frameworks/F.framework/F", "Versions/Current/F"),
        ])
    }

    #[test]
    fn finds_the_bundle_around_its_exe() {
        let (dir, bundle) = installed("#!/bin/sh\n");
        assert_eq!(bundle.app, dir.path().join("stash.app"));
        assert_eq!(bundle.exe, "Contents/MacOS/stash");
        assert!(bundle.is_writable());
        // A build without the helper, like one from `flutter run`.
        fs::remove_file(bundle.app.join("Contents/MacOS").join(HELPER)).unwrap();
        assert!(Bundle::of(&bundle.app.join("Contents/MacOS/stash")).is_none());
        assert!(Bundle::of(Path::new("/usr/bin/stash")).is_none());
    }

    #[test]
    fn swaps_in_the_new_bundle_and_keeps_the_old_one() {
        let (dir, bundle) = installed("#!/bin/sh\n");
        let pkg = package("#!/bin/sh\n");
        let (sha, size) = hash(pkg.path());

        let restart = install(pkg.path(), &sha, size, &bundle, 42).unwrap();

        let app = &bundle.app;
        assert_eq!(fs::read_to_string(app.join("Contents/Info.plist")).unwrap(), "new");
        let exe = fs::metadata(app.join("Contents/MacOS/stash")).unwrap();
        assert_eq!(exe.permissions().mode() & 0o777, 0o755);
        let framework = app.join("Contents/Frameworks/F.framework");
        assert_eq!(fs::read_to_string(framework.join("F")).unwrap(), "framework");
        assert!(
            fs::symlink_metadata(framework.join("Versions/Current"))
                .unwrap()
                .is_symlink()
        );

        // The helper runs from the old bundle, kept in an owned folder.
        let previous = PathBuf::from(&restart.args[7]);
        assert!(previous.starts_with(dir.path()));
        assert!(previous.join(OWNED).is_file());
        assert_eq!(restart.program, previous.join("stash.app/Contents/MacOS").join(HELPER));
        assert_eq!(
            fs::read_to_string(previous.join("stash.app/Contents/Info.plist")).unwrap(),
            "old"
        );
        assert_eq!(restart.args[..2], ["--wait".to_string(), "42".to_string()]);
    }

    #[test]
    fn a_failed_install_leaves_the_old_bundle() {
        let (_dir, bundle) = installed("#!/bin/sh\n");
        let pkg = package("#!/bin/sh\n");
        let (sha, size) = hash(pkg.path());
        assert!(install(pkg.path(), &sha, size + 1, &bundle, 1).is_err());

        let no_exe = zip_of(&[Item::File("stash.app/Contents/Info.plist", "new", 0o644)]);
        let (sha, size) = hash(no_exe.path());
        assert!(install(no_exe.path(), &sha, size, &bundle, 1).is_err());
        assert_eq!(
            fs::read_to_string(bundle.app.join("Contents/Info.plist")).unwrap(),
            "old"
        );
    }

    #[test]
    fn refuses_links_out_of_the_bundle() {
        let (_dir, bundle) = installed("#!/bin/sh\n");
        for (link, target) in [
            ("stash.app/Contents/escape", "../../outside"),
            ("stash.app/Contents/absolute", "/etc/passwd"),
        ] {
            let pkg = zip_of(&[
                Item::File("stash.app/Contents/MacOS/stash", "#!/bin/sh\n", 0o755),
                Item::Link(link, target),
            ]);
            let (sha, size) = hash(pkg.path());
            assert!(install(pkg.path(), &sha, size, &bundle, 1).is_err(), "{target}");
            assert_eq!(
                fs::read_to_string(bundle.app.join("Contents/Info.plist")).unwrap(),
                "old"
            );
        }
        assert!(link_stays_inside(
            &["stash.app".into(), "Contents".into(), "F".into(), "link".into()],
            "../MacOS/stash"
        ));
        assert!(!link_stays_inside(&["stash.app".into(), "link".into()], ".."));
    }

    #[test]
    fn confirming_removes_old_bundles_once_their_helper_is_gone() {
        let (dir, bundle) = installed("#!/bin/sh\n");
        let pkg = package("#!/bin/sh\n");
        let (sha, size) = hash(pkg.path());
        let restart = install(pkg.path(), &sha, size, &bundle, 1).unwrap();
        let previous = PathBuf::from(&restart.args[7]);
        fs::create_dir(dir.path().join(".stash-update-users")).unwrap();

        confirm_started(&bundle);
        assert!(previous.join(CONFIRMED).exists());
        // The next start removes what no helper did.
        confirm_started(&bundle);
        assert!(!previous.exists());
        assert!(dir.path().join(".stash-update-users").exists());
    }

    /// A process id that isn't running: a child that already exited.
    fn gone_pid() -> u32 {
        let mut child = Command::new("true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        pid
    }

    #[test]
    fn the_helper_keeps_a_version_that_confirms() {
        let (dir, bundle) = installed("#!/bin/sh\n");
        // The new version confirms its start, then keeps running a moment.
        let confirm = format!(
            "#!/bin/sh\nfor d in {}/.stash-update-*; do touch \"$d/confirmed\"; done\nsleep 2\n",
            dir.path().display()
        );
        let pkg = package(&confirm);
        let (sha, size) = hash(pkg.path());
        let restart = install(pkg.path(), &sha, size, &bundle, 1).unwrap();
        let previous = PathBuf::from(&restart.args[7]);

        let outcome = supervise(gone_pid(), &bundle.app, &bundle.exe, &previous, Duration::from_secs(10)).unwrap();
        assert_eq!(outcome, Outcome::Confirmed);
        assert!(!previous.exists());
        assert_eq!(
            fs::read_to_string(bundle.app.join("Contents/Info.plist")).unwrap(),
            "new"
        );
    }

    #[test]
    fn the_helper_rolls_back_a_version_that_crashes() {
        let marker = tempfile::tempdir().unwrap();
        // The old version notes that it was started again.
        let old = format!("#!/bin/sh\ntouch {}/old-started\n", marker.path().display());
        let (_dir, bundle) = installed(&old);
        let pkg = package("#!/bin/sh\nexit 1\n");
        let (sha, size) = hash(pkg.path());
        let restart = install(pkg.path(), &sha, size, &bundle, 1).unwrap();
        let previous = PathBuf::from(&restart.args[7]);

        let outcome = supervise(gone_pid(), &bundle.app, &bundle.exe, &previous, Duration::from_secs(10)).unwrap();
        assert_eq!(outcome, Outcome::RolledBack);
        assert_eq!(
            fs::read_to_string(bundle.app.join("Contents/Info.plist")).unwrap(),
            "old"
        );
        assert!(!previous.exists());
        let started = Instant::now();
        while !marker.path().join("old-started").exists() && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(marker.path().join("old-started").exists());
    }

    /// A Linux install, in a folder the user renamed.
    fn installed_folder(exe_script: &str) -> (tempfile::TempDir, Bundle) {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("my-stash");
        write(&app.join("stash"), exe_script, 0o755);
        write(&app.join(HELPER), "helper", 0o755);
        write(&app.join(OWNED), "", 0o644);
        write(&app.join("data/version"), "old", 0o644);
        write(&app.join("lib/libapp.so"), "old", 0o644);
        let bundle = Bundle::of(&app.join("stash")).unwrap();
        (dir, bundle)
    }

    fn tar_of(files: &[(&str, &str, u32)], link: Option<(&str, &str)>) -> tempfile::NamedTempFile {
        let out = tempfile::NamedTempFile::new().unwrap();
        let gz = flate2::write::GzEncoder::new(out.reopen().unwrap(), flate2::Compression::fast());
        let mut tar = tar::Builder::new(gz);
        for (name, body, mode) in files {
            let mut header = tar::Header::new_gnu();
            // Set directly, as `set_path` refuses the `..` some tests need.
            header.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
            header.set_size(body.len() as u64);
            header.set_mode(*mode);
            header.set_cksum();
            tar.append(&header, body.as_bytes()).unwrap();
        }
        if let Some((name, target)) = link {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Symlink);
            header.set_size(0);
            tar.append_link(&mut header, name, target).unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap();
        out
    }

    fn folder_package(exe_script: &str) -> tempfile::NamedTempFile {
        tar_of(
            &[
                ("stash/stash", exe_script, 0o755),
                ("stash/stash-update-helper", "helper", 0o755),
                ("stash/.stash-owned", "", 0o644),
                ("stash/data/version", "new", 0o644),
            ],
            None,
        )
    }

    #[test]
    fn a_linux_folder_updates_only_when_it_is_all_ours() {
        let (_dir, bundle) = installed_folder("#!/bin/sh\n");
        let exe = bundle.app.join("stash");
        assert_eq!(bundle.exe, "stash");
        assert!(bundle.is_writable());

        fs::write(bundle.app.join("my notes.txt"), "mine").unwrap();
        assert!(Bundle::of(&exe).is_none());
        fs::remove_file(bundle.app.join("my notes.txt")).unwrap();

        fs::write(bundle.app.join(PACKAGED), "").unwrap();
        assert!(Bundle::of(&exe).is_none());
        fs::remove_file(bundle.app.join(PACKAGED)).unwrap();

        assert!(Bundle::of(&exe).is_some());
        fs::remove_file(bundle.app.join(OWNED)).unwrap();
        assert!(Bundle::of(&exe).is_none());
    }

    #[test]
    fn swaps_in_a_new_linux_folder_and_rolls_it_back() {
        for (script, outcome, version) in [
            ("#!/bin/sh\nexit 1\n", Outcome::RolledBack, "old"),
            // Can't be started at all.
            ("#!/no/such/program\n", Outcome::RolledBack, "old"),
            ("#!/bin/sh\nexit 0\n", Outcome::Undecided, "new"),
        ] {
            let (_dir, bundle) = installed_folder("#!/bin/sh\n");
            let pkg = folder_package(script);
            let (sha, size) = hash(pkg.path());
            let restart = install(pkg.path(), &sha, size, &bundle, 1).unwrap();
            let read = || fs::read_to_string(bundle.app.join("data/version")).unwrap();
            assert_eq!(read(), "new");
            // Nothing of the old version is mixed in.
            assert!(!bundle.app.join("lib").exists());
            let mode = fs::metadata(bundle.app.join("stash")).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o755);
            assert!(Bundle::of(&bundle.app.join("stash")).is_some());

            let previous = PathBuf::from(&restart.args[7]);
            assert_eq!(restart.program, previous.join("my-stash").join(HELPER));
            let ended = supervise(gone_pid(), &bundle.app, &bundle.exe, &previous, Duration::from_secs(10)).unwrap();
            assert_eq!(ended, outcome, "{script}");
            assert_eq!(read(), version);
        }
    }

    #[test]
    fn refuses_linux_downloads_that_reach_outside() {
        let (dir, bundle) = installed_folder("#!/bin/sh\n");
        let exe = ("stash/stash", "#!/bin/sh\n", 0o755);
        for pkg in [
            tar_of(&[exe, ("stash/../../escaped", "x", 0o644)], None),
            tar_of(&[exe, ("other/file", "x", 0o644)], None),
            tar_of(&[exe], Some(("stash/link", "/etc/passwd"))),
            tar_of(&[("stash/data/version", "new", 0o644)], None),
        ] {
            let (sha, size) = hash(pkg.path());
            assert!(install(pkg.path(), &sha, size, &bundle, 1).is_err());
            assert_eq!(fs::read_to_string(bundle.app.join("data/version")).unwrap(), "old");
        }
        // Nothing left next to the app either.
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
