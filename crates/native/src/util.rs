//! Small helpers shared by the native modules: wide strings, the QPC clock, elevation.

use std::sync::OnceLock;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// NUL-terminated UTF-16 buffer.
pub struct Wide(pub Vec<u16>);

impl Wide {
    pub fn new(s: &str) -> Self {
        Self(s.encode_utf16().chain(std::iter::once(0)).collect())
    }

    pub fn pcwstr(&self) -> PCWSTR {
        PCWSTR(self.0.as_ptr())
    }
}

pub fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

struct Clock {
    freq: f64,
    epoch: i64,
}

fn clock() -> &'static Clock {
    static C: OnceLock<Clock> = OnceLock::new();
    C.get_or_init(|| {
        let mut f = 0i64;
        let mut t = 0i64;
        unsafe {
            let _ = QueryPerformanceFrequency(&mut f);
            let _ = QueryPerformanceCounter(&mut t);
        }
        Clock {
            freq: f.max(1) as f64,
            epoch: t,
        }
    })
}

/// Seconds since process start on the QPC clock. ETW timestamps use the same clock.
pub fn now() -> f64 {
    let mut t = 0i64;
    unsafe {
        let _ = QueryPerformanceCounter(&mut t);
    }
    qpc_to_secs(t)
}

pub fn qpc_to_secs(qpc: i64) -> f64 {
    let c = clock();
    (qpc - c.epoch) as f64 / c.freq
}

/// Owned Win32 handle closed on drop.
pub struct OwnedHandle(pub HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0 .0.is_null() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

/// True if this process runs elevated (administrator).
pub fn is_elevated() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let token = OwnedHandle(token);
        let mut elev = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        let ok = GetTokenInformation(
            token.0,
            TokenElevation,
            Some(&mut elev as *mut _ as *mut _),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
        .is_ok();
        ok && elev.TokenIsElevated != 0
    }
}

static APP_DIR_OVERRIDE: OnceLock<std::path::PathBuf> = OnceLock::new();

/// Uses `dir` as the data directory for this process. An elevated FrameKit may run as a
/// different Windows account (standard users elevate with an administrator's credentials),
/// so the launching user's directory is passed along explicitly with `--data-dir`.
pub fn set_app_dir(dir: std::path::PathBuf) {
    let _ = APP_DIR_OVERRIDE.set(dir);
}

/// `%APPDATA%\FrameKit` of the user who started FrameKit (see [`set_app_dir`]).
pub fn app_dir() -> std::path::PathBuf {
    if let Some(d) = APP_DIR_OVERRIDE.get() {
        return d.clone();
    }
    if let Some(d) = std::env::var_os("FRAMEKIT_DATA_DIR") {
        return std::path::PathBuf::from(d);
    }
    let base = std::env::var_os("APPDATA").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let dir = base.join("FrameKit");
    // One-time migration from the app's earlier name.
    static MIGRATE: std::sync::Once = std::sync::Once::new();
    MIGRATE.call_once(|| {
        let old = base.join("Overframe");
        if !dir.exists() && old.is_dir() {
            let _ = std::fs::rename(&old, &dir);
        }
        let old_log = dir.join("overframe.log");
        if old_log.exists() {
            let _ = std::fs::rename(&old_log, dir.join("framekit.log"));
        }
    });
    dir
}

/// Lower-case hex SHA-256 of `data` (Windows CNG).
pub fn sha256_hex(data: &[u8]) -> Option<String> {
    use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
    let mut out = [0u8; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) }.ok().ok()?;
    Some(out.iter().map(|b| format!("{b:02x}")).collect())
}

/// Appends a line to `%APPDATA%\FrameKit\framekit.log` (kept small).
pub fn log(msg: impl AsRef<str>) {
    use std::io::Write;
    let path = app_dir().join("framekit.log");
    let _ = std::fs::create_dir_all(app_dir());
    if std::fs::metadata(&path).map(|m| m.len() > 1_000_000).unwrap_or(false) {
        // Keep the previous log: it holds the per-start hardware diagnostics a bug report needs.
        let _ = std::fs::rename(&path, path.with_extension("log.old"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(f, "[{t}] {}", msg.as_ref());
    }
}

/// True if this account is an administrator whose token UAC filters, i.e. it can elevate
/// as itself. False for standard accounts, which elevate with another account.
pub fn can_elevate_as_self() -> bool {
    use windows::Win32::Security::{TokenElevationType, TokenElevationTypeFull, TokenElevationTypeLimited, TOKEN_ELEVATION_TYPE};
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let token = OwnedHandle(token);
        let mut ty = TOKEN_ELEVATION_TYPE::default();
        let mut len = 0u32;
        let ok = GetTokenInformation(
            token.0,
            TokenElevationType,
            Some(&mut ty as *mut _ as *mut _),
            std::mem::size_of::<TOKEN_ELEVATION_TYPE>() as u32,
            &mut len,
        )
        .is_ok();
        // Full: already elevated as itself (UAC elevation of an admin account). Limited: admin, filtered.
        ok && (ty == TokenElevationTypeLimited || ty == TokenElevationTypeFull)
    }
}

/// True when this process runs as a different account than the user who launched FrameKit
/// (elevated with another account's credentials).
pub fn running_as_other_user() -> bool {
    let (Some(over), Some(own)) = (APP_DIR_OVERRIDE.get(), std::env::var_os("APPDATA")) else {
        return false;
    };
    !over.to_string_lossy().to_lowercase().starts_with(&own.to_string_lossy().to_lowercase())
}

/// Local time as `2026-12-11_14-03-22`, for file names.
pub fn local_stamp() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:04}-{:02}-{:02}_{:02}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

/// Runs the calling background thread below normal priority so sensor sampling and overlay
/// bookkeeping never compete with the game for a core.
pub fn lower_thread_priority() {
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

/// Asks Windows to move this process's idle pages out of its working set. Used while the editor
/// window is hidden in the tray; pages that are needed again are simply faulted back in.
pub fn trim_working_set() {
    use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}
