//! Window and monitor discovery for target selection, game detection and tracking.
//!
//! Everything here is observation from the outside: window enumeration, window rects,
//! executable paths via `PROCESS_QUERY_LIMITED_INFORMATION`, and icons extracted from the
//! executable file. Game processes are never opened for reading or writing.

use std::collections::HashMap;
use std::sync::OnceLock;

use parking_lot::Mutex;
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, DeleteObject, EnumDisplayMonitors, GetDC, GetDIBits, GetMonitorInfoW, MonitorFromWindow, ReleaseDC, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
use windows::Win32::System::Threading::{GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, EnumWindows, GetClientRect, GetForegroundWindow, GetIconInfo, GetWindow, GetWindowLongW, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, GWL_EXSTYLE, GW_OWNER, HICON, ICONINFO, WS_EX_TOOLWINDOW,
};

use crate::util::{from_wide, OwnedHandle, Wide};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct IRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl IRect {
    fn from_rect(r: RECT) -> Self {
        Self {
            x: r.left,
            y: r.top,
            w: r.right - r.left,
            h: r.bottom - r.top,
        }
    }

    pub fn contains_rect(&self, o: &IRect) -> bool {
        o.x >= self.x && o.y >= self.y && o.x + o.w <= self.x + self.w && o.y + o.h <= self.y + self.h
    }
}

#[derive(Clone, Debug)]
pub struct WindowInfo {
    pub hwnd: isize,
    pub pid: u32,
    pub title: String,
    pub exe_path: String,
    pub exe_name: String,
    /// Client area in physical screen pixels.
    pub client: IRect,
    pub monitor: Option<usize>,
    pub fullscreen: bool,
    pub likely_game: bool,
}

#[derive(Clone, Debug)]
pub struct MonitorInfo {
    pub index: usize,
    pub name: String,
    pub rect: IRect,
    pub primary: bool,
}

pub fn hwnd(h: isize) -> HWND {
    HWND(h as *mut _)
}

pub fn exe_path_of(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let h = OwnedHandle(h);
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        QueryFullProcessImageNameW(h.0, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len).ok()?;
        Some(from_wide(&buf[..len as usize]))
    }
}

fn exe_cache() -> &'static Mutex<HashMap<u32, (String, u64)>> {
    static C: OnceLock<Mutex<HashMap<u32, (String, u64)>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Executable path for a pid, cached briefly (pids are reused, so entries expire).
fn cached_exe(pid: u32) -> String {
    let now = (crate::util::now() * 1000.0) as u64;
    let mut c = exe_cache().lock();
    if let Some((p, t)) = c.get(&pid) {
        if now.saturating_sub(*t) < 10_000 {
            return p.clone();
        }
    }
    let p = exe_path_of(pid).unwrap_or_default();
    if c.len() > 512 {
        c.clear();
    }
    c.insert(pid, (p.clone(), now));
    p
}

const GAME_DIRS: &[&str] = &[
    "\\steamapps\\common\\",
    "\\epic games\\",
    "\\gog games\\",
    "\\gog galaxy\\games\\",
    "\\xboxgames\\",
    "\\riot games\\",
    "\\ubisoft game launcher\\games\\",
    "\\ea games\\",
    "\\battle.net\\",
    "\\games\\",
];

const NOT_GAMES: &[&str] = &[
    "explorer.exe",
    "applicationframehost.exe",
    "textinputhost.exe",
    "searchhost.exe",
    "shellexperiencehost.exe",
    "startmenuexperiencehost.exe",
    "steamwebhelper.exe",
    "steam.exe",
    "epicgameslauncher.exe",
    "battle.net.exe",
    "galaxyclient.exe",
    "devenv.exe",
    "code.exe",
    "chrome.exe",
    "chromium.exe",
    "msedge.exe",
    "firefox.exe",
    "zen.exe",
    "brave.exe",
    "opera.exe",
    "vivaldi.exe",
    "arc.exe",
    "thorium.exe",
    "vlc.exe",
    "mpc-hc64.exe",
    "mpv.exe",
    "potplayermini64.exe",
    "slack.exe",
    "ms-teams.exe",
    "zoom.exe",
    "telegram.exe",
    "streamlabs obs.exe",
    "discord.exe",
    "spotify.exe",
    "claude.exe",
    "whatsapp.root.exe",
    "obs64.exe",
    "taskmgr.exe",
    "medal.exe",
    "modrinth app.exe",
    "minecraftlauncher.exe",
];

/// Browser and desktop-app runtimes, recognized by files next to the executable: Gecko
/// browsers (Firefox, Zen, LibreWolf, Floorp, Waterfox…) ship `xul.dll` / `omni.ja`;
/// Electron and CEF apps (Discord, Slack, Teams, launchers…) ship `resources.pak` with
/// `chrome_100_percent.pak`. They present frames and often fill the screen (video), so
/// size and presenting alone would call them games.
fn is_app_runtime(exe_path: &str) -> bool {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();
    let Some(dir) = std::path::Path::new(exe_path).parent().filter(|d| !d.as_os_str().is_empty()) else {
        return false;
    };
    let key = dir.to_string_lossy().to_lowercase();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(v) = cache.lock().ok().and_then(|c| c.get(&key).copied()) {
        return v;
    }
    let has = |f: &str| dir.join(f).is_file();
    let v = has("xul.dll") || has("omni.ja") || (has("resources.pak") && has("chrome_100_percent.pak"));
    if let Ok(mut c) = cache.lock() {
        c.insert(key, v);
    }
    v
}

pub fn is_likely_game(exe_path: &str, fullscreen: bool, presenting: bool) -> bool {
    let p = exe_path.to_lowercase();
    let name = p.rsplit('\\').next().unwrap_or(&p);
    if NOT_GAMES.contains(&name) || p.contains("\\windows\\") {
        return false;
    }
    if GAME_DIRS.iter().any(|d| p.contains(d)) {
        return true; // also Electron/CEF-based games from a store library
    }
    fullscreen && presenting && !is_app_runtime(exe_path)
}

pub fn list_monitors() -> Vec<MonitorInfo> {
    unsafe extern "system" fn cb(m: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        let v = unsafe { &mut *(data.0 as *mut Vec<MonitorInfo>) };
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(m, &mut mi as *mut _ as *mut MONITORINFO) }.as_bool() {
            v.push(MonitorInfo {
                index: v.len(),
                name: from_wide(&mi.szDevice).trim_start_matches("\\\\.\\").to_string(),
                rect: IRect::from_rect(mi.monitorInfo.rcMonitor),
                primary: mi.monitorInfo.dwFlags & 1 != 0,
            });
        }
        BOOL(1)
    }
    let mut v: Vec<MonitorInfo> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(cb), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

fn window_text(h: HWND) -> String {
    unsafe {
        let n = GetWindowTextLengthW(h);
        if n <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; n as usize + 1];
        let got = GetWindowTextW(h, &mut buf);
        from_wide(&buf[..got.max(0) as usize])
    }
}

pub fn client_rect(h: HWND) -> Option<IRect> {
    unsafe {
        let mut r = RECT::default();
        GetClientRect(h, &mut r).ok()?;
        let mut p = POINT { x: 0, y: 0 };
        if !ClientToScreen(h, &mut p).as_bool() {
            return None;
        }
        Some(IRect {
            x: p.x,
            y: p.y,
            w: r.right - r.left,
            h: r.bottom - r.top,
        })
    }
}

fn monitor_of(h: HWND, monitors: &[MonitorInfo]) -> Option<usize> {
    unsafe {
        let m = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(m, &mut mi).as_bool() {
            return None;
        }
        let r = IRect::from_rect(mi.rcMonitor);
        monitors.iter().position(|x| x.rect == r)
    }
}

fn is_candidate(h: HWND, own_pid: u32) -> Option<u32> {
    unsafe {
        if !IsWindowVisible(h).as_bool() {
            return None;
        }
        if GetWindow(h, GW_OWNER).map(|o| !o.0.is_null()).unwrap_or(false) {
            return None;
        }
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TOOLWINDOW.0 != 0 {
            return None;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
        if cloaked != 0 {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == 0 || pid == own_pid {
            return None;
        }
        Some(pid)
    }
}

/// Top-level application windows, likely games first. `presenting` holds pids that ETW saw
/// presenting frames recently.
pub fn list_windows(presenting: &[u32]) -> Vec<WindowInfo> {
    unsafe extern "system" fn cb(h: HWND, data: LPARAM) -> BOOL {
        let v = unsafe { &mut *(data.0 as *mut Vec<HWND>) };
        v.push(h);
        BOOL(1)
    }
    let mut hwnds: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut hwnds as *mut _ as isize));
    }
    let own = unsafe { GetCurrentProcessId() };
    let monitors = list_monitors();
    let mut out: Vec<WindowInfo> = hwnds.into_iter().filter_map(|h| describe(h, own, &monitors, presenting)).collect();
    out.sort_by_key(|w| (!w.likely_game, w.title.to_lowercase()));
    out
}

/// Describes one top-level window if it is a selectable application window.
fn describe(h: HWND, own: u32, monitors: &[MonitorInfo], presenting: &[u32]) -> Option<WindowInfo> {
    let pid = is_candidate(h, own)?;
    let title = window_text(h);
    if title.trim().is_empty() {
        return None;
    }
    let client = client_rect(h)?;
    if client.w < 64 || client.h < 64 {
        return None;
    }
    let exe_path = cached_exe(pid);
    let exe_name = exe_path.rsplit('\\').next().unwrap_or("").to_string();
    let monitor = monitor_of(h, monitors);
    let fullscreen = monitor
        .and_then(|m| monitors.get(m))
        .is_some_and(|m| client.contains_rect(&m.rect) || client == m.rect);
    // A window covering most of its monitor (maximized windowed games such as Minecraft).
    let large = monitor
        .and_then(|m| monitors.get(m))
        .is_some_and(|m| (client.w as i64 * client.h as i64) * 4 >= (m.rect.w as i64 * m.rect.h as i64) * 3);
    // An empty presenting list means ETW is unavailable (no admin): then size alone is the hint.
    let is_presenting = presenting.is_empty() || presenting.contains(&pid);
    // Minecraft (javaw.exe) runs from the Java folder, not a game library; a browser tab
    // about Minecraft is not the game.
    let exe_lower = exe_name.to_lowercase();
    let minecraft = title.to_lowercase().contains("minecraft") && (exe_lower.starts_with("java") || exe_lower.starts_with("minecraft.windows"));
    let likely_game = is_likely_game(&exe_path, fullscreen || large, is_presenting) || minecraft;
    Some(WindowInfo {
        hwnd: h.0 as isize,
        pid,
        title,
        exe_path,
        exe_name,
        client,
        monitor,
        fullscreen,
        likely_game,
    })
}

/// Live state of a tracked window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowState {
    pub client: IRect,
    pub minimized: bool,
    pub foreground: bool,
    pub dpi: u32,
    pub pid: u32,
}

pub fn window_state(h: isize) -> Option<WindowState> {
    let w = hwnd(h);
    unsafe {
        if !IsWindow(Some(w)).as_bool() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(w, Some(&mut pid));
        let fg = GetForegroundWindow();
        let mut fg_pid = 0u32;
        if !fg.0.is_null() {
            GetWindowThreadProcessId(fg, Some(&mut fg_pid));
        }
        Some(WindowState {
            client: client_rect(w).unwrap_or_default(),
            minimized: IsIconic(w).as_bool() || !IsWindowVisible(w).as_bool(),
            foreground: fg == w || (fg_pid != 0 && fg_pid == pid),
            dpi: GetDpiForWindow(w),
            pid,
        })
    }
}

/// The largest visible window of a process with the given executable name.
pub fn find_by_exe(exe: &str) -> Option<WindowInfo> {
    list_windows(&[])
        .into_iter()
        .filter(|w| w.exe_name.eq_ignore_ascii_case(exe))
        .max_by_key(|w| w.client.w as i64 * w.client.h as i64)
}

/// The foreground window if it qualifies as a target.
pub fn foreground_window(presenting: &[u32]) -> Option<WindowInfo> {
    let fg = unsafe { GetForegroundWindow() };
    if fg.0.is_null() {
        return None;
    }
    describe(fg, unsafe { GetCurrentProcessId() }, &list_monitors(), presenting)
}

/// Handle of the foreground window (0 if none).
pub fn foreground_hwnd() -> isize {
    unsafe { GetForegroundWindow() }.0 as isize
}

/// 32×32 RGBA icon of an executable, cached per path.
pub type Icon = (u32, u32, Vec<u8>);

pub fn exe_icon(path: &str) -> Option<Icon> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<Icon>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(v) = cache.lock().get(path) {
        return v.clone();
    }
    let icon = unsafe { load_icon(path) };
    cache.lock().insert(path.to_string(), icon.clone());
    icon
}

unsafe fn load_icon(path: &str) -> Option<(u32, u32, Vec<u8>)> {
    if path.is_empty() {
        return None;
    }
    let w = Wide::new(path);
    let mut info = SHFILEINFOW::default();
    let r = unsafe {
        SHGetFileInfoW(
            w.pcwstr(),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        )
    };
    if r == 0 || info.hIcon.is_invalid() {
        return None;
    }
    let out = unsafe { icon_to_rgba(info.hIcon) };
    unsafe {
        let _ = DestroyIcon(info.hIcon);
    }
    out
}

unsafe fn icon_to_rgba(icon: HICON) -> Option<(u32, u32, Vec<u8>)> {
    let mut ii = ICONINFO::default();
    unsafe { GetIconInfo(icon, &mut ii) }.ok()?;
    let cleanup = |ii: &ICONINFO| unsafe {
        if !ii.hbmColor.is_invalid() {
            let _ = DeleteObject(ii.hbmColor.into());
        }
        if !ii.hbmMask.is_invalid() {
            let _ = DeleteObject(ii.hbmMask.into());
        }
    };
    if ii.hbmColor.is_invalid() {
        cleanup(&ii);
        return None;
    }
    let (w, h) = (32i32, 32i32);
    let mut bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut px = vec![0u8; (w * h * 4) as usize];
    let dc = unsafe { GetDC(None) };
    let lines = unsafe { GetDIBits(dc, ii.hbmColor, 0, h as u32, Some(px.as_mut_ptr() as *mut _), &mut bmi, DIB_RGB_COLORS) };
    unsafe {
        ReleaseDC(None, dc);
    }
    cleanup(&ii);
    if lines == 0 {
        return None;
    }
    let has_alpha = px.chunks(4).any(|c| c[3] != 0);
    for c in px.chunks_mut(4) {
        c.swap(0, 2); // BGRA -> RGBA
        if !has_alpha {
            c[3] = 255;
        }
    }
    Some((w as u32, h as u32, px))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_heuristics() {
        assert!(is_likely_game("D:\\SteamLibrary\\steamapps\\common\\Game\\game.exe", false, false));
        assert!(!is_likely_game("C:\\Windows\\explorer.exe", true, true));
        assert!(is_likely_game("C:\\Tools\\demo.exe", true, true));
        assert!(!is_likely_game("C:\\Tools\\demo.exe", true, false));
        assert!(!is_likely_game("C:\\Program Files (x86)\\Steam\\steam.exe", false, false));
        assert!(!is_likely_game("C:\\Program Files\\Zen Browser\\zen.exe", true, true));
        // An unknown Gecko browser and an Electron app are recognized by their files.
        let dir = std::env::temp_dir().join(format!("framekit-heur-{}", std::process::id()));
        for (sub, files) in [
            ("gecko", vec!["xul.dll"]),
            ("electron", vec!["resources.pak", "chrome_100_percent.pak"]),
            ("game", vec!["UnityPlayer.dll"]),
        ] {
            let d = dir.join(sub);
            std::fs::create_dir_all(&d).unwrap();
            for f in files {
                std::fs::write(d.join(f), b"").unwrap();
            }
        }
        let exe = |sub: &str| dir.join(sub).join("app.exe").to_string_lossy().into_owned();
        assert!(!is_likely_game(&exe("gecko"), true, true));
        assert!(!is_likely_game(&exe("electron"), true, true));
        assert!(is_likely_game(&exe("game"), true, true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn enumerates_monitors_and_windows() {
        let m = list_monitors();
        assert!(!m.is_empty());
        assert!(m.iter().any(|x| x.primary));
        // Window listing must not panic even when nothing qualifies.
        let _ = list_windows(&[]);
    }
}
