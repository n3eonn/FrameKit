//! Settings and the sensor browser.

use framekit_core::metrics::{Availability, Category};
use framekit_core::profile::{EditorTheme, Hotkey, VisibilityMode, ACCENT_PRESETS, OVERLAY_SCALES, UI_SCALES};
use framekit_core::Color;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::editor::{ColorField, Editor, HotkeySlot, Modal, PopKind, Popover};
use crate::theme::{hsla, Pal, MONO};
use crate::ui::*;

pub fn record_hotkey(e: &mut Editor, k: &Keystroke, cx: &mut Context<Editor>) {
    let key = k.key.as_str();
    if key == "escape" {
        e.recording_hotkey = false;
        cx.notify();
        return;
    }
    let vk = match key {
        f if f.len() >= 2 && f.starts_with('f') && f[1..].parse::<u32>().is_ok_and(|n| (1..=24).contains(&n)) => 0x6F + f[1..].parse::<u32>().unwrap_or(1),
        "insert" => 0x2D,
        "delete" => 0x2E,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" => 0x21,
        "pagedown" => 0x22,
        "`" => 0xC0,
        s if s.len() == 1 && s.chars().all(|c| c.is_ascii_alphanumeric()) => s.to_ascii_uppercase().chars().next().map(|c| c as u32).unwrap_or(0),
        _ => return, // modifier alone or unsupported key: keep waiting
    };
    let mut mods = 0;
    if k.modifiers.alt {
        mods |= 1;
    }
    if k.modifiers.control {
        mods |= 2;
    }
    if k.modifiers.shift {
        mods |= 4;
    }
    let is_fkey = (0x70..=0x87).contains(&vk);
    if mods == 0 && !is_fkey {
        e.notify_error("Use a modifier (Ctrl/Alt/Shift) with letter and number keys.");
        return;
    }
    let hk = Hotkey { modifiers: mods, vk };
    let other = match e.hotkey_slot {
        HotkeySlot::Toggle => e.settings.record_hotkey,
        HotkeySlot::Record => e.settings.toggle_hotkey,
    };
    if hk == other {
        e.notify_error(format!("{} is already the other FrameKit hotkey.", hk.label()));
        return;
    }
    match e.hotkey_slot {
        HotkeySlot::Toggle => e.settings.toggle_hotkey = hk,
        HotkeySlot::Record => e.settings.record_hotkey = hk,
    }
    e.recording_hotkey = false;
    e.settings_changed(cx);
}

impl Editor {
    /// Restarts FrameKit elevated (UAC prompt), keeping the current state on disk.
    pub fn restart_as_admin(&mut self, cx: &mut Context<Self>) {
        self.flush_profile();
        self.flush_settings();
        match framekit_native::elevation::relaunch_elevated("--elevated-restart") {
            Ok(()) => {
                self.shared.stop.store(true, std::sync::atomic::Ordering::SeqCst);
                cx.quit();
            }
            Err(err) => self.notify_error(err),
        }
    }
}

impl Editor {
    /// Checks GitHub for a newer release: one second after start, then every 6 hours.
    /// Debug builds and the self-test only check when asked.
    pub fn start_update_checks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if cfg!(debug_assertions) || std::env::args().any(|a| a == "--selftest") {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            let mut wait = std::time::Duration::from_secs(1);
            loop {
                cx.background_executor().timer(wait).await;
                wait = std::time::Duration::from_secs(6 * 3600);
                let Ok(enabled) = this.update(cx, |e, _| e.settings.check_updates) else {
                    break;
                };
                if !enabled {
                    continue;
                }
                let _ = this.update(cx, |e, cx| {
                    e.update_state = crate::editor::UpdState::Checking;
                    cx.notify();
                });
                let res = cx.background_executor().spawn(async { crate::update::latest(false) }).await;
                if this.update(cx, |e, cx| e.update_checked(res, false, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn check_for_update(&mut self, manual: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.update_state = crate::editor::UpdState::Checking;
        if manual {
            self.notify("Checking for updates…");
        }
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let res = cx.background_executor().spawn(async move { crate::update::latest(manual) }).await;
            let _ = this.update(cx, |e, cx| e.update_checked(res, manual, cx));
        })
        .detach();
    }

    fn update_checked(&mut self, res: Result<crate::update::Release, String>, manual: bool, cx: &mut Context<Self>) {
        self.update_state = match &res {
            Ok(_) => crate::editor::UpdState::Latest,
            Err(_) => crate::editor::UpdState::Failed,
        };
        match res {
            Ok(r) if crate::update::is_newer(&r) => {
                let ask = manual || (self.settings.skipped_update.as_deref() != Some(r.tag.as_str()) && !crate::update::dismissed(&r.tag));
                if ask && (self.modal.is_none() || (manual && self.modal == Some(Modal::Settings))) {
                    crate::update::dismiss(&r.tag); // ask once per run unless asked for
                    self.modal = Some(Modal::Update);
                }
                self.update = Some(r);
            }
            Ok(_) => {
                self.update = None;
                if manual {
                    self.notify(format!(
                        "FrameKit {} is up to date.",
                        crate::update::version_label(crate::update::current_version())
                    ));
                }
            }
            Err(err) => {
                framekit_native::util::log(&err);
                if manual {
                    self.notify_error(err);
                }
            }
        }
        cx.notify();
    }

    fn install_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self.update.clone() else { return };
        if self.updating {
            return;
        }
        self.updating = true;
        self.flush_profile();
        self.flush_settings();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let res = cx.background_executor().spawn(async move { crate::update::install(&r) }).await;
            let _ = this.update(cx, |e, cx| {
                match res.and_then(|exe| crate::update::restart(&exe)) {
                    Ok(()) => {
                        e.shared.stop.store(true, std::sync::atomic::Ordering::SeqCst);
                        cx.quit();
                    }
                    Err(err) => {
                        e.updating = false;
                        e.notify_error(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn update_body(&mut self, p: Pal, cx: &mut Context<Self>) -> AnyElement {
        let Some(r) = self.update.clone() else {
            return div().p(sp(16.)).child("No update available.").into_any_element();
        };
        let current = crate::update::version_label(crate::update::current_version());
        let mut notes = r.notes.trim().to_string();
        if notes.chars().count() > 1500 {
            notes = notes.chars().take(1500).collect::<String>() + "…";
        }
        let busy = self.updating;
        div()
            .flex()
            .flex_col()
            .gap(sp(10.))
            .p(sp(16.))
            .child(div().text_size(sp(13.)).child(format!("FrameKit {} is available. You have {current}.", r.tag)))
            .when(!notes.is_empty(), |d| {
                d.child(
                    div()
                        .id("upd-notes")
                        .max_h(sp(260.))
                        .overflow_y_scroll()
                        .p(sp(8.))
                        .rounded(sp(4.))
                        .bg(p.raised)
                        .text_size(sp(11.))
                        .text_color(p.muted)
                        .child(notes),
                )
            })
            .child(div().text_size(sp(10.)).text_color(p.dim).child(
                "The new FrameKit.exe is downloaded from this project's GitHub releases, checked against its published SHA-256 and replaces the current file. FrameKit then restarts; your profiles and settings are kept.",
            ))
            .child(if busy {
                hstack().child(div().text_size(sp(12.)).text_color(p.accent).child("Downloading and installing…"))
            } else {
                hstack()
                    .gap(sp(8.))
                    .child(button("upd-go", "Update and restart", p, true, cx, |e, window, cx| e.install_update(window, cx)))
                    .child(button("upd-later", "Later", p, false, cx, |e, _, cx| {
                        e.modal = None;
                        cx.notify();
                    }))
                    .child(button("upd-skip", "Skip this version", p, false, cx, |e, _, cx| {
                        e.settings.skipped_update = e.update.as_ref().map(|r| r.tag.clone());
                        e.modal = None;
                        e.settings_changed(cx);
                    }))
            })
            .into_any_element()
    }

    fn diagnostics_facts(&self) -> crate::diagnostics::Facts {
        let cs = self.shared.collector_status.read().clone();
        let st = self.shared.status.read().clone();
        let tel = self.shared.telemetry.read();
        crate::diagnostics::gather(&cs, &st, &tel, &self.settings)
    }

    /// Builds the report from the current state and shows it.
    pub fn open_diagnostics(&mut self, reason: Option<String>, cx: &mut Context<Self>) {
        self.diag_report = Some(crate::diagnostics::render(&self.diagnostics_facts()));
        self.diag_reason = reason;
        self.modal = Some(Modal::Diagnostics);
        cx.notify();
    }

    /// With the opt-in on: a few minutes after start and then every 10 minutes, looks for
    /// sensors FrameKit could not read and suggests a report once per set of problems.
    pub fn start_diagnostics_watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::env::args().any(|a| a == "--selftest") {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            let mut wait = std::time::Duration::from_secs(180);
            loop {
                cx.background_executor().timer(wait).await;
                wait = std::time::Duration::from_secs(600);
                let alive = this.update(cx, |e, cx| {
                    if !e.settings.share_diagnostics || e.modal.is_some() {
                        return;
                    }
                    let problems = crate::diagnostics::prompt_problems(&e.diagnostics_facts());
                    if problems.is_empty() {
                        return;
                    }
                    let key = format!("{} {}", env!("CARGO_PKG_VERSION"), problems.join(", "));
                    if e.settings.diagnostics_prompted.as_deref() == Some(key.as_str()) {
                        return;
                    }
                    e.settings.diagnostics_prompted = Some(key);
                    e.settings_changed(cx);
                    e.open_diagnostics(Some(format!("FrameKit could not read {} on this PC.", problems.join(", "))), cx);
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn copy_diagnostics(&mut self, cx: &mut Context<Self>) -> Option<crate::diagnostics::Report> {
        let r = self.diag_report.clone()?;
        cx.write_to_clipboard(ClipboardItem::new_string(r.full.clone()));
        if let Err(err) = crate::diagnostics::save(&r) {
            framekit_native::util::log(format!("could not save diagnostics.md: {err}"));
        }
        Some(r)
    }

    fn diagnostics_body(&mut self, p: Pal, cx: &mut Context<Self>) -> AnyElement {
        let Some(r) = self.diag_report.clone() else {
            return div().p(sp(16.)).child("No report.").into_any_element();
        };
        div()
            .flex()
            .flex_col()
            .gap(sp(10.))
            .p(sp(16.))
            .when_some(self.diag_reason.clone(), |d, reason| {
                d.child(div().text_size(sp(13.)).text_color(p.warn).child(reason)).child(
                    div()
                        .text_size(sp(12.))
                        .child("Sending this report helps add support for this hardware. Nothing is sent unless you submit it."),
                )
            })
            .child(div().text_size(sp(12.)).text_color(p.muted).child(
                "\"Send on GitHub\" copies the report below and opens a new issue in your browser. Paste the report there (Ctrl+V), add what doesn't work, and click Submit. It contains no user, computer or window names and no file paths.",
            ))
            .child(
                div()
                    .id("diag-text")
                    .max_h(sp(320.))
                    .overflow_y_scroll()
                    .p(sp(8.))
                    .rounded(sp(4.))
                    .bg(p.raised)
                    .font_family(MONO)
                    .text_size(sp(10.))
                    .text_color(p.muted)
                    .child(format!("{}\n\n{}", r.title, r.full)),
            )
            .child(
                hstack()
                    .gap(sp(8.))
                    .child(button("diag-send", "Send on GitHub", p, true, cx, |e, _, cx| {
                        if let Some(r) = e.copy_diagnostics(cx) {
                            cx.open_url(&crate::diagnostics::issue_url(&r));
                            e.modal = None;
                            e.notify("Opened a new GitHub issue. The report is on the clipboard: paste it into the issue (Ctrl+V), then click Submit.");
                        }
                        cx.notify();
                    }))
                    .child(button("diag-copy", "Copy report", p, false, cx, |e, _, cx| {
                        if e.copy_diagnostics(cx).is_some() {
                            e.notify("Report copied to the clipboard.");
                        }
                        cx.notify();
                    }))
                    .child(button("diag-close", "Not now", p, false, cx, |e, _, cx| {
                        e.modal = None;
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    fn shortcuts_body(&self, p: Pal) -> AnyElement {
        let s = &self.settings;
        let groups: Vec<(&str, Vec<(String, &str)>)> = vec![
            (
                "In game (global)",
                vec![
                    (s.toggle_hotkey.label(), "Show or hide the overlay"),
                    (s.record_hotkey.label(), "Start or stop a benchmark recording"),
                ],
            ),
            (
                "Editing",
                vec![
                    ("Ctrl+Z  /  Ctrl+Y".into(), "Undo / redo (also Ctrl+Shift+Z)"),
                    ("Ctrl+C  /  Ctrl+X  /  Ctrl+V".into(), "Copy, cut, paste"),
                    ("Ctrl+D".into(), "Duplicate"),
                    ("Delete".into(), "Delete the selection"),
                    ("Ctrl+A".into(), "Select everything"),
                    ("Esc".into(), "Close a menu or dialog, leave preview, clear the selection"),
                    ("Arrow keys".into(), "Nudge by 1 px (Shift: 10 px)"),
                    ("Ctrl+G  /  Ctrl+Shift+G".into(), "Group / ungroup"),
                    ("[  /  ]".into(), "Send backward / bring forward"),
                    ("Ctrl+[  /  Ctrl+]".into(), "Send to back / bring to front"),
                    ("Ctrl+L".into(), "Lock or unlock"),
                    ("Ctrl+Shift+H".into(), "Hide or show"),
                ],
            ),
            (
                "View",
                vec![
                    ("Ctrl+0".into(), "Fit the canvas to the window"),
                    ("Ctrl+=  /  Ctrl+-".into(), "Zoom in / out (also Ctrl+mouse wheel)"),
                    ("Space + drag".into(), "Pan the canvas"),
                    ("P".into(), "Preview without selection and guides"),
                    ("K".into(), "Scale content when resizing"),
                    ("Alt while dragging".into(), "Turn off snapping"),
                    ("Ctrl+K".into(), "Command palette: search every action"),
                    ("F1".into(), "This list"),
                ],
            ),
        ];
        let mut col = div().flex().flex_col().gap(sp(14.)).p(sp(16.));
        for (title, items) in groups {
            let mut g = div()
                .flex()
                .flex_col()
                .gap(sp(2.))
                .child(div().text_size(sp(10.)).text_color(p.dim).mb(sp(4.)).child(title.to_uppercase()));
            for (keys, what) in items {
                g = g.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(sp(12.))
                        .py(sp(3.))
                        .child(
                            div().w(sp(200.)).flex_none().child(
                                div()
                                    .px(sp(6.))
                                    .py(sp(1.))
                                    .rounded(sp(3.))
                                    .bg(p.raised)
                                    .border_1()
                                    .border_color(p.border)
                                    .text_size(sp(11.))
                                    .font_family(MONO)
                                    .text_color(p.text)
                                    .child(keys),
                            ),
                        )
                        .child(div().text_size(sp(12.)).text_color(p.muted).child(what)),
                );
            }
            col = col.child(g);
        }
        col.child(div().text_size(sp(10.)).text_color(p.dim).child("Editing and view shortcuts work while the canvas or the layer list has focus (click the canvas first if you were typing in a field). The global hotkeys can be changed in Settings."))
            .into_any_element()
    }

    pub fn render_modal(&mut self, p: Pal, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.modal?;
        let (title, body, width) = match m {
            Modal::Settings => ("Settings", self.settings_body(p, cx), 560.),
            Modal::Sensors => ("Sensor browser", self.sensors_body(p, window, cx), 900.),
            Modal::Update => ("Update available", self.update_body(p, cx), 480.),
            Modal::Diagnostics => ("Hardware report", self.diagnostics_body(p, cx), 620.),
            Modal::Recording => ("Recording finished", self.recording_body(p, cx), 520.),
            Modal::Shortcuts => ("Keyboard shortcuts", self.shortcuts_body(p), 560.),
            Modal::Palette => ("Command palette", self.palette_body(p, window, cx), 620.),
        };
        Some(
            div()
                .id("modal-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(black().opacity(0.45))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|e, _: &MouseDownEvent, _, cx| {
                        e.modal = None;
                        e.recording_hotkey = false;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("modal")
                        .occlude()
                        .flex()
                        .flex_col()
                        .w(sp(width))
                        .max_h(relative(0.86))
                        .rounded(sp(8.))
                        .bg(p.panel)
                        .border_1()
                        .border_color(p.border_strong)
                        .shadow_lg()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            hstack()
                                .px(sp(14.))
                                .h(sp(42.))
                                .border_b_1()
                                .border_color(p.border)
                                .child(div().flex_1().text_size(sp(13.)).font_weight(FontWeight::SEMIBOLD).child(title))
                                .child(icon_btn("modal-close", "x", p, false, "Close (Esc)", cx, |e, w, cx| e.close_modal(w, cx))),
                        )
                        .child(div().id("modal-body").flex_1().overflow_y_scroll().child(body)),
                )
                .into_any_element(),
        )
    }

    fn settings_body(&mut self, p: Pal, cx: &mut Context<Self>) -> AnyElement {
        let s = self.settings.clone();
        let cs = self.shared.collector_status.read().clone();
        let st = self.shared.status.read().clone();
        let tel_cpu = self.shared.telemetry.read().values.get("framekit.cpu.core").copied();
        let tel_mem = self.shared.telemetry.read().values.get("framekit.mem").copied();
        let frames = cs.frames.clone();
        let mut col = div().flex().flex_col();

        // Appearance
        col = col.child(
            section("Appearance", p)
                .child(row("Theme", p).child(segmented(
                    "editor-theme",
                    EditorTheme::ALL.into_iter().map(|t| (t, t.label().into())).collect(),
                    &s.editor_theme,
                    p,
                    cx,
                    |e, t, _, cx| e.set_editor_theme(t, cx),
                )))
                .child(
                    row("Size", p).child(segmented(
                        "ui-scale",
                        UI_SCALES
                            .into_iter()
                            .map(|v| ((v * 100.0).round() as u32, format!("{:.0} %", v * 100.0).into()))
                            .collect(),
                        &((s.ui_scale * 100.0).round() as u32),
                        p,
                        cx,
                        |e, v, _, cx| e.set_ui_scale(v as f32 / 100.0, cx),
                    )),
                )
                .child(
                    row("Accent", p)
                        .child(div().flex().gap(sp(6.)).children(ACCENT_PRESETS.into_iter().map(|(name, hex)| {
                            let c = Color::hex(hex);
                            let active = s.accent.with_alpha(255) == c;
                            div()
                                .id(SharedString::from(format!("accent-{name}")))
                                .size(sp(20.))
                                .rounded_full()
                                .bg(hsla(c))
                                .cursor_pointer()
                                .border_2()
                                .border_color(if active { p.text } else { gpui_kit::transparent_black() })
                                .hover(|d| d.border_color(p.muted))
                                .tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(name).build(w, cx))
                                .on_click(cx.listener(move |e, _: &ClickEvent, _, cx| {
                                    e.settings.accent = c;
                                    crate::theme::apply(e.settings.editor_theme, c, cx);
                                    e.settings_changed(cx);
                                }))
                        })))
                        .child(swatch("accent", Some(s.accent), p, cx, |e, at, _, cx| {
                            e.popover = Some(Popover {
                                kind: PopKind::Color(ColorField::Accent),
                                at,
                            });
                            cx.notify();
                        }))
                        .child(div().text_size(sp(11.)).font_family(MONO).text_color(p.muted).child(s.accent.to_hex())),
                )
                .child(
                    div()
                        .text_size(sp(10.))
                        .text_color(p.dim)
                        .child("The editor theme only changes FrameKit's window. To restyle the overlay itself, use Overlay style in the profile menu."),
                ),
        );

        // Frame capture / permissions
        let (ftext, fcolor, fneeds) = match &frames {
            Some(Availability::Available) => ("Frame capture running (ETW)".to_string(), p.accent, false),
            Some(Availability::NeedsElevation(r)) => (r.clone(), p.warn, true),
            Some(a) => (a.reason().to_string(), p.danger, false),
            None => ("Starting…".into(), p.dim, false),
        };
        let task = self.elevated_task;
        let can_task = framekit_native::util::can_elevate_as_self() && !framekit_native::util::running_as_other_user();
        col = col.child(
            section("Administrator rights", p)
                .child(div().text_size(sp(12.)).text_color(fcolor).child(ftext))
                .when(fneeds || !cs.elevated, |d| {
                    d.child(button("elevate", "Restart as administrator", p, true, cx, |e, _, cx| e.restart_as_admin(cx)))
                })
                .child(
                    row("At start", p)
                        .child(toggle("s-admin", s.run_as_admin, p, cx, |e, on, _, cx| {
                            e.settings.run_as_admin = on;
                            e.settings_changed(cx);
                        }))
                        .child(div().text_size(sp(11.)).text_color(p.dim).child("Ask for administrator rights when FrameKit starts")),
                )
                .when(can_task, |d| {
                    d                .child(
                    row("No prompt", p)
                        .child(toggle("s-task", task, p, cx, |e, on, _, cx| {
                            let r = if on { framekit_native::elevation::create_task() } else { framekit_native::elevation::delete_task() };
                            match r {
                                Ok(()) => {
                                    e.elevated_task = on;
                                    e.notify(if on { "FrameKit now starts elevated without a UAC prompt." } else { "Removed the elevated start task." });
                                }
                                Err(err) => e.notify_error(err),
                            }
                            cx.notify();
                        }))
                        .child(div().text_size(sp(11.)).text_color(p.dim).child("Start elevated through a scheduled task (one UAC prompt now, none later)")),
                    )
                })
                .when(!can_task, |d| {
                    d.child(div().text_size(sp(10.)).text_color(p.dim).child(
                        "Your Windows account is a standard account and elevates with another account's password, so FrameKit asks once per start. Your profiles and settings stay in your own folder.",
                    ))
                })
                .child(div().text_size(sp(10.)).text_color(p.dim).child(format!("Running elevated: {}. FPS and frametimes come from DXGI/D3D9/DxgKrnl present events, the same data PresentMon uses. Nothing is injected into games.", if cs.elevated { "yes" } else { "no" }))),
        );

        // Overlay
        col = col.child(
            section("Overlay", p)
                .child(row("Show", p).child(segmented(
                    "vis",
                    vec![
                        (VisibilityMode::TargetFocused, "When game is focused".into()),
                        (VisibilityMode::Always, "Always".into()),
                    ],
                    &s.visibility,
                    p,
                    cx,
                    |e, v, _, cx| {
                        e.settings.visibility = v;
                        e.settings_changed(cx);
                    },
                )))
                .child(row("Refresh", p).child(segmented(
                    "hz",
                    vec![(10u32, "10 Hz".into()), (30, "30 Hz".into()), (60, "60 Hz".into()), (120, "120 Hz".into())],
                    &s.overlay_hz,
                    p,
                    cx,
                    |e, v, _, cx| {
                        e.settings.overlay_hz = v;
                        e.settings_changed(cx);
                    },
                )))
                .child(row("Size", p).child(segmented(
                    "ovl-scale",
                    std::iter::once((0u32, "Auto".into()))
                        .chain(OVERLAY_SCALES.into_iter().map(|v| ((v * 100.0).round() as u32, format!("{:.0} %", v * 100.0).into())))
                        .collect(),
                    &((s.overlay_scale * 100.0).round() as u32),
                    p,
                    cx,
                    |e, v, _, cx| {
                        e.settings.overlay_scale = v as f32 / 100.0;
                        e.settings_changed(cx);
                    },
                )))
                .child(div().text_size(sp(10.)).text_color(p.dim).child(
                    "Auto draws the overlay in proportion to the game's resolution (a layout designed at 1080p keeps its look at 1440p or 4K). A percentage draws it at a fixed size.",
                ))
                .child(
                    row("Hotkey", p)
                        .child(button(
                            "hotkey",
                            if self.recording_hotkey && self.hotkey_slot == HotkeySlot::Toggle {
                                "Press a key combination…".to_string()
                            } else {
                                s.toggle_hotkey.label()
                            },
                            p,
                            self.recording_hotkey && self.hotkey_slot == HotkeySlot::Toggle,
                            cx,
                            |e, w, cx| {
                                e.recording_hotkey = true;
                                e.hotkey_slot = HotkeySlot::Toggle;
                                w.focus(&e.focus, cx);
                                cx.notify();
                            },
                        ))
                        .child(div().text_size(sp(10.)).text_color(p.dim).child("Show/hide in game")),
                )
                .when_some(st.hotkey_error.clone(), |d, err| {
                    d.child(div().text_size(sp(11.)).text_color(p.warn).child(err))
                })
                .child(
                    row("Record", p)
                        .child(button(
                            "rec-hotkey",
                            if self.recording_hotkey && self.hotkey_slot == HotkeySlot::Record {
                                "Press a key combination…".to_string()
                            } else {
                                s.record_hotkey.label()
                            },
                            p,
                            self.recording_hotkey && self.hotkey_slot == HotkeySlot::Record,
                            cx,
                            |e, w, cx| {
                                e.recording_hotkey = true;
                                e.hotkey_slot = HotkeySlot::Record;
                                w.focus(&e.focus, cx);
                                cx.notify();
                            },
                        ))
                        .child(div().text_size(sp(10.)).text_color(p.dim).child("Start/stop a benchmark recording (CSV)")),
                )
                .when_some(st.record_hotkey_error.clone(), |d, err| {
                    d.child(div().text_size(sp(11.)).text_color(p.warn).child(err))
                })
                .child(
                    row("Auto-detect", p)
                        .child(toggle("s-auto", s.auto_detect_games, p, cx, |e, on, _, cx| {
                            e.settings.auto_detect_games = on;
                            e.settings_changed(cx);
                        }))
                        .child(
                            div()
                                .text_size(sp(11.))
                                .text_color(p.dim)
                                .child("Attach to the focused game when no target is fixed"),
                        ),
                )
                .child(
                    row("Profiles", p)
                        .child(toggle("s-switch", s.auto_switch_profiles, p, cx, |e, on, _, cx| {
                            e.settings.auto_switch_profiles = on;
                            e.settings_changed(cx);
                        }))
                        .child(div().text_size(sp(11.)).text_color(p.dim).child("Switch profile automatically per game")),
                ),
        );

        // Sensors
        let gpus = cs.gpus.clone();
        let mut gpu_opts: Vec<(Option<usize>, SharedString)> = Vec::new();
        if gpus.len() > 1 {
            gpu_opts.push((None, "Auto".into()));
        }
        for (i, g) in gpus.iter().enumerate() {
            gpu_opts.push((
                Some(i),
                SharedString::from(format!("{i}: {}", g.replace("NVIDIA GeForce ", "").replace("AMD Radeon", "Radeon"))),
            ));
        }
        // With a single adapter, "Auto" and that adapter are the same.
        let gpu_current = if gpus.len() > 1 { s.gpu } else { Some(0) };
        let cpu_label = s
            .cpu_temp_sensor
            .clone()
            .map(|id| self.shared.telemetry.read().sensor(&id).map(|si| si.label.clone()).unwrap_or(id))
            .unwrap_or_else(|| "Automatic".into());
        let prov = |a: &Option<Availability>| match a {
            Some(Availability::Available) => ("connected", p.accent),
            Some(_) => ("not running", p.dim),
            None => ("off", p.dim),
        };
        let (hw_t, hw_c) = prov(&cs.hwinfo);
        let (lhm_t, lhm_c) = prov(&cs.lhm);
        col = col.child(
            section("Sensors", p)
                .when(!gpu_opts.is_empty(), |d| {
                    d.child(row("GPU", p).child(segmented("gpu", gpu_opts, &gpu_current, p, cx, |e, v, _, cx| {
                        e.settings.gpu = if e.shared.collector_status.read().gpus.len() > 1 { v } else { None };
                        e.settings_changed(cx);
                    })))
                    .when(gpus.len() > 1 && s.gpu.is_none(), |d| {
                        d.child(div().text_size(sp(10.)).text_color(p.dim).child(format!(
                            "Auto uses {} (the GPU games render on).",
                            gpus.get(cs.auto_gpu).cloned().unwrap_or_default()
                        )))
                    })
                })
                .child(row("CPU temp", p).child(dropdown("cputemp", cpu_label, p, cx, |e, at, _, cx| {
                    e.popover = Some(Popover { kind: PopKind::CpuTemp, at });
                    cx.notify();
                })))
                .child(row("Interval", p).child(segmented("intv", vec![(250u32, "250 ms".into()), (500, "500 ms".into()), (1000, "1 s".into()), (2000, "2 s".into())], &s.sensor_interval_ms, p, cx, |e, v, _, cx| {
                    e.settings.sensor_interval_ms = v;
                    e.settings_changed(cx);
                })))
                .child(row("HWiNFO", p).child(toggle("s-hw", s.enable_hwinfo, p, cx, |e, on, _, cx| {
                    e.settings.enable_hwinfo = on;
                    e.settings_changed(cx);
                })).child(pill(hw_t, hw_c)))
                .child(row("LibreHM", p).child(toggle("s-lhm", s.enable_lhm, p, cx, |e, on, _, cx| {
                    e.settings.enable_lhm = on;
                    e.settings_changed(cx);
                })).child(pill(lhm_t, lhm_c)))
                .when_some(cs.laptop.clone(), |d, (model, a)| {
                    let (text, color) = match &a {
                        Availability::Available => ("reading CPU/GPU temperature and fans".to_string(), p.accent),
                        Availability::NeedsElevation(m) | Availability::NeedsProvider(m) | Availability::Unsupported(m) => (m.clone(), p.warn),
                        #[allow(unreachable_patterns)]
                        _ => ("unavailable".to_string(), p.dim),
                    };
                    d.child(row("Laptop", p).child(div().text_size(sp(11.)).text_color(p.muted).child(model)).child(pill("firmware", if matches!(a, Availability::Available) { p.accent } else { p.dim })))
                        .child(div().text_size(sp(10.)).text_color(color).child(text))
                })
                .child(div().text_size(sp(10.)).text_color(p.dim).child("HWiNFO (Settings → Shared Memory Support) and LibreHardwareMonitor are optional extra sources, e.g. for GPU hotspot, GPU power in watts on AMD/Intel, fans and voltages. GPU temperature and clocks work without them on WDDM 2.4+ drivers.")),
        );

        // Built-in CPU temperature / power (PawnIO)
        let driver = framekit_native::pawnio::driver_installed();
        let modules = framekit_native::pawnio::modules_present();
        let (pt, pc) = match &cs.pawnio {
            Some(Ok(())) => ("Running: CPU temperature and package power are read directly.".to_string(), p.accent),
            Some(Err(e)) => (e.clone(), p.warn),
            None => ("Starting…".to_string(), p.dim),
        };
        let running = matches!(cs.pawnio, Some(Ok(())));
        col = col.child(
            section("CPU temperature & power", p)
                .child(div().text_size(sp(12.)).text_color(pc).child(pt))
                .when(!running, |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(sp(6.))
                            .child(div().text_size(sp(11.)).text_color(p.muted).child("Windows has no API for CPU temperature (CPU power comes from the Windows energy meter on Windows 11; supported gaming laptops also report temperature through their firmware). FrameKit reads the CPU's thermal and energy registers through PawnIO, the signed open-source driver LibreHardwareMonitor uses. Its modules only allow reading those registers."))
                            .child(
                                hstack()
                                    .child(pill(if driver { "1. Driver installed" } else { "1. Driver missing" }, if driver { p.accent } else { p.warn }))
                                    .when(!driver, |d| {
                                        d.child(button("pawn-drv", "Install PawnIO", p, true, cx, |e, window, cx| {
                                            e.notify("Downloading the PawnIO installer…");
                                            cx.notify();
                                            cx.spawn_in(window, async move |this, cx| {
                                                let res = cx
                                                    .background_executor()
                                                    .spawn(async { framekit_native::pawnio::start_driver_install() })
                                                    .await;
                                                let _ = this.update_in(cx, |e, _, cx| {
                                                    match res {
                                                        Ok(()) => e.notify("The PawnIO installer opened. Confirm the installation there; FrameKit picks the driver up automatically."),
                                                        Err(err) => e.notify_error(err),
                                                    }
                                                    cx.notify();
                                                });
                                            })
                                            .detach();
                                        }))
                                    }),
                            )
                            .child(
                                hstack()
                                    .child(pill(if modules { "2. Modules present" } else { "2. Modules missing" }, if modules { p.accent } else { p.warn }))
                                    .when(!modules, |d| {
                                        d.child(button("pawn-mod", "Download signed modules (83 KB)", p, driver, cx, |e, _, cx| {
                                            match framekit_native::pawnio::download_modules() {
                                                Ok(dir) => e.notify(format!("Modules saved to {}", dir.display())),
                                                Err(err) => e.notify_error(err),
                                            }
                                            cx.notify();
                                        }))
                                    }),
                            )
                            .child(pill(if cs.elevated { "3. Running as administrator" } else { "3. Needs administrator" }, if cs.elevated { p.accent } else { p.warn }))
                            .child(div().text_size(sp(10.)).text_color(p.dim).child(format!(
                                "Driver: official signed installer {} from github.com/namazso/PawnIO.Setup (pawnio.eu), checksum-verified. Modules: official signed release {} from github.com/namazso/PawnIO.Modules (LGPL-2.1).",
                                framekit_native::pawnio::DRIVER_RELEASE,
                                framekit_native::pawnio::MODULES_RELEASE
                            ))),
                    )
                }),
        );

        // Updates
        let current = crate::update::version_label(crate::update::current_version());
        let (utext, ucolor) = match &self.update {
            Some(r) => (format!("FrameKit {current}. Version {} is available.", r.tag), p.accent),
            None => (format!("FrameKit {current}"), p.muted),
        };
        let has_update = self.update.is_some();
        col = col.child(
            section("Updates", p)
                .child(div().text_size(sp(12.)).text_color(ucolor).child(utext))
                .child(
                    row("Check", p)
                        .child(toggle("s-upd", s.check_updates, p, cx, |e, on, _, cx| {
                            e.settings.check_updates = on;
                            e.settings_changed(cx);
                        }))
                        .child(
                            div()
                                .text_size(sp(11.))
                                .text_color(p.dim)
                                .child("Look for new versions on GitHub and ask before updating"),
                        ),
                )
                .child(hstack().child(button(
                    "upd-now",
                    if has_update { "Update…" } else { "Check now" },
                    p,
                    has_update,
                    cx,
                    |e, window, cx| {
                        if e.update.is_some() {
                            e.modal = Some(Modal::Update);
                            cx.notify();
                        } else {
                            e.check_for_update(true, window, cx);
                        }
                    },
                ))),
        );

        // Diagnostics (opt-in)
        col = col.child(
            section("Diagnostics", p)
                .child(
                    row("Help", p)
                        .child(toggle("s-diag", s.share_diagnostics, p, cx, |e, on, _, cx| {
                            e.settings.share_diagnostics = on;
                            e.settings_changed(cx);
                        }))
                        .child(
                            div()
                                .text_size(sp(11.))
                                .text_color(p.dim)
                                .child("Suggest a hardware report when a sensor or FPS doesn't work on this PC"),
                        ),
                )
                .child(div().text_size(sp(10.)).text_color(p.dim).child(
                    "The report lists FrameKit's version, Windows build, PC model, CPU, GPUs and which sensors and FPS sources work. It is never sent automatically: you review it and submit it as a GitHub issue yourself. No names or file paths are included.",
                ))
                .when(s.share_diagnostics, |d| {
                    d.child(hstack().child(button("diag-open", "View report…", p, false, cx, |e, _, cx| e.open_diagnostics(None, cx))))
                }),
        );

        // App
        col = col.child(
            section("Application", p)
                .child(
                    row("Tray", p)
                        .child(toggle("s-tray", s.minimize_to_tray, p, cx, |e, on, _, cx| {
                            e.settings.minimize_to_tray = on;
                            e.settings_changed(cx);
                        }))
                        .child(
                            div()
                                .text_size(sp(11.))
                                .text_color(p.dim)
                                .child("Closing the window keeps FrameKit running in the tray"),
                        ),
                )
                .child(
                    row("Start", p)
                        .child(toggle("s-min", s.start_minimized, p, cx, |e, on, _, cx| {
                            e.settings.start_minimized = on;
                            e.settings_changed(cx);
                        }))
                        .child(div().text_size(sp(11.)).text_color(p.dim).child("Start in the tray")),
                )
                .child(
                    row("Login", p)
                        .child(toggle("s-autostart", self.autostart, p, cx, |e, on, _, cx| e.set_autostart(on, cx)))
                        .child(div().text_size(sp(11.)).text_color(p.dim).child(if self.settings.run_as_admin {
                            "Start with Windows, in the tray, without an administrator prompt (one prompt when turning it on)"
                        } else {
                            "Start with Windows, in the tray"
                        })),
                ),
        );

        // Measured overhead
        col = col.child(
            section("Measured overhead", p).child(
                div()
                    .flex()
                    .flex_col()
                    .gap(sp(3.))
                    .font_family(MONO)
                    .text_size(sp(11.))
                    .text_color(p.muted)
                    .child(format!(
                        "Overlay render   {:.3} ms avg · {:.3} ms max · {:.1} frames/s",
                        st.render_ms_avg, st.render_ms_max, st.render_fps
                    ))
                    .child(format!("Sensor sampling  {:.2} ms per sample", cs.sample_ms))
                    .child(format!(
                        "Process CPU      {}",
                        tel_cpu.map(|c| format!("{c:.2}% of one core")).unwrap_or_else(|| "—".into())
                    ))
                    .child(format!(
                        "Working set      {}",
                        tel_mem.map(|m| format!("{:.1} MB", m / 1048576.0)).unwrap_or_else(|| "—".into())
                    ))
                    .child(
                        div()
                            .text_color(p.dim)
                            .font_family(crate::theme::SANS)
                            .text_size(sp(10.))
                            .child("Measured live in this process. The overlay redraws only when values change and stops rendering while hidden."),
                    ),
            ),
        );
        col = col.child(
            section("Reset", p).child(
                hstack()
                    .gap(sp(10.))
                    .child(button("s-reset", "Reset settings…", p, false, cx, |e, w, cx| e.confirm_reset_settings(w, cx)))
                    .child(
                        div()
                            .text_size(sp(10.))
                            .text_color(p.dim)
                            .child("Restores every setting to its default. Profiles, their game assignments and the chosen game stay."),
                    ),
            ),
        );
        col.into_any_element()
    }

    fn sensors_body(&mut self, p: Pal, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let search = self.input("search_sensor", window, cx);
        let q = self.input_text("search_sensor", cx).to_lowercase();
        // Copy only what the list shows: cloning the whole telemetry would copy every sensor's history buffer.
        let (mut sensors, values, texts) = {
            let t = self.shared.telemetry.read();
            (t.sensors.clone(), t.values.clone(), t.texts.clone())
        };
        let can_assign = self.selected().and_then(|n| n.widget()).and_then(|w| w.source()).is_some();
        let mut rows = div().flex().flex_col();
        let mut last = None;
        sensors.sort_by_key(|s| (category_order(s.category), s.device.clone().unwrap_or_default()));
        let total = sensors.len();
        let live = sensors.iter().filter(|s| s.availability.is_available()).count();
        for (i, s) in sensors.into_iter().enumerate() {
            if !q.is_empty()
                && !(s.id.to_lowercase().contains(&q)
                    || s.label.to_lowercase().contains(&q)
                    || s.source.to_lowercase().contains(&q)
                    || s.device.as_deref().unwrap_or("").to_lowercase().contains(&q))
            {
                continue;
            }
            let cat = (s.category, s.device.clone());
            if last.as_ref() != Some(&cat) {
                rows = rows.child(div().px(sp(14.)).pt(sp(10.)).pb(sp(3.)).text_size(sp(10.)).text_color(p.dim).child(format!(
                    "{}{}",
                    s.category.label().to_uppercase(),
                    s.device.as_ref().map(|d| format!("  ·  {d}")).unwrap_or_default()
                )));
                last = Some(cat);
            }
            let value = if s.text {
                texts.get(&s.id).cloned().unwrap_or_else(|| "N/A".into())
            } else {
                let v = values.get(&s.id).copied();
                let f = framekit_core::format::format_value(v, s.unit, &Default::default());
                format!("{}{}", f.number, f.unit)
            };
            let (status, color) = match &s.availability {
                Availability::Available if value != "N/A" => ("Live", p.accent),
                Availability::Available => ("No data", p.dim),
                Availability::Waiting(_) => ("Waiting", p.dim),
                Availability::NeedsElevation(_) => ("Needs admin", p.warn),
                Availability::NeedsProvider(_) => ("Needs provider", p.warn),
                Availability::Unsupported(_) => ("Unsupported", p.danger),
            };
            let reason = s.availability.reason().to_string();
            let id = s.id.clone();
            rows = rows.child(
                div()
                    .id(SharedString::from(format!("sen-{i}")))
                    .flex()
                    .items_center()
                    .gap(sp(10.))
                    .px(sp(14.))
                    .min_h(sp(26.))
                    .text_size(sp(12.))
                    .hover(|st| st.bg(p.hover))
                    .child(
                        div()
                            .w(sp(230.))
                            .flex_none()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(s.label.clone()),
                    )
                    .child(
                        div()
                            .w(sp(180.))
                            .flex_none()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .font_family(MONO)
                            .text_size(sp(11.))
                            .text_color(p.dim)
                            .child(s.id.clone()),
                    )
                    .child(
                        div()
                            .w(sp(150.))
                            .flex_none()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(sp(11.))
                            .text_color(p.muted)
                            .child(s.source.clone()),
                    )
                    .child(div().w(sp(110.)).flex_none().font_family(MONO).child(value))
                    .child(pill(status, color))
                    .child(
                        div()
                            .flex_1()
                            .min_w(sp(0.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(sp(10.))
                            .text_color(p.dim)
                            .child(reason),
                    )
                    .when(can_assign && !s.text, |d| {
                        d.child(button(SharedString::from(format!("use-{i}")), "Use", p, false, cx, move |e, w, cx| {
                            e.set_metric(&crate::editor::MetricField::Source, &id, w, cx);
                            e.notify(format!("Widget now shows {id}"));
                        }))
                    }),
            );
        }
        div()
            .flex()
            .flex_col()
            .child(
                hstack()
                    .px(sp(14.))
                    .py(sp(8.))
                    .border_b_1()
                    .border_color(p.border)
                    .child(icon("search", 13., p.dim))
                    .child(div().w(sp(320.)).child(field(&search, p, false)))
                    .child(div().text_size(sp(11.)).text_color(p.dim).child(format!("{live} of {total} sensors live"))),
            )
            .child(rows)
            .child(div().p(sp(14.)).text_size(sp(10.)).text_color(p.dim).child("Ids can be used in any widget, expression or text template. gpu.* refers to the GPU selected in Settings; gpu0.*, gpu1.* address a specific adapter."))
            .into_any_element()
    }
}

fn category_order(c: Category) -> u8 {
    match c {
        Category::Frames => 0,
        Category::Gpu => 1,
        Category::Cpu => 2,
        Category::Memory => 3,
        Category::Disk => 4,
        Category::Network => 5,
        Category::System => 6,
        Category::Provider => 7,
    }
}

#[allow(dead_code)]
fn _h(c: framekit_core::Color) -> Hsla {
    hsla(c)
}
