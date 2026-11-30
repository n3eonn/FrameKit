//! Diagnostics used by the probe and the documentation: screen capture to PNG and a
//! click-through check.

use windows::core::GUID;
use windows::Win32::Foundation::{GENERIC_WRITE, POINT};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, WindowFromPoint};

use crate::targets::IRect;
use crate::util::{from_wide, Wide};

/// Class name of the window that receives mouse input at a screen point.
pub fn window_class_at(x: i32, y: i32) -> String {
    unsafe {
        let h = WindowFromPoint(POINT { x, y });
        let mut buf = [0u16; 256];
        let n = GetClassNameW(h, &mut buf);
        from_wide(&buf[..n.max(0) as usize])
    }
}

/// Captures a screen region (including layered/composited windows) into a PNG file.
pub fn capture_png(r: IRect, path: &str) -> windows::core::Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, r.w, r.h);
        let old = SelectObject(mem, bmp.into());
        BitBlt(mem, 0, 0, r.w, r.h, Some(screen), r.x, r.y, SRCCOPY | CAPTUREBLT)?;
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: r.w,
                biHeight: -r.h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut px = vec![0u8; (r.w * r.h * 4) as usize];
        GetDIBits(mem, bmp, 0, r.h as u32, Some(px.as_mut_ptr() as *mut _), &mut bmi, DIB_RGB_COLORS);
        SelectObject(mem, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        write_png(&mut px, r.w, r.h, path)
    }
}

fn write_png(px: &mut [u8], w: i32, h: i32, path: &str) -> windows::core::Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        for c in px.chunks_mut(4) {
            c[3] = 255;
        }
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = wic.CreateStream()?;
        let p = Wide::new(path);
        stream.InitializeFromFilename(p.pcwstr(), GENERIC_WRITE.0)?;
        let enc = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null::<GUID>())?;
        enc.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame: Option<IWICBitmapFrameEncode> = None;
        enc.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.ok_or_else(|| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))?;
        frame.Initialize(None)?;
        frame.SetSize(w as u32, h as u32)?;
        let mut fmt = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut fmt)?;
        frame.WritePixels(h as u32, (w * 4) as u32, px)?;
        frame.Commit()?;
        enc.Commit()?;
    }
    Ok(())
}

/// The visible top-level window of this process with the given title.
pub fn own_window(title: &str) -> Option<isize> {
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible};
    struct Search {
        title: String,
        found: Option<isize>,
    }
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let s = &mut *(l.0 as *mut Search);
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == GetCurrentProcessId() && IsWindowVisible(h).as_bool() {
            let mut buf = [0u16; 256];
            let n = GetWindowTextW(h, &mut buf);
            if from_wide(&buf[..n.max(0) as usize]) == s.title {
                s.found = Some(h.0 as isize);
                return false.into();
            }
        }
        true.into()
    }
    let mut s = Search {
        title: title.into(),
        found: None,
    };
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut s as *mut _ as isize));
    }
    s.found
}

/// Renders a window's own content (also when other windows cover it) into a PNG file,
/// cropped to the visible frame without the invisible resize borders.
pub fn capture_window_png(hwnd: isize, path: &str) -> windows::core::Result<()> {
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
    use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    unsafe {
        let h = HWND(hwnd as *mut _);
        let mut wr = RECT::default();
        GetWindowRect(h, &mut wr)?;
        let mut fr = wr;
        let _ = DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut fr as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32);
        let (w, ht) = (wr.right - wr.left, wr.bottom - wr.top);
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, w, ht);
        let old = SelectObject(mem, bmp.into());
        // PW_RENDERFULLCONTENT (2) includes DirectComposition / DirectX content.
        let ok = PrintWindow(h, mem, PRINT_WINDOW_FLAGS(2)).as_bool();
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -ht,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut px = vec![0u8; (w * ht * 4) as usize];
        GetDIBits(mem, bmp, 0, ht as u32, Some(px.as_mut_ptr() as *mut _), &mut bmi, DIB_RGB_COLORS);
        SelectObject(mem, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        if !ok {
            return Err(windows::core::Error::from_thread());
        }
        let (cx, cy) = ((fr.left - wr.left).clamp(0, w - 1), (fr.top - wr.top).clamp(0, ht - 1));
        let (cw, ch) = ((fr.right - fr.left).clamp(1, w - cx), (fr.bottom - fr.top).clamp(1, ht - cy));
        let mut out = Vec::with_capacity((cw * ch * 4) as usize);
        for y in cy..cy + ch {
            let row = ((y * w + cx) * 4) as usize;
            out.extend_from_slice(&px[row..row + (cw * 4) as usize]);
        }
        write_png(&mut out, cw, ch, path)
    }
}
