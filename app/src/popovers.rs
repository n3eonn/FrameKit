//! Dropdown panels: target picker, profiles, metric picker, fonts, colors, menus.

use framekit_core::format::{ByteScale, UnitMode};
use framekit_core::icons::IconKind;
use framekit_core::metrics::{Availability, Category, CATALOG};
use framekit_core::model::*;
use framekit_core::ops::Reorder;
use framekit_core::presets::LayoutPreset;
use framekit_core::profile::TargetMatch;
use framekit_core::Color;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::editor::{ColorField, Editor, MetricField, PopKind};
use crate::theme::{hsla, Pal, MONO};
use crate::ui::*;

pub fn set_color(e: &mut Editor, field: &ColorField, c: Option<Color>, cx: &mut Context<Editor>) {
    if *field == ColorField::Accent {
        if let Some(c) = c {
            e.settings.accent = c;
            crate::theme::apply(e.settings.editor_theme, c, cx);
            e.settings_changed(cx);
        }
        return;
    }
    let Some(id) = e.selected().map(|n| n.id) else { return };
    let field = field.clone();
    e.edit(cx, move |d, _| {
        let Some(n) = d.node_mut(id) else { return false };
        match &field {
            ColorField::Background => n.style.background = c,
            ColorField::Border => n.style.border = c,
            _ => {
                let Some(w) = n.widget_mut() else { return false };
                match (&field, w) {
                    (ColorField::TextColor, Widget::Value { text, .. } | Widget::Text { text, .. }) => text.color = c.unwrap_or(text.color),
                    (ColorField::UnitColor, Widget::Value { unit_color, .. }) => *unit_color = c,
                    (ColorField::Primary, w) => {
                        if let (Some(slot), Some(c)) = (w.primary_color_mut(), c) {
                            *slot = c;
                        }
                    }
                    (ColorField::Fill, Widget::Graph { fill, .. }) => *fill = c,
                    (ColorField::Track, Widget::Progress { track, .. } | Widget::Gauge { track, .. }) => *track = c.unwrap_or(*track),
                    (ColorField::Track, Widget::BarChart { track, .. }) => *track = c,
                    (ColorField::Grid, Widget::Graph { grid_color, .. }) => *grid_color = c.unwrap_or(Color::TRANSPARENT),
                    (ColorField::Rule(i), w) => {
                        if let (Some(r), Some(c)) = (w.rules_mut().and_then(|r| r.get_mut(*i)), c) {
                            r.color = c;
                        }
                    }
                    _ => return false,
                }
            }
        }
        true
    });
}

fn current_color(e: &Editor, field: &ColorField) -> Option<Color> {
    if *field == ColorField::Accent {
        return Some(e.settings.accent);
    }
    let n = e.selected()?;
    let w = n.widget();
    match field {
        ColorField::Background => n.style.background,
        ColorField::Border => n.style.border,
        ColorField::TextColor => match w? {
            Widget::Value { text, .. } | Widget::Text { text, .. } => Some(text.color),
            _ => None,
        },
        ColorField::UnitColor => match w? {
            Widget::Value { unit_color, .. } => *unit_color,
            _ => None,
        },
        ColorField::Fill => match w? {
            Widget::Graph { fill, .. } => *fill,
            _ => None,
        },
        _ => None,
    }
}

const SWATCHES: [u32; 24] = [
    0xFFFFFF, 0xE6E8EB, 0x9097A1, 0x5F6670, 0x2A2D33, 0x15171A, 0x0E1013, 0x000000, 0x4ADE80, 0x22C55E, 0x34D399, 0x2DD4BF, 0x60A5FA, 0x3B82F6, 0xA78BFA,
    0x8B5CF6, 0xF472B6, 0xF87171, 0xEF4444, 0xFB923C, 0xFBBF24, 0xFACC15, 0xA3E635, 0x38BDF8,
];

impl Editor {
    pub fn render_popover(&mut self, p: Pal, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pop = self.popover.clone()?;
        let content: AnyElement = match &pop.kind {
            PopKind::Target => self.pop_target(p, window, cx),
            PopKind::Profile => self.pop_profile(p, cx),
            PopKind::NewProfile => self.pop_new_profile(p, cx),
            PopKind::OverlayStyle => self.pop_overlay_style(p, cx),
            PopKind::Metric(f) => self.pop_metric(f.clone(), p, window, cx),
            PopKind::Font => self.pop_font(p, window, cx),
            PopKind::Weight => self.pop_weight(p, cx),
            PopKind::Color(f) => self.pop_color(f.clone(), p, window, cx),
            PopKind::Icon => self.pop_icon(p, cx),
            PopKind::Context => self.pop_context(p, cx),
            PopKind::RuleOp(i) => self.pop_rule_op(*i, p, cx),
            PopKind::CpuTemp => self.pop_cpu_temp(p, cx),
            PopKind::Decimals => self.pop_decimals(p, cx),
            PopKind::UnitMode => self.pop_unit_mode(p, window, cx),
            PopKind::ByteScale => self.pop_byte_scale(p, cx),
        };
        Some(
            deferred(
                div()
                    .id("popover-backdrop")
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|e, _: &MouseDownEvent, _, cx| {
                            e.popover = None;
                            cx.notify();
                        }),
                    )
                    .child(
                        anchored().position(pop.at).snap_to_window_with_margin(sp(8.)).child(
                            div()
                                .id("popover")
                                .occlude()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .child(content),
                        ),
                    ),
            )
            .with_priority(10)
            .into_any_element(),
        )
    }

    fn close_popover(&mut self, cx: &mut Context<Self>) {
        self.popover = None;
        cx.notify();
    }

    fn pop_target(&mut self, p: Pal, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let search = self.input("search_target", window, cx);
        let q = self.input_text("search_target", cx).to_lowercase();
        let cur = self.settings.target.clone();
        let presenting = self.shared.collector_status.read().presenting.clone();
        let rows: Vec<_> = self
            .targets
            .iter()
            .filter(|t| q.is_empty() || t.info.title.to_lowercase().contains(&q) || t.info.exe_name.to_lowercase().contains(&q))
            .cloned()
            .collect();
        let mut list = div().flex().flex_col().gap(sp(1.));
        let auto = self.settings.auto_detect_games;
        list = list.child(
            hstack()
                .px(sp(8.))
                .h(sp(30.))
                .child(div().flex_1().text_size(sp(12.)).child("Auto-detect games"))
                .child(toggle("auto-detect", auto, p, cx, |e, on, _, cx| {
                    e.settings.auto_detect_games = on;
                    e.settings_changed(cx);
                })),
        );
        list = list.child(menu_item("t-none", "No fixed target", p, cur.is_none(), cx, |e, _, cx| e.set_target(None, cx)));
        let section = |title: &str, list: Div| {
            list.child(
                div()
                    .px(sp(8.))
                    .pt(sp(8.))
                    .pb(sp(2.))
                    .text_size(sp(10.))
                    .text_color(p.dim)
                    .child(title.to_uppercase()),
            )
        };
        let games: Vec<_> = rows.iter().filter(|r| r.info.likely_game).cloned().collect();
        let others: Vec<_> = rows.iter().filter(|r| !r.info.likely_game).cloned().collect();
        for (title, group) in [("Games", games), ("Windows", others)] {
            if group.is_empty() {
                continue;
            }
            list = section(title, list);
            for (i, r) in group.into_iter().enumerate() {
                let active = cur
                    .as_ref()
                    .is_some_and(|c| c.monitor.is_none() && c.exe.eq_ignore_ascii_case(&r.info.exe_name));
                let fps = presenting.iter().find(|x| x.0 == r.info.pid).map(|x| x.1);
                let tm = TargetMatch {
                    exe: r.info.exe_name.to_lowercase(),
                    title: r.info.title.clone(),
                    monitor: None,
                };
                list = list.child(
                    div()
                        .id(SharedString::from(format!("t-{title}-{i}")))
                        .flex()
                        .items_center()
                        .gap(sp(8.))
                        .px(sp(8.))
                        .py(sp(5.))
                        .rounded(sp(4.))
                        .cursor_pointer()
                        .when(active, |d| d.bg(p.accent_soft))
                        .hover(|s| s.bg(p.hover))
                        .child(match &r.icon {
                            Some(img_src) => img(ImageSource::Render(img_src.clone())).size(sp(20.)).flex_none().into_any_element(),
                            None => icon("app-window", 18., p.dim).into_any_element(),
                        })
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w(sp(0.))
                                .child(
                                    div()
                                        .text_size(sp(12.))
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .child(r.info.title.clone()),
                                )
                                .child(div().text_size(sp(10.)).text_color(p.dim).font_family(MONO).child(format!(
                                    "{}  ·  pid {}  ·  {}×{}{}",
                                    r.info.exe_name,
                                    r.info.pid,
                                    r.info.client.w,
                                    r.info.client.h,
                                    if r.info.fullscreen { "  ·  fullscreen" } else { "" }
                                ))),
                        )
                        .when_some(fps, |d, f| d.child(pill(format!("{f} presents/s"), p.accent)))
                        .on_click(cx.listener(move |e, _: &ClickEvent, _, cx| e.set_target(Some(tm.clone()), cx))),
                );
            }
        }
        list = section("Monitors", list);
        for m in self.monitors.clone() {
            let active = cur.as_ref().and_then(|c| c.monitor) == Some(m.index as u32);
            let label = format!(
                "Monitor {}  ·  {}×{}{}",
                m.index + 1,
                m.rect.w,
                m.rect.h,
                if m.primary { "  ·  primary" } else { "" }
            );
            list = list.child(menu_item(
                SharedString::from(format!("m-{}", m.index)),
                label,
                p,
                active,
                cx,
                move |e, _, cx| {
                    e.set_target(
                        Some(TargetMatch {
                            monitor: Some(m.index as u32),
                            ..Default::default()
                        }),
                        cx,
                    )
                },
            ));
        }
        panel(p)
            .w(sp(420.))
            .child(div().p(sp(4.)).child(hstack().child(icon("search", 13., p.dim)).child(field(&search, p, false))))
            .child(div().id("target-list").max_h(sp(460.)).overflow_y_scroll().child(list))
            .child(div().px(sp(8.)).py(sp(6.)).text_size(sp(10.)).text_color(p.dim).child("Windowed and borderless games are supported. Exclusive fullscreen games show the overlay only when Windows runs them through fullscreen optimizations."))
            .into_any_element()
    }

    fn pop_profile(&mut self, p: Pal, cx: &mut Context<Self>) -> AnyElement {
        let mut list = div().flex().flex_col();
        for (i, pr) in self.profiles.iter().enumerate() {
            let label = if pr.games.is_empty() {
                pr.name.clone()
            } else {
                format!("{}  ·  {}", pr.name, pr.games.join(", "))
            };
            list = list.child(menu_item(
                SharedString::from(format!("prof-{i}")),
                label,
                p,
                i == self.active,
                cx,
                move |e, w, cx| {
                    e.popover = None;
                    e.switch_profile(i, w, cx);
                },
            ));
        }
        panel(p)
            .w(sp(280.))
            .child(div().id("profiles").max_h(sp(320.)).overflow_y_scroll().child(list))
            .child(menu_sep(p))
            .child(menu_item("p-new", "New profile from preset…", p, false, cx, |e, _, cx| {
                if let Some(pp) = e.popover.as_mut() {
                    pp.kind = PopKind::NewProfile;
                }
                cx.notify();
            }))
            .child(menu_item("p-style", "Overlay style…", p, false, cx, |e, _, cx| {
                if let Some(pp) = e.popover.as_mut() {
                    pp.kind = PopKind::OverlayStyle;
                }
                cx.notify();
            }))
            .child(menu_item("p-dup", "Duplicate", p, false, cx, |e, w, cx| {
                e.popover = None;
                e.duplicate_profile(w, cx)
            }))
            .child(menu_item("p-imp", "Import…", p, false, cx, |e, w, cx| {
                e.popover = None;
                e.import_profile(w, cx)
            }))
            .child(menu_item("p-exp", "Export…", p, false, cx, |e, w, cx| {
                e.popover = None;
                e.export_profile(w, cx)
            }))
            .child(menu_sep(p))
            .child(menu_item("p-del", "Delete profile…", p, false, cx, |e, w, cx| {
                e.popover = None;
                e.confirm_delete_profile(w, cx)
            }))
            .into_any_element()
    }

    fn pop_overlay_style(&mut self, p: Pal, cx: &mut Context<Self>) -> AnyElement {
        use framekit_core::styles::OverlayStyle;
        let mut list = panel(p).w(sp(300.)).child(
            div()
                .px(sp(8.))
                .py(sp(4.))
                .text_size(sp(10.))
                .text_color(p.dim)
                .child("RESTYLE THIS PROFILE  ·  HOVER TO PREVIEW"),
        );
        for style in OverlayStyle::ALL {
            let c = style.colors();
            let dots = div()
                .flex()
                .gap(sp(3.))
                .child(
                    div()
                        .size(sp(14.))
                        .rounded(sp(3.))
                        .bg(hsla(c.card.with_alpha(255)))
                        .border_1()
                        .border_color(p.border_strong),
                )
                .children(c.series[..3].iter().map(|s| div().size(sp(10.)).rounded_full().bg(hsla(*s))));
            list = list.child(
                div()
                    .id(SharedString::from(format!("style-{}", style.label())))
                    .flex()
                    .items_center()
                    .gap(sp(10.))
                    .px(sp(8.))
                    .py(sp(6.))
                    .rounded(sp(4.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .child(dots)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(div().text_size(sp(12.)).text_color(p.text).child(style.label()))
                            .child(div().text_size(sp(10.)).text_color(p.dim).child(style.description())),
                    )
                    .on_hover(cx.listener(move |e, hovered: &bool, _, cx| {
                        if *hovered {
                            e.style_preview = Some(style);
                        } else if e.style_preview == Some(style) {
                            e.style_preview = None;
                        }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |e, _: &ClickEvent, _, cx| e.apply_overlay_style(style, cx))),
            );
        }
        list.child(menu_sep(p))
            .child(
                div()
                    .px(sp(8.))
                    .py(sp(4.))
                    .text_size(sp(10.))
                    .text_color(p.dim)
                    .child("Threshold colors (e.g. red when hot) are kept. Ctrl+Z undoes it."),
            )
            .into_any_element()
    }

    fn pop_new_profile(&mut self, p: Pal, cx: &mut Context<Self>) -> AnyElement {
        let mut list = panel(p)
            .w(sp(260.))
            .child(div().px(sp(8.)).py(sp(4.)).text_size(sp(10.)).text_color(p.dim).child("START FROM"));
        for (i, preset) in LayoutPreset::ALL.into_iter().enumerate() {
            list = list.child(menu_item(
                SharedString::from(format!("np-{i}")),
                preset.label(),
                p,
                false,
                cx,
                move |e, w, cx| {
                    e.popover = None;
                    e.new_profile(preset, w, cx)
                },
            ));
        }
        list.into_any_element()
    }

    fn pop_metric(&mut self, f: MetricField, p: Pal, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let search = self.input("search_metric", window, cx);
        let q = self.input_text("search_metric", cx).to_lowercase();
        // Standard metrics first, then every sensor the collectors report (devices, providers).
        let mut entries: Vec<(String, String, String, Option<Availability>, String)> = Vec::new();
        self.telemetry_snapshot(|t| {
            let fmt = |id: &str| {
                let v = t.values.get(id).copied();
                let unit = framekit_core::metrics::MetricSource::unit(t, id);
                if let Some(s) = t.texts.get(id) {
                    return s.clone();
                }
                let f = framekit_core::format::format_value(v, unit, &Default::default());
                format!("{}{}", f.number, f.unit)
            };
            for c in CATALOG.iter().filter(|c| !c.id.contains('*')) {
                let avail = t
                    .sensors
                    .iter()
                    .find(|s| s.id == c.id || s.id == c.id.replacen("gpu.", "gpu0.", 1))
                    .map(|s| s.availability.clone());
                entries.push((c.id.to_string(), c.label.to_string(), c.category.label().to_string(), avail, fmt(c.id)));
            }
            for s in &t.sensors {
                if entries.iter().any(|e| e.0 == s.id) {
                    continue;
                }
                let cat = if s.category == Category::Provider {
                    format!("{} · {}", s.source, s.device.clone().unwrap_or_default())
                } else {
                    format!("{} · {}", s.category.label(), s.device.clone().unwrap_or_default())
                };
                entries.push((s.id.clone(), s.label.clone(), cat, Some(s.availability.clone()), fmt(&s.id)));
            }
        });
        let entries: Vec<_> = entries
            .into_iter()
            .filter(|e| q.is_empty() || e.0.to_lowercase().contains(&q) || e.1.to_lowercase().contains(&q) || e.2.to_lowercase().contains(&q))
            .take(300)
            .collect();
        let mut list = div().flex().flex_col();
        let mut last_cat = String::new();
        for (i, (id, label, cat, avail, value)) in entries.into_iter().enumerate() {
            if cat != last_cat {
                list = list.child(
                    div()
                        .px(sp(8.))
                        .pt(sp(8.))
                        .pb(sp(2.))
                        .text_size(sp(10.))
                        .text_color(p.dim)
                        .child(cat.to_uppercase()),
                );
                last_cat = cat.clone();
            }
            let status = match &avail {
                Some(Availability::Available) | None => None,
                Some(a) => Some(a.short()),
            };
            let f2 = f.clone();
            let id2 = id.clone();
            list = list.child(
                div()
                    .id(SharedString::from(format!("met-{i}")))
                    .flex()
                    .items_center()
                    .gap(sp(8.))
                    .px(sp(8.))
                    .h(sp(26.))
                    .rounded(sp(4.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .child(
                        div()
                            .flex_1()
                            .min_w(sp(0.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(sp(12.))
                            .child(label),
                    )
                    .child(div().text_size(sp(10.)).text_color(p.dim).font_family(MONO).child(id.clone()))
                    .child(
                        div()
                            .w(sp(110.))
                            .flex_none()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(sp(11.))
                            .font_family(MONO)
                            .text_color(p.muted)
                            .child(value),
                    )
                    .when_some(status, |d, s| d.child(pill(s, p.warn)))
                    .on_click(cx.listener(move |e, _: &ClickEvent, w, cx| {
                        e.popover = None;
                        e.set_metric(&f2, &id2, w, cx);
                    })),
            );
        }
        panel(p)
            .w(sp(520.))
            .child(
                div()
                    .p(sp(4.))
                    .child(hstack().child(icon("search", 13., p.dim)).child(field(&search, p, false))),
            )
            .child(div().id("metric-list").max_h(sp(440.)).overflow_y_scroll().child(list))
            .into_any_element()
    }

    pub fn set_metric(&mut self, f: &MetricField, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(node) = self.selected().map(|n| n.id) else { return };
        let id = id.to_string();
        let f = f.clone();
        self.edit(cx, move |d, _| {
            let Some(w) = d.node_mut(node).and_then(|n| n.widget_mut()) else {
                return false;
            };
            match f {
                MetricField::Source => {
                    if let Some(s) = w.source_mut() {
                        s.metric = id.clone();
                    }
                }
                MetricField::BarSources => {
                    if let Widget::BarChart { sources, .. } = w {
                        let n = framekit_core::metrics::normalize_id(&id);
                        *sources = if n.contains('*') { n } else { id.clone() };
                    }
                }
            }
            true
        });
        self.sync_inputs(window, cx);
    }

    fn pop_font(&mut self, p: Pal, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let search = self.input("search_font", window, cx);
        let q = self.input_text("search_font", cx).to_lowercase();
        let fonts: Vec<String> = self
            .fonts
            .iter()
            .filter(|f| q.is_empty() || f.to_lowercase().contains(&q))
            .take(200)
            .cloned()
            .collect();
        let mut list = div().flex().flex_col();
        for (i, f) in fonts.into_iter().enumerate() {
            let f2 = f.clone();
            list = list.child(
                div()
                    .id(SharedString::from(format!("font-{i}")))
                    .px(sp(8.))
                    .h(sp(26.))
                    .flex()
                    .items_center()
                    .rounded(sp(4.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .font_family(SharedString::from(f.clone()))
                    .text_size(sp(13.))
                    .child(f.clone())
                    .on_click(cx.listener(move |e, _: &ClickEvent, _, cx| {
                        let Some(id) = e.selected().map(|n| n.id) else { return };
                        let fam = f2.clone();
                        e.popover = None;
                        e.edit(cx, |d, _| {
                            if let Some(t) = d.node_mut(id).and_then(|n| n.widget_mut()).and_then(|w| w.text_style_mut()) {
                                t.family = fam;
                            }
                            true
                        });
                    })),
            );
        }
        panel(p)
            .w(sp(280.))
            .child(div().p(sp(4.)).child(field(&search, p, false)))
            .child(div().id("font-list").max_h(sp(360.)).overflow_y_scroll().child(list))
            .into_any_element()
    }

    fn pop_weight(&mut self, p: Pal, cx: &mut Context<Self>) -> AnyElement {
        let mut list = panel(p).w(sp(160.));
        for (i, w) in [300u16, 400, 500, 600, 700, 800].into_iter().enumerate() {
            list = list.child(menu_item(
                SharedString::from(format!("w-{i}")),
                crate::props::weight_name(w),
                p,
                false,
                cx,
                move |e, _, cx| {
                    let Some(id) = e.selected().map(|n| n.id) else { return };
                    e.popover = None;
                    e.edit(cx, |d, _| {
                        if let Some(t) = d.node_mut(id).and_then(|n| n.widget_mut()).and_then(|w| w.text_style_mut()) {
                            t.weight = w;
                        }
                        true
                    });
                },
            ));
        }
        list.into_any_element()
    }

    fn pop_color(&mut self, f: ColorField, p: Pal, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let hex = self.input("color_hex", window, cx);
        let cur = current_color(self, &f);
        let nullable = matches!(
            f,
            ColorField::Background | ColorField::Border | ColorField::UnitColor | ColorField::Fill | ColorField::Track | ColorField::Grid
        );
        let mut grid = div().flex().flex_wrap().gap(sp(4.)).w(sp(216.));
        let accent = self.settings.accent;
        for (i, v) in std::iter::once(accent).chain(SWATCHES.iter().map(|v| Color::hex(*v))).enumerate() {
            let f2 = f.clone();
            grid = grid.child(
                div()
                    .id(SharedString::from(format!("sw-{i}")))
                    .size(sp(20.))
                    .rounded(sp(3.))
                    .bg(hsla(v))
                    .border_1()
                    .border_color(p.border_strong)
                    .cursor_pointer()
                    .hover(|s| s.border_color(p.text))
                    .on_click(cx.listener(move |e, _: &ClickEvent, _, cx| {
                        let a = current_color(e, &f2).map(|c| c.a).unwrap_or(255);
                        set_color(e, &f2, Some(v.with_alpha(if a == 0 { 255 } else { a })), cx);
                    })),
            );
        }
        let mut alpha_row = hstack();
        for (i, a) in [255u8, 224, 192, 128, 64, 0].into_iter().enumerate() {
            let f2 = f.clone();
            alpha_row = alpha_row.child(
                div()
                    .id(SharedString::from(format!("al-{i}")))
                    .px(sp(5.))
                    .h(sp(20.))
                    .flex()
                    .items_center()
                    .rounded(sp(3.))
                    .text_size(sp(10.))
                    .bg(p.bg)
                    .border_1()
                    .border_color(if cur.map(|c| c.a) == Some(a) { p.accent } else { p.border })
                    .cursor_pointer()
                    .child(format!("{}%", (a as u32 * 100 + 127) / 255))
                    .on_click(cx.listener(move |e, _: &ClickEvent, _, cx| {
                        let c = current_color(e, &f2).unwrap_or(Color::WHITE);
                        set_color(e, &f2, Some(c.with_alpha(a)), cx);
                    })),
            );
        }
        let f3 = f.clone();
        panel(p)
            .p(sp(8.))
            .gap(sp(8.))
            .child(
                hstack()
                    .child(
                        div()
                            .size(sp(24.))
                            .rounded(sp(4.))
                            .border_1()
                            .border_color(p.border_strong)
                            .bg(cur.map(hsla).unwrap_or(transparent_black())),
                    )
                    .child(field(&hex, p, true))
                    .child(
                        div()
                            .text_size(sp(10.))
                            .text_color(p.dim)
                            .child(cur.map(|c| c.to_hex()).unwrap_or_else(|| "none".into())),
                    ),
            )
            .child(div().text_size(sp(10.)).text_color(p.dim).child("Type #RRGGBB or #RRGGBBAA"))
            .child(grid)
            .child(alpha_row)
            .when(nullable, |d| {
                d.child(button("col-none", "No color", p, false, cx, move |e, _, cx| {
                    set_color(e, &f3, None, cx);
                }))
            })
            .into_any_element()
    }

    fn pop_icon(&mut self, p: Pal, cx: &mut Context<Self>) -> AnyElement {
        let mut list = panel(p).w(sp(200.));
        for (i, k) in IconKind::ALL.into_iter().enumerate() {
            list = list.child(menu_item(SharedString::from(format!("ic-{i}")), k.label(), p, false, cx, move |e, _, cx| {
                let Some(id) = e.selected().map(|n| n.id) else { return };
                e.popover = None;
                e.edit(cx, |d, _| {
                    if let Some(Widget::Icon { icon, .. }) = d.node_mut(id).and_then(|n| n.widget_mut()) {
                        *icon = k;
                    }
                    true
                });
            }));
        }
        list.into_any_element()
    }

    fn pop_context(&mut self, p: Pal, cx: &mut Context<Self>) -> AnyElement {
        let has = !self.selection.is_empty();
        let single_container = self.selected().is_some_and(|n| n.is_container());
        let mut m = panel(p).w(sp(220.));
        if has {
            m = m
                .child(menu_item("cx-dup", "Duplicate          Ctrl+D", p, false, cx, |e, w, cx| {
                    e.close_popover(cx);
                    e.duplicate_selection(w, cx)
                }))
                .child(menu_item("cx-copy", "Copy               Ctrl+C", p, false, cx, |e, _, cx| {
                    e.close_popover(cx);
                    e.copy_selection()
                }))
                .child(menu_item("cx-group", "Group              Ctrl+G", p, false, cx, |e, w, cx| {
                    e.close_popover(cx);
                    e.group_selection(w, cx)
                }))
                .when(single_container, |d| {
                    d.child(menu_item("cx-ungroup", "Ungroup     Ctrl+Shift+G", p, false, cx, |e, w, cx| {
                        e.close_popover(cx);
                        e.ungroup_selection(w, cx)
                    }))
                })
                .child(menu_sep(p))
                .child(menu_item("cx-front", "Bring to front     Ctrl+]", p, false, cx, |e, _, cx| {
                    e.close_popover(cx);
                    e.reorder_selection(Reorder::ToFront, cx)
                }))
                .child(menu_item("cx-fwd", "Bring forward      ]", p, false, cx, |e, _, cx| {
                    e.close_popover(cx);
                    e.reorder_selection(Reorder::Forward, cx)
                }))
                .child(menu_item("cx-bwd", "Send backward      [", p, false, cx, |e, _, cx| {
                    e.close_popover(cx);
                    e.reorder_selection(Reorder::Backward, cx)
                }))
                .child(menu_item("cx-back", "Send to back       Ctrl+[", p, false, cx, |e, _, cx| {
                    e.close_popover(cx);
                    e.reorder_selection(Reorder::ToBack, cx)
                }))
                .child(menu_sep(p))
                .child(menu_item("cx-del", "Delete             Del", p, false, cx, |e, w, cx| {
                    e.close_popover(cx);
                    e.delete_selection(w, cx)
                }));
        }
        if !self.clipboard.is_empty() {
            m = m.child(menu_item("cx-paste", "Paste              Ctrl+V", p, false, cx, |e, w, cx| {
                e.close_popover(cx);
                e.paste(w, cx)
            }));
        }
        m = m.child(menu_item("cx-all", "Select all         Ctrl+A", p, false, cx, |e, w, cx| {
            e.close_popover(cx);
            let all = e.doc().roots.clone();
            e.select(all, w, cx)
        }));
        m.into_any_element()
    }

    fn pop_rule_op(&mut self, i: usize, p: Pal, cx: &mut Context<Self>) -> AnyElement {
        let mut list = panel(p).w(sp(120.));
        for (k, op) in CompareOp::ALL.into_iter().enumerate() {
            list = list.child(menu_item(
                SharedString::from(format!("op-{k}")),
                format!("x {}", op.symbol()),
                p,
                false,
                cx,
                move |e, _, cx| {
                    let Some(id) = e.selected().map(|n| n.id) else { return };
                    e.popover = None;
                    e.edit(cx, |d, _| {
                        if let Some(r) = d
                            .node_mut(id)
                            .and_then(|n| n.widget_mut())
                            .and_then(|w| w.rules_mut())
                            .and_then(|r| r.get_mut(i))
                        {
                            r.op = op;
                        }
                        true
                    });
                },
            ));
        }
        list.into_any_element()
    }

    fn pop_cpu_temp(&mut self, p: Pal, cx: &mut Context<Self>) -> AnyElement {
        let sensors: Vec<(String, String, String)> = self
            .shared
            .telemetry
            .read()
            .sensors
            .iter()
            .filter(|s| s.category == Category::Provider && s.unit == framekit_core::metrics::Unit::Celsius)
            .map(|s| (s.id.clone(), s.label.clone(), s.device.clone().unwrap_or_default()))
            .collect();
        let cur = self.settings.cpu_temp_sensor.clone();
        let mut list = div()
            .flex()
            .flex_col()
            .child(menu_item("ct-auto", "Automatic", p, cur.is_none(), cx, |e, _, cx| {
                e.settings.cpu_temp_sensor = None;
                e.popover = None;
                e.settings_changed(cx);
            }));
        if sensors.is_empty() {
            list = list.child(
                div()
                    .px(sp(8.))
                    .py(sp(6.))
                    .text_size(sp(11.))
                    .text_color(p.dim)
                    .child("No provider temperatures. Start HWiNFO (shared memory on) or LibreHardwareMonitor."),
            );
        }
        for (i, (id, label, dev)) in sensors.into_iter().enumerate() {
            let active = cur.as_deref() == Some(id.as_str());
            list = list.child(menu_item(
                SharedString::from(format!("ct-{i}")),
                format!("{label}  ·  {dev}"),
                p,
                active,
                cx,
                move |e, _, cx| {
                    e.settings.cpu_temp_sensor = Some(id.clone());
                    e.popover = None;
                    e.settings_changed(cx);
                },
            ));
        }
        panel(p)
            .w(sp(380.))
            .child(div().id("ct-list").max_h(sp(360.)).overflow_y_scroll().child(list))
            .into_any_element()
    }

    fn pop_decimals(&mut self, p: Pal, cx: &mut Context<Self>) -> AnyElement {
        let mut list = panel(p).w(sp(120.));
        for (i, d) in [None, Some(0u8), Some(1), Some(2), Some(3)].into_iter().enumerate() {
            let label = d.map(|d| d.to_string()).unwrap_or_else(|| "Auto".into());
            list = list.child(menu_item(SharedString::from(format!("dec-{i}")), label, p, false, cx, move |e, _, cx| {
                let Some(id) = e.selected().map(|n| n.id) else { return };
                e.popover = None;
                e.edit(cx, |doc, _| {
                    if let Some(Widget::Value { format, .. }) = doc.node_mut(id).and_then(|n| n.widget_mut()) {
                        format.decimals = d;
                    }
                    true
                });
            }));
        }
        list.into_any_element()
    }

    fn pop_unit_mode(&mut self, p: Pal, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let _ = window;
        let mut list = panel(p).w(sp(140.));
        for (i, (label, m)) in [
            ("Auto", UnitMode::Auto),
            ("Hidden", UnitMode::Hidden),
            ("Custom", UnitMode::Custom(String::new())),
        ]
        .into_iter()
        .enumerate()
        {
            list = list.child(menu_item(SharedString::from(format!("um-{i}")), label, p, false, cx, move |e, w, cx| {
                let Some(id) = e.selected().map(|n| n.id) else { return };
                e.popover = None;
                let m = m.clone();
                e.edit(cx, |doc, _| {
                    if let Some(Widget::Value { format, .. }) = doc.node_mut(id).and_then(|n| n.widget_mut()) {
                        format.unit = m;
                    }
                    true
                });
                e.sync_inputs(w, cx);
            }));
        }
        list.into_any_element()
    }

    fn pop_byte_scale(&mut self, p: Pal, cx: &mut Context<Self>) -> AnyElement {
        let mut list = panel(p).w(sp(120.));
        for (i, (label, s)) in [("Auto", ByteScale::Auto), ("KB", ByteScale::KB), ("MB", ByteScale::MB), ("GB", ByteScale::GB)]
            .into_iter()
            .enumerate()
        {
            list = list.child(menu_item(SharedString::from(format!("bs-{i}")), label, p, false, cx, move |e, _, cx| {
                let Some(id) = e.selected().map(|n| n.id) else { return };
                e.popover = None;
                e.edit(cx, |doc, _| {
                    if let Some(Widget::Value { format, .. }) = doc.node_mut(id).and_then(|n| n.widget_mut()) {
                        format.byte_scale = s;
                    }
                    true
                });
            }));
        }
        list.into_any_element()
    }
}
