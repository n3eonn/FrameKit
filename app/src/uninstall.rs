//! `FrameKit.exe --uninstall`: removes an installation made by FrameKit-Setup.exe
//! (Settings → Apps → FrameKit → Uninstall runs it). `--silent` skips the questions and
//! keeps the user's profiles and settings.

use std::path::{Path, PathBuf};

use windows::core::HSTRING;
use windows::Win32::System::Registry::{RegDeleteTreeW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ};
use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Programs, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, IDCANCEL, IDYES, MB_DEFBUTTON2, MB_ICONINFORMATION, MB_ICONQUESTION, MB_ICONWARNING, MB_OK, MB_RETRYCANCEL, MB_YESNO, MESSAGEBOX_STYLE,
};

/// Written by FrameKit-Setup.exe (installer/src/main.rs).
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\FrameKit";
const LINK_NAME: &str = "FrameKit.lnk";

fn message(text: &str, style: MESSAGEBOX_STYLE) -> i32 {
    unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from("Uninstall FrameKit"), style).0 }
}

fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

fn read_value(name: &str) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(UNINSTALL_KEY),
            &HSTRING::from(name),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
    };
    if r.is_err() {
        return None;
    }
    let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

/// Whether `exe` is the installed copy (its folder is the registered install location).
fn is_installed_copy(exe: &Path) -> bool {
    let (Some(loc), Some(dir)) = (read_value("InstallLocation"), exe.parent()) else {
        return false;
    };
    let norm = |p: &Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
    norm(Path::new(&loc)) == norm(dir)
}

/// After an in-app update: keep the version shown under Settings → Apps current.
pub fn record_version(exe: &Path, version: &str) {
    if !is_installed_copy(exe) {
        return;
    }
    let data: Vec<u16> = version.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let _ = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(UNINSTALL_KEY),
            &HSTRING::from("DisplayVersion"),
            REG_SZ.0,
            Some(data.as_ptr() as *const _),
            (data.len() * 2) as u32,
        );
    }
}

pub fn run(args: &[String]) {
    let silent = args.iter().any(|a| a == "--silent" || a.eq_ignore_ascii_case("/S"));
    if !silent
        && message(
            "Remove FrameKit from this PC?\n\nThis removes the program, its shortcuts and its entry under Settings → Apps.",
            MB_YESNO | MB_ICONQUESTION,
        ) != IDYES.0
    {
        return;
    }
    while crate::instance_running() {
        if silent {
            std::process::exit(1);
        }
        if message(
            "FrameKit is still running. Quit it from its tray icon (right-click → Quit), then click Retry.",
            MB_RETRYCANCEL | MB_ICONWARNING,
        ) == IDCANCEL.0
        {
            return;
        }
    }
    let delete_data = !silent
        && message(
            &format!(
                "Also delete your profiles and settings?\n\n{}\n\nChoose No to keep them for a later reinstall.",
                framekit_native::util::app_dir().display()
            ),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
        ) == IDYES.0;

    // The optional "start elevated without a prompt" task (asks for UAC itself).
    if framekit_native::elevation::task_exists() {
        if let Err(e) = framekit_native::elevation::delete_task() {
            framekit_native::util::log(format!("uninstall: could not remove the elevated start task: {e}"));
        }
    }
    // Start with Windows: the Run value (Windows would otherwise try to start a deleted program at
    // every login) and the at-logon task.
    if let Err(e) = framekit_native::autostart::set_run_value(false) {
        framekit_native::util::log(format!("uninstall: could not remove the startup entry: {e}"));
    }
    if let Err(e) = framekit_native::autostart::delete_task() {
        framekit_native::util::log(format!("uninstall: could not remove the at-logon task: {e}"));
    }
    for folder in [&FOLDERID_Programs, &FOLDERID_Desktop] {
        if let Some(d) = known_folder(folder) {
            let _ = std::fs::remove_file(d.join(LINK_NAME));
        }
    }
    let exe = std::env::current_exe().ok();
    let installed = exe.as_deref().is_some_and(is_installed_copy);
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(UNINSTALL_KEY));
    }
    if delete_data {
        let _ = std::fs::remove_dir_all(framekit_native::util::app_dir());
    }
    // The running exe cannot delete itself: a hidden cmd.exe removes it (and the then
    // empty install folder; `rmdir` without /s never deletes other files) a moment later.
    if let Some(exe) = exe.filter(|_| installed) {
        use std::os::windows::process::CommandExt;
        let e = exe.display().to_string();
        let dir = exe.parent().map(|d| d.display().to_string()).unwrap_or_default();
        let script = format!("ping -n 3 127.0.0.1 >nul & del /f /q \"{e}\" \"{e}.old\" \"{e}.new\" & rmdir \"{dir}\"");
        let _ = std::process::Command::new("cmd.exe")
            .arg("/c")
            .raw_arg(script)
            .creation_flags(0x0800_0000)
            .spawn();
    }
    if !silent {
        message("FrameKit was removed from this PC.", MB_OK | MB_ICONINFORMATION);
    }
}
