//! Running FrameKit with administrator rights.
//!
//! Frame timing (ETW) and the CPU temperature/power sensors (PawnIO) need an elevated
//! process. FrameKit asks once per start through the normal UAC prompt, or, if the user
//! enables it, through a scheduled task created with "highest privileges" so later starts
//! need no prompt. Nothing is ever elevated without the user's consent.

use std::os::windows::process::CommandExt;
use std::process::Command;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNORMAL};

pub const TASK_NAME: &str = "FrameKit (elevated)";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub use crate::util::is_elevated;

/// Starts `file args` through the UAC "runas" verb. With `wait`, waits and returns the exit code.
pub fn runas(file: &str, args: &str, wait: bool, show: bool) -> Result<u32, String> {
    let verb = HSTRING::from("runas");
    let file_w = HSTRING::from(file);
    let args_w = HSTRING::from(args);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file_w.as_ptr()),
        lpParameters: PCWSTR(args_w.as_ptr()),
        nShow: if show { SW_SHOWNORMAL.0 } else { SW_HIDE.0 },
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut info).map_err(|e| {
            if e.code().0 as u32 == 0x800704C7 {
                "The administrator prompt was cancelled.".to_string()
            } else {
                format!("Could not start elevated: {}", e.message())
            }
        })?;
        let mut code = 0u32;
        if !info.hProcess.is_invalid() {
            if wait {
                WaitForSingleObject(info.hProcess, 120_000);
                let _ = GetExitCodeProcess(info.hProcess, &mut code);
            }
            let _ = CloseHandle(info.hProcess);
        }
        Ok(code)
    }
}

/// Relaunches this executable elevated (UAC prompt). The caller should exit on success.
pub fn relaunch_elevated(extra_args: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    // The elevated copy may run as another account: keep this user's data directory.
    let args = format!("{extra_args} --data-dir \"{}\"", crate::util::app_dir().display());
    runas(&exe.to_string_lossy(), &args, false, true).map(|_| ())
}

fn schtasks(args: &[&str]) -> Option<std::process::Output> {
    Command::new("schtasks.exe").args(args).creation_flags(CREATE_NO_WINDOW).output().ok()
}

/// Whether the elevated start task exists.
pub fn task_exists() -> bool {
    schtasks(&["/Query", "/TN", TASK_NAME]).is_some_and(|o| o.status.success())
}

/// Starts FrameKit through the elevated task (no UAC prompt).
pub fn run_task() -> bool {
    schtasks(&["/Run", "/TN", TASK_NAME]).is_some_and(|o| o.status.success())
}

/// Creates the elevated start task for the current user. Needs elevation itself: when not
/// elevated this shows one UAC prompt.
pub fn create_task() -> Result<(), String> {
    if !crate::util::can_elevate_as_self() || crate::util::running_as_other_user() {
        return Err(
            "Your Windows account elevates with another account's credentials, so a no-prompt start is not possible. FrameKit will ask once per start instead."
                .into(),
        );
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let tr = format!("\"{}\" --from-task --data-dir \"{}\"", exe.display(), crate::util::app_dir().display());
    let args = [
        "/Create", "/TN", TASK_NAME, "/TR", &tr, "/SC", "ONCE", "/ST", "00:00", "/RL", "HIGHEST", "/IT", "/F",
    ];
    if is_elevated() {
        let out = schtasks(&args).ok_or("schtasks.exe not found")?;
        if out.status.success() {
            return Ok(());
        }
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let line = args
        .iter()
        .map(|a| {
            if a.contains(' ') || a.contains('"') {
                format!("\"{}\"", a.replace('"', "\\\""))
            } else {
                a.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    match runas("schtasks.exe", &line, true, false)? {
        0 => Ok(()),
        c => Err(format!("schtasks failed ({c})")),
    }
}

pub fn delete_task() -> Result<(), String> {
    let args = ["/Delete", "/TN", TASK_NAME, "/F"];
    if is_elevated() {
        return match schtasks(&args) {
            Some(o) if o.status.success() => Ok(()),
            Some(o) => Err(String::from_utf8_lossy(&o.stderr).trim().to_string()),
            None => Err("schtasks.exe not found".into()),
        };
    }
    let line = format!("/Delete /TN \"{TASK_NAME}\" /F");
    match runas("schtasks.exe", &line, true, false)? {
        0 => Ok(()),
        c => Err(format!("schtasks failed ({c})")),
    }
}
