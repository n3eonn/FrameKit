//! Captures a top-level window (by exact title) to a PNG. Used to document the editor.
//!   cargo run -p framekit-native --example shot -- "FrameKit" out.png

use framekit_native::diag::capture_png;
use framekit_native::targets::IRect;
use windows::core::HSTRING;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SetForegroundWindow};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let title = HSTRING::from(args.first().map(String::as_str).unwrap_or("FrameKit"));
    let out = args.get(1).cloned().unwrap_or_else(|| "shot.png".into());
    unsafe {
        let Ok(h) = FindWindowW(None, &title) else {
            eprintln!("window not found");
            std::process::exit(1);
        };
        let _ = SetForegroundWindow(h);
        std::thread::sleep(std::time::Duration::from_millis(400));
        let mut r = RECT::default();
        let _ = DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32);
        let rect = IRect {
            x: r.left,
            y: r.top,
            w: r.right - r.left,
            h: r.bottom - r.top,
        };
        println!("{rect:?} -> {:?}", capture_png(rect, &out));
    }
}
