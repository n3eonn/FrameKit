//! Starting FrameKit with Windows.
//!
//! Two rules decide the design: logging in never shows a UAC prompt, and logging in never opens
//! the editor window (FrameKit starts in the tray).
//!
//! - The Run value `"<exe>" --tray --autostart` under `HKCU` is the single source of truth for
//!   "starts with Windows"; the toggle reads the registry, so it cannot drift from reality.
//! - FrameKit needs administrator rights for frame timing. A Run entry cannot start elevated
//!   without a prompt, so when the user wants both, a second scheduled task with "highest
//!   privileges" and an at-logon trigger starts it (created once, with one UAC prompt, when the
//!   toggle is turned on). Without that task the login start simply continues without elevation.

use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;

use windows::core::HSTRING;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegGetValueW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
    RRF_RT_REG_SZ,
};

pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const RUN_VALUE: &str = "FrameKit";
pub const TASK_NAME: &str = "FrameKit (autostart)";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The command Windows runs at login.
pub fn run_command(exe: &Path) -> String {
    format!("\"{}\" --tray --autostart", exe.display())
}

/// What a start should do about elevation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartAction {
    /// Run in this process.
    Continue,
    /// Start the "no prompt" elevated task and exit (falls back to a UAC relaunch if it fails).
    RunElevatedTask,
    /// Show the UAC prompt and relaunch elevated.
    RelaunchElevated,
    /// Start the at-logon elevated task and exit.
    RunAutostartTask,
}

/// Decides how to start. `autostart` is true for the login start (`--autostart`).
pub fn start_action(autostart: bool, run_as_admin: bool, elevated: bool, task_exists: bool, autostart_task_exists: bool) -> StartAction {
    if !run_as_admin || elevated {
        return StartAction::Continue;
    }
    if autostart {
        // Never a UAC prompt at login: use the logon task if there is one, else run unelevated.
        return if autostart_task_exists {
            StartAction::RunAutostartTask
        } else {
            StartAction::Continue
        };
    }
    if task_exists {
        StartAction::RunElevatedTask
    } else {
        StartAction::RelaunchElevated
    }
}

fn read_value(key: &str, name: &str) -> Option<String> {
    let (k, n) = (HSTRING::from(key), HSTRING::from(name));
    let mut buf = [0u16; 1024];
    let mut size = std::mem::size_of_val(&buf) as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &k,
            &n,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
    };
    if r != ERROR_SUCCESS {
        return None;
    }
    let len = (size as usize / 2).saturating_sub(1).min(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

fn write_value(key: &str, name: &str, data: Option<&str>) -> Result<(), String> {
    let (k, n) = (HSTRING::from(key), HSTRING::from(name));
    unsafe {
        let mut h = HKEY::default();
        let r = RegCreateKeyExW(HKEY_CURRENT_USER, &k, Some(0), None, REG_OPTION_NON_VOLATILE, KEY_SET_VALUE, None, &mut h, None);
        if r != ERROR_SUCCESS {
            return Err(format!("could not open the registry key ({})", r.0));
        }
        let res = match data {
            Some(d) => {
                let wide: Vec<u16> = d.encode_utf16().chain(std::iter::once(0)).collect();
                let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
                RegSetValueExW(h, &n, Some(0), REG_SZ, Some(bytes))
            }
            None => {
                let r = RegDeleteValueW(h, &n);
                // Removing something that is not there is fine.
                if r.0 == 2 {
                    ERROR_SUCCESS
                } else {
                    r
                }
            }
        };
        let _ = RegCloseKey(h);
        if res == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(format!("could not change the registry ({})", res.0))
        }
    }
}

/// Whether FrameKit starts with Windows (the Run value exists).
pub fn enabled() -> bool {
    read_value(RUN_KEY, RUN_VALUE).is_some()
}

/// Whether the Run value points at this executable (a moved or reinstalled copy needs refreshing).
pub fn points_here() -> bool {
    match (read_value(RUN_KEY, RUN_VALUE), std::env::current_exe()) {
        (Some(v), Ok(exe)) => v == run_command(&exe),
        _ => false,
    }
}

pub fn set_run_value(on: bool) -> Result<(), String> {
    if on {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        write_value(RUN_KEY, RUN_VALUE, Some(&run_command(&exe)))
    } else {
        write_value(RUN_KEY, RUN_VALUE, None)
    }
}

fn schtasks(args: &[&str]) -> Option<std::process::Output> {
    Command::new("schtasks.exe").args(args).creation_flags(CREATE_NO_WINDOW).output().ok()
}

pub fn task_exists() -> bool {
    schtasks(&["/Query", "/TN", TASK_NAME]).is_some_and(|o| o.status.success())
}

/// Starts the at-logon task (elevated, no prompt).
pub fn run_task() -> bool {
    schtasks(&["/Run", "/TN", TASK_NAME]).is_some_and(|o| o.status.success())
}

fn quote(a: &str) -> String {
    if a.contains(' ') || a.contains('"') {
        format!("\"{}\"", a.replace('"', "\\\""))
    } else {
        a.to_string()
    }
}

fn run_schtasks(args: &[&str]) -> Result<(), String> {
    if crate::util::is_elevated() {
        let out = schtasks(args).ok_or("schtasks.exe not found")?;
        return if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        };
    }
    let line = args.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ");
    match crate::elevation::runas("schtasks.exe", &line, true, false)? {
        0 => Ok(()),
        c => Err(format!("schtasks failed ({c})")),
    }
}

/// Creates the at-logon elevated task for the current user (one UAC prompt unless elevated).
pub fn create_task() -> Result<(), String> {
    if !crate::util::can_elevate_as_self() || crate::util::running_as_other_user() {
        return Err("Your Windows account elevates with another account's credentials, so an elevated start at login is not possible.".into());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let tr = format!(
        "\"{}\" --from-task --tray --autostart --data-dir \"{}\"",
        exe.display(),
        crate::util::app_dir().display()
    );
    run_schtasks(&["/Create", "/TN", TASK_NAME, "/TR", &tr, "/SC", "ONLOGON", "/RL", "HIGHEST", "/IT", "/F"])
}

pub fn delete_task() -> Result<(), String> {
    if !task_exists() {
        return Ok(());
    }
    run_schtasks(&["/Delete", "/TN", TASK_NAME, "/F"])
}

/// Turns "start with Windows" on or off. Returns a note when the elevated part could not be set up
/// (the plain start still works).
pub fn set_enabled(on: bool, want_elevated: bool) -> Result<Option<String>, String> {
    if on {
        set_run_value(true)?;
        if want_elevated {
            if let Err(e) = create_task() {
                return Ok(Some(format!("Starts with Windows without administrator rights: {e}")));
            }
        }
        Ok(None)
    } else {
        set_run_value(false)?;
        // Leaving the task would still start FrameKit at login.
        delete_task().map(|_| None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn the_run_command_is_quoted_and_starts_in_the_tray() {
        let c = run_command(&PathBuf::from(r"C:\Program Files\FrameKit\FrameKit.exe"));
        assert_eq!(c, r#""C:\Program Files\FrameKit\FrameKit.exe" --tray --autostart"#);
    }

    #[test]
    fn login_never_prompts_for_administrator_rights() {
        use StartAction::*;
        // (autostart, run_as_admin, elevated, task, autostart_task)
        for task in [false, true] {
            // At login with no logon task: carry on unelevated, never RelaunchElevated.
            assert_eq!(start_action(true, true, false, task, false), Continue);
            assert_ne!(start_action(true, true, false, task, true), RelaunchElevated);
        }
        assert_eq!(start_action(true, true, false, false, true), RunAutostartTask);
        // Normal starts keep today's behavior.
        assert_eq!(start_action(false, true, false, true, false), RunElevatedTask);
        assert_eq!(start_action(false, true, false, false, false), RelaunchElevated);
        assert_eq!(
            start_action(false, true, false, false, true),
            RelaunchElevated,
            "the logon task is not for manual starts"
        );
        // Already elevated, or not asked to: nothing to do.
        for autostart in [false, true] {
            assert_eq!(start_action(autostart, true, true, true, true), Continue);
            assert_eq!(start_action(autostart, false, false, true, true), Continue);
        }
    }

    #[test]
    fn run_values_round_trip_in_a_throwaway_key() {
        // Never the real Run key: a throwaway key under HKCU\Software\FrameKitTest.
        let key = r"Software\FrameKitTest\Run";
        assert_eq!(read_value(key, "x"), None);
        write_value(key, "x", Some(r#""C:\a b\f.exe" --tray"#)).unwrap();
        assert_eq!(read_value(key, "x").as_deref(), Some(r#""C:\a b\f.exe" --tray"#));
        write_value(key, "x", None).unwrap();
        assert_eq!(read_value(key, "x"), None);
        write_value(key, "x", None).unwrap();
        unsafe {
            let _ = windows::Win32::System::Registry::RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(r"Software\FrameKitTest"));
        }
    }
}
