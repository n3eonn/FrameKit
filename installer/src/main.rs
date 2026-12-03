//! FrameKit-Setup.exe: installs FrameKit for the current user.
//!
//! * Copies the embedded FrameKit.exe to `%LOCALAPPDATA%\Programs\FrameKit` (no
//!   administrator rights needed; FrameKit's in-app updates can replace it later).
//! * Creates a Start Menu shortcut and, if chosen, a desktop shortcut.
//! * Registers FrameKit under Settings → Apps; uninstalling runs `FrameKit.exe --uninstall`.
//!
//! `FrameKit-Setup.exe /S` installs silently (no dialogs, with a desktop shortcut unless
//! `--no-desktop`); `--dir <folder>` installs elsewhere.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};

use windows::core::{w, Interface, HSTRING, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD, REG_SZ};
use windows::Win32::UI::Controls::{
    TaskDialogIndirect, TASKDIALOGCONFIG, TASKDIALOG_BUTTON, TDCBF_CANCEL_BUTTON, TDCBF_CLOSE_BUTTON, TDF_ALLOW_DIALOG_CANCELLATION, TDF_SIZE_TO_CONTENT,
    TDF_USE_COMMAND_LINKS, TDF_VERIFICATION_FLAG_CHECKED, TD_ERROR_ICON,
};
use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Programs, IShellLinkW, SHGetKnownFolderPath, ShellExecuteW, ShellLink, KF_FLAG_DEFAULT};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

const PAYLOAD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.exe"));
const VERSION: &str = env!("CARGO_PKG_VERSION");
const TITLE: &str = "FrameKit Setup";
/// Shared with FrameKit's `--uninstall` (app/src/uninstall.rs).
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\FrameKit";
const LINK_NAME: &str = "FrameKit.lnk";
const EXE_NAME: &str = "FrameKit.exe";

const ID_INSTALL: i32 = 100;
const ID_START: i32 = 101;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let silent = args.iter().any(|a| a.eq_ignore_ascii_case("/S") || a == "--silent");
    let dir = args
        .iter()
        .position(|a| a == "--dir")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from)
        .unwrap_or_else(default_dir);
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    if PAYLOAD.is_empty() {
        fail(silent, "This setup was built without FrameKit.exe (FRAMEKIT_SETUP_PAYLOAD was not set).");
    }
    let exe = dir.join(EXE_NAME);
    let upgrading = exe.exists();
    let desktop = if silent {
        !args.iter().any(|a| a == "--no-desktop")
    } else {
        let heading = if upgrading {
            format!("Update FrameKit to {VERSION}")
        } else {
            format!("Install FrameKit {VERSION}")
        };
        let text = format!(
            "FrameKit is a real-time performance overlay for games.\n\nInstall folder: {}\nNo administrator rights are needed for the installation.",
            dir.display()
        );
        let had_desktop_link = known_folder(&FOLDERID_Desktop).is_some_and(|d| d.join(LINK_NAME).exists());
        let (button, checked) = task_dialog(
            &heading,
            &text,
            &[(ID_INSTALL, if upgrading { "Update" } else { "Install" })],
            TDCBF_CANCEL_BUTTON.0,
            Some(("Create a desktop shortcut", !upgrading || had_desktop_link)),
            false,
        );
        if button != ID_INSTALL {
            return;
        }
        checked
    };
    match install(&dir, desktop) {
        Ok(was_running) => {
            if silent {
                return;
            }
            let text = if was_running {
                "FrameKit is still running in the background with the previous version. Quit it from its tray icon and start it again to use the new version."
            } else {
                "Start FrameKit from the Start Menu or the desktop shortcut. It asks for administrator rights at start: they are needed for FPS, frametimes and CPU temperature."
            };
            let (button, _) = task_dialog(
                &format!("FrameKit {VERSION} is installed"),
                text,
                if was_running { &[] } else { &[(ID_START, "Start FrameKit")] },
                TDCBF_CLOSE_BUTTON.0,
                None,
                false,
            );
            if button == ID_START {
                let exe = HSTRING::from(exe.as_os_str());
                unsafe {
                    ShellExecuteW(None, w!("open"), &exe, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
                }
            }
        }
        Err(e) => fail(silent, &format!("FrameKit could not be installed:\n\n{e}")),
    }
}

fn fail(silent: bool, text: &str) -> ! {
    if !silent {
        task_dialog("Setup failed", text, &[], TDCBF_CLOSE_BUTTON.0, None, true);
    } else {
        eprintln!("{text}");
    }
    std::process::exit(1);
}

fn default_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("Programs").join("FrameKit")
}

/// Installs into `dir`. Returns whether a running FrameKit had to be moved aside.
fn install(dir: &Path, desktop: bool) -> Result<bool, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let exe = dir.join(EXE_NAME);
    let new = dir.join(format!("{EXE_NAME}.new"));
    let old = dir.join(format!("{EXE_NAME}.old"));
    std::fs::write(&new, PAYLOAD).map_err(|e| format!("{}: {e}", new.display()))?;
    let mut was_running = false;
    if exe.exists() && std::fs::remove_file(&exe).is_err() {
        // A running exe cannot be deleted but can be renamed; FrameKit removes the
        // `.old` file at its next start.
        let _ = std::fs::remove_file(&old);
        std::fs::rename(&exe, &old).map_err(|e| {
            let _ = std::fs::remove_file(&new);
            format!("{} is in use and could not be replaced: {e}", exe.display())
        })?;
        was_running = true;
    }
    std::fs::rename(&new, &exe).map_err(|e| format!("{}: {e}", exe.display()))?;

    if let Some(programs) = known_folder(&FOLDERID_Programs) {
        create_link(&programs.join(LINK_NAME), &exe, dir)?;
    }
    if let Some(d) = known_folder(&FOLDERID_Desktop) {
        let link = d.join(LINK_NAME);
        if desktop {
            create_link(&link, &exe, dir)?;
        } else if link.exists() {
            let _ = std::fs::remove_file(link);
        }
    }
    register(dir, &exe)?;
    Ok(was_running)
}

fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

fn create_link(link: &Path, target: &Path, workdir: &Path) -> Result<(), String> {
    let r: windows::core::Result<()> = unsafe {
        (|| {
            let sl: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            sl.SetPath(&HSTRING::from(target.as_os_str()))?;
            sl.SetWorkingDirectory(&HSTRING::from(workdir.as_os_str()))?;
            sl.SetIconLocation(&HSTRING::from(target.as_os_str()), 0)?;
            sl.SetDescription(w!("FrameKit performance overlay"))?;
            sl.cast::<IPersistFile>()?.Save(&HSTRING::from(link.as_os_str()), true)
        })()
    };
    r.map_err(|e| format!("Shortcut {}: {}", link.display(), e.message()))
}

/// The entry under Settings → Apps → Installed apps.
fn register(dir: &Path, exe: &Path) -> Result<(), String> {
    let key = HSTRING::from(UNINSTALL_KEY);
    let exe_s = exe.display().to_string();
    let size_kb = (PAYLOAD.len() / 1024) as u32;
    let strings = [
        ("DisplayName", "FrameKit".to_string()),
        ("DisplayVersion", VERSION.to_string()),
        ("Publisher", "N3EONN".to_string()),
        ("DisplayIcon", format!("{exe_s},0")),
        ("InstallLocation", dir.display().to_string()),
        ("UninstallString", format!("\"{exe_s}\" --uninstall")),
        ("QuietUninstallString", format!("\"{exe_s}\" --uninstall --silent")),
        ("URLInfoAbout", "https://github.com/n3eonn/FrameKit".to_string()),
        ("HelpLink", "https://github.com/n3eonn/FrameKit/issues".to_string()),
    ];
    for (name, value) in strings {
        let data: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
        let e = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &key,
                &HSTRING::from(name),
                REG_SZ.0,
                Some(data.as_ptr() as *const _),
                (data.len() * 2) as u32,
            )
        };
        if e.is_err() {
            return Err(format!("Registering FrameKit in Apps failed ({})", e.0));
        }
    }
    for (name, value) in [("NoModify", 1u32), ("NoRepair", 1), ("EstimatedSize", size_kb)] {
        unsafe {
            let _ = RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &key,
                &HSTRING::from(name),
                REG_DWORD.0,
                Some(&value as *const u32 as *const _),
                4,
            );
        }
    }
    Ok(())
}

/// Shows a task dialog. Returns the clicked button id and the checkbox state.
fn task_dialog(heading: &str, text: &str, buttons: &[(i32, &str)], common: i32, checkbox: Option<(&str, bool)>, error: bool) -> (i32, bool) {
    let title = HSTRING::from(TITLE);
    let heading = HSTRING::from(heading);
    let text = HSTRING::from(text);
    let labels: Vec<HSTRING> = buttons.iter().map(|(_, l)| HSTRING::from(*l)).collect();
    let tbuttons: Vec<TASKDIALOG_BUTTON> = buttons
        .iter()
        .zip(&labels)
        .map(|((id, _), l)| TASKDIALOG_BUTTON {
            nButtonID: *id,
            pszButtonText: PCWSTR(l.as_ptr()),
        })
        .collect();
    let verify = checkbox.map(|(t, _)| HSTRING::from(t));
    let mut flags = TDF_ALLOW_DIALOG_CANCELLATION | TDF_SIZE_TO_CONTENT;
    if !tbuttons.is_empty() {
        flags |= TDF_USE_COMMAND_LINKS;
    }
    if checkbox.is_some_and(|(_, on)| on) {
        flags |= TDF_VERIFICATION_FLAG_CHECKED;
    }
    let mut cfg = TASKDIALOGCONFIG {
        cbSize: std::mem::size_of::<TASKDIALOGCONFIG>() as u32,
        hwndParent: HWND::default(),
        hInstance: unsafe { GetModuleHandleW(None) }.map(|h| h.into()).unwrap_or_default(),
        dwFlags: flags,
        dwCommonButtons: windows::Win32::UI::Controls::TASKDIALOG_COMMON_BUTTON_FLAGS(common),
        pszWindowTitle: PCWSTR(title.as_ptr()),
        pszMainInstruction: PCWSTR(heading.as_ptr()),
        pszContent: PCWSTR(text.as_ptr()),
        cButtons: tbuttons.len() as u32,
        pButtons: if tbuttons.is_empty() { std::ptr::null() } else { tbuttons.as_ptr() },
        nDefaultButton: buttons.first().map(|b| b.0).unwrap_or(0),
        pszVerificationText: verify.as_ref().map(|v| PCWSTR(v.as_ptr())).unwrap_or(PCWSTR::null()),
        ..Default::default()
    };
    // Main icon: the app icon (resource 1), or the error icon.
    cfg.Anonymous1.pszMainIcon = if error {
        TD_ERROR_ICON
    } else {
        PCWSTR(std::ptr::without_provenance(1)) /* MAKEINTRESOURCE(1) */
    };
    let mut button = 0i32;
    let mut checked = windows::core::BOOL(0);
    let ok = unsafe { TaskDialogIndirect(&cfg, Some(&mut button), None, Some(&mut checked)) };
    if ok.is_err() {
        return (0, false);
    }
    (button, checked.as_bool())
}
