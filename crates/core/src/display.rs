//! Turns a laid-out document into a flat list of drawing commands. The native overlay
//! renderer (Direct2D) and the editor canvas (GPUI) both consume this list.

use crate::color::Color;
use crate::icons;
use crate::layout::{LayoutResult, Rect, Resolver, TextBlock};
use crate::metrics::Unit;
use crate::model::{ColorRule, Document, GraphKind, ImageFit, NodeId, NodeKind, Scale, TextAlign, TextStyle, Widget};

#[derive(Clone, Debug, PartialEq)]
pub enum DrawCmd {
    Rect {
        rect: Rect,
        radius: f32,
        fill: Option<Color>,
        stroke: Option<(Color, f32)>,
    },
    Text {
        x: f32,
        baseline: f32,
        text: String,
        family: String,
        size: f32,
        weight: u16,
        color: Color,
    },
    Polyline {
        points: Vec<(f32, f32)>,
        color: Color,
        width: f32,
        closed: bool,
    },
    Polygon {
        points: Vec<(f32, f32)>,
        color: Color,
    },
    Image {
        rect: Rect,
        path: String,
        fit: ImageFit,
        opacity: f32,
    },
    PushClip {
        rect: Rect,
        radius: f32,
    },
    PopClip,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DisplayList {
    pub cmds: Vec<DrawCmd>,
}

impl DisplayList {
    /// Bounding box of everything drawn (used to size the overlay's dirty region).
    pub fn bounds(&self) -> Option<Rect> {
        let mut acc: Option<Rect> = None;
        let mut add = |r: Rect| acc = Some(acc.map_or(r, |a| a.union(&r)));
        for c in &self.cmds {
            match c {
                DrawCmd::Rect { rect, .. } | DrawCmd::Image { rect, .. } => add(*rect),
                DrawCmd::Polyline { points, .. } | DrawCmd::Polygon { points, .. } => {
                    for p in points {
                        add(Rect::new(p.0, p.1, 0.0, 0.0));
                    }
                }
                DrawCmd::Text { x, baseline, size, .. } => add(Rect::new(*x, baseline - size, size * 2.0, size * 1.4)),
                _ => {}
            }
        }
        acc
    }
}

fn apply_rules(rules: &[ColorRule], value: Option<f64>, base: Color, r: &mut Resolver) -> Color {
    for rule in rules {
        let hit = match rule.expr.as_deref().map(str::trim).filter(|e| !e.is_empty()) {
            Some(e) => r.condition(e, value).unwrap_or(false),
            None => value.is_some_and(|v| rule.op.test(v, rule.value)),
        };
        if hit {
            return rule.color;
        }
    }
    base
}

fn scale_range(scale: &Scale, values: impl Iterator<Item = f64>, unit: Unit) -> (f64, f64) {
    if !scale.auto {
        let (a, b) = (scale.min, scale.max);
        return if (b - a).abs() < 1e-9 { (a, a + 1.0) } else { (a, b) };
    }
    if unit == Unit::Percent {
        return (0.0, 100.0);
    }
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for v in values {
        lo = lo.min(v);
        hi = hi.max(v);
    }
    if !lo.is_finite() {
        return (0.0, 1.0);
    }
    let lo = if lo >= 0.0 { 0.0 } else { lo * 1.1 };
    let hi = if hi <= lo { lo + 1.0 } else { hi + (hi - lo) * 0.1 };
    (lo, hi)
}

pub struct Builder<'a, 'b> {
    pub doc: &'a Document,
    pub layout: &'a LayoutResult,
    pub resolver: Resolver<'b>,
    pub out: DisplayList,
}

pub fn build(doc: &Document, layout: &LayoutResult, resolver: Resolver) -> DisplayList {
    let mut b = Builder {
        doc,
        layout,
        resolver,
        out: DisplayList::default(),
    };
    for &r in &doc.roots {
        b.node(r, 1.0);
    }
    b.out
}

impl Builder<'_, '_> {
    fn push(&mut self, c: DrawCmd) {
        self.out.cmds.push(c);
    }

    fn node(&mut self, id: NodeId, parent_opacity: f32) {
        if !self.layout.is_visible(id) {
            return;
        }
        let (Some(node), Some(rect)) = (self.doc.node(id), self.layout.rect(id)) else {
            return;
        };
        let op = parent_opacity * node.style.opacity.clamp(0.0, 1.0);
        if op <= 0.001 {
            return;
        }
        let st = &node.style;
        let fill = st.background.map(|c| c.fade(op)).filter(|c| c.a > 0);
        let stroke = st
            .border
            .filter(|_| st.border_width > 0.0)
            .map(|c| (c.fade(op), st.border_width))
            .filter(|(c, _)| c.a > 0);
        if fill.is_some() || stroke.is_some() {
            self.push(DrawCmd::Rect {
                rect,
                radius: st.radius,
                fill,
                stroke,
            });
        }
        let content = rect.inset(st.padding.l, st.padding.t, st.padding.r, st.padding.b);
        match &node.kind {
            NodeKind::Container(c) => {
                if c.clip {
                    self.push(DrawCmd::PushClip { rect, radius: st.radius });
                }
                for &k in &node.children {
                    self.node(k, op);
                }
                if c.clip {
                    self.push(DrawCmd::PopClip);
                }
            }
            NodeKind::Widget(w) => self.widget(id, w, rect, content, op, st.radius),
        }
    }

    fn text_lines(&mut self, block: &TextBlock, content: Rect, style: &TextStyle, color: Color, unit_scale: f32, unit_color: Color) {
        let total = block.height;
        let mut y = content.y + ((content.h - total) / 2.0).max(0.0).min(content.h.max(0.0));
        if content.h < total {
            y = content.y;
        }
        let n = block.lines.len();
        for (i, line) in block.lines.iter().enumerate() {
            let baseline = y + line.ascent;
            let x = match style.align {
                TextAlign::Left => content.x,
                TextAlign::Center => content.x + (content.w - line.width) / 2.0,
                TextAlign::Right => content.right() - line.width,
            };
            if !line.number.is_empty() {
                self.push(DrawCmd::Text {
                    x,
                    baseline,
                    text: line.number.clone(),
                    family: style.family.clone(),
                    size: style.size,
                    weight: style.weight,
                    color,
                });
            }
            if !line.unit.is_empty() {
                self.push(DrawCmd::Text {
                    x: x + line.number_w + line.gap,
                    baseline,
                    text: line.unit.clone(),
                    family: style.family.clone(),
                    size: style.size * unit_scale,
                    weight: style.weight,
                    color: unit_color,
                });
            }
            let h = line.ascent + line.descent;
            y += if i + 1 < n { h * crate::layout::LINE_GAP } else { h };
        }
    }

    fn widget(&mut self, id: NodeId, w: &Widget, rect: Rect, content: Rect, op: f32, radius: f32) {
        match w {
            Widget::Value {
                text,
                unit_scale,
                unit_color,
                rules,
                ..
            } => {
                let value = self.layout.values.get(&id).copied().flatten();
                let color = apply_rules(rules, value, text.color, &mut self.resolver).fade(op);
                let ucol = unit_color.map(|c| c.fade(op)).unwrap_or(color);
                if let Some(block) = self.layout.texts.get(&id) {
                    let block = block.clone();
                    self.text_lines(&block, content, text, color, unit_scale.clamp(0.2, 2.0), ucol);
                }
            }
            Widget::Text { text, .. } => {
                if let Some(block) = self.layout.texts.get(&id) {
                    let block = block.clone();
                    let c = text.color.fade(op);
                    self.text_lines(&block, content, text, c, 1.0, c);
                }
            }
            Widget::Graph {
                source,
                kind,
                history_secs,
                color,
                fill,
                thickness,
                scale,
                grid_lines,
                grid_color,
                rules,
            } => {
                let current = self.resolver.value(source);
                let color = apply_rules(rules, current, *color, &mut self.resolver).fade(op);
                let r = content;
                if *grid_lines > 0 && grid_color.a > 0 {
                    let gc = grid_color.fade(op);
                    for i in 0..=*grid_lines {
                        let y = (r.y + r.h * i as f32 / *grid_lines as f32).round() + 0.5;
                        self.push(DrawCmd::Polyline {
                            points: vec![(r.x, y), (r.right(), y)],
                            color: gc,
                            width: 1.0,
                            closed: false,
                        });
                    }
                }
                let secs = history_secs.clamp(1.0, 600.0) as f64;
                let now = self.resolver.metrics.now();
                let unit = self.resolver.unit(source);
                let expr = source.expr.clone().filter(|e| !e.trim().is_empty());
                let Some(hist) = self.resolver.metrics.history(&source.metric) else {
                    self.na_label(r, op);
                    return;
                };
                let raw: Vec<(f64, f32)> = hist.since(now, secs).collect();
                let mut samples: Vec<(f64, f64)> = Vec::with_capacity(raw.len());
                for (t, v) in raw {
                    let v = match &expr {
                        Some(e) => match self.resolver.exprs.eval(e, self.resolver.metrics, Some(v as f64)) {
                            Some(v) => v,
                            None => continue,
                        },
                        None => v as f64,
                    };
                    samples.push((t, v));
                }
                if samples.is_empty() {
                    self.na_label(r, op);
                    return;
                }
                let (lo, hi) = scale_range(scale, samples.iter().map(|s| s.1), unit);
                // Bucket to at most one point per device pixel, keeping peaks (spikes matter
                // for frametime graphs).
                let cols = (r.w.max(1.0) as usize).max(1);
                let mut buckets: Vec<Option<f64>> = vec![None; cols];
                for (t, v) in &samples {
                    let fx = 1.0 - ((now - t) / secs).clamp(0.0, 1.0);
                    let i = ((fx * (cols - 1) as f64).round() as usize).min(cols - 1);
                    buckets[i] = Some(buckets[i].map_or(*v, |b: f64| b.max(*v)));
                }
                let ymap = |v: f64| -> f32 {
                    let t = ((v - lo) / (hi - lo)).clamp(0.0, 1.0) as f32;
                    r.bottom() - t * r.h
                };
                let pts: Vec<(f32, f32)> = buckets
                    .iter()
                    .enumerate()
                    .filter_map(|(i, b)| b.map(|v| (r.x + i as f32 * r.w / (cols.max(2) - 1) as f32, ymap(v))))
                    .collect();
                match kind {
                    GraphKind::Line | GraphKind::Area => {
                        if *kind == GraphKind::Area && pts.len() >= 2 {
                            let fc = fill.unwrap_or(color.with_alpha(color.a / 4)).fade(op);
                            let mut poly = Vec::with_capacity(pts.len() + 2);
                            poly.push((pts[0].0, r.bottom()));
                            poly.extend(pts.iter().copied());
                            poly.push((pts[pts.len() - 1].0, r.bottom()));
                            self.push(DrawCmd::Polygon { points: poly, color: fc });
                        }
                        if pts.len() >= 2 {
                            self.push(DrawCmd::Polyline {
                                points: pts,
                                color,
                                width: thickness.max(0.5),
                                closed: false,
                            });
                        }
                    }
                    GraphKind::Bars => {
                        let n = (r.w / (thickness.max(1.0) + 1.0)).floor().max(1.0) as usize;
                        let bw = r.w / n as f32;
                        let mut bars: Vec<Option<f64>> = vec![None; n];
                        for (t, v) in &samples {
                            let fx = 1.0 - ((now - t) / secs).clamp(0.0, 1.0);
                            let i = ((fx * (n - 1) as f64).round() as usize).min(n - 1);
                            bars[i] = Some(bars[i].map_or(*v, |b: f64| b.max(*v)));
                        }
                        let fc = fill.map(|c| c.fade(op)).unwrap_or(color);
                        for (i, b) in bars.iter().enumerate() {
                            if let Some(v) = b {
                                let y = ymap(*v);
                                self.push(DrawCmd::Rect {
                                    rect: Rect::new(r.x + i as f32 * bw, y, (bw - 1.0).max(1.0), r.bottom() - y),
                                    radius: 0.0,
                                    fill: Some(fc),
                                    stroke: None,
                                });
                            }
                        }
                    }
                }
            }
            Widget::BarChart {
                sources,
                color,
                track,
                gap,
                scale,
                vertical,
                rules,
            } => {
                let ids: Vec<String> = if sources.contains('*') {
                    self.resolver.metrics.matching(sources.trim())
                } else {
                    sources.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
                };
                if ids.is_empty() {
                    self.na_label(content, op);
                    return;
                }
                let vals: Vec<Option<f64>> = ids.iter().map(|i| self.resolver.metrics.value(i)).collect();
                let unit = self.resolver.metrics.unit(&ids[0]);
                let (lo, hi) = scale_range(scale, vals.iter().flatten().copied(), unit);
                let n = ids.len() as f32;
                let r = content;
                let g = gap.max(0.0);
                // `vertical` = bars grow upwards (columns); otherwise horizontal bars.
                let thick = if *vertical { (r.w - g * (n - 1.0)) / n } else { (r.h - g * (n - 1.0)) / n };
                let rad = radius.min(thick / 2.0).max(0.0);
                for (i, v) in vals.iter().enumerate() {
                    let o = i as f32 * (thick + g);
                    let full = if *vertical {
                        Rect::new(r.x + o, r.y, thick.max(0.5), r.h)
                    } else {
                        Rect::new(r.x, r.y + o, r.w, thick.max(0.5))
                    };
                    if let Some(t) = track {
                        self.push(DrawCmd::Rect {
                            rect: full,
                            radius: rad,
                            fill: Some(t.fade(op)),
                            stroke: None,
                        });
                    }
                    if let Some(v) = v {
                        let f = ((v - lo) / (hi - lo)).clamp(0.0, 1.0) as f32;
                        let c = apply_rules(rules, Some(*v), *color, &mut self.resolver).fade(op);
                        let bar = if *vertical {
                            Rect::new(full.x, full.bottom() - full.h * f, full.w, full.h * f)
                        } else {
                            Rect::new(full.x, full.y, full.w * f, full.h)
                        };
                        if bar.w > 0.0 && bar.h > 0.0 {
                            self.push(DrawCmd::Rect {
                                rect: bar,
                                radius: rad,
                                fill: Some(c),
                                stroke: None,
                            });
                        }
                    }
                }
            }
            Widget::Progress {
                source,
                min,
                max,
                color,
                track,
                vertical,
                rules,
            } => {
                let v = self.resolver.value(source);
                let c = apply_rules(rules, v, *color, &mut self.resolver).fade(op);
                let r = content;
                let rad = radius.min(r.w.min(r.h) / 2.0);
                self.push(DrawCmd::Rect {
                    rect: r,
                    radius: rad,
                    fill: Some(track.fade(op)),
                    stroke: None,
                });
                if let Some(v) = v {
                    let span = if (max - min).abs() < 1e-9 { 1.0 } else { max - min };
                    let f = ((v - min) / span).clamp(0.0, 1.0) as f32;
                    let bar = if *vertical {
                        Rect::new(r.x, r.bottom() - r.h * f, r.w, r.h * f)
                    } else {
                        Rect::new(r.x, r.y, r.w * f, r.h)
                    };
                    if bar.w > 0.0 && bar.h > 0.0 {
                        self.push(DrawCmd::Rect {
                            rect: bar,
                            radius: rad.min(bar.w.min(bar.h) / 2.0),
                            fill: Some(c),
                            stroke: None,
                        });
                    }
                }
            }
            Widget::Gauge {
                source,
                min,
                max,
                color,
                track,
                thickness,
                sweep,
                rules,
            } => {
                let v = self.resolver.value(source);
                let c = apply_rules(rules, v, *color, &mut self.resolver).fade(op);
                let (cx, cy) = content.center();
                let th = thickness.max(1.0);
                let rr = (content.w.min(content.h) / 2.0 - th / 2.0).max(1.0);
                let sweep = sweep.clamp(10.0, 360.0);
                let start = 90.0 + (360.0 - sweep) / 2.0;
                self.push(DrawCmd::Polyline {
                    points: icons::arc(cx, cy, rr, start, sweep),
                    color: track.fade(op),
                    width: th,
                    closed: sweep >= 360.0,
                });
                if let Some(v) = v {
                    let span = if (max - min).abs() < 1e-9 { 1.0 } else { max - min };
                    let f = ((v - min) / span).clamp(0.0, 1.0) as f32;
                    if f > 0.0 {
                        self.push(DrawCmd::Polyline {
                            points: icons::arc(cx, cy, rr, start, sweep * f),
                            color: c,
                            width: th,
                            closed: false,
                        });
                    }
                }
            }
            Widget::Rect => {}
            Widget::Divider { color, thickness, vertical } => {
                let (cx, cy) = content.center();
                let pts = if *vertical {
                    vec![(cx, content.y), (cx, content.bottom())]
                } else {
                    vec![(content.x, cy), (content.right(), cy)]
                };
                self.push(DrawCmd::Polyline {
                    points: pts,
                    color: color.fade(op),
                    width: thickness.max(0.5),
                    closed: false,
                });
            }
            Widget::Image { path, fit } => {
                if !path.trim().is_empty() {
                    self.push(DrawCmd::Image {
                        rect: content,
                        path: path.clone(),
                        fit: *fit,
                        opacity: op,
                    });
                }
            }
            Widget::Icon { icon, color, stroke } => {
                let s = content.w.min(content.h);
                let k = s / 24.0;
                let ox = content.x + (content.w - s) / 2.0;
                let oy = content.y + (content.h - s) / 2.0;
                let c = color.fade(op);
                for (pts, closed) in icon.strokes() {
                    self.push(DrawCmd::Polyline {
                        points: pts.into_iter().map(|(x, y)| (ox + x * k, oy + y * k)).collect(),
                        color: c,
                        width: (stroke * k).max(0.75),
                        closed,
                    });
                }
            }
        }
        let _ = rect;
    }

    fn na_label(&mut self, r: Rect, op: f32) {
        let size = (r.h * 0.3).clamp(8.0, 13.0);
        if r.h < size || r.w < size * 2.0 {
            return;
        }
        self.push(DrawCmd::Text {
            x: r.x + 4.0,
            baseline: r.y + size + 2.0,
            text: crate::format::NA.to_string(),
            family: crate::model::SANS.to_string(),
            size,
            weight: 400,
            color: Color::rgba(160, 166, 175, 160).fade(op),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expr::ExprCache;
    use crate::layout::{layout, ApproxMeasurer};
    use crate::metrics::{MetricSource, Telemetry, Unit};
    use crate::model::*;
    use crate::{ops, presets};

    fn render(doc: &Document, t: &Telemetry) -> DisplayList {
        let mut c = ExprCache::default();
        let l = layout(doc, 1920.0, 1080.0, t, &mut c, &mut ApproxMeasurer);
        build(doc, &l, Resolver { metrics: t, exprs: &mut c })
    }

    #[test]
    fn battery_card_shows_text_metrics_and_colors_low_charge() {
        let mut d = Document::default();
        presets::insert_smart(&mut d, None, presets::Smart::Battery, 10.0, 10.0);
        let mut t = Telemetry::default();
        t.set("battery.pct", 64.0, Unit::Percent);
        t.set("battery.drain", 21.0, Unit::Watts);
        t.set_text("battery.state", "On battery");
        t.set_text("battery.left", "1:12:00");
        t.set_text("power.mode", "Balanced");
        let texts = |dl: &DisplayList| -> Vec<String> {
            dl.cmds
                .iter()
                .filter_map(|c| if let DrawCmd::Text { text, .. } = c { Some(text.clone()) } else { None })
                .collect()
        };
        let shown = texts(&render(&d, &t));
        assert!(shown.iter().any(|s| s == "On battery"), "{shown:?}");
        assert!(shown.iter().any(|s| s == "1:12:00 left  ·  Balanced"), "{shown:?}");
        assert!(shown.iter().any(|s| s == "64"), "{shown:?}");
        // Low charge: the bar turns red, a healthy one keeps the accent.
        let fills = |t: &Telemetry| {
            render(&d, t)
                .cmds
                .iter()
                .filter_map(|c| if let DrawCmd::Rect { fill: Some(f), .. } = c { Some(*f) } else { None })
                .collect::<Vec<_>>()
        };
        let healthy = fills(&t);
        t.set("battery.pct", 8.0, Unit::Percent);
        let low = fills(&t);
        assert!(
            low.contains(&presets::HOT) && !healthy.contains(&presets::HOT),
            "healthy {healthy:?} low {low:?}"
        );
    }

    #[test]
    fn value_uses_conditional_color_and_na() {
        let mut d = Document::default();
        let mut w = presets::value_widget("gpu.temp", 20.0, Color::WHITE);
        if let Widget::Value { rules, .. } = &mut w {
            rules.push(ColorRule {
                op: CompareOp::Ge,
                value: 80.0,
                expr: None,
                color: Color::rgb(255, 0, 0),
            });
        }
        ops::add_node(
            &mut d,
            None,
            None,
            "v",
            NodeKind::Widget(w),
            Frame {
                width: SizeMode::Hug,
                height: SizeMode::Hug,
                ..Default::default()
            },
        );
        let mut t = Telemetry::default();
        let dl = render(&d, &t);
        assert!(dl.cmds.iter().any(|c| matches!(c, DrawCmd::Text { text, .. } if text == "N/A")));
        t.set("gpu.temp", 85.0, Unit::Celsius);
        let dl = render(&d, &t);
        let red = dl
            .cmds
            .iter()
            .any(|c| matches!(c, DrawCmd::Text { text, color, .. } if text == "85" && *color == Color::rgb(255, 0, 0)));
        assert!(red, "{:?}", dl.cmds);
    }

    #[test]
    fn graph_draws_history_and_na_without_data() {
        let mut d = Document::default();
        let g = presets::graph_widget("gpu.util", Color::WHITE, GraphKind::Line);
        ops::add_node(
            &mut d,
            None,
            None,
            "g",
            NodeKind::Widget(g),
            Frame {
                w: 200.0,
                h: 50.0,
                ..Default::default()
            },
        );
        let mut t = Telemetry::default();
        assert!(render(&d, &t).cmds.iter().any(|c| matches!(c, DrawCmd::Text { text, .. } if text == "N/A")));
        for i in 0..20 {
            t.now = i as f64;
            t.set("gpu.util", (i * 5) as f64, Unit::Percent);
            t.record_history();
        }
        assert_eq!(t.history("gpu.util").unwrap().len(), 20);
        let dl = render(&d, &t);
        let line = dl.cmds.iter().find_map(|c| match c {
            DrawCmd::Polyline { points, .. } if points.len() > 2 => Some(points.clone()),
            _ => None,
        });
        let pts = line.expect("graph polyline");
        // Newest sample at the right edge, highest value (95%) near the top.
        let last = pts.last().unwrap();
        assert!((last.0 - 200.0).abs() < 1.0);
        assert!(last.1 < 5.0);
    }
}
