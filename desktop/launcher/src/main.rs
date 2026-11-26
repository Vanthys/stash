//! `stash.exe` at the top of the portable Windows build: starts the version
//! `current` names, or the previous one if that never started (see
//! `stash_update`), passing its arguments on. Updates replace versions and
//! switch `current`, never this exe, so shortcuts and pins to it keep
//! working.

#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    match launch() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            show_error(&e);
            ExitCode::FAILURE
        }
    }
}

fn launch() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let root = exe.parent().ok_or("the launcher has no folder")?;
    let version = stash_update::version_to_start(root)
        .ok_or_else(|| format!("No Stash version found in {}. Download Stash again.", root.display()))?;
    Command::new(version.join(stash_update::EXE))
        .args(std::env::args_os().skip(1))
        .current_dir(&version)
        .spawn()
        .map_err(|e| format!("Couldn't start Stash: {e}"))?;
    Ok(())
}

#[cfg(windows)]
fn show_error(message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (text, title) = (wide(message), wide("Stash"));
    // SAFETY: both strings are NUL-terminated and outlive the call.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        )
    };
}

#[cfg(not(windows))]
fn show_error(message: &str) {
    eprintln!("stash-launcher: {message}");
}
