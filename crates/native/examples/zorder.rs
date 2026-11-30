//! Watches the windows of a process and the FrameKit overlay: styles, rects, z-order.
//! `cargo run -p framekit-native --example zorder -- javaw.exe [seconds]`

use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::UI::WindowsAndMessaging::*;

fn class_name(h: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let exe = args.get(1).cloned().unwrap_or_else(|| "javaw.exe".into());
    let secs: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(30);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    let mut last = String::new();
    while std::time::Instant::now() < end {
        unsafe extern "system" fn cb(h: HWND, data: LPARAM) -> BOOL {
            unsafe { &mut *(data.0 as *mut Vec<HWND>) }.push(h);
            BOOL(1)
        }
        let mut all: Vec<HWND> = Vec::new();
        unsafe {
            let _ = EnumWindows(Some(cb), LPARAM(&mut all as *mut _ as isize));
        }
        let fg = unsafe { GetForegroundWindow() };
        let mut out = String::new();
        for (z, h) in all.iter().enumerate() {
            let cls = class_name(*h);
            let pid = {
                let mut p = 0u32;
                unsafe { GetWindowThreadProcessId(*h, Some(&mut p)) };
                p
            };
            let name = framekit_native::targets::list_windows(&[])
                .into_iter()
                .find(|w| w.pid == pid)
                .map(|w| w.exe_name)
                .unwrap_or_default();
            let is_overlay = cls == "FrameKitOverlayWindow";
            if !is_overlay && !name.eq_ignore_ascii_case(&exe) {
                continue;
            }
            let (style, ex, visible) = unsafe {
                (
                    GetWindowLongW(*h, GWL_STYLE) as u32,
                    GetWindowLongW(*h, GWL_EXSTYLE) as u32,
                    IsWindowVisible(*h).as_bool(),
                )
            };
            let mut wr = RECT::default();
            unsafe {
                let _ = GetWindowRect(*h, &mut wr);
            }
            let mon = unsafe {
                let m = MonitorFromWindow(*h, MONITOR_DEFAULTTONEAREST);
                let mut mi = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                let _ = GetMonitorInfoW(m, &mut mi);
                mi.rcMonitor
            };
            out += &format!(
                "z={z:<4} hwnd={:<9x} {:<24} vis={} fg={} topmost={} style={style:08x} ex={ex:08x} rect=({},{})-({},{}) mon=({},{})-({},{})\n",
                h.0 as usize,
                if is_overlay { "OVERLAY".to_string() } else { cls },
                visible as u8,
                (fg == *h) as u8,
                (ex & WS_EX_TOPMOST.0 != 0) as u8,
                wr.left,
                wr.top,
                wr.right,
                wr.bottom,
                mon.left,
                mon.top,
                mon.right,
                mon.bottom
            );
        }
        if out != last {
            println!("--- {:?}\n{out}", std::time::SystemTime::now());
            last = out;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}
