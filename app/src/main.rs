//! FrameKit — a customizable real-time game performance overlay.
//!
//!   FrameKit.exe               start (or bring up the running copy)
//!   FrameKit.exe --tray        start in the tray
//!   FrameKit.exe --uninstall   remove an installation made by FrameKit-Setup.exe

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod canvas;
mod diagnostics;
mod editor;
mod modals;
mod paint;
mod palette;
mod popovers;
mod props;
mod recording;
mod selftest;
mod theme;
mod ui;
mod uninstall;
mod update;
mod workspace;

use std::borrow::Cow;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use framekit_native::{collector, elevation, overlay, util, Shared};
use gpui_kit::*;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton as TrayButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows::core::w;
use windows::Win32::Foundation::WAIT_OBJECT_0;
use windows::Win32::Security::SECURITY_ATTRIBUTES;
use windows::Win32::System::Threading::{CreateEventW, CreateMutexW, OpenEventW, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE};

/// The icons the UI draws (Lucide, ISC license), bundled into the exe.
struct Assets;

macro_rules! icon_assets {
    ($($name:literal),* $(,)?) => {
        fn icon_bytes(path: &str) -> Option<&'static [u8]> {
            match path {
                $(concat!("icons/", $name, ".svg") => Some(include_bytes!(concat!("../assets/icons/", $name, ".svg")).as_slice()),)*
                _ => None,
            }
        }
    };
}

icon_assets!(
    "scaling",
    "undo-2",
    "redo-2",
    "eye",
    "eye-off",
    "power",
    "monitor",
    "search",
    "chevron-down",
    "chevron-right",
    "chevron-up",
    "plus",
    "trash",
    "copy",
    "lock",
    "lock-open",
    "group",
    "ungroup",
    "layers",
    "settings",
    "x",
    "check",
    "type",
    "hash",
    "chart-line",
    "chart-area",
    "chart-column",
    "chart-bar-big",
    "gauge",
    "square",
    "minus",
    "image",
    "shapes",
    "frame",
    "columns-2",
    "rows-2",
    "cpu",
    "memory-stick",
    "thermometer",
    "activity",
    "network",
    "microchip",
    "zap",
    "fan",
    "hard-drive",
    "wifi",
    "move",
    "magnet",
    "grid-3x3",
    "zoom-in",
    "zoom-out",
    "scan",
    "download",
    "upload",
    "folder-open",
    "save",
    "sliders-horizontal",
    "radar",
    "bring-to-front",
    "send-to-back",
    "arrow-up",
    "arrow-down",
    "triangle-alert",
    "info",
    "keyboard",
    "app-window",
    "gamepad-2",
    "palette",
    "table-2",
    "list",
    "refresh-cw",
    "pencil",
    "copy-plus",
    "file-plus",
    "play",
    "pause",
    "circle-dot",
    "crosshair",
    "shield-check",
    "maximize-2",
    "star",
    "ellipsis",
    "box",
    "anchor",
    "align-start-vertical",
    "align-center-vertical",
    "align-end-vertical",
    "align-start-horizontal",
    "align-center-horizontal",
    "align-end-horizontal",
    "align-horizontal-distribute-center",
    "align-vertical-distribute-center",
);

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(icon_bytes(path).map(Cow::Borrowed))
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

#[derive(Default)]
struct Windows {
    main: Option<(AnyWindowHandle, Entity<editor::Editor>)>,
    /// A tray icon exists, so closing the window can hide it instead of ending the app.
    tray: bool,
    selftest: Option<String>,
}

impl Global for Windows {}

/// Shows or hides the native window without destroying it: the editor keeps running behind it
/// (auto-switching profiles, the record hotkey, the overlay settings), which is why a "tray"
/// start or a close to the tray hides the window and never drops the editor.
pub(crate) fn set_window_visible(window: &Window, visible: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE, SW_SHOW};
    if let Ok(h) = HasWindowHandle::window_handle(window) {
        if let RawWindowHandle::Win32(w) = h.as_raw() {
            unsafe {
                let _ = ShowWindow(HWND(w.hwnd.get() as *mut _), if visible { SW_SHOW } else { SW_HIDE });
            }
        }
    }
}

/// Whether the native window is currently visible.
pub(crate) fn window_visible(window: &Window) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible;
    match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(w)) => unsafe { IsWindowVisible(HWND(w.hwnd.get() as *mut _)).as_bool() },
        _ => false,
    }
}

/// Opens the editor window (or brings it forward). With `show` false the window is created hidden,
/// which is how a tray start still gets a running editor.
fn open_or_focus(shared: &Arc<Shared>, cx: &mut App, show: bool) {
    if let Some((handle, view)) = cx.global::<Windows>().main.clone() {
        let ok = handle
            .update(cx, |_, window, cx| {
                if show {
                    set_window_visible(window, true);
                    window.activate_window();
                    view.update(cx, |e, cx| e.set_hidden(false, cx));
                }
            })
            .is_ok();
        if ok {
            return;
        }
    }
    let saved = framekit_core::profile::Store::new(util::app_dir()).load_settings().window;
    let screens: Vec<(f32, f32, f32, f32)> = cx
        .displays()
        .iter()
        .map(|d| {
            let b = d.bounds();
            (f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height))
        })
        .collect();
    let restored = saved.filter(|w| w.is_reachable(&screens)).map(|w| {
        let b = Bounds::new(point(px(w.x), px(w.y)), size(px(w.w), px(w.h)));
        if w.maximized {
            WindowBounds::Maximized(b)
        } else {
            WindowBounds::Windowed(b)
        }
    });
    let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
    let options = WindowOptions {
        window_bounds: Some(restored.unwrap_or(WindowBounds::Windowed(bounds))),
        titlebar: Some(TitlebarOptions {
            title: Some("FrameKit".into()),
            ..Default::default()
        }),
        window_min_size: Some(size(px(980.), px(600.))),
        show,
        focus: show,
        app_id: Some("FrameKit".into()),
        ..Default::default()
    };
    let shared = shared.clone();
    match gpui_kit::open_window(options, cx, move |window, cx| {
        let st = framekit_core::profile::Store::new(util::app_dir()).load_settings();
        ui::set_scale(st.ui_scale.clamp(0.7, 2.0));
        theme::apply(st.editor_theme, st.accent, cx);
        let view = cx.new(|cx| editor::Editor::new(shared, window, cx));
        if let Some(dir) = cx.global::<Windows>().selftest.clone() {
            selftest::run(view.clone(), dir, window, cx);
        }
        let v2 = view.clone();
        window.on_window_should_close(cx, move |w, cx| {
            // Persist before the window goes away.
            let to_tray = cx.global::<Windows>().tray;
            let hide = v2.update(cx, |e, _| {
                e.track_window(w);
                e.flush_profile();
                e.flush_settings();
                to_tray && e.settings.minimize_to_tray
            });
            if hide {
                // The app keeps running in the tray: hide, do not destroy, so the editor logic goes on.
                v2.update(cx, |e, _| e.hidden = true);
                set_window_visible(w, false);
                return false;
            }
            cx.quit();
            true
        });
        view
    }) {
        Ok((handle, view)) => {
            view.update(cx, |e, _| e.hidden = !show);
            cx.global_mut::<Windows>().main = Some((handle, view));
        }
        Err(e) => util::log(format!("could not open window: {e}")),
    }
}

/// 32×32 tray icon (the logo mark on its tile; generated by `examples/brand_assets.rs`).
fn tray_icon() -> anyhow::Result<tray_icon::Icon> {
    let img = image::load_from_memory(include_bytes!("../assets/brand/tray-32.png"))?.into_rgba8();
    let (w, h) = img.dimensions();
    Ok(tray_icon::Icon::from_rgba(img.into_raw(), w, h)?)
}

struct Tray {
    _icon: TrayIcon,
    open: MenuItem,
    toggle: MenuItem,
    quit: MenuItem,
}

fn build_tray() -> anyhow::Result<Tray> {
    let open = MenuItem::new("Open FrameKit", true, None);
    let toggle = MenuItem::new("Overlay on/off", true, None);
    let quit = MenuItem::new("Quit", true, None);
    let menu = Menu::new();
    menu.append_items(&[&open, &toggle, &PredefinedMenuItem::separator(), &quit])?;
    let icon = tray_icon()?;
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip("FrameKit")
        .with_icon(icon)
        .build()?;
    Ok(Tray {
        _icon: tray,
        open,
        toggle,
        quit,
    })
}

fn set_dpi_awareness() {
    use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let tray_only = args.iter().any(|a| a == "--tray");
    let selftest_dir = args
        .iter()
        .position(|a| a == "--selftest")
        .map(|i| args.get(i + 1).cloned().unwrap_or_else(|| ".".into()));
    std::panic::set_hook(Box::new(|info| util::log(format!("panic: {info}"))));
    set_dpi_awareness();

    // An elevated restart may run as another Windows account; keep the original user's data.
    if let Some(dir) = args.iter().position(|a| a == "--data-dir").and_then(|i| args.get(i + 1)) {
        util::set_app_dir(std::path::PathBuf::from(dir));
    }
    // Settings → Apps → Uninstall (registered by FrameKit-Setup.exe).
    if args.iter().any(|a| a == "--uninstall") {
        uninstall::run(&args);
        return;
    }
    // After a self-update: let the previous copy exit, then remove its exe.
    update::finish_pending(&args);
    let settings = framekit_core::profile::Store::new(util::app_dir()).load_settings();
    let selftest = selftest_dir.is_some();

    // Single instance: a second launch asks the running copy (elevated or not) to show itself.
    let restarting = args.iter().any(|a| a == "--elevated-restart");
    if !selftest && !restarting && instance_running() {
        unsafe {
            if let Ok(ev) = OpenEventW(EVENT_MODIFY_STATE, false, w!("Local\\FrameKit.Show")) {
                let _ = SetEvent(ev);
            }
        }
        return;
    }
    // Frame timing and CPU sensors need administrator rights: ask once per start.
    let autostart = args.iter().any(|a| a == "--autostart");
    if !selftest && !args.iter().any(|a| a == "--no-elevate") {
        use framekit_native::autostart::{self, StartAction};
        let action = autostart::start_action(
            autostart,
            settings.run_as_admin,
            elevation::is_elevated(),
            elevation::task_exists(),
            autostart::task_exists(),
        );
        match action {
            StartAction::Continue => {}
            StartAction::RunAutostartTask => {
                if autostart::run_task() {
                    return;
                }
                util::log("could not start the at-logon task; continuing without administrator rights");
            }
            StartAction::RunElevatedTask | StartAction::RelaunchElevated => {
                if action == StartAction::RunElevatedTask && elevation::run_task() {
                    return;
                }
                match elevation::relaunch_elevated("--elevated-restart") {
                    Ok(()) => return,
                    Err(e) => util::log(format!("continuing without administrator rights: {e}")),
                }
            }
        }
    }

    let (show_tx, show_rx) = mpsc::channel::<()>();
    unsafe {
        let sa = permissive_sa();
        let sa_ptr = sa.as_ref().map(|s| s as *const SECURITY_ATTRIBUTES);
        let _mutex = CreateMutexW(sa_ptr, false, w!("Local\\FrameKit.SingleInstance"));
        std::mem::forget(_mutex);
        if let Ok(ev) = CreateEventW(sa_ptr, false, false, w!("Local\\FrameKit.Show")) {
            let raw = ev.0 as usize;
            std::thread::spawn(move || loop {
                let h = windows::Win32::Foundation::HANDLE(raw as *mut _);
                if WaitForSingleObject(h, u32::MAX) == WAIT_OBJECT_0 && show_tx.send(()).is_err() {
                    break;
                }
            });
        }
    }

    let shared = Shared::new();
    let collector = collector::spawn(shared.clone());
    let overlay = overlay::spawn(shared.clone());
    let start_hidden = (tray_only || autostart || settings.start_minimized) && selftest_dir.is_none();

    let app_shared = shared.clone();
    gpui_kit::application().with_assets(Assets).run(move |cx: &mut App| {
        gpui_kit::init(cx);
        cx.set_global(Windows {
            main: None,
            tray: false,
            selftest: selftest_dir.clone(),
        });
        let tray = match build_tray() {
            Ok(t) => Some(t),
            Err(e) => {
                util::log(format!("no tray icon: {e}"));
                None
            }
        };
        cx.global_mut::<Windows>().tray = tray.is_some();
        if tray.is_some() && settings.minimize_to_tray {
            cx.set_quit_mode(QuitMode::Explicit);
        }
        // Always create the editor; a tray start only keeps its window hidden.
        open_or_focus(&app_shared, cx, !start_hidden || tray.is_none());
        let shared = app_shared.clone();
        cx.spawn(async move |cx: &mut AsyncApp| loop {
            cx.background_executor().timer(Duration::from_millis(150)).await;
            let quit = cx.update(|cx| {
                while show_rx.try_recv().is_ok() {
                    open_or_focus(&shared, cx, true);
                }
                let mut quit = false;
                if let Some(t) = &tray {
                    while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
                        if let TrayIconEvent::Click {
                            button: TrayButton::Left,
                            button_state: MouseButtonState::Up,
                            ..
                        }
                        | TrayIconEvent::DoubleClick { button: TrayButton::Left, .. } = ev
                        {
                            open_or_focus(&shared, cx, true);
                        }
                    }
                    while let Ok(ev) = MenuEvent::receiver().try_recv() {
                        if ev.id == *t.open.id() {
                            open_or_focus(&shared, cx, true);
                        } else if ev.id == *t.toggle.id() {
                            let store = framekit_core::profile::Store::new(util::app_dir());
                            let mut s = store.load_settings();
                            if let Some((h, view)) = cx.global::<Windows>().main.clone() {
                                let ok = h
                                    .update(cx, |_, _, cx| {
                                        view.update(cx, |e, cx| {
                                            e.settings.overlay_enabled = !e.settings.overlay_enabled;
                                            e.settings_changed(cx);
                                        })
                                    })
                                    .is_ok();
                                if ok {
                                    continue;
                                }
                            }
                            s.overlay_enabled = !s.overlay_enabled;
                            let _ = store.save_settings(&s);
                            shared.overlay.write().enabled = s.overlay_enabled;
                        } else if ev.id == *t.quit.id() {
                            quit = true;
                        }
                    }
                }
                if quit {
                    if let Some((h, view)) = cx.global::<Windows>().main.clone() {
                        let _ = h.update(cx, |_, _, cx| {
                            view.update(cx, |e, _| {
                                e.flush_profile();
                                e.flush_settings();
                            })
                        });
                    }
                    cx.quit();
                }
                quit
            });
            if quit {
                break;
            }
        })
        .detach();
    });
    shared.stop.store(true, std::sync::atomic::Ordering::SeqCst);
    let _ = collector.join();
    let _ = overlay.join();
}

/// True if another FrameKit instance holds the single-instance mutex (access denied also
/// means it exists, owned by an elevated copy).
pub(crate) fn instance_running() -> bool {
    use windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
    match unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, w!("Local\\FrameKit.SingleInstance")) } {
        Ok(h) => {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(h);
            }
            true
        }
        Err(e) => e.code().0 as u32 == 0x80070005,
    }
}

/// Security attributes that let a non-elevated launch signal an elevated FrameKit
/// (everyone may set the event; low mandatory label so no "write-up" block).
fn permissive_sa() -> Option<SECURITY_ATTRIBUTES> {
    use windows::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
    use windows::Win32::Security::PSECURITY_DESCRIPTOR;
    let mut sd = PSECURITY_DESCRIPTOR::default();
    unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(w!("D:(A;;GA;;;WD)S:(ML;;NW;;;LW)"), SDDL_REVISION_1, &mut sd, None) }.ok()?;
    Some(SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: false.into(),
    })
}
