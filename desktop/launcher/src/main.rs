//! `stash.exe` at the top of the portable Windows build: starts the version
//! `current` names, or the previous one if that never started (see
//! `stash_update`), passing its arguments on. Updates replace versions and
//! switch `current`, never this exe, so shortcuts and pins to it keep
//! working.

#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process::ExitCode;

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
    start(&version.join(stash_update::EXE), &version, std::env::args_os().skip(1))
        .map_err(|e| format!("Couldn't start Stash: {e}"))
}

/// Starts the app as Explorer would: no inherited handles and no standard
/// handles, but the window state the launcher was started with. Rust's
/// `Command` passes a `NUL` stdin and inherits handles, and video played
/// through libmpv stayed black in an app started that way.
#[cfg(windows)]
fn start(
    exe: &std::path::Path,
    dir: &std::path::Path,
    args: impl Iterator<Item = std::ffi::OsString>,
) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        CreateProcessW, GetStartupInfoW, PROCESS_INFORMATION, STARTF_USESHOWWINDOW, STARTUPINFOW,
    };

    let wide = |s: &std::ffi::OsStr| s.encode_wide().chain([0]).collect::<Vec<u16>>();
    let mut line = quote(&exe.as_os_str().encode_wide().collect::<Vec<_>>());
    for arg in args {
        line.push(u16::from(b' '));
        line.extend(quote(&arg.encode_wide().collect::<Vec<_>>()));
    }
    line.push(0);
    let (exe, dir) = (wide(exe.as_os_str()), wide(dir.as_os_str()));

    // SAFETY: the structs are plain data, zeroed as the API expects; every
    // string is NUL-terminated and outlives the call; the handles returned
    // are closed once.
    unsafe {
        let mut own: STARTUPINFOW = std::mem::zeroed();
        GetStartupInfoW(&mut own);
        let mut si: STARTUPINFOW = std::mem::zeroed();
        si.cb = size_of::<STARTUPINFOW>() as u32;
        if own.dwFlags & STARTF_USESHOWWINDOW != 0 {
            si.dwFlags = STARTF_USESHOWWINDOW;
            si.wShowWindow = own.wShowWindow;
        }
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let ok = CreateProcessW(
            exe.as_ptr(),
            line.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            0,
            std::ptr::null(),
            dir.as_ptr(),
            &si,
            &mut pi,
        );
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    }
    Ok(())
}

#[cfg(not(windows))]
fn start(
    exe: &std::path::Path,
    dir: &std::path::Path,
    args: impl Iterator<Item = std::ffi::OsString>,
) -> std::io::Result<()> {
    std::process::Command::new(exe)
        .args(args)
        .current_dir(dir)
        .spawn()
        .map(|_| ())
}

/// One argument for a Windows command line, quoted so `CommandLineToArgvW`
/// reads it back unchanged.
#[cfg_attr(not(windows), allow(dead_code))]
fn quote(arg: &[u16]) -> Vec<u16> {
    let (space, tab, quote_mark, backslash) = (u16::from(b' '), u16::from(b'\t'), u16::from(b'"'), u16::from(b'\\'));
    if !arg.is_empty() && !arg.iter().any(|&c| c == space || c == tab || c == quote_mark) {
        return arg.to_vec();
    }
    let mut out = vec![quote_mark];
    let mut backslashes = 0;
    for &c in arg {
        if c == backslash {
            backslashes += 1;
            continue;
        }
        let escaped = if c == quote_mark {
            backslashes * 2 + 1
        } else {
            backslashes
        };
        out.extend(std::iter::repeat_n(backslash, escaped));
        out.push(c);
        backslashes = 0;
    }
    // Doubled, so the closing quote isn't escaped.
    out.extend(std::iter::repeat_n(backslash, backslashes * 2));
    out.push(quote_mark);
    out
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

#[cfg(test)]
mod tests {
    use super::quote;

    fn quoted(arg: &str) -> String {
        String::from_utf16(&quote(&arg.encode_utf16().collect::<Vec<_>>())).unwrap()
    }

    #[test]
    fn quotes_only_what_needs_it() {
        assert_eq!(quoted("--after-update"), "--after-update");
        assert_eq!(quoted(r"C:\Stash\app-12\stash.exe"), r"C:\Stash\app-12\stash.exe");
        assert_eq!(quoted(r"C:\Program Files\Stash"), r#""C:\Program Files\Stash""#);
        assert_eq!(quoted(""), r#""""#);
        assert_eq!(quoted(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(quoted(r"ends in \ "), r#""ends in \ ""#);
        assert_eq!(quoted(r"dir with space\"), r#""dir with space\\""#);
    }
}
