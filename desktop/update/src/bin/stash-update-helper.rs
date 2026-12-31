//! `stash-update-helper`, next to the exe on macOS and Linux: restarts
//! the app into an update and rolls the update back if it crashes on start.
//! The app starts it from the old bundle (see `stash_update::bundle`):
//!
//!   stash-update-helper --wait <pid> --app <bundle> --exe <path in it> --previous <folder>

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn main() -> std::process::ExitCode {
    use std::path::PathBuf;
    use std::time::Duration;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let (Some(pid), Some(app), Some(exe), Some(previous)) = (
        get("--wait").and_then(|p| p.parse().ok()),
        get("--app"),
        get("--exe"),
        get("--previous"),
    ) else {
        eprintln!("usage: stash-update-helper --wait <pid> --app <bundle> --exe <name> --previous <folder>");
        return std::process::ExitCode::FAILURE;
    };
    let wait = Duration::from_secs(120);
    match stash_update::bundle::supervise(pid, &PathBuf::from(app), &exe, &PathBuf::from(previous), wait) {
        Ok(_) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("stash-update-helper: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn main() {
    eprintln!("stash-update-helper is for the macOS and Linux builds");
}
