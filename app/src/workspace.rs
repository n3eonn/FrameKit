//! The window layout: toolbar, left sidebar (widgets + layers), canvas, properties,
//! status bar, plus keyboard shortcuts.

use framekit_core::model::{NodeId, NodeKind};
use framekit_core::ops::Reorder;
use framekit_core::presets::{Primitive, Smart};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::canvas::{DragPreview, PaletteItem};
use crate::editor::{DataMode, Editor, LeftTab, Modal, PopKind, Popover};
use crate::theme::{Pal, MONO, SANS};
use crate::ui::*;

fn primitive_icon(p: Primitive) -> &'static str {
    match p {
        Primitive::Value => "hash",
        Primitive::Text => "type",
        Primitive::LineGraph => "chart-line",
        Primitive::AreaGraph => "chart-area",
        Primitive::BarChart => "chart-column",
        Primitive::Progress => "minus",
        Primitive::Gauge => "gauge",
        Primitive::Rect => "square",
        Primitive::Divider => "minus",
        Primitive::Image => "image",
        Primitive::Icon => "shapes",
        Primitive::Container => "frame",
        Primitive::Row => "columns-2",
        Primitive::Column => "rows-2",
    }
}

fn smart_icon(s: Smart) -> &'static str {
    match s {
        Smart::Gpu => "microchip",
        Smart::Cpu => "cpu",
        Smart::Frames => "activity",
        Smart::Memory => "memory-stick",
        Smart::CompactBar => "gauge",
        Smart::Temperatures => "thermometer",
        Smart::Network => "network",
        Smart::Battery => "zap",
    }
}

fn node_icon(k: &NodeKind) -> &'static str {
    use framekit_core::model::{GraphKind, LayoutMode, Widget};
    match k {
        NodeKind::Container(c) => match c.mode {
            LayoutMode::Absolute => "frame",
            LayoutMode::Row => "columns-2",
            LayoutMode::Column => "rows-2",
        },
        NodeKind::Widget(w) => match w {
            Widget::Value { .. } => "hash",
            Widget::Text { .. } => "type",
            Widget::Graph { kind: GraphKind::Line, .. } => "chart-line",
            Widget::Graph { .. } => "chart-area",
            Widget::BarChart { .. } => "chart-column",
            Widget::Progress { .. } | Widget::Divider { .. } => "minus",
            Widget::Gauge { .. } => "gauge",
            Widget::Rect => "square",
            Widget::Image { .. } => "image",
            Widget::Icon { .. } => "shapes",
        },
    }
}

impl Editor {
    fn render_toolbar(&mut self, p: Pal, cx: &mut Context<Self>) -> Div {
        let status = self.shared.status.read().clone();
        let target_label = match &self.settings.target {
            Some(t) if t.monitor.is_some() => t.label(),
            Some(t) => {
                if status.target_title.is_empty() {
                    format!("{} (not running)", t.exe)
                } else {
                    status.target_title.clone()
                }
            }
            None if !status.target_title.is_empty() => format!("Auto: {}", status.target_title),
            None if self.settings.auto_detect_games => "Auto-detect game".into(),
            None => "Select target".into(),
        };
        let connected = status.target_size.0 > 0;
        let enabled = self.settings.overlay_enabled;
        let profile_name = self.profile().name.clone();
        let can_undo = !self.undo.is_empty();
        let can_redo = !self.redo.is_empty();
        div()
            .flex()
            .items_center()
            .gap(sp(6.))
            .h(sp(44.))
            .px(sp(10.))
            .bg(p.panel)
            .border_b_1()
            .border_color(p.border)
            .child(
                hstack()
                    .gap(sp(8.))
                    .pr(sp(6.))
                    .child(match crate::paint::brand_mark() {
                        Some(mark) => img(ImageSource::Render(mark)).size(sp(22.)).flex_none().into_any_element(),
                        None => icon("activity", 14., p.accent).into_any_element(),
                    })
                    // Wordmark as in the logo: "Frame" in the text color, "Kit" in the accent.
                    .child({
                        let ver = crate::update::version_label(crate::update::current_version());
                        let (line, color) = match (&self.update, self.update_state) {
                            (Some(r), _) => (format!("v{ver} · update {}", r.tag.trim_start_matches(['v', 'V'])), p.accent),
                            (None, crate::editor::UpdState::Latest) => (format!("v{ver} · latest"), p.muted),
                            (None, crate::editor::UpdState::Checking) => (format!("v{ver} · checking…"), p.dim),
                            (None, crate::editor::UpdState::Failed) => (format!("v{ver} · check failed"), p.warn),
                            (None, crate::editor::UpdState::Unchecked) => (format!("v{ver}"), p.dim),
                        };
                        let has_update = self.update.is_some();
                        div()
                            .id("brand")
                            .flex()
                            .flex_col()
                            .cursor_pointer()
                            .child(
                                div()
                                    .flex()
                                    .text_size(sp(13.))
                                    .font_weight(FontWeight::BOLD)
                                    .italic()
                                    .child(div().text_color(p.text).child("Frame"))
                                    .child(div().text_color(p.accent).child("Kit")),
                            )
                            .child(div().text_size(sp(10.)).text_color(color).whitespace_nowrap().child(line))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |e, _: &MouseDownEvent, w, cx| {
                                    cx.stop_propagation();
                                    if has_update {
                                        e.modal = Some(crate::editor::Modal::Update);
                                        cx.notify();
                                    } else {
                                        e.check_for_update(true, w, cx);
                                    }
                                }),
                            )
                    }),
            )
            .child(div().w(sp(1.)).h(sp(20.)).bg(p.border))
            // Target
            .child(
                div()
                    .id("target-btn")
                    .flex()
                    .items_center()
                    .gap(sp(6.))
                    .h(sp(28.))
                    .px(sp(8.))
                    .w(sp(260.))
                    .rounded(sp(4.))
                    .bg(p.bg)
                    .border_1()
                    .border_color(p.border)
                    .cursor_pointer()
                    .hover(|s| s.border_color(p.border_strong))
                    .child(div().size(sp(7.)).rounded(sp(4.)).bg(if connected { p.accent } else { p.dim }))
                    .child(icon("gamepad-2", 14., p.muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w(sp(0.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(sp(12.))
                            .child(target_label),
                    )
                    .child(icon("chevron-down", 12., p.dim))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|e, ev: &MouseDownEvent, w, cx| {
                            cx.stop_propagation();
                            e.refresh_targets();
                            if let Some(s) = e.inputs.get("search_target").cloned() {
                                s.update(cx, |s, cx| s.set_value("", w, cx));
                            }
                            e.popover = Some(Popover {
                                kind: PopKind::Target,
                                at: point(ev.position.x - sp(40.), sp(40.)),
                            });
                            cx.notify();
                        }),
                    ),
            )
            // Profile
            .child(
                div()
                    .id("profile-btn")
                    .flex()
                    .items_center()
                    .gap(sp(6.))
                    .h(sp(28.))
                    .px(sp(8.))
                    .w(sp(190.))
                    .rounded(sp(4.))
                    .bg(p.bg)
                    .border_1()
                    .border_color(p.border)
                    .cursor_pointer()
                    .hover(|s| s.border_color(p.border_strong))
                    .child(icon("layers", 14., p.muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w(sp(0.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(sp(12.))
                            .child(profile_name),
                    )
                    .child(icon("chevron-down", 12., p.dim))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|e, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            e.popover = Some(Popover {
                                kind: PopKind::Profile,
                                at: point(ev.position.x - sp(40.), sp(40.)),
                            });
                            cx.notify();
                        }),
                    ),
            )
            .child(div().w(sp(1.)).h(sp(20.)).bg(p.border))
            .child(icon_btn("undo", "undo-2", p, false, "Undo (Ctrl+Z)", cx, |e, w, cx| e.undo(w, cx)).when(!can_undo, |d| d.opacity(0.4)))
            .child(icon_btn("redo", "redo-2", p, false, "Redo (Ctrl+Y)", cx, |e, w, cx| e.redo(w, cx)).when(!can_redo, |d| d.opacity(0.4)))
            .child(icon_btn(
                "preview",
                "eye",
                p,
                self.preview,
                "Preview without editor guides (P)",
                cx,
                |e, _, cx| {
                    e.preview = !e.preview;
                    cx.notify();
                },
            ))
            .child(div().flex_1())
            .when_some(status.hotkey_error.clone().filter(|_| !self.doc_shots), |d, err| {
                d.child(
                    div()
                        .text_size(sp(11.))
                        .text_color(p.warn)
                        .max_w(sp(260.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(err),
                )
            })
            .child(self.record_button(p, cx))
            .child(icon_btn(
                "sensors",
                "radar",
                p,
                self.modal == Some(Modal::Sensors),
                "Sensor browser",
                cx,
                |e, _, cx| {
                    e.modal = if e.modal == Some(Modal::Sensors) { None } else { Some(Modal::Sensors) };
                    cx.notify();
                },
            ))
            .child(icon_btn(
                "settings",
                "settings",
                p,
                self.modal == Some(Modal::Settings),
                "Settings",
                cx,
                |e, _, cx| {
                    e.modal = if e.modal == Some(Modal::Settings) { None } else { Some(Modal::Settings) };
                    cx.notify();
                },
            ))
            .child(
                div()
                    .id("activate")
                    .flex()
                    .items_center()
                    .gap(sp(6.))
                    .h(sp(28.))
                    .px(sp(12.))
                    .rounded(sp(4.))
                    .cursor_pointer()
                    .text_size(sp(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .when(enabled, |d| d.bg(p.accent).text_color(p.accent_text))
                    .when(!enabled, |d| {
                        d.bg(p.raised)
                            .border_1()
                            .border_color(p.border_strong)
                            .text_color(p.text)
                            .hover(|s| s.bg(p.hover))
                    })
                    .child(icon("power", 13., if enabled { p.accent_text } else { p.muted }))
                    .child(if enabled {
                        if status.visible {
                            "Overlay on".to_string()
                        } else if status.hidden_by_hotkey {
                            "On · hidden by hotkey".to_string()
                        } else {
                            "On · waiting for game".to_string()
                        }
                    } else {
                        "Activate overlay".to_string()
                    })
                    .tooltip(|window, cx| Tooltip::new("Show the overlay on the target. Toggle in game with the hotkey.").build(window, cx))
                    .on_click(cx.listener(|e, _: &ClickEvent, _, cx| {
                        e.settings.overlay_enabled = !e.settings.overlay_enabled;
                        e.settings_changed(cx);
                    })),
            )
    }

    fn palette_item(&self, id: SharedString, label: &'static str, ic: &'static str, item: PaletteItem, p: Pal, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id(id)
            .flex()
            .items_center()
            .gap(sp(8.))
            .h(sp(28.))
            .px(sp(8.))
            .rounded(sp(4.))
            .text_size(sp(12.))
            .cursor_pointer()
            .hover(|s| s.bg(p.hover))
            .child(icon(ic, 14., p.muted))
            .child(label)
            .on_drag(item, move |_, _, _, cx| cx.new(|_| DragPreview { label: label.into(), pal: p }))
            .on_click(cx.listener(move |e, _: &ClickEvent, w, cx| match item {
                PaletteItem::Primitive(pr) => e.add_primitive(pr, None, w, cx),
                PaletteItem::Smart(s) => e.add_smart(s, None, w, cx),
            }))
    }

    fn render_left(&mut self, p: Pal, cx: &mut Context<Self>) -> Div {
        let tab = self.left_tab;
        let tabs = segmented(
            "ltab",
            vec![(LeftTab::Widgets, "Widgets".into()), (LeftTab::Layers, "Layers".into())],
            &tab,
            p,
            cx,
            |e, t, _, cx| {
                e.left_tab = t;
                cx.notify();
            },
        );
        let body: AnyElement = match tab {
            LeftTab::Widgets => {
                let mut col = div().flex().flex_col().gap(sp(1.)).p(sp(6.));
                col = col.child(
                    div()
                        .px(sp(6.))
                        .pt(sp(4.))
                        .pb(sp(2.))
                        .text_size(sp(10.))
                        .text_color(p.dim)
                        .child("SMART WIDGETS"),
                );
                for (i, s) in Smart::ALL.into_iter().enumerate() {
                    col = col.child(self.palette_item(SharedString::from(format!("sm-{i}")), s.label(), smart_icon(s), PaletteItem::Smart(s), p, cx));
                }
                col = col.child(div().px(sp(6.)).pt(sp(10.)).pb(sp(2.)).text_size(sp(10.)).text_color(p.dim).child("PRIMITIVES"));
                for (i, pr) in Primitive::ALL.into_iter().enumerate() {
                    col = col.child(self.palette_item(
                        SharedString::from(format!("pr-{i}")),
                        pr.label(),
                        primitive_icon(pr),
                        PaletteItem::Primitive(pr),
                        p,
                        cx,
                    ));
                }
                col = col.child(
                    div()
                        .px(sp(6.))
                        .pt(sp(10.))
                        .text_size(sp(10.))
                        .text_color(p.dim)
                        .child("Click to add, or drag onto the canvas. Smart widgets are groups of primitives — select inside with double-click."),
                );
                col.into_any_element()
            }
            LeftTab::Layers => self.render_layers(p, cx).into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .w(sp(240.))
            .flex_none()
            .h_full()
            .bg(p.panel)
            .border_r_1()
            .border_color(p.border)
            .child(div().p(sp(8.)).border_b_1().border_color(p.border).child(tabs))
            .child(div().id("left-body").flex_1().overflow_y_scroll().child(body))
    }

    fn render_layers(&mut self, p: Pal, cx: &mut Context<Self>) -> Div {
        let doc = self.doc().clone();
        let mut col = div().flex().flex_col().py(sp(4.));
        if doc.roots.is_empty() {
            return col.child(
                div()
                    .p(sp(12.))
                    .text_size(sp(11.))
                    .text_color(p.dim)
                    .child("No layers yet. Add widgets from the Widgets tab."),
            );
        }
        // Front-most first, like Figma.
        fn rec(e: &Editor, doc: &framekit_core::model::Document, ids: &[NodeId], depth: usize, out: &mut Vec<(NodeId, usize)>) {
            for id in ids.iter().rev() {
                out.push((*id, depth));
                if !e.collapsed.contains(id) {
                    if let Some(n) = doc.node(*id) {
                        rec(e, doc, &n.children, depth + 1, out);
                    }
                }
            }
        }
        let mut rows = Vec::new();
        rec(self, &doc, &doc.roots, 0, &mut rows);
        let dragging_layer = match &self.drag {
            Some(crate::editor::Drag::Layer { id }) => Some(*id),
            _ => None,
        };
        for (id, depth) in rows {
            let Some(n) = doc.node(id) else { continue };
            let selected = self.selection.contains(&id);
            let is_container = n.is_container();
            let collapsed = self.collapsed.contains(&id);
            let (locked, hidden) = (n.locked, n.hidden);
            let name = n.name.clone();
            let ic = node_icon(&n.kind);
            col = col.child(
                div()
                    .id(SharedString::from(format!("layer-{id}")))
                    .group("layer")
                    .flex()
                    .items_center()
                    .gap(sp(4.))
                    .h(sp(26.))
                    .pl(sp(6. + depth as f32 * 14.))
                    .pr(sp(6.))
                    .mx(sp(4.))
                    .rounded(sp(4.))
                    .text_size(sp(12.))
                    .cursor_pointer()
                    .when(selected, |d| d.bg(p.accent_soft))
                    .when(!selected, |d| d.hover(|s| s.bg(p.hover)))
                    .when(dragging_layer.is_some() && dragging_layer != Some(id), |d| {
                        d.hover(|s| s.border_t_1().border_color(p.accent))
                    })
                    .child(
                        div()
                            .id(SharedString::from(format!("lc-{id}")))
                            .size(sp(14.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(is_container, |d| {
                                d.child(icon(if collapsed { "chevron-right" } else { "chevron-down" }, 11., p.dim))
                            })
                            .on_click(cx.listener(move |e, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                if !e.collapsed.remove(&id) {
                                    e.collapsed.insert(id);
                                }
                                cx.notify();
                            })),
                    )
                    .child(icon(ic, 13., if selected { p.accent } else { p.dim }))
                    .child(
                        div()
                            .flex_1()
                            .min_w(sp(0.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .when(hidden, |d| d.text_color(p.dim))
                            .child(name),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("ll-{id}")))
                            .when(!locked, |d| d.invisible().group_hover("layer", |s| s.visible()))
                            .child(icon(if locked { "lock" } else { "lock-open" }, 12., p.dim))
                            .on_click(cx.listener(move |e, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                e.toggle_lock(id, cx)
                            })),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("lh-{id}")))
                            .when(!hidden, |d| d.invisible().group_hover("layer", |s| s.visible()))
                            .child(icon(if hidden { "eye-off" } else { "eye" }, 12., p.dim))
                            .on_click(cx.listener(move |e, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                e.toggle_hidden(id, cx)
                            })),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |e, ev: &MouseDownEvent, w, cx| {
                            w.focus(&e.focus, cx);
                            if ev.modifiers.shift || ev.modifiers.control {
                                let mut s = e.selection.clone();
                                if let Some(i) = s.iter().position(|x| *x == id) {
                                    s.remove(i);
                                } else {
                                    s.push(id);
                                }
                                e.select(s, w, cx);
                            } else {
                                e.select(vec![id], w, cx);
                                e.drag = Some(crate::editor::Drag::Layer { id });
                            }
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |e, _: &MouseUpEvent, _, cx| {
                            // Drop a dragged layer onto this row: into containers, otherwise before it.
                            if let Some(crate::editor::Drag::Layer { id: src }) = e.drag.take() {
                                if src != id {
                                    let doc = e.doc();
                                    let (parent, idx) = if doc.node(id).is_some_and(|n| n.is_container()) && !doc.is_descendant(id, src) {
                                        (Some(id), doc.node(id).map(|n| n.children.len()).unwrap_or(0))
                                    } else {
                                        let parent = doc.parent_of(id);
                                        let i = doc.siblings(parent).iter().position(|x| *x == id).map(|i| i + 1).unwrap_or(0);
                                        (parent, i)
                                    };
                                    e.edit(cx, |d, lay| framekit_core::ops::reparent(d, Some(lay), src, parent, idx));
                                }
                            }
                            cx.notify();
                        }),
                    ),
            );
        }
        col
    }

    fn render_status(&mut self, p: Pal, cx: &mut Context<Self>) -> Div {
        let mode = self.data_mode;
        let zoom = (self.zoom * 100.0).round();
        let (dw, dh) = (self.doc().width, self.doc().height);
        let cs = self.shared.collector_status.read().clone();
        let st = self.shared.status.read().clone();
        let frames_note = match &cs.frames {
            Some(framekit_core::metrics::Availability::NeedsElevation(_)) => Some(("FPS needs admin", p.warn)),
            Some(framekit_core::metrics::Availability::Unsupported(_)) => Some(("FPS capture failed", p.danger)),
            _ => None,
        }
        .filter(|_| !self.doc_shots);
        let (cpu, mem) = {
            let t = self.shared.telemetry.read();
            (t.values.get("framekit.cpu").copied(), t.values.get("framekit.mem").copied())
        };
        div()
            .flex()
            .items_center()
            .gap(sp(10.))
            .h(sp(28.))
            .px(sp(10.))
            .bg(p.panel)
            .border_t_1()
            .border_color(p.border)
            .text_size(sp(11.))
            .text_color(p.muted)
            .child(div().w(sp(210.)).child(segmented(
                "dmode",
                vec![(DataMode::Live, "Live data".into()), (DataMode::Simulated, "Simulated preview".into())],
                &mode,
                p,
                cx,
                |e, m, _, cx| {
                    e.data_mode = m;
                    if m == DataMode::Simulated && e.sim_tel.seq == 0 {
                        for _ in 0..50 {
                            e.sim.step(&mut e.sim_tel, 0.1);
                        }
                    }
                    e.relayout();
                    cx.notify();
                },
            )))
            .when_some(frames_note, |d, (t, c)| {
                d.child(
                    div()
                        .id("fps-note")
                        .cursor_pointer()
                        .child(pill(t, c))
                        .on_click(cx.listener(|e, _: &ClickEvent, _, cx| {
                            e.modal = Some(Modal::Settings);
                            cx.notify();
                        })),
                )
            })
            .child(div().flex_1())
            .child(div().font_family(MONO).child(format!(
                "overlay {}   app {}   {}",
                if st.visible {
                    format!("{:.2} ms · {:.0} fps", st.render_ms_avg, st.render_fps)
                } else if self.settings.overlay_enabled {
                    "waiting".to_string()
                } else {
                    "off".to_string()
                },
                cpu.map(|c| format!("{c:.1}% CPU")).unwrap_or_else(|| "—".into()),
                mem.map(|m| format!("{:.0} MB", m / 1048576.0)).unwrap_or_else(|| "—".into())
            )))
            .child(div().w(sp(1.)).h(sp(14.)).bg(p.border))
            .child(icon_btn(
                "scale",
                "scaling",
                p,
                self.settings.scale_content,
                "Scale content when resizing (K): text, spacing and lines grow with the box. Hold Ctrl while dragging to invert.",
                cx,
                |e, _, cx| e.toggle_scale_content(cx),
            ))
            .child(icon_btn("grid", "grid-3x3", p, self.settings.show_grid, "Show grid", cx, |e, _, cx| {
                e.settings.show_grid = !e.settings.show_grid;
                e.settings_changed(cx);
            }))
            .child(icon_btn(
                "snap",
                "magnet",
                p,
                self.settings.snap_to_grid,
                "Snap to grid (alignment guides are always on; hold Alt to disable)",
                cx,
                |e, _, cx| {
                    e.settings.snap_to_grid = !e.settings.snap_to_grid;
                    e.settings_changed(cx);
                },
            ))
            .child(icon_btn("palette", "search", p, false, "Command palette (Ctrl+K)", cx, |e, w, cx| {
                e.open_palette(w, cx)
            }))
            .child(icon_btn("shortcuts", "keyboard", p, false, "Keyboard shortcuts (F1)", cx, |e, _, cx| {
                e.popover = None;
                e.modal = Some(Modal::Shortcuts);
                cx.notify();
            }))
            .child(div().font_family(MONO).child(format!("{}×{}", dw, dh)))
            .child(icon_btn("zout", "zoom-out", p, false, "Zoom out (Ctrl+-)", cx, |e, _, cx| {
                let c = e.canvas_bounds.get().center();
                e.zoom_at(1.0 / 1.25, c);
                cx.notify();
            }))
            .child(
                div()
                    .id("zoom-fit")
                    .w(sp(44.))
                    .text_center()
                    .font_family(MONO)
                    .cursor_pointer()
                    .child(format!("{zoom}%"))
                    .tooltip(|w, cx| Tooltip::new("Fit (Ctrl+0)").build(w, cx))
                    .on_click(cx.listener(|e, _: &ClickEvent, _, cx| {
                        e.fit();
                        cx.notify();
                    })),
            )
            .child(icon_btn("zin", "zoom-in", p, false, "Zoom in (Ctrl+=)", cx, |e, _, cx| {
                let c = e.canvas_bounds.get().center();
                e.zoom_at(1.25, c);
                cx.notify();
            }))
    }

    pub fn toggle_scale_content(&mut self, cx: &mut Context<Self>) {
        self.settings.scale_content = !self.settings.scale_content;
        self.settings_changed(cx);
        self.notify(if self.settings.scale_content {
            "Scale mode on: resizing scales text, spacing and lines (K)"
        } else {
            "Scale mode off: resizing changes only the box (K)"
        });
    }

    pub fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        let key = k.key.as_str();
        let ctrl = k.modifiers.control;
        let shift = k.modifiers.shift;
        if self.recording_hotkey {
            crate::modals::record_hotkey(self, k, cx);
            return;
        }
        // Ctrl+K opens the command palette from anywhere (also while typing in a field).
        if ctrl && key == "k" {
            if self.modal == Some(Modal::Palette) {
                self.close_modal(window, cx);
            } else {
                self.open_palette(window, cx);
            }
            return;
        }
        if self.modal == Some(Modal::Palette) {
            match key {
                "down" => self.palette_move(1, cx),
                "up" => self.palette_move(-1, cx),
                "enter" => {
                    let n = self.palette_sel;
                    self.run_palette(n, window, cx)
                }
                _ => {}
            }
            if matches!(key, "down" | "up" | "enter") {
                return;
            }
        }
        if key == "escape" {
            if self.popover.take().is_some() {
            } else if self.modal.is_some() {
                self.close_modal(window, cx);
            } else if self.preview {
                self.preview = false;
            } else {
                self.select(Vec::new(), window, cx);
            }
            cx.notify();
            return;
        }
        if key == "f1" {
            self.popover = None;
            self.modal = if self.modal == Some(Modal::Shortcuts) { None } else { Some(Modal::Shortcuts) };
            cx.notify();
            return;
        }
        // Shortcuts only while the canvas/layers have focus (not while typing in a field).
        if !self.focus.is_focused(window) {
            return;
        }
        let step = if shift { 10.0 } else { 1.0 };
        match (ctrl, key) {
            (true, "z") if shift => self.redo(window, cx),
            (true, "z") => self.undo(window, cx),
            (true, "y") => self.redo(window, cx),
            (true, "d") => self.duplicate_selection(window, cx),
            (true, "c") => self.copy_selection(),
            (true, "x") => {
                self.copy_selection();
                self.delete_selection(window, cx)
            }
            (true, "v") => self.paste(window, cx),
            (true, "g") if shift => self.ungroup_selection(window, cx),
            (true, "g") => self.group_selection(window, cx),
            (true, "a") => {
                let all = self.doc().roots.clone();
                self.select(all, window, cx)
            }
            (true, "0") => self.fit(),
            (true, "=") | (true, "+") => {
                let c = self.canvas_bounds.get().center();
                self.zoom_at(1.25, c)
            }
            (true, "-") => {
                let c = self.canvas_bounds.get().center();
                self.zoom_at(0.8, c)
            }
            (true, "]") => self.reorder_selection(Reorder::ToFront, cx),
            (true, "[") => self.reorder_selection(Reorder::ToBack, cx),
            (true, "l") => {
                for id in self.selection.clone() {
                    self.toggle_lock(id, cx);
                }
            }
            (true, "h") if shift => {
                for id in self.selection.clone() {
                    self.toggle_hidden(id, cx);
                }
            }
            (false, "]") => self.reorder_selection(Reorder::Forward, cx),
            (false, "[") => self.reorder_selection(Reorder::Backward, cx),
            (false, "delete") | (false, "backspace") => self.delete_selection(window, cx),
            (false, "left") => self.nudge(-step, 0.0, cx),
            (false, "right") => self.nudge(step, 0.0, cx),
            (false, "up") => self.nudge(0.0, -step, cx),
            (false, "down") => self.nudge(0.0, step, cx),
            (false, "p") => self.preview = !self.preview,
            (false, "k") => self.toggle_scale_content(cx),
            (false, "space") => self.space_down = true,
            _ => return,
        }
        self.sync_inputs(window, cx);
        cx.notify();
    }
}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.track_window(window);
        crate::ui::set_scale(self.settings.ui_scale);
        let p = Pal::new(self.settings.editor_theme, self.settings.accent);
        let toolbar = self.render_toolbar(p, cx);
        let notice = self.render_notice(p, cx);
        let left = self.render_left(p, cx);
        let canvas = self.render_canvas(p, window, cx);
        let props = self.render_props(p, window, cx);
        let status = self.render_status(p, cx);
        let pop = self.render_popover(p, window, cx);
        let modal = self.render_modal(p, window, cx);
        let toast = self.toast.as_ref().map(|t| {
            div().absolute().bottom(sp(40.)).left_0().right_0().flex().justify_center().child(
                div()
                    .max_w(sp(640.))
                    .px(sp(12.))
                    .py(sp(7.))
                    .rounded(sp(6.))
                    .bg(p.raised)
                    .border_1()
                    .border_color(if t.error { p.danger.opacity(0.6) } else { p.border_strong })
                    .shadow_lg()
                    .text_size(sp(12.))
                    .text_color(if t.error { p.danger } else { p.text })
                    .child(t.text.clone()),
            )
        });
        div()
            .id("root")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.bg)
            .text_color(p.text)
            .font_family(SANS)
            .text_size(sp(12.))
            .on_key_down(cx.listener(|e, ev: &KeyDownEvent, w, cx| e.on_key(ev, w, cx)))
            .on_key_up(cx.listener(|e, ev: &KeyUpEvent, _, cx| {
                if ev.keystroke.key == "space" {
                    e.space_down = false;
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|e, _: &MouseUpEvent, _, cx| {
                    if matches!(e.drag, Some(crate::editor::Drag::Layer { .. })) {
                        e.drag = None;
                        cx.notify();
                    }
                }),
            )
            .child(toolbar)
            .children(notice)
            .child(div().flex().flex_1().min_h(sp(0.)).child(left).child(canvas).child(props))
            .child(status)
            .children(toast)
            .children(modal)
            .children(pop)
    }
}

impl Editor {
    /// A slim bar under the toolbar when measurements are missing for a fixable reason.
    fn render_notice(&mut self, p: Pal, cx: &mut Context<Self>) -> Option<Div> {
        if self.doc_shots {
            return None;
        }
        let cs = self.shared.collector_status.read().clone();
        let bar = |text: String, color: Hsla| {
            div()
                .flex()
                .items_center()
                .gap(sp(10.))
                .h(sp(32.))
                .px(sp(12.))
                .bg(color.opacity(0.10))
                .border_b_1()
                .border_color(color.opacity(0.35))
                .text_size(sp(12.))
                .child(icon("triangle-alert", 14., color))
                .child(div().flex_1().text_color(p.text).child(text))
        };
        // CPU power comes from the Windows energy meter without elevation where it exists, and
        // some laptops report CPU temperature through their firmware.
        let (cpu_power_live, cpu_temp_live) = {
            let tel = self.shared.telemetry.read();
            (tel.values.contains_key("cpu.power"), tel.values.contains_key("cpu.temp"))
        };
        let cpu_missing = match (cpu_temp_live, cpu_power_live) {
            (true, true) => "",
            (false, true) => "CPU temperature",
            (true, false) => "CPU power",
            (false, false) => "CPU temperature/power",
        };
        if !cs.elevated {
            return Some(
                bar(
                    if cpu_missing.is_empty() {
                        "FrameKit is running without administrator rights, so FPS and frametimes show N/A.".to_string()
                    } else {
                        format!("FrameKit is running without administrator rights, so FPS, frametimes and {cpu_missing} show N/A.")
                    },
                    p.warn,
                )
                .child(button("notice-admin", "Restart as administrator", p, true, cx, |e, _, cx| {
                    e.restart_as_admin(cx)
                })),
            );
        }
        match &cs.pawnio {
            Some(Err(e)) if e != "Starting" && !e.contains("not supported") && !e.contains("Unsupported") && !cpu_missing.is_empty() => {
                let what = if cpu_power_live {
                    "CPU temperature needs"
                } else {
                    "CPU temperature and power need"
                };
                Some(
                    bar(format!("{what} a one-time setup ({e})."), p.warn).child(button("notice-cpu", "Set up", p, true, cx, |e, _, cx| {
                        e.modal = Some(Modal::Settings);
                        cx.notify();
                    })),
                )
            }
            _ => None,
        }
    }
}
