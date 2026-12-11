//! The right sidebar: properties of the selection (or of the canvas/profile when
//! nothing is selected), plus the text-field bindings for every property.

use framekit_core::format::{ByteScale, UnitMode};
use framekit_core::metrics::{metric_label, Telemetry};
use framekit_core::model::*;
use framekit_core::model::{Anchor, TextAlign};
use framekit_core::ops;
use framekit_core::Color;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::editor::{ColorField, Editor, MetricField, PopKind, Popover};
use crate::theme::{hsla, Pal, MONO};
use crate::ui::*;

pub fn is_search_field(k: &str) -> bool {
    k.starts_with("search_")
}

/// Fields applied on every keystroke (others on Enter / focus loss).
pub fn is_live_field(k: &str) -> bool {
    is_search_field(k) || matches!(k, "name" | "content" | "prefix" | "suffix" | "unit_custom" | "color_hex")
}

fn num(v: f32) -> String {
    if (v - v.round()).abs() < 0.005 {
        format!("{}", v.round() as i64)
    } else {
        format!("{:.2}", v).trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// Parses a number, allowing simple arithmetic ("120+16", "1920/2").
pub fn parse_num(s: &str) -> Option<f64> {
    let s = s.trim().trim_end_matches('%').trim_end_matches("px");
    if s.is_empty() {
        return None;
    }
    if let Ok(v) = s.parse::<f64>() {
        return Some(v);
    }
    let e = framekit_core::expr::parse(s).ok()?;
    e.eval(&Telemetry::default(), None)
}

fn source_expr(n: &Node) -> String {
    n.widget().and_then(|w| w.source()).and_then(|s| s.expr.clone()).unwrap_or_default()
}

/// Current text of a property field.
pub fn field_value(e: &Editor, key: &str) -> String {
    let doc = e.doc();
    match key {
        "doc_w" => return num(doc.width),
        "doc_h" => return num(doc.height),
        "profile_name" => return e.profile().name.clone(),
        "games" => return e.profile().games.join(", "),
        _ => {}
    }
    if is_search_field(key) || key == "color_hex" {
        return String::new();
    }
    let Some(n) = e.selected() else { return String::new() };
    let rect = e.layout.rect(n.id).unwrap_or_default();
    let f = n.frame;
    let w = n.widget();
    if let Some(i) = key.strip_prefix("rule_val_").and_then(|i| i.parse::<usize>().ok()) {
        return rules_of(n).and_then(|r| r.get(i)).map(|r| num(r.value as f32)).unwrap_or_default();
    }
    if let Some(i) = key.strip_prefix("rule_expr_").and_then(|i| i.parse::<usize>().ok()) {
        return rules_of(n).and_then(|r| r.get(i)).and_then(|r| r.expr.clone()).unwrap_or_default();
    }
    match key {
        "name" => n.name.clone(),
        "x" => num(f.x),
        "y" => num(f.y),
        "w" => num(if f.width == SizeMode::Fixed { f.w } else { rect.w }),
        "h" => num(if f.height == SizeMode::Fixed { f.h } else { rect.h }),
        "spacing" => n.container().map(|c| num(c.spacing)).unwrap_or_default(),
        "pad" => {
            let p = n.style.padding;
            if p.l == p.r && p.t == p.b && p.l == p.t {
                num(p.l)
            } else if p.l == p.r && p.t == p.b {
                format!("{} {}", num(p.l), num(p.t))
            } else {
                format!("{} {} {} {}", num(p.l), num(p.t), num(p.r), num(p.b))
            }
        }
        "radius" => num(n.style.radius),
        "border_w" => num(n.style.border_width),
        "opacity" => num(n.style.opacity * 100.0),
        "visible_when" => n.visible_when.clone().unwrap_or_default(),
        "expr" => source_expr(n),
        "font_size" => match w {
            Some(Widget::Value { text, .. } | Widget::Text { text, .. }) => num(text.size),
            _ => String::new(),
        },
        "prefix" | "suffix" | "unit_custom" | "unit_scale" | "min_digits" => match w {
            Some(Widget::Value { format, unit_scale, .. }) => match key {
                "prefix" => format.prefix.clone(),
                "suffix" => format.suffix.clone(),
                "unit_custom" => match &format.unit {
                    UnitMode::Custom(s) => s.clone(),
                    _ => String::new(),
                },
                "unit_scale" => num(unit_scale * 100.0),
                _ => num(format.min_digits as f32),
            },
            _ => String::new(),
        },
        "content" => match w {
            Some(Widget::Text { content, .. }) => content.clone(),
            _ => String::new(),
        },
        "history" | "thickness" | "grid_lines" | "scale_min" | "scale_max" => match w {
            Some(Widget::Graph {
                history_secs,
                thickness,
                grid_lines,
                scale,
                ..
            }) => match key {
                "history" => num(*history_secs),
                "thickness" => num(*thickness),
                "grid_lines" => num(*grid_lines as f32),
                "scale_min" => num(scale.min as f32),
                _ => num(scale.max as f32),
            },
            Some(Widget::BarChart { scale, .. }) => match key {
                "scale_min" => num(scale.min as f32),
                "scale_max" => num(scale.max as f32),
                _ => String::new(),
            },
            Some(Widget::Gauge { thickness, .. }) if key == "thickness" => num(*thickness),
            Some(Widget::Divider { thickness, .. }) if key == "thickness" => num(*thickness),
            _ => String::new(),
        },
        "sources" => match w {
            Some(Widget::BarChart { sources, .. }) => sources.clone(),
            _ => String::new(),
        },
        "gap" => match w {
            Some(Widget::BarChart { gap, .. }) => num(*gap),
            _ => String::new(),
        },
        "min" | "max" => match w {
            Some(Widget::Progress { min, max, .. } | Widget::Gauge { min, max, .. }) => num(if key == "min" { *min } else { *max } as f32),
            _ => String::new(),
        },
        "sweep" => match w {
            Some(Widget::Gauge { sweep, .. }) => num(*sweep),
            _ => String::new(),
        },
        "image_path" => match w {
            Some(Widget::Image { path, .. }) => path.clone(),
            _ => String::new(),
        },
        "stroke" => match w {
            Some(Widget::Icon { stroke, .. }) => num(*stroke),
            _ => String::new(),
        },
        _ => String::new(),
    }
}

fn rules_of(n: &Node) -> Option<&Vec<ColorRule>> {
    match n.widget()? {
        Widget::Value { rules, .. }
        | Widget::Graph { rules, .. }
        | Widget::BarChart { rules, .. }
        | Widget::Progress { rules, .. }
        | Widget::Gauge { rules, .. } => Some(rules),
        _ => None,
    }
}

/// Applies an edited field to the document.
pub fn commit(e: &mut Editor, key: &str, value: &str, window: &mut Window, cx: &mut Context<Editor>) {
    if is_search_field(key) || key == "color_hex" {
        if key == "color_hex" {
            if let (
                Some(c),
                Some(Popover {
                    kind: PopKind::Color(field), ..
                }),
            ) = (Color::parse(value), e.popover.clone())
            {
                crate::popovers::set_color(e, &field, Some(c), cx);
            }
        }
        cx.notify();
        return;
    }
    match key {
        "doc_w" | "doc_h" => {
            if let Some(v) = parse_num(value).filter(|v| *v >= 64.0 && *v <= 16384.0) {
                let v = v.round() as f32;
                e.edit(cx, |d, _| {
                    if key == "doc_w" {
                        d.width = v;
                    } else {
                        d.height = v;
                    }
                    true
                });
                e.fit_pending = true;
            }
            return;
        }
        "profile_name" => {
            let v = value.trim();
            if !v.is_empty() && v != e.profile().name {
                let i = e.active;
                e.profiles[i].name = v.to_string();
                e.dirty_profile = Some(std::time::Instant::now());
                cx.notify();
            }
            return;
        }
        "games" => {
            let games: Vec<String> = value.split(',').map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect();
            let i = e.active;
            if e.profiles[i].games != games {
                e.profiles[i].games = games;
                e.dirty_profile = Some(std::time::Instant::now());
            }
            cx.notify();
            return;
        }
        _ => {}
    }
    let Some(id) = e.selected().map(|n| n.id) else { return };
    let screen = (e.doc().width, e.doc().height);
    let v = value.to_string();
    let n = parse_num(value);
    let key = key.to_string();
    e.edit(cx, move |doc, lay| {
        // Geometry goes through set_rect so anchors/parents are respected.
        if matches!(key.as_str(), "x" | "y" | "w" | "h") {
            let Some(n) = n else { return false };
            let n = n as f32;
            let Some(node) = doc.node_mut(id) else { return false };
            match key.as_str() {
                "x" => node.frame.x = n.round(),
                "y" => node.frame.y = n.round(),
                "w" => {
                    node.frame.width = SizeMode::Fixed;
                    node.frame.w = n.max(1.0).round();
                }
                _ => {
                    node.frame.height = SizeMode::Fixed;
                    node.frame.h = n.max(1.0).round();
                }
            }
            let _ = (lay, screen);
            return true;
        }
        if let Some(i) = key.strip_prefix("rule_val_").and_then(|i| i.parse::<usize>().ok()) {
            let Some(n) = n else { return false };
            if let Some(r) = doc
                .node_mut(id)
                .and_then(|nd| nd.widget_mut())
                .and_then(|w| w.rules_mut())
                .and_then(|r| r.get_mut(i))
            {
                r.value = n;
                return true;
            }
            return false;
        }
        if let Some(i) = key.strip_prefix("rule_expr_").and_then(|i| i.parse::<usize>().ok()) {
            if let Some(r) = doc
                .node_mut(id)
                .and_then(|nd| nd.widget_mut())
                .and_then(|w| w.rules_mut())
                .and_then(|r| r.get_mut(i))
            {
                let t = v.trim();
                r.expr = (!t.is_empty()).then(|| t.to_string());
                return true;
            }
            return false;
        }
        let Some(node) = doc.node_mut(id) else { return false };
        match key.as_str() {
            "name" => {
                if v.trim().is_empty() {
                    return false;
                }
                node.name = v.clone();
            }
            "spacing" => {
                if let (NodeKind::Container(c), Some(n)) = (&mut node.kind, n) {
                    c.spacing = (n as f32).max(0.0);
                }
            }
            "pad" => {
                let parts: Vec<f32> = v.split([' ', ',']).filter_map(|s| parse_num(s).map(|x| (x as f32).max(0.0))).collect();
                node.style.padding = match parts.as_slice() {
                    [a] => Insets::all(*a),
                    [x, y] => Insets::xy(*x, *y),
                    [l, t, r, b] => Insets { l: *l, t: *t, r: *r, b: *b },
                    _ => return false,
                };
            }
            "radius" => node.style.radius = n.map(|x| x as f32).unwrap_or(node.style.radius).max(0.0),
            "border_w" => node.style.border_width = n.map(|x| x as f32).unwrap_or(node.style.border_width).max(0.0),
            "opacity" => node.style.opacity = n.map(|x| (x as f32 / 100.0).clamp(0.0, 1.0)).unwrap_or(node.style.opacity),
            "visible_when" => {
                let t = v.trim();
                node.visible_when = (!t.is_empty()).then(|| t.to_string());
            }
            "expr" => {
                if let Some(s) = node.widget_mut().and_then(|w| w.source_mut()) {
                    let t = v.trim();
                    s.expr = (!t.is_empty()).then(|| t.to_string());
                }
            }
            "font_size" => {
                if let (Some(t), Some(n)) = (node.widget_mut().and_then(|w| w.text_style_mut()), n) {
                    t.size = (n as f32).clamp(4.0, 400.0);
                }
            }
            "content" => {
                if let Some(Widget::Text { content, .. }) = node.widget_mut() {
                    *content = v.replace("\\n", "\n");
                }
            }
            _ => {
                let Some(w) = node.widget_mut() else { return false };
                return apply_widget_field(w, &key, &v, n);
            }
        }
        true
    });
    e.sync_inputs(window, cx);
}

fn apply_widget_field(w: &mut Widget, key: &str, v: &str, n: Option<f64>) -> bool {
    apply_widget_field_opt(w, key, v, n).is_some()
}

fn apply_widget_field_opt(w: &mut Widget, key: &str, v: &str, n: Option<f64>) -> Option<()> {
    match (w, key) {
        (Widget::Value { format, .. }, "prefix") => format.prefix = v.to_string(),
        (Widget::Value { format, .. }, "suffix") => format.suffix = v.to_string(),
        (Widget::Value { format, .. }, "unit_custom") => format.unit = UnitMode::Custom(v.to_string()),
        (Widget::Value { unit_scale, .. }, "unit_scale") => *unit_scale = (n? as f32 / 100.0).clamp(0.2, 2.0),
        (Widget::Value { format, .. }, "min_digits") => format.min_digits = n?.clamp(0.0, 9.0) as u8,
        (Widget::Graph { history_secs, .. }, "history") => *history_secs = (n? as f32).clamp(1.0, 600.0),
        (Widget::Graph { thickness, .. } | Widget::Gauge { thickness, .. } | Widget::Divider { thickness, .. }, "thickness") => {
            *thickness = (n? as f32).clamp(0.5, 64.0)
        }
        (Widget::Graph { grid_lines, .. }, "grid_lines") => *grid_lines = n?.clamp(0.0, 10.0) as u8,
        (Widget::Graph { scale, .. } | Widget::BarChart { scale, .. }, "scale_min") => scale.min = n?,
        (Widget::Graph { scale, .. } | Widget::BarChart { scale, .. }, "scale_max") => scale.max = n?,
        (Widget::BarChart { sources, .. }, "sources") => *sources = v.trim().to_string(),
        (Widget::BarChart { gap, .. }, "gap") => *gap = (n? as f32).clamp(0.0, 64.0),
        (Widget::Progress { min, .. } | Widget::Gauge { min, .. }, "min") => *min = n?,
        (Widget::Progress { max, .. } | Widget::Gauge { max, .. }, "max") => *max = n?,
        (Widget::Gauge { sweep, .. }, "sweep") => *sweep = (n? as f32).clamp(10.0, 360.0),
        (Widget::Image { path, .. }, "image_path") => *path = v.trim().trim_matches('"').to_string(),
        (Widget::Icon { stroke, .. }, "stroke") => *stroke = (n? as f32).clamp(0.25, 6.0),
        _ => return None,
    }
    Some(())
}

fn open(e: &mut Editor, kind: PopKind, at: Point<Pixels>, cx: &mut Context<Editor>) {
    e.popover = Some(Popover { kind, at });
    cx.notify();
}

fn color_of(n: &Node, f: &ColorField) -> Option<Color> {
    let w = n.widget();
    match f {
        ColorField::Background => n.style.background,
        ColorField::Border => n.style.border,
        ColorField::TextColor => match w? {
            Widget::Value { text, .. } | Widget::Text { text, .. } => Some(text.color),
            _ => None,
        },
        ColorField::UnitColor => match w? {
            Widget::Value { unit_color, text, .. } => Some(unit_color.unwrap_or(text.color)),
            _ => None,
        },
        ColorField::Primary => match w? {
            Widget::Graph { color, .. }
            | Widget::BarChart { color, .. }
            | Widget::Progress { color, .. }
            | Widget::Gauge { color, .. }
            | Widget::Divider { color, .. }
            | Widget::Icon { color, .. } => Some(*color),
            _ => None,
        },
        ColorField::Fill => match w? {
            Widget::Graph { fill, .. } => *fill,
            _ => None,
        },
        ColorField::Track => match w? {
            Widget::Progress { track, .. } | Widget::Gauge { track, .. } => Some(*track),
            Widget::BarChart { track, .. } => *track,
            _ => None,
        },
        ColorField::Grid => match w? {
            Widget::Graph { grid_color, .. } => Some(*grid_color),
            _ => None,
        },
        ColorField::Rule(i) => rules_of(n)?.get(*i).map(|r| r.color),
        ColorField::Accent => None,
    }
}

fn color_row(label: &'static str, id: &'static str, n: &Node, field: ColorField, p: Pal, cx: &mut Context<Editor>) -> Div {
    let c = color_of(n, &field);
    let hex = c.map(|c| c.to_hex()).unwrap_or_else(|| "None".into());
    let f2 = field.clone();
    row(label, p).child(
        hstack()
            .flex_1()
            .child(swatch(id, c, p, cx, move |e, at, _, cx| open(e, PopKind::Color(f2.clone()), at, cx)))
            .child(div().text_size(sp(11.)).font_family(MONO).text_color(p.muted).child(hex)),
    )
}

fn metric_display(id: &str, tel: &Telemetry) -> String {
    if id.is_empty() {
        return "None".into();
    }
    let label = tel.sensor(id).map(|s| s.label.clone()).unwrap_or_else(|| metric_label(id));
    if label == id {
        id.to_string()
    } else {
        format!("{label}  ·  {id}")
    }
}

impl Editor {
    pub fn render_props(&mut self, p: Pal, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let body = match self.selection.len() {
            0 => self.props_document(p, window, cx),
            1 => self.props_node(p, window, cx),
            _ => self.props_multi(p, cx),
        };
        div()
            .id("props")
            .flex()
            .flex_col()
            .w(sp(284.))
            .flex_none()
            .h_full()
            .bg(p.panel)
            .border_l_1()
            .border_color(p.border)
            .overflow_y_scroll()
            .child(body)
            .into_any_element()
    }

    fn props_document(&mut self, p: Pal, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let w = self.input("doc_w", window, cx);
        let h = self.input("doc_h", window, cx);
        let name = self.input("profile_name", window, cx);
        let games = self.input("games", window, cx);
        let status = self.shared.status.read().clone();
        let target_size = status.target_size;
        let has_target = target_size.0 > 0;
        let doc = self.doc();
        let mismatch = has_target && (doc.width as i32 != target_size.0 || doc.height as i32 != target_size.1);
        let is_default = self.settings.default_profile.as_deref() == Some(self.profile().id.as_str());
        let reference = doc.reference_image.clone();
        let exe = status.target_exe.to_lowercase();
        let assigned = !exe.is_empty() && self.profile().games.contains(&exe);
        div()
            .flex()
            .flex_col()
            .child(
                section("Profile", p)
                    .child(row("Name", p).child(field(&name, p, false)))
                    .child(row("Games", p).child(field(&games, p, false)))
                    .child(
                        div()
                            .text_size(sp(10.))
                            .text_color(p.dim)
                            .child("Executable names, comma separated. The profile activates automatically when one of them is the target."),
                    )
                    .when(!exe.is_empty(), |d| {
                        let exe2 = exe.clone();
                        d.child(button(
                            "assign",
                            if assigned { format!("Assigned to {exe}") } else { format!("Use for {exe}") },
                            p,
                            !assigned,
                            cx,
                            move |e, w, cx| {
                                let i = e.active;
                                if !e.profiles[i].games.contains(&exe2) {
                                    e.profiles[i].games.push(exe2.clone());
                                    e.dirty_profile = Some(std::time::Instant::now());
                                    e.sync_inputs(w, cx);
                                }
                                cx.notify();
                            },
                        ))
                    })
                    .child(
                        row("Default", p)
                            .child(toggle("default-prof", is_default, p, cx, |e, on, _, cx| {
                                e.settings.default_profile = on.then(|| e.profile().id.clone());
                                e.settings_changed(cx);
                            }))
                            .child(div().text_size(sp(11.)).text_color(p.dim).child("Used for games without a profile")),
                    ),
            )
            .child(
                section("Canvas", p)
                    .child(hstack().child(labeled_field("W", &w, p)).child(labeled_field("H", &h, p)))
                    .when(mismatch, |d| {
                        d.child(button(
                            "match-res",
                            format!("Match target ({}×{})", target_size.0, target_size.1),
                            p,
                            true,
                            cx,
                            move |e, w, cx| {
                                let (tw, th) = target_size;
                                e.edit(cx, |d, _| {
                                    d.width = tw as f32;
                                    d.height = th as f32;
                                    true
                                });
                                e.fit_pending = true;
                                e.sync_inputs(w, cx);
                            },
                        ))
                    })
                    .child(
                        div()
                            .text_size(sp(10.))
                            .text_color(p.dim)
                            .child("The canvas is the design resolution of the overlay. With Settings → Overlay → Size on Auto it is scaled in proportion to the game's resolution; anchors keep widgets in place at other aspect ratios."),
                    )
                    .child(
                        hstack()
                            .child(button("ref-load", "Reference image…", p, false, cx, |e, w, cx| e.load_reference(w, cx)))
                            .when(has_target, |d| {
                                d.child(button("ref-cap", "Capture target", p, false, cx, |e, _, cx| e.capture_reference(cx)))
                            })
                            .when(reference.is_some(), |d| {
                                d.child(icon_btn("ref-clear", "x", p, false, "Remove reference image", cx, |e, _, cx| {
                                    e.edit(cx, |d, _| {
                                        d.reference_image = None;
                                        true
                                    })
                                }))
                            }),
                    ),
            )
            .child(
                section("Getting started", p).child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(sp(4.))
                        .text_size(sp(11.))
                        .text_color(p.muted)
                        .child("1. Pick a game in the toolbar (or let auto-detect find it).")
                        .child("2. Add widgets from the left panel and arrange them.")
                        .child("3. Turn the overlay on. Toggle it in game with the hotkey.")
                        .child(div().text_color(p.dim).child(format!("Hotkey: {}", self.settings.toggle_hotkey.label()))),
                ),
            )
    }

    fn props_multi(&mut self, p: Pal, cx: &mut Context<Self>) -> Div {
        let n = self.selection.len();
        let align = |id: &'static str, ic: &'static str, tip: &'static str, how: &'static str, cx: &mut Context<Self>| {
            icon_btn(id, ic, p, false, tip, cx, move |e, _, cx| e.align(how, cx))
        };
        div().flex().flex_col().child(
            section("Selection", p)
                .child(div().text_size(sp(12.)).child(format!("{n} layers selected")))
                .child(
                    hstack()
                        .child(align("al-l", "align-start-vertical", "Align left", "left", cx))
                        .child(align("al-hc", "align-center-vertical", "Align horizontal centers", "hcenter", cx))
                        .child(align("al-r", "align-end-vertical", "Align right", "right", cx))
                        .child(align("al-t", "align-start-horizontal", "Align top", "top", cx))
                        .child(align("al-vc", "align-center-horizontal", "Align vertical centers", "vcenter", cx))
                        .child(align("al-b", "align-end-horizontal", "Align bottom", "bottom", cx)),
                )
                .child(
                    hstack()
                        .child(align("di-h", "align-horizontal-distribute-center", "Distribute horizontally", "hdist", cx))
                        .child(align("di-v", "align-vertical-distribute-center", "Distribute vertically", "vdist", cx)),
                )
                .child(
                    hstack()
                        .child(button("grp", "Group  Ctrl+G", p, true, cx, |e, w, cx| e.group_selection(w, cx)))
                        .child(button("dup", "Duplicate", p, false, cx, |e, w, cx| e.duplicate_selection(w, cx))),
                ),
        )
    }

    fn props_node(&mut self, p: Pal, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let Some(node) = self.selected().cloned() else { return div() };
        let id = node.id;
        let free = ops::is_free(self.doc(), id);
        let name = self.input("name", window, cx);
        let x = self.input("x", window, cx);
        let y = self.input("y", window, cx);
        let w = self.input("w", window, cx);
        let h = self.input("h", window, cx);
        let mut col = div().flex().flex_col();

        // Header
        col = col.child(
            div()
                .flex()
                .items_center()
                .gap(sp(6.))
                .px(sp(12.))
                .py(sp(10.))
                .border_b_1()
                .border_color(p.border)
                .child(div().text_size(sp(10.)).text_color(p.dim).child(node.type_name().to_uppercase()))
                .child(field(&name, p, false))
                .child(icon_btn(
                    "p-lock",
                    if node.locked { "lock" } else { "lock-open" },
                    p,
                    node.locked,
                    "Lock",
                    cx,
                    move |e, _, cx| e.toggle_lock(id, cx),
                ))
                .child(icon_btn(
                    "p-hide",
                    if node.hidden { "eye-off" } else { "eye" },
                    p,
                    node.hidden,
                    "Hide",
                    cx,
                    move |e, _, cx| e.toggle_hidden(id, cx),
                )),
        );

        // Layout
        let f = node.frame;
        let mut layout_sec = section("Layout", p);
        if free {
            layout_sec = layout_sec.child(hstack().child(labeled_field("X", &x, p)).child(labeled_field("Y", &y, p)));
        } else {
            layout_sec = layout_sec.child(
                div()
                    .text_size(sp(10.))
                    .text_color(p.dim)
                    .child("Positioned by the parent's auto layout. Drag to reorder."),
            );
        }
        layout_sec = layout_sec.child(hstack().child(labeled_field("W", &w, p)).child(labeled_field("H", &h, p)));
        let size_opts = || {
            vec![
                (SizeMode::Fixed, "Fixed".into()),
                (SizeMode::Hug, "Hug".into()),
                (SizeMode::Fill, "Fill".into()),
            ]
        };
        layout_sec = layout_sec
            .child(row("Width", p).child(segmented("wmode", size_opts(), &f.width, p, cx, move |e, m, w, cx| {
                e.edit(cx, |d, lay| {
                    let r = lay.rect(id).unwrap_or_default();
                    if let Some(n) = d.node_mut(id) {
                        if m == SizeMode::Fixed {
                            n.frame.w = r.w.max(1.0).round();
                        }
                        n.frame.width = m;
                    }
                    true
                });
                e.sync_inputs(w, cx);
            })))
            .child(row("Height", p).child(segmented("hmode", size_opts(), &f.height, p, cx, move |e, m, w, cx| {
                e.edit(cx, |d, lay| {
                    let r = lay.rect(id).unwrap_or_default();
                    if let Some(n) = d.node_mut(id) {
                        if m == SizeMode::Fixed {
                            n.frame.h = r.h.max(1.0).round();
                        }
                        n.frame.height = m;
                    }
                    true
                });
                e.sync_inputs(w, cx);
            })));
        if free {
            layout_sec = layout_sec.child(row("Anchor", p).child(self.anchor_picker(id, f.anchor, p, cx)));
        }
        col = col.child(layout_sec);

        // Container
        if let Some(c) = node.container().cloned() {
            let spacing = self.input("spacing", window, cx);
            let mut sec = section("Auto layout", p).child(segmented(
                "cmode",
                vec![
                    (LayoutMode::Absolute, "Free".into()),
                    (LayoutMode::Row, "Row".into()),
                    (LayoutMode::Column, "Column".into()),
                ],
                &c.mode,
                p,
                cx,
                move |e, m, _, cx| {
                    e.edit(cx, |d, _| {
                        if let Some(NodeKind::Container(c)) = d.node_mut(id).map(|n| &mut n.kind) {
                            c.mode = m;
                        }
                        true
                    })
                },
            ));
            if c.mode != LayoutMode::Absolute {
                sec = sec
                    .child(row("Spacing", p).child(field(&spacing, p, true)))
                    .child(row("Align", p).child(segmented(
                        "calign",
                        vec![
                            (Align::Start, "Start".into()),
                            (Align::Center, "Center".into()),
                            (Align::End, "End".into()),
                            (Align::Stretch, "Stretch".into()),
                        ],
                        &c.align,
                        p,
                        cx,
                        move |e, a, _, cx| {
                            e.edit(cx, |d, _| {
                                if let Some(NodeKind::Container(c)) = d.node_mut(id).map(|n| &mut n.kind) {
                                    c.align = a;
                                }
                                true
                            })
                        },
                    )))
                    .child(row("Distribute", p).child(segmented(
                        "cjust",
                        vec![
                            (Justify::Start, "Start".into()),
                            (Justify::Center, "Center".into()),
                            (Justify::End, "End".into()),
                            (Justify::SpaceBetween, "Between".into()),
                        ],
                        &c.justify,
                        p,
                        cx,
                        move |e, j, _, cx| {
                            e.edit(cx, |d, _| {
                                if let Some(NodeKind::Container(c)) = d.node_mut(id).map(|n| &mut n.kind) {
                                    c.justify = j;
                                }
                                true
                            })
                        },
                    )));
            }
            sec = sec.child(row("Clip", p).child(toggle("clip", c.clip, p, cx, move |e, on, _, cx| {
                e.edit(cx, |d, _| {
                    if let Some(NodeKind::Container(c)) = d.node_mut(id).map(|n| &mut n.kind) {
                        c.clip = on;
                    }
                    true
                })
            })));
            col = col.child(sec);
        }

        // Widget specifics
        if let Some(wd) = node.widget().cloned() {
            col = col.child(self.props_widget(&node, &wd, p, window, cx));
        }

        // Appearance
        let pad = self.input("pad", window, cx);
        let radius = self.input("radius", window, cx);
        let bw = self.input("border_w", window, cx);
        let opacity = self.input("opacity", window, cx);
        col = col.child(
            section("Appearance", p)
                .child(color_row("Fill", "c-bg", &node, ColorField::Background, p, cx))
                .child(color_row("Border", "c-border", &node, ColorField::Border, p, cx).child(div().w(sp(56.)).child(field(&bw, p, true))))
                .child(hstack().child(labeled_field("R", &radius, p)).child(labeled_field("%", &opacity, p)))
                .child(row("Padding", p).child(field(&pad, p, true))),
        );

        // Conditional colors
        if let Some(rules) = rules_of(&node).cloned() {
            col = col.child(self.props_rules(id, &rules, p, window, cx));
        }

        // Visibility
        let vis = self.input("visible_when", window, cx);
        let vis_err = node
            .visible_when
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .and_then(|s| framekit_core::expr::parse(s).err())
            .map(|e| e.to_string());
        col = col.child(
            section("Conditional visibility", p).child(field(&vis, p, true)).child(
                div()
                    .text_size(sp(10.))
                    .text_color(if vis_err.is_some() { p.danger } else { p.dim })
                    .child(vis_err.unwrap_or_else(|| "Show only while true, e.g. fps < 60 or gpu.temp >= 80. Empty = always.".into())),
            ),
        );
        col
    }

    fn anchor_picker(&mut self, id: NodeId, cur: Anchor, p: Pal, cx: &mut Context<Self>) -> Div {
        let mut grid = div()
            .flex()
            .flex_col()
            .gap(sp(2.))
            .p(sp(3.))
            .rounded(sp(4.))
            .bg(p.bg)
            .border_1()
            .border_color(p.border);
        for r in 0..3 {
            let mut line = div().flex().gap(sp(2.));
            for c in 0..3 {
                let a = Anchor::ALL[r * 3 + c];
                let active = a == cur;
                line = line.child(
                    div()
                        .id(SharedString::from(format!("anc-{}", r * 3 + c)))
                        .size(sp(14.))
                        .rounded(sp(2.))
                        .cursor_pointer()
                        .bg(if active { p.accent } else { p.border })
                        .hover(|s| s.bg(p.border_strong))
                        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(a.label()).build(window, cx))
                        .on_click(cx.listener(move |e, _: &ClickEvent, w, cx| {
                            // Keep the node where it is on screen while changing the anchor.
                            let screen = (e.doc().width, e.doc().height);
                            e.edit(cx, |d, lay| {
                                let Some(r) = lay.rect(id) else { return false };
                                if let Some(n) = d.node_mut(id) {
                                    n.frame.anchor = a;
                                }
                                ops::set_rect(d, lay, id, r, screen);
                                true
                            });
                            e.sync_inputs(w, cx);
                        })),
                );
            }
            grid = grid.child(line);
        }
        div()
            .flex()
            .items_center()
            .gap(sp(8.))
            .child(grid)
            .child(div().text_size(sp(11.)).text_color(p.muted).child(cur.label()))
    }

    fn source_row(&mut self, node: &Node, p: Pal, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let src = node.widget().and_then(|w| w.source()).cloned().unwrap_or_default();
        let label = self.telemetry_snapshot(|t| metric_display(&src.metric, t));
        let live = self.telemetry_snapshot(|t| {
            let v = t.values.get(&src.metric).copied();
            let unit = framekit_core::metrics::MetricSource::unit(t, &src.metric);
            let f = framekit_core::format::format_value(v, unit, &Default::default());
            format!("{}{}", f.number, f.unit)
        });
        let expr = self.input("expr", window, cx);
        let err = src
            .expr
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .and_then(|s| framekit_core::expr::parse(s).err())
            .map(|e| e.to_string());
        div()
            .flex()
            .flex_col()
            .gap(sp(6.))
            .child(row("Source", p).child(dropdown("src", label, p, cx, |e, at, w, cx| {
                if let Some(s) = e.inputs.get("search_metric").cloned() {
                    s.update(cx, |s, cx| s.set_value("", w, cx));
                }
                open(e, PopKind::Metric(MetricField::Source), at, cx)
            })))
            .child(row("Live", p).child(div().text_size(sp(11.)).font_family(MONO).text_color(p.muted).child(live)))
            .child(row("Expression", p).child(field(&expr, p, true)))
            .child(
                div()
                    .text_size(sp(10.))
                    .text_color(if err.is_some() { p.danger } else { p.dim })
                    .child(err.unwrap_or_else(|| "Optional. x is the source value: x / 1024, x * 9 / 5 + 32, max(x, gpu.hotspot)".into())),
            )
    }

    fn text_style_rows(&mut self, node: &Node, p: Pal, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let Some(ts) = (match node.widget() {
            Some(Widget::Value { text, .. } | Widget::Text { text, .. }) => Some(text.clone()),
            _ => None,
        }) else {
            return div();
        };
        let id = node.id;
        let size = self.input("font_size", window, cx);
        div()
            .flex()
            .flex_col()
            .gap(sp(6.))
            .child(row("Font", p).child(dropdown("font", ts.family.clone(), p, cx, |e, at, w, cx| {
                if let Some(s) = e.inputs.get("search_font").cloned() {
                    s.update(cx, |s, cx| s.set_value("", w, cx));
                }
                open(e, PopKind::Font, at, cx)
            })))
            .child(row("Size", p).child(div().w(sp(56.)).child(field(&size, p, true))).child(dropdown(
                "weight",
                weight_name(ts.weight),
                p,
                cx,
                |e, at, _, cx| open(e, PopKind::Weight, at, cx),
            )))
            .child(color_row("Color", "c-text", node, ColorField::TextColor, p, cx))
            .child(row("Align", p).child(segmented(
                "talign",
                vec![
                    (TextAlign::Left, "Left".into()),
                    (TextAlign::Center, "Center".into()),
                    (TextAlign::Right, "Right".into()),
                ],
                &ts.align,
                p,
                cx,
                move |e, a, _, cx| {
                    e.edit(cx, |d, _| {
                        if let Some(t) = d.node_mut(id).and_then(|n| n.widget_mut()).and_then(|w| w.text_style_mut()) {
                            t.align = a;
                        }
                        true
                    })
                },
            )))
    }

    fn props_widget(&mut self, node: &Node, w: &Widget, p: Pal, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let id = node.id;
        let mut out = div().flex().flex_col();
        match w {
            Widget::Value { format, unit_color, .. } => {
                let prefix = self.input("prefix", window, cx);
                let suffix = self.input("suffix", window, cx);
                let us = self.input("unit_scale", window, cx);
                let md = self.input("min_digits", window, cx);
                let unit_custom = self.input("unit_custom", window, cx);
                let dec_label = format.decimals.map(|d| d.to_string()).unwrap_or_else(|| "Auto".into());
                let unit_label = match &format.unit {
                    UnitMode::Auto => "Auto".to_string(),
                    UnitMode::Hidden => "Hidden".to_string(),
                    UnitMode::Custom(_) => "Custom".to_string(),
                };
                let fahrenheit = format.fahrenheit;
                let bs = match format.byte_scale {
                    ByteScale::Auto => "Auto",
                    ByteScale::KB => "KB",
                    ByteScale::MB => "MB",
                    ByteScale::GB => "GB",
                };
                let custom = matches!(format.unit, UnitMode::Custom(_));
                let _ = unit_color;
                out = out
                    .child(section("Data", p).child(self.source_row(node, p, window, cx)))
                    .child(section("Text", p).child(self.text_style_rows(node, p, window, cx)))
                    .child(
                        section("Number format", p)
                            .child(row("Decimals", p).child(dropdown("dec", dec_label, p, cx, |e, at, _, cx| open(e, PopKind::Decimals, at, cx))))
                            .child(row("Unit", p).child(dropdown("unitm", unit_label, p, cx, |e, at, _, cx| open(e, PopKind::UnitMode, at, cx))))
                            .when(custom, |d| d.child(row("Unit text", p).child(field(&unit_custom, p, false))))
                            .child(
                                row("Unit size", p)
                                    .child(div().w(sp(56.)).child(field(&us, p, true)))
                                    .child(div().text_size(sp(10.)).text_color(p.dim).child("% of number")),
                            )
                            .child(color_row("Unit color", "c-unit", node, ColorField::UnitColor, p, cx))
                            .child(hstack().child(labeled_field("Prefix", &prefix, p)).child(labeled_field("Suffix", &suffix, p)))
                            .child(row("Bytes as", p).child(dropdown("bscale", bs, p, cx, |e, at, _, cx| open(e, PopKind::ByteScale, at, cx))))
                            .child(row("Min digits", p).child(div().w(sp(56.)).child(field(&md, p, true))))
                            .child(row("Fahrenheit", p).child(toggle("fahr", fahrenheit, p, cx, move |e, on, _, cx| {
                                e.edit(cx, |d, _| {
                                    if let Some(Widget::Value { format, .. }) = d.node_mut(id).and_then(|n| n.widget_mut()) {
                                        format.fahrenheit = on;
                                    }
                                    true
                                })
                            }))),
                    );
            }
            Widget::Text { .. } => {
                let content = self.input("content", window, cx);
                out = out
                    .child(
                        section("Content", p).child(field(&content, p, false)).child(
                            div()
                                .text_size(sp(10.))
                                .text_color(p.dim)
                                .child("Insert live values with {metric}, e.g. {gpu.name}, {gpu.temp:1}, {sys.time}. \\n for a new line."),
                        ),
                    )
                    .child(section("Text", p).child(self.text_style_rows(node, p, window, cx)));
            }
            Widget::Graph { kind, scale, .. } => {
                let hist = self.input("history", window, cx);
                let th = self.input("thickness", window, cx);
                let gl = self.input("grid_lines", window, cx);
                let smin = self.input("scale_min", window, cx);
                let smax = self.input("scale_max", window, cx);
                let auto = scale.auto;
                out = out.child(section("Data", p).child(self.source_row(node, p, window, cx))).child(
                    section("Graph", p)
                        .child(segmented(
                            "gkind",
                            vec![
                                (GraphKind::Line, "Line".into()),
                                (GraphKind::Area, "Area".into()),
                                (GraphKind::Bars, "Bars".into()),
                            ],
                            kind,
                            p,
                            cx,
                            move |e, k, _, cx| {
                                e.edit(cx, |d, _| {
                                    if let Some(Widget::Graph { kind, .. }) = d.node_mut(id).and_then(|n| n.widget_mut()) {
                                        *kind = k;
                                    }
                                    true
                                })
                            },
                        ))
                        .child(hstack().child(labeled_field("Secs", &hist, p)).child(labeled_field("Line", &th, p)))
                        .child(color_row("Color", "c-prim", node, ColorField::Primary, p, cx))
                        .child(color_row("Fill", "c-fill", node, ColorField::Fill, p, cx))
                        .child(row("Auto scale", p).child(toggle("gauto", auto, p, cx, move |e, on, _, cx| {
                            e.edit(cx, |d, _| {
                                if let Some(Widget::Graph { scale, .. }) = d.node_mut(id).and_then(|n| n.widget_mut()) {
                                    scale.auto = on;
                                }
                                true
                            })
                        })))
                        .when(!auto, |d| {
                            d.child(hstack().child(labeled_field("Min", &smin, p)).child(labeled_field("Max", &smax, p)))
                        })
                        .child(row("Grid lines", p).child(div().w(sp(56.)).child(field(&gl, p, true))))
                        .child(color_row("Grid", "c-grid", node, ColorField::Grid, p, cx)),
                );
            }
            Widget::BarChart { vertical, scale, .. } => {
                let sources = self.input("sources", window, cx);
                let gap = self.input("gap", window, cx);
                let smin = self.input("scale_min", window, cx);
                let smax = self.input("scale_max", window, cx);
                let (vertical, auto) = (*vertical, scale.auto);
                out = out.child(
                    section("Bars", p)
                        .child(row("Sources", p).child(field(&sources, p, true)).child(div().w(sp(60.)).child(dropdown(
                            "bsrc",
                            "Pick",
                            p,
                            cx,
                            |e, at, w, cx| {
                                if let Some(s) = e.inputs.get("search_metric").cloned() {
                                    s.update(cx, |s, cx| s.set_value("", w, cx));
                                }
                                open(e, PopKind::Metric(MetricField::BarSources), at, cx)
                            },
                        ))))
                        .child(
                            div()
                                .text_size(sp(10.))
                                .text_color(p.dim)
                                .child("A pattern like cpu.core*.util, or ids separated by commas."),
                        )
                        .child(row("Direction", p).child(segmented(
                            "bdir",
                            vec![(true, "Columns".into()), (false, "Rows".into())],
                            &vertical,
                            p,
                            cx,
                            move |e, v, _, cx| {
                                e.edit(cx, |d, _| {
                                    if let Some(Widget::BarChart { vertical, .. }) = d.node_mut(id).and_then(|n| n.widget_mut()) {
                                        *vertical = v;
                                    }
                                    true
                                })
                            },
                        )))
                        .child(row("Gap", p).child(div().w(sp(56.)).child(field(&gap, p, true))))
                        .child(color_row("Color", "c-prim", node, ColorField::Primary, p, cx))
                        .child(color_row("Track", "c-track", node, ColorField::Track, p, cx))
                        .child(row("Auto scale", p).child(toggle("bauto", auto, p, cx, move |e, on, _, cx| {
                            e.edit(cx, |d, _| {
                                if let Some(Widget::BarChart { scale, .. }) = d.node_mut(id).and_then(|n| n.widget_mut()) {
                                    scale.auto = on;
                                }
                                true
                            })
                        })))
                        .when(!auto, |d| {
                            d.child(hstack().child(labeled_field("Min", &smin, p)).child(labeled_field("Max", &smax, p)))
                        }),
                );
            }
            Widget::Progress { vertical, .. } => {
                let min = self.input("min", window, cx);
                let max = self.input("max", window, cx);
                let vertical = *vertical;
                out = out.child(section("Data", p).child(self.source_row(node, p, window, cx))).child(
                    section("Bar", p)
                        .child(hstack().child(labeled_field("Min", &min, p)).child(labeled_field("Max", &max, p)))
                        .child(row("Direction", p).child(segmented(
                            "pdir",
                            vec![(false, "Horizontal".into()), (true, "Vertical".into())],
                            &vertical,
                            p,
                            cx,
                            move |e, v, _, cx| {
                                e.edit(cx, |d, _| {
                                    if let Some(Widget::Progress { vertical, .. }) = d.node_mut(id).and_then(|n| n.widget_mut()) {
                                        *vertical = v;
                                    }
                                    true
                                })
                            },
                        )))
                        .child(color_row("Color", "c-prim", node, ColorField::Primary, p, cx))
                        .child(color_row("Track", "c-track", node, ColorField::Track, p, cx)),
                );
            }
            Widget::Gauge { .. } => {
                let min = self.input("min", window, cx);
                let max = self.input("max", window, cx);
                let th = self.input("thickness", window, cx);
                let sweep = self.input("sweep", window, cx);
                out = out.child(section("Data", p).child(self.source_row(node, p, window, cx))).child(
                    section("Gauge", p)
                        .child(hstack().child(labeled_field("Min", &min, p)).child(labeled_field("Max", &max, p)))
                        .child(hstack().child(labeled_field("Width", &th, p)).child(labeled_field("Arc°", &sweep, p)))
                        .child(color_row("Color", "c-prim", node, ColorField::Primary, p, cx))
                        .child(color_row("Track", "c-track", node, ColorField::Track, p, cx)),
                );
            }
            Widget::Rect => {}
            Widget::Divider { vertical, .. } => {
                let th = self.input("thickness", window, cx);
                let vertical = *vertical;
                out = out.child(
                    section("Divider", p)
                        .child(color_row("Color", "c-prim", node, ColorField::Primary, p, cx))
                        .child(row("Thickness", p).child(div().w(sp(56.)).child(field(&th, p, true))))
                        .child(row("Direction", p).child(segmented(
                            "ddir",
                            vec![(false, "Horizontal".into()), (true, "Vertical".into())],
                            &vertical,
                            p,
                            cx,
                            move |e, v, _, cx| {
                                e.edit(cx, |d, _| {
                                    if let Some(Widget::Divider { vertical, .. }) = d.node_mut(id).and_then(|n| n.widget_mut()) {
                                        *vertical = v;
                                    }
                                    true
                                })
                            },
                        ))),
                );
            }
            Widget::Image { fit, .. } => {
                let path = self.input("image_path", window, cx);
                out = out.child(
                    section("Image", p)
                        .child(row("File", p).child(field(&path, p, false)))
                        .child(button("img-browse", "Choose file…", p, false, cx, move |e, w, cx| e.choose_image(id, w, cx)))
                        .child(row("Fit", p).child(segmented(
                            "ifit",
                            vec![
                                (ImageFit::Contain, "Contain".into()),
                                (ImageFit::Cover, "Cover".into()),
                                (ImageFit::Stretch, "Stretch".into()),
                            ],
                            fit,
                            p,
                            cx,
                            move |e, f, _, cx| {
                                e.edit(cx, |d, _| {
                                    if let Some(Widget::Image { fit, .. }) = d.node_mut(id).and_then(|n| n.widget_mut()) {
                                        *fit = f;
                                    }
                                    true
                                })
                            },
                        ))),
                );
            }
            Widget::Icon { icon: ic, .. } => {
                let stroke = self.input("stroke", window, cx);
                out = out.child(
                    section("Icon", p)
                        .child(row("Shape", p).child(dropdown("icon", ic.label(), p, cx, |e, at, _, cx| open(e, PopKind::Icon, at, cx))))
                        .child(color_row("Color", "c-prim", node, ColorField::Primary, p, cx))
                        .child(row("Stroke", p).child(div().w(sp(56.)).child(field(&stroke, p, true)))),
                );
            }
        }
        out
    }

    fn props_rules(&mut self, id: NodeId, rules: &[ColorRule], p: Pal, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut sec = section("Conditional colors", p);
        let node = self.doc().node(id).cloned();
        for (i, r) in rules.iter().enumerate() {
            let val = self.input(&format!("rule_val_{i}"), window, cx);
            let ex = self.input(&format!("rule_expr_{i}"), window, cx);
            let uses_expr = r.expr.is_some();
            let mut line = hstack().child(div().text_size(sp(10.)).text_color(p.dim).w(sp(14.)).child("if"));
            if !uses_expr {
                line = line
                    .child(div().w(sp(44.)).child(dropdown(
                        SharedString::from(format!("rop-{i}")),
                        format!("x {}", r.op.symbol()),
                        p,
                        cx,
                        move |e, at, _, cx| open(e, PopKind::RuleOp(i), at, cx),
                    )))
                    .child(div().w(sp(64.)).child(field(&val, p, true)));
            } else {
                line = line.child(field(&ex, p, true));
            }
            if let Some(n) = &node {
                let c = color_of(n, &ColorField::Rule(i));
                line = line.child(swatch(SharedString::from(format!("rc-{i}")), c, p, cx, move |e, at, _, cx| {
                    open(e, PopKind::Color(ColorField::Rule(i)), at, cx)
                }));
            }
            line = line
                .child(icon_btn(
                    SharedString::from(format!("rx-{i}")),
                    "hash",
                    p,
                    uses_expr,
                    "Use an expression instead of a threshold",
                    cx,
                    move |e, w, cx| {
                        e.edit(cx, |d, _| {
                            if let Some(r) = d
                                .node_mut(id)
                                .and_then(|n| n.widget_mut())
                                .and_then(|w| w.rules_mut())
                                .and_then(|r| r.get_mut(i))
                            {
                                r.expr = if r.expr.is_some() { None } else { Some("x > 0".into()) };
                            }
                            true
                        });
                        e.sync_inputs(w, cx);
                    },
                ))
                .child(icon_btn(
                    SharedString::from(format!("rd-{i}")),
                    "trash",
                    p,
                    false,
                    "Remove rule",
                    cx,
                    move |e, w, cx| {
                        e.edit(cx, |d, _| {
                            if let Some(r) = d.node_mut(id).and_then(|n| n.widget_mut()).and_then(|w| w.rules_mut()) {
                                if i < r.len() {
                                    r.remove(i);
                                }
                            }
                            true
                        });
                        e.sync_inputs(w, cx);
                    },
                ));
            sec = sec.child(line);
        }
        sec.child(
            div()
                .text_size(sp(10.))
                .text_color(p.dim)
                .child("First matching rule replaces the color. x is the widget's value."),
        )
        .child(button("rule-add", "Add rule", p, false, cx, move |e, w, cx| {
            e.edit(cx, |d, _| {
                if let Some(r) = d.node_mut(id).and_then(|n| n.widget_mut()).and_then(|w| w.rules_mut()) {
                    r.push(ColorRule {
                        op: CompareOp::Ge,
                        value: 80.0,
                        expr: None,
                        color: Color::hex(0xF87171),
                    });
                }
                true
            });
            e.sync_inputs(w, cx);
        }))
    }

    pub fn choose_image(&mut self, id: NodeId, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose image".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let s = path.to_string_lossy().to_string();
            let _ = this.update_in(cx, |e, w, cx| {
                e.edit(cx, |d, _| {
                    if let Some(Widget::Image { path, .. }) = d.node_mut(id).and_then(|n| n.widget_mut()) {
                        *path = s.clone();
                    }
                    true
                });
                e.sync_inputs(w, cx);
            });
        })
        .detach();
    }

    pub fn load_reference(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Reference screenshot".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let s = path.to_string_lossy().to_string();
            let _ = this.update_in(cx, |e, _, cx| {
                e.images.remove(&s);
                e.edit(cx, |d, _| {
                    d.reference_image = Some(s.clone());
                    true
                });
            });
        })
        .detach();
    }

    /// Screenshot of the target's client area (screen capture, no access to the game).
    pub fn capture_reference(&mut self, cx: &mut Context<Self>) {
        let st = self.shared.status.read().clone();
        let Some(h) = st.target_hwnd else {
            self.notify_error("No target window to capture.");
            return;
        };
        let Some(ws) = framekit_native::targets::window_state(h) else { return };
        let dir = framekit_native::util::app_dir().join("references");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(format!("{}.png", self.profile().id)).to_string_lossy().to_string();
        match framekit_native::diag::capture_png(ws.client, &path) {
            Ok(()) => {
                self.images.remove(&path);
                let (w, h) = (ws.client.w as f32, ws.client.h as f32);
                self.edit(cx, |d, _| {
                    d.reference_image = Some(path.clone());
                    d.width = w;
                    d.height = h;
                    true
                });
                self.fit_pending = true;
                self.notify("Captured the target as the canvas reference. Make sure the game was visible.");
            }
            Err(e) => self.notify_error(format!("Capture failed: {e}")),
        }
    }
}

pub fn weight_name(w: u16) -> String {
    match w {
        0..=150 => "Thin",
        151..=250 => "Extra light",
        251..=350 => "Light",
        351..=450 => "Regular",
        451..=550 => "Medium",
        551..=650 => "Semibold",
        651..=750 => "Bold",
        751..=850 => "Extra bold",
        _ => "Black",
    }
    .to_string()
}

#[allow(dead_code)]
fn _hsla(c: Color) -> Hsla {
    hsla(c)
}
