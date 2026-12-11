//! The in-game overlay: a separate top-level window that is
//! * click-through (`WS_EX_LAYERED | WS_EX_TRANSPARENT`, `HTTRANSPARENT`),
//! * never activated (`WS_EX_NOACTIVATE`, `SW_SHOWNOACTIVATE`), not in Alt-Tab
//!   (`WS_EX_TOOLWINDOW`), topmost,
//! * per-pixel transparent and hardware accelerated: Direct2D draws into a premultiplied
//!   BGRA composition swap chain that DirectComposition attaches to the window
//!   (`WS_EX_NOREDIRECTIONBITMAP`).
//!
//! It sits over the target's client area, follows it, and draws the same display list as
//! the editor. Nothing is injected into the game process.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use framekit_core::display::{self, DisplayList, DrawCmd};
use framekit_core::expr::ExprCache;
use framekit_core::layout::{layout, Rect, Resolver};
use framekit_core::model::ImageFit;
use framekit_core::profile::{Hotkey, VisibilityMode};
use framekit_core::Color;
use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION};
use windows::Win32::Graphics::DirectComposition::{DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual};
use windows::Win32::Graphics::DirectWrite::{IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout};
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_NOREPEAT};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_numerics::Vector2;

use crate::dwrite::{create_format, measure_layout, DwMeasurer, FormatKey, Measured};
use crate::targets::{self, IRect};
use crate::util::{now, Wide};
use crate::Shared;

static HOTKEY_HIT: AtomicBool = AtomicBool::new(false);
static RECORD_HIT: AtomicBool = AtomicBool::new(false);
const HOTKEY_ID: i32 = 0x4F46;
const RECORD_HOTKEY_ID: i32 = 0x4F47;

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_HOTKEY => {
            match wp.0 as i32 {
                HOTKEY_ID => HOTKEY_HIT.store(true, Ordering::SeqCst),
                RECORD_HOTKEY_ID => RECORD_HIT.store(true, Ordering::SeqCst),
                _ => {}
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn create_window() -> windows::core::Result<HWND> {
    unsafe {
        let hinst = GetModuleHandleW(None)?;
        let class = Wide::new("FrameKitOverlayWindow");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: class.pcwstr(),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let title = Wide::new("FrameKit overlay");
        let hwnd = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.pcwstr(),
            title.pcwstr(),
            WS_POPUP,
            0,
            0,
            16,
            16,
            None,
            None,
            Some(hinst.into()),
            None,
        )?;
        // Layered + transparent makes the window invisible to hit testing; alpha 255 keeps
        // the DirectComposition content fully opaque where we draw.
        SetLayeredWindowAttributes(hwnd, windows::Win32::Foundation::COLORREF(0), 255, LWA_ALPHA)?;
        Ok(hwnd)
    }
}

fn color_f(c: Color) -> D2D1_COLOR_F {
    let [r, g, b, a] = c.to_f32();
    D2D1_COLOR_F { r, g, b, a }
}

fn rect_f(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x,
        top: r.y,
        right: r.x + r.w,
        bottom: r.y + r.h,
    }
}

/// Device-dependent drawing resources; recreated together when the device is lost.
struct Device {
    _d3d: ID3D11Device,
    swap: IDXGISwapChain1,
    dc: ID2D1DeviceContext,
    target: Option<ID2D1Bitmap1>,
    _dcomp_target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    dcomp: IDCompositionDevice,
    brush: ID2D1SolidColorBrush,
    size: (u32, u32),
    images: HashMap<String, Option<ID2D1Bitmap1>>,
}

pub struct Renderer {
    hwnd: HWND,
    factory: ID2D1Factory1,
    dwrite: IDWriteFactory,
    wic: Option<IWICImagingFactory>,
    stroke: ID2D1StrokeStyle,
    dev: Option<Device>,
    formats: HashMap<FormatKey, IDWriteTextFormat>,
    layouts: HashMap<(String, FormatKey), (IDWriteTextLayout, Measured)>,
}

impl Renderer {
    pub fn new(hwnd: HWND) -> windows::core::Result<Self> {
        unsafe {
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, Some(&D2D1_FACTORY_OPTIONS::default()))?;
            let base: &ID2D1Factory = &factory;
            let stroke = base.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 10.0,
                    dashStyle: D2D1_DASH_STYLE_SOLID,
                    dashOffset: 0.0,
                },
                None,
            )?;
            let wic = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok();
            Ok(Self {
                hwnd,
                factory: factory.cast()?,
                dwrite: crate::dwrite::factory()?,
                wic,
                stroke: stroke.cast()?,
                dev: None,
                formats: HashMap::new(),
                layouts: HashMap::new(),
            })
        }
    }

    fn create_device(&self, w: u32, h: u32) -> windows::core::Result<Device> {
        unsafe {
            let mut d3d = None;
            let mut r = D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut d3d),
                None,
                None,
            );
            if r.is_err() {
                r = D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_WARP,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut d3d),
                    None,
                    None,
                );
            }
            r?;
            let d3d: ID3D11Device = d3d.ok_or_else(|| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))?;
            let dxgi: IDXGIDevice = d3d.cast()?;
            let dxgi_factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: w.max(1),
                Height: h.max(1),
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: false.into(),
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: 0,
            };
            let swap = dxgi_factory.CreateSwapChainForComposition(&d3d, &desc, None)?;
            let d2d_dev = self.factory.CreateDevice(&dxgi)?;
            let dc = d2d_dev.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            let dcomp: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
            let dcomp_target = dcomp.CreateTargetForHwnd(self.hwnd, true)?;
            let visual = dcomp.CreateVisual()?;
            visual.SetContent(&swap)?;
            dcomp_target.SetRoot(&visual)?;
            dcomp.Commit()?;
            let brush = dc.CreateSolidColorBrush(&color_f(Color::WHITE), None)?;
            let mut dev = Device {
                _d3d: d3d,
                swap,
                dc,
                target: None,
                _dcomp_target: dcomp_target,
                _visual: visual,
                dcomp,
                brush,
                size: (w.max(1), h.max(1)),
                images: HashMap::new(),
            };
            Self::bind_target(&mut dev)?;
            Ok(dev)
        }
    }

    fn bind_target(dev: &mut Device) -> windows::core::Result<()> {
        unsafe {
            let surface: IDXGISurface = dev.swap.GetBuffer(0)?;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                colorContext: std::mem::ManuallyDrop::new(None),
            };
            let bmp = dev.dc.CreateBitmapFromDxgiSurface(&surface, Some(&props))?;
            dev.dc.SetTarget(&bmp);
            dev.dc.SetDpi(96.0, 96.0);
            dev.target = Some(bmp);
        }
        Ok(())
    }

    fn ensure_size(&mut self, w: u32, h: u32) -> windows::core::Result<()> {
        let (w, h) = (w.max(1), h.max(1));
        match &mut self.dev {
            Some(dev) if dev.size == (w, h) => Ok(()),
            Some(dev) => unsafe {
                dev.dc.SetTarget(None);
                dev.target = None;
                dev.swap.ResizeBuffers(2, w, h, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
                dev.size = (w, h);
                Self::bind_target(dev)
            },
            None => {
                self.dev = Some(self.create_device(w, h)?);
                Ok(())
            }
        }
    }

    fn text_layout(&mut self, text: &str, family: &str, size: f32, weight: u16) -> Option<(IDWriteTextLayout, Measured)> {
        let key = FormatKey::new(family, size, weight);
        let ck = (text.to_string(), key.clone());
        if let Some(v) = self.layouts.get(&ck) {
            return Some(v.clone());
        }
        if !self.formats.contains_key(&key) {
            let f = create_format(&self.dwrite, &key).ok()?;
            self.formats.insert(key.clone(), f);
        }
        let w: Vec<u16> = text.encode_utf16().collect();
        let layout = unsafe { self.dwrite.CreateTextLayout(&w, &self.formats[&key], 100_000.0, 10_000.0) }.ok()?;
        let m = measure_layout(&layout);
        if self.layouts.len() > 512 {
            self.layouts.clear();
        }
        self.layouts.insert(ck, (layout.clone(), m));
        Some((layout, m))
    }

    fn image(&mut self, path: &str) -> Option<ID2D1Bitmap1> {
        let dev = self.dev.as_mut()?;
        if let Some(b) = dev.images.get(path) {
            return b.clone();
        }
        let bmp = (|| -> windows::core::Result<ID2D1Bitmap1> {
            let wic = self
                .wic
                .as_ref()
                .ok_or_else(|| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))?;
            unsafe {
                let p = Wide::new(path);
                let dec = wic.CreateDecoderFromFilename(p.pcwstr(), None, windows::Win32::Foundation::GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
                let frame = dec.GetFrame(0)?;
                let conv = wic.CreateFormatConverter()?;
                conv.Initialize(
                    &frame,
                    &GUID_WICPixelFormat32bppPBGRA,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeMedianCut,
                )?;
                dev.dc.CreateBitmapFromWicBitmap(&conv, None)
            }
        })()
        .ok();
        dev.images.insert(path.to_string(), bmp.clone());
        bmp
    }

    fn geometry(&self, pts: &[(f32, f32)], closed: bool, filled: bool) -> Option<ID2D1PathGeometry> {
        if pts.len() < 2 {
            return None;
        }
        unsafe {
            let base: &ID2D1Factory = &self.factory;
            let g = base.CreatePathGeometry().ok()?;
            let sink = g.Open().ok()?;
            sink.BeginFigure(
                Vector2 { X: pts[0].0, Y: pts[0].1 },
                if filled { D2D1_FIGURE_BEGIN_FILLED } else { D2D1_FIGURE_BEGIN_HOLLOW },
            );
            let rest: Vec<Vector2> = pts[1..].iter().map(|p| Vector2 { X: p.0, Y: p.1 }).collect();
            sink.AddLines(&rest);
            sink.EndFigure(if closed { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
            sink.Close().ok()?;
            Some(g)
        }
    }

    /// Draws a display list. Returns Ok(false) if the device was lost and recreated.
    pub fn render(&mut self, dl: &DisplayList, w: u32, h: u32) -> windows::core::Result<bool> {
        self.ensure_size(w, h)?;
        // Resolve text layouts and images before borrowing the device context.
        let mut texts: Vec<Option<(IDWriteTextLayout, Measured)>> = Vec::new();
        let mut imgs: Vec<Option<ID2D1Bitmap1>> = Vec::new();
        for c in &dl.cmds {
            match c {
                DrawCmd::Text {
                    text, family, size, weight, ..
                } => texts.push(self.text_layout(text, family, *size, *weight)),
                DrawCmd::Image { path, .. } => imgs.push(self.image(path)),
                _ => {}
            }
        }
        let mut geoms: Vec<Option<ID2D1PathGeometry>> = Vec::new();
        for c in &dl.cmds {
            match c {
                DrawCmd::Polyline { points, closed, .. } => geoms.push(self.geometry(points, *closed, false)),
                DrawCmd::Polygon { points, .. } => geoms.push(self.geometry(points, true, true)),
                _ => {}
            }
        }
        let dev = self.dev.as_ref().expect("device");
        let dc = &dev.dc;
        let brush = &dev.brush;
        let (mut ti, mut ii, mut gi) = (0, 0, 0);
        unsafe {
            let t0 = now();
            dc.BeginDraw();
            dc.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
            for c in &dl.cmds {
                match c {
                    DrawCmd::Rect { rect, radius, fill, stroke } => {
                        let rr = D2D1_ROUNDED_RECT {
                            rect: rect_f(*rect),
                            radiusX: *radius,
                            radiusY: *radius,
                        };
                        if let Some(f) = fill {
                            brush.SetColor(&color_f(*f));
                            dc.FillRoundedRectangle(&rr, brush);
                        }
                        if let Some((sc, sw)) = stroke {
                            // Stroke inside the bounds so borders line up with the editor.
                            let i = sw / 2.0;
                            let inner = D2D1_ROUNDED_RECT {
                                rect: rect_f(Rect::new(rect.x + i, rect.y + i, (rect.w - sw).max(0.0), (rect.h - sw).max(0.0))),
                                radiusX: (radius - i).max(0.0),
                                radiusY: (radius - i).max(0.0),
                            };
                            brush.SetColor(&color_f(*sc));
                            dc.DrawRoundedRectangle(&inner, brush, *sw, None);
                        }
                    }
                    DrawCmd::Text { x, baseline, color, .. } => {
                        if let Some((layout, m)) = &texts[ti] {
                            brush.SetColor(&color_f(*color));
                            dc.DrawTextLayout(
                                Vector2 {
                                    X: *x,
                                    Y: baseline - m.baseline,
                                },
                                layout,
                                brush,
                                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                            );
                        }
                        ti += 1;
                    }
                    DrawCmd::Polyline { color, width, .. } => {
                        if let Some(g) = &geoms[gi] {
                            brush.SetColor(&color_f(*color));
                            dc.DrawGeometry(g, brush, *width, &self.stroke);
                        }
                        gi += 1;
                    }
                    DrawCmd::Polygon { color, .. } => {
                        if let Some(g) = &geoms[gi] {
                            brush.SetColor(&color_f(*color));
                            dc.FillGeometry(g, brush, None);
                        }
                        gi += 1;
                    }
                    DrawCmd::Image { rect, fit, opacity, .. } => {
                        if let Some(b) = &imgs[ii] {
                            let s = b.GetSize();
                            let dest = fit_rect(*rect, s.width, s.height, *fit);
                            dc.PushAxisAlignedClip(&rect_f(*rect), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                            dc.DrawBitmap(b, Some(&rect_f(dest)), *opacity, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
                            dc.PopAxisAlignedClip();
                        }
                        ii += 1;
                    }
                    DrawCmd::PushClip { rect, .. } => dc.PushAxisAlignedClip(&rect_f(*rect), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE),
                    DrawCmd::PopClip => dc.PopAxisAlignedClip(),
                }
            }
            let t1 = now();
            let end = dc.EndDraw(None, None);
            let t2 = now();
            if let Err(e) = end {
                if e.code() == windows::Win32::Foundation::D2DERR_RECREATE_TARGET {
                    self.dev = None;
                    self.layouts.clear();
                    return Ok(false);
                }
                return Err(e);
            }
            let hr = dev.swap.Present(0, DXGI_PRESENT(0));
            let t3 = now();
            if hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET {
                self.dev = None;
                return Ok(false);
            }
            let _ = dev.dcomp.Commit();
            let t4 = now();
            if t4 - t0 > 0.05 {
                crate::util::log(format!(
                    "overlay draw {:.1} ms, EndDraw {:.1} ms, Present {:.1} ms, Commit {:.1} ms",
                    (t1 - t0) * 1e3,
                    (t2 - t1) * 1e3,
                    (t3 - t2) * 1e3,
                    (t4 - t3) * 1e3
                ));
            }
        }
        Ok(true)
    }
}

pub fn fit_rect(r: Rect, iw: f32, ih: f32, fit: ImageFit) -> Rect {
    if iw <= 0.0 || ih <= 0.0 {
        return r;
    }
    match fit {
        ImageFit::Stretch => r,
        ImageFit::Contain | ImageFit::Cover => {
            let s = if fit == ImageFit::Contain {
                (r.w / iw).min(r.h / ih)
            } else {
                (r.w / iw).max(r.h / ih)
            };
            let (w, h) = (iw * s, ih * s);
            Rect::new(r.x + (r.w - w) / 2.0, r.y + (r.h - h) / 2.0, w, h)
        }
    }
}

/// Scales every coordinate of a display list (overlay scale setting).
pub fn scale_list(dl: &mut DisplayList, s: f32) {
    if (s - 1.0).abs() < 1e-4 {
        return;
    }
    let sr = |r: &mut Rect| {
        r.x *= s;
        r.y *= s;
        r.w *= s;
        r.h *= s;
    };
    for c in &mut dl.cmds {
        match c {
            DrawCmd::Rect { rect, radius, stroke, .. } => {
                sr(rect);
                *radius *= s;
                if let Some((_, w)) = stroke {
                    *w *= s;
                }
            }
            DrawCmd::Text { x, baseline, size, .. } => {
                *x *= s;
                *baseline *= s;
                *size *= s;
            }
            DrawCmd::Polyline { points, width, .. } => {
                points.iter_mut().for_each(|p| {
                    p.0 *= s;
                    p.1 *= s;
                });
                *width *= s;
            }
            DrawCmd::Polygon { points, .. } => points.iter_mut().for_each(|p| {
                p.0 *= s;
                p.1 *= s;
            }),
            DrawCmd::Image { rect, .. } | DrawCmd::PushClip { rect, .. } => sr(rect),
            DrawCmd::PopClip => {}
        }
    }
}

enum Target {
    Window(isize),
    Monitor(IRect),
}

struct Tracker {
    current: Option<(isize, String, String)>,
    last_search: f64,
    last_fg: isize,
    /// With a whole-monitor target: the process whose frames are measured (the last
    /// foreground window that presented frames).
    monitor_pid: u32,
}

pub fn spawn(shared: Arc<Shared>) -> JoinHandle<()> {
    std::thread::Builder::new()
        .name("framekit-overlay".into())
        .spawn(move || {
            crate::util::lower_thread_priority();
            if let Err(e) = run(&shared) {
                crate::util::log(format!("overlay thread failed: {e}"));
                let mut st = shared.status.write();
                st.running = false;
                st.error = Some(e.to_string());
            }
        })
        .expect("spawn overlay")
}

fn register_hotkey(hwnd: HWND, id: i32, hk: Option<Hotkey>) -> Option<String> {
    let hk = hk?;
    unsafe {
        let _ = UnregisterHotKey(Some(hwnd), id);
        match RegisterHotKey(Some(hwnd), id, HOT_KEY_MODIFIERS(hk.modifiers) | MOD_NOREPEAT, hk.vk) {
            Ok(()) => None,
            Err(e) => Some(format!("Could not register {}: {} (in use by another application?)", hk.label(), e.message())),
        }
    }
}

fn run(shared: &Shared) -> windows::core::Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let hwnd = create_window()?;
    let mut renderer = Renderer::new(hwnd)?;
    let mut measurer = DwMeasurer::new();
    let mut exprs = ExprCache::default();
    let mut tracker = Tracker {
        current: None,
        last_search: f64::NEG_INFINITY,
        last_fg: 0,
        monitor_pid: 0,
    };
    let mut shown = false;
    let mut hidden_by_hotkey = false;
    let mut hotkey: Option<Hotkey> = None;
    let mut record_hotkey: Option<Option<Hotkey>> = None;
    let mut last_seq = u64::MAX;
    let mut last_rev = u64::MAX;
    let mut last_rect = IRect::default();
    let mut last_render = f64::NEG_INFINITY;
    // The last display list that reached the screen: an identical one is not drawn or presented again.
    let mut last_dl: Option<DisplayList> = None;
    let mut last_topmost = f64::NEG_INFINITY;
    let mut render_times: Vec<f64> = Vec::with_capacity(128);
    let mut frames_count = 0u32;
    let mut stat_t = now();
    shared.status.write().running = true;

    while !shared.stopping() {
        // Pump window messages (hotkey).
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        let cfg = shared.overlay.read().clone();
        if hotkey != Some(cfg.hotkey) {
            let err = register_hotkey(hwnd, HOTKEY_ID, Some(cfg.hotkey));
            shared.status.write().hotkey_error = err;
            hotkey = Some(cfg.hotkey);
        }
        if record_hotkey != Some(cfg.record_hotkey) {
            if cfg.record_hotkey.is_none() {
                unsafe {
                    let _ = UnregisterHotKey(Some(hwnd), RECORD_HOTKEY_ID);
                }
            }
            let err = register_hotkey(hwnd, RECORD_HOTKEY_ID, cfg.record_hotkey);
            shared.status.write().record_hotkey_error = err;
            record_hotkey = Some(cfg.record_hotkey);
        }
        if RECORD_HIT.swap(false, Ordering::SeqCst) {
            shared.record_presses.fetch_add(1, Ordering::Relaxed);
        }
        if HOTKEY_HIT.swap(false, Ordering::SeqCst) {
            hidden_by_hotkey = !hidden_by_hotkey;
            shared.hotkey_presses.fetch_add(1, Ordering::Relaxed);
        }
        let t = now();
        let presenting: Vec<u32> = shared.collector_status.read().presenting.iter().map(|p| p.0).collect();

        let fg = targets::foreground_hwnd();
        let fg_changed = fg != tracker.last_fg;
        tracker.last_fg = fg;

        // Resolve the target.
        let target = match cfg.target.as_ref().and_then(|tm| tm.monitor) {
            Some(m) => {
                tracker.current = None;
                targets::list_monitors().get(m as usize).map(|mi| Target::Monitor(mi.rect))
            }
            None => {
                let valid = tracker.current.as_ref().is_some_and(|(h, exe, _)| {
                    targets::window_state(*h).is_some() && cfg.target.as_ref().is_none_or(|tm| tm.exe.is_empty() || tm.exe.eq_ignore_ascii_case(exe))
                });
                if !valid {
                    tracker.current = None;
                }
                // Auto-detect follows the game in front: switching from one game to another
                // (Fortnite left running, Minecraft in front) retargets; a non-game in front
                // (browser, chat) keeps the current game.
                let auto = cfg.auto_detect && cfg.target.as_ref().is_none_or(|tm| tm.exe.is_empty());
                let other_in_front = auto && tracker.current.as_ref().is_some_and(|(h, _, _)| *h != fg);
                if (tracker.current.is_none() || other_in_front) && (fg_changed || t - tracker.last_search > 1.0) {
                    tracker.last_search = t;
                    let found = match cfg.target.as_ref().filter(|tm| !tm.exe.is_empty()) {
                        Some(tm) => targets::find_by_exe(&tm.exe),
                        None if cfg.auto_detect => targets::foreground_window(&presenting).filter(|w| w.likely_game),
                        None => None,
                    };
                    let current_pid = tracker.current.as_ref().and_then(|(h, _, _)| targets::window_state(*h)).map(|ws| ws.pid);
                    if let Some(w) = found.filter(|w| current_pid != Some(w.pid)) {
                        let verb = if tracker.current.is_some() { "switched to" } else { "acquired" };
                        crate::util::log(format!(
                            "overlay target: {verb} {} ({}) pid={} presenting={} fullscreen={}",
                            w.exe_name,
                            w.title,
                            w.pid,
                            presenting.contains(&w.pid),
                            w.fullscreen
                        ));
                        tracker.current = Some((w.hwnd, w.exe_name, w.title));
                    }
                }
                tracker.current.as_ref().map(|(h, _, _)| Target::Window(*h))
            }
        };

        let mut rect = None;
        let mut visible = cfg.enabled && !hidden_by_hotkey;
        {
            let mut st = shared.status.write();
            st.hidden_by_hotkey = hidden_by_hotkey;
            match &target {
                Some(Target::Window(h)) => match targets::window_state(*h) {
                    Some(ws) => {
                        st.target_hwnd = Some(*h);
                        st.target_pid = ws.pid;
                        st.target_size = (ws.client.w, ws.client.h);
                        st.target_dpi = ws.dpi;
                        if let Some((_, exe, title)) = &tracker.current {
                            st.target_exe.clone_from(exe);
                            st.target_title.clone_from(title);
                        }
                        visible &= !ws.minimized && ws.client.w > 0 && ws.client.h > 0;
                        visible &= cfg.visibility == VisibilityMode::Always || ws.foreground;
                        rect = Some(ws.client);
                    }
                    None => {
                        visible = false;
                    }
                },
                Some(Target::Monitor(r)) => {
                    // A monitor has no frames of its own: measure the game in front.
                    let own = std::process::id();
                    if let Some(pid) = targets::window_state(fg).map(|ws| ws.pid).filter(|p| *p != own && presenting.contains(p)) {
                        tracker.monitor_pid = pid;
                    }
                    st.target_hwnd = None;
                    st.target_pid = tracker.monitor_pid;
                    st.target_exe.clear();
                    st.target_title = "Monitor".into();
                    st.target_size = (r.w, r.h);
                    rect = Some(*r);
                }
                None => {
                    st.target_hwnd = None;
                    st.target_pid = 0;
                    st.target_exe.clear();
                    st.target_title.clear();
                    visible = false;
                }
            }
            st.visible = visible && rect.is_some();
        }

        let Some(r) = rect.filter(|_| visible) else {
            if shown {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
                shown = false;
            }
            // Hidden: no rendering, just keep tracking at a low rate.
            last_dl = None;
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };

        if r != last_rect || !shown {
            unsafe {
                let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), r.x, r.y, r.w, r.h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            }
            last_topmost = t;
        } else if fg_changed || t - last_topmost > 2.0 {
            // Games that make their own window topmost (GLFW/SDL fullscreen) rise above the
            // overlay when activated; put the overlay back on top of the topmost band.
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER,
                );
            }
            last_topmost = t;
        }
        if !shown {
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
            shown = true;
        }

        let hz = cfg.hz.clamp(1, 144) as f64;
        let frame_dt = 1.0 / hz;
        let seq = shared.telemetry.read().seq;
        let dirty = seq != last_seq || cfg.revision != last_rev || r != last_rect;
        if dirty && t - last_render >= frame_dt * 0.98 {
            let started = now();
            // The first frame after (re)creating the device includes D3D/DComp setup; keep it out of the per-frame stats.
            let fresh_device = renderer.dev.is_none();
            let scale = framekit_core::profile::overlay_scale(cfg.scale, r.h as f32, cfg.document.height);
            let mut dl = {
                let tel = shared.telemetry.read();
                let lay = layout(&cfg.document, r.w as f32 / scale, r.h as f32 / scale, &*tel, &mut exprs, &mut measurer);
                display::build(
                    &cfg.document,
                    &lay,
                    Resolver {
                        metrics: &*tel,
                        exprs: &mut exprs,
                    },
                )
            };
            scale_list(&mut dl, scale);
            if let Some(elapsed) = shared.recording.lock().as_ref().map(|r| r.elapsed()) {
                let dpi = shared.status.read().target_dpi.max(96) as f32 / 96.0;
                dl.cmds.extend(framekit_core::capture::rec_badge(r.w as f32, dpi, elapsed));
            }
            let built = now();
            // Many telemetry updates leave every visible value unchanged (a steady fps, a text-only
            // overlay): skip the Direct2D pass, Present and the DWM composition for those.
            let unchanged = !fresh_device && r == last_rect && last_dl.as_ref() == Some(&dl);
            let result = if unchanged { Ok(true) } else { renderer.render(&dl, r.w as u32, r.h as u32) };
            if !unchanged {
                last_dl = Some(dl);
            }
            let total = now() - started;
            if total > 0.05 && !fresh_device {
                crate::util::log(format!(
                    "slow overlay frame: {:.1} ms (layout+build {:.1} ms, draw+present {:.1} ms)",
                    total * 1000.0,
                    (built - started) * 1000.0,
                    (now() - built) * 1000.0
                ));
            }
            match result {
                Ok(true) => {}
                Ok(false) => {} // device recreated; the next telemetry update redraws
                Err(e) => {
                    crate::util::log(format!("overlay render failed: {e}"));
                    shared.status.write().error = Some(e.to_string());
                    renderer.dev = None;
                    last_dl = None;
                    std::thread::sleep(Duration::from_millis(250));
                }
            }
            if !fresh_device && !unchanged {
                render_times.push((now() - started) * 1000.0);
            }
            if !unchanged {
                frames_count += 1;
            }
            last_render = t;
            last_seq = seq;
            last_rev = cfg.revision;
            last_rect = r;
        }
        if t - stat_t >= 1.0 {
            let mut st = shared.status.write();
            if !render_times.is_empty() {
                st.render_ms_avg = render_times.iter().sum::<f64>() / render_times.len() as f64;
                st.render_ms_max = render_times.iter().copied().fold(0.0, f64::max);
            }
            st.render_fps = frames_count as f64 / (t - stat_t);
            render_times.clear();
            frames_count = 0;
            stat_t = t;
        }
        // Nothing to draw: wake at 50-125 Hz to notice new telemetry and keep tracking the window,
        // not every 2 ms (that ran the whole tracking pass about 500 times a second beside the game).
        let next = last_render + frame_dt - now();
        std::thread::sleep(Duration::from_secs_f64(next.clamp(frame_dt.clamp(0.008, 0.020), frame_dt.max(0.020))));
    }
    unsafe {
        let _ = UnregisterHotKey(Some(hwnd), HOTKEY_ID);
        let _ = DestroyWindow(hwnd);
    }
    renderer.dev = None;
    shared.status.write().running = false;
    Ok(())
}

#[allow(dead_code)]
fn pcwstr(w: &Wide) -> PCWSTR {
    w.pcwstr()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_modes() {
        let r = Rect::new(0.0, 0.0, 100.0, 50.0);
        assert_eq!(fit_rect(r, 10.0, 10.0, ImageFit::Contain), Rect::new(25.0, 0.0, 50.0, 50.0));
        assert_eq!(fit_rect(r, 10.0, 10.0, ImageFit::Cover), Rect::new(0.0, -25.0, 100.0, 100.0));
        assert_eq!(fit_rect(r, 10.0, 10.0, ImageFit::Stretch), r);
    }
}
