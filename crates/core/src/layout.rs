//! The layout engine. One pass measures intrinsic sizes bottom-up, a second arranges
//! nodes top-down. The result (absolute rectangles in document pixels) is used both by
//! the editor canvas and by the native overlay renderer, which is what keeps the two in
//! sync.

use std::collections::HashMap;

use crate::expr::ExprCache;
use crate::format::{format_duration, format_value, Formatted};
use crate::metrics::{MetricSource, Unit};
use crate::model::{Align, Document, Justify, LayoutMode, Node, NodeId, NodeKind, SizeMode, TextStyle, ValueSource, Widget};

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && py >= self.y && px <= self.right() && py <= self.bottom()
    }

    pub fn intersects(&self, o: &Rect) -> bool {
        self.x < o.right() && o.x < self.right() && self.y < o.bottom() && o.y < self.bottom()
    }

    pub fn union(&self, o: &Rect) -> Rect {
        let x = self.x.min(o.x);
        let y = self.y.min(o.y);
        Rect::new(x, y, self.right().max(o.right()) - x, self.bottom().max(o.bottom()) - y)
    }

    pub fn inset(&self, l: f32, t: f32, r: f32, b: f32) -> Rect {
        Rect::new(self.x + l, self.y + t, (self.w - l - r).max(0.0), (self.h - t - b).max(0.0))
    }

    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct TextMetrics {
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
}

/// Measures single-line text. Implemented with DirectWrite on Windows so the editor and
/// the overlay agree; tests use a deterministic fake.
pub trait TextMeasurer {
    fn measure(&mut self, text: &str, family: &str, size: f32, weight: u16) -> TextMetrics;
}

/// Approximate measurer for tests and headless use.
pub struct ApproxMeasurer;

impl TextMeasurer for ApproxMeasurer {
    fn measure(&mut self, text: &str, _family: &str, size: f32, _weight: u16) -> TextMetrics {
        TextMetrics {
            width: text.chars().count() as f32 * size * 0.6,
            ascent: size * 0.9,
            descent: size * 0.25,
        }
    }
}

/// Resolves widget values and text templates against live metrics.
pub struct Resolver<'a> {
    pub metrics: &'a dyn MetricSource,
    pub exprs: &'a mut ExprCache,
}

impl Resolver<'_> {
    pub fn value(&mut self, src: &ValueSource) -> Option<f64> {
        let base = if src.metric.is_empty() { None } else { self.metrics.value(&src.metric) };
        match src.expr.as_deref().map(str::trim).filter(|e| !e.is_empty()) {
            Some(e) => self.exprs.eval(e, self.metrics, base),
            None => base,
        }
    }

    pub fn unit(&self, src: &ValueSource) -> Unit {
        if src.expr.as_deref().is_some_and(|e| !e.trim().is_empty()) && src.metric.is_empty() {
            return Unit::None;
        }
        self.metrics.unit(&src.metric)
    }

    pub fn condition(&mut self, expr: &str, x: Option<f64>) -> Option<bool> {
        self.exprs.eval(expr, self.metrics, x).map(|v| v != 0.0)
    }

    /// Expands `{metric}` / `{metric:decimals}` / `{expression}` placeholders.
    pub fn template(&mut self, src: &str) -> String {
        if !src.contains('{') {
            return src.to_string();
        }
        let mut out = String::with_capacity(src.len() + 8);
        let mut rest = src;
        while let Some(start) = rest.find('{') {
            out.push_str(&rest[..start]);
            let after = &rest[start + 1..];
            let Some(end) = after.find('}') else {
                out.push_str(&rest[start..]);
                return out;
            };
            let inner = after[..end].trim();
            out.push_str(&self.placeholder(inner));
            rest = &after[end + 1..];
        }
        out.push_str(rest);
        out
    }

    fn placeholder(&mut self, inner: &str) -> String {
        let (body, dec) = match inner.rsplit_once(':') {
            // `{metric:1}`; a ternary such as `{x > 1 ? 2 : 3}` has a space before the colon.
            Some((b, d)) if !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()) && !b.ends_with(' ') => (b.trim(), d.parse::<u8>().ok()),
            _ => (inner, None),
        };
        if let Some(t) = self.metrics.text(body) {
            return t.to_string();
        }
        if body == "sys.session" {
            if let Some(v) = self.metrics.value("sys.session.secs") {
                return format_duration(v);
            }
        }
        let unit = self.metrics.unit(body);
        let v = if self.metrics.value(body).is_some() {
            self.metrics.value(body)
        } else {
            self.exprs.eval(body, self.metrics, None)
        };
        let fmt = crate::format::NumberFormat {
            decimals: dec,
            unit: crate::format::UnitMode::Hidden,
            ..Default::default()
        };
        let f = format_value(v, unit, &fmt);
        // Byte values need their scaled unit to be meaningful.
        if matches!(unit, Unit::Bytes | Unit::BytesPerSec) && v.is_some() {
            let f2 = format_value(
                v,
                unit,
                &crate::format::NumberFormat {
                    decimals: dec,
                    ..Default::default()
                },
            );
            return format!("{} {}", f2.number, f2.unit);
        }
        f.number
    }

    /// Whether a node should be drawn given its `visible_when` expression. A condition that
    /// cannot be evaluated (missing metric) hides the node.
    pub fn visible(&mut self, node: &Node) -> bool {
        if node.hidden {
            return false;
        }
        match node.visible_when.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(e) => self.condition(e, None).unwrap_or(false),
            None => true,
        }
    }
}

/// Text resolved and measured during layout, reused by the display list.
#[derive(Clone, Debug, Default)]
pub struct TextBlock {
    pub lines: Vec<TextLine>,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Debug, Default)]
pub struct TextLine {
    pub number: String,
    pub unit: String,
    pub number_w: f32,
    pub unit_w: f32,
    pub gap: f32,
    pub ascent: f32,
    pub descent: f32,
    pub width: f32,
}

#[derive(Clone, Debug, Default)]
pub struct LayoutResult {
    pub rects: HashMap<NodeId, Rect>,
    pub texts: HashMap<NodeId, TextBlock>,
    /// Resolved primary value of value-bound widgets (None = N/A).
    pub values: HashMap<NodeId, Option<f64>>,
    pub visible: HashMap<NodeId, bool>,
}

impl LayoutResult {
    pub fn rect(&self, id: NodeId) -> Option<Rect> {
        self.rects.get(&id).copied()
    }

    pub fn is_visible(&self, id: NodeId) -> bool {
        self.visible.get(&id).copied().unwrap_or(false)
    }
}

pub const LINE_GAP: f32 = 1.15;

fn stable_digits(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_digit() { '0' } else { c }).collect()
}

fn unit_gap(size: f32, unit: &str) -> f32 {
    if unit.is_empty() || unit.starts_with(' ') {
        0.0
    } else {
        (size * 0.08).round().max(1.0)
    }
}

struct Ctx<'a, 'b> {
    doc: &'a Document,
    measurer: &'a mut dyn TextMeasurer,
    resolver: Resolver<'b>,
    sizes: HashMap<NodeId, (f32, f32)>,
    out: LayoutResult,
}

pub fn layout(
    doc: &Document,
    screen_w: f32,
    screen_h: f32,
    metrics: &dyn MetricSource,
    exprs: &mut ExprCache,
    measurer: &mut dyn TextMeasurer,
) -> LayoutResult {
    let mut ctx = Ctx {
        doc,
        measurer,
        resolver: Resolver { metrics, exprs },
        sizes: HashMap::with_capacity(doc.nodes.len()),
        out: LayoutResult::default(),
    };
    // Resolve visibility top-down first: a hidden parent hides its subtree.
    for &r in &doc.roots {
        ctx.resolve_visibility(r, true);
    }
    let screen = Rect::new(0.0, 0.0, screen_w, screen_h);
    for &r in &doc.roots {
        ctx.place_absolute(r, screen);
    }
    ctx.out
}

impl Ctx<'_, '_> {
    fn resolve_visibility(&mut self, id: NodeId, parent_visible: bool) {
        let Some(node) = self.doc.node(id) else { return };
        let v = parent_visible && self.resolver.visible(node);
        self.out.visible.insert(id, v);
        for &c in &node.children {
            self.resolve_visibility(c, v);
        }
    }

    fn visible(&self, id: NodeId) -> bool {
        self.out.visible.get(&id).copied().unwrap_or(false)
    }

    fn text_style_metrics(&mut self, text: &str, st: &TextStyle) -> TextMetrics {
        self.measurer.measure(text, &st.family, st.size.max(1.0), st.weight)
    }

    /// Resolves the text of a text-like widget and returns its stable measured size.
    fn text_block(&mut self, id: NodeId, w: &Widget) -> (f32, f32) {
        let mut block = TextBlock::default();
        let mut stable_w = 0.0f32;
        match w {
            Widget::Value {
                source,
                format,
                text,
                unit_scale,
                ..
            } => {
                let v = self.resolver.value(source);
                self.out.values.insert(id, v);
                let unit = self.resolver.unit(source);
                let Formatted { number, unit } = format_value(v, unit, format);
                let usize_ = text.size * unit_scale.clamp(0.2, 2.0);
                let unit_style = TextStyle { size: usize_, ..text.clone() };
                let mn = self.text_style_metrics(&number, text);
                let mu = if unit.is_empty() {
                    TextMetrics::default()
                } else {
                    self.text_style_metrics(&unit, &unit_style)
                };
                let gap = unit_gap(text.size, &unit);
                let sn = self.text_style_metrics(&stable_digits(&number), text).width;
                stable_w = sn.max(mn.width) + gap + mu.width;
                block.lines.push(TextLine {
                    width: mn.width + gap + mu.width,
                    number,
                    unit,
                    number_w: mn.width,
                    unit_w: mu.width,
                    gap,
                    ascent: mn.ascent.max(mu.ascent),
                    descent: mn.descent.max(mu.descent),
                });
            }
            Widget::Text { content, text } => {
                let s = self.resolver.template(content);
                for line in s.split('\n') {
                    let m = self.text_style_metrics(line, text);
                    let sw = self.text_style_metrics(&stable_digits(line), text).width;
                    stable_w = stable_w.max(sw.max(m.width));
                    block.lines.push(TextLine {
                        number: line.to_string(),
                        width: m.width,
                        number_w: m.width,
                        ascent: m.ascent,
                        descent: m.descent,
                        ..Default::default()
                    });
                }
            }
            _ => {}
        }
        let n = block.lines.len();
        let height: f32 = block
            .lines
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let h = l.ascent + l.descent;
                if i + 1 < n {
                    h * LINE_GAP
                } else {
                    h
                }
            })
            .sum();
        block.width = stable_w.ceil();
        block.height = height.ceil();
        let r = (block.width, block.height);
        self.out.texts.insert(id, block);
        r
    }

    /// Outer size of a node before stretching (memoized per pass).
    fn measure(&mut self, id: NodeId) -> (f32, f32) {
        if let Some(s) = self.sizes.get(&id) {
            return *s;
        }
        let Some(node) = self.doc.node(id) else { return (0.0, 0.0) };
        let f = node.frame;
        let pad = node.style.padding;
        let content = match &node.kind {
            NodeKind::Widget(w) if w.hugs_text() => {
                let (tw, th) = self.text_block(id, w);
                (tw + pad.h(), th + pad.v())
            }
            NodeKind::Widget(_) => (f.w, f.h),
            NodeKind::Container(c) => {
                let kids: Vec<NodeId> = node.children.iter().copied().filter(|k| self.visible(*k)).collect();
                let sizes: Vec<(f32, f32, &Node)> = kids
                    .iter()
                    .filter_map(|k| {
                        let s = self.measure(*k);
                        self.doc.node(*k).map(|n| (s.0, s.1, n))
                    })
                    .collect();
                let gaps = c.spacing * (sizes.len().saturating_sub(1)) as f32;
                let (cw, ch) = match c.mode {
                    LayoutMode::Absolute => sizes.iter().fold((0.0f32, 0.0f32), |acc, (w, h, n)| {
                        (acc.0.max(n.frame.x.max(0.0) + w), acc.1.max(n.frame.y.max(0.0) + h))
                    }),
                    LayoutMode::Row => (sizes.iter().map(|s| s.0).sum::<f32>() + gaps, sizes.iter().map(|s| s.1).fold(0.0, f32::max)),
                    LayoutMode::Column => (sizes.iter().map(|s| s.0).fold(0.0, f32::max), sizes.iter().map(|s| s.1).sum::<f32>() + gaps),
                };
                (cw + pad.h(), ch + pad.v())
            }
        };
        // Text widgets measure even when fixed so their text block exists for drawing.
        let w = match f.width {
            SizeMode::Fixed => f.w,
            SizeMode::Hug | SizeMode::Fill => content.0,
        };
        let h = match f.height {
            SizeMode::Fixed => f.h,
            SizeMode::Hug | SizeMode::Fill => content.1,
        };
        let r = (w.max(0.0), h.max(0.0));
        self.sizes.insert(id, r);
        r
    }

    /// Places a node positioned by its frame (top level or inside an absolute container).
    fn place_absolute(&mut self, id: NodeId, parent: Rect) {
        if !self.visible(id) {
            return;
        }
        let Some(node) = self.doc.node(id) else { return };
        let f = node.frame;
        let (mut w, mut h) = self.measure(id);
        if f.width == SizeMode::Fill {
            w = parent.w;
        }
        if f.height == SizeMode::Fill {
            h = parent.h;
        }
        let (ax, ay) = f.anchor.factors();
        let x = parent.x + parent.w * ax + f.x - w * ax;
        let y = parent.y + parent.h * ay + f.y - h * ay;
        self.arrange(id, Rect::new(x, y, w, h));
    }

    fn arrange(&mut self, id: NodeId, rect: Rect) {
        self.out.rects.insert(id, rect);
        let Some(node) = self.doc.node(id) else { return };
        let NodeKind::Container(c) = &node.kind else { return };
        let pad = node.style.padding;
        let content = rect.inset(pad.l, pad.t, pad.r, pad.b);
        let kids: Vec<NodeId> = node.children.iter().copied().filter(|k| self.visible(*k)).collect();
        match c.mode {
            LayoutMode::Absolute => {
                for k in kids {
                    self.place_absolute(k, content);
                }
            }
            LayoutMode::Row | LayoutMode::Column => {
                let row = c.mode == LayoutMode::Row;
                let main_len = if row { content.w } else { content.h };
                let cross_len = if row { content.h } else { content.w };
                let mut items: Vec<(NodeId, f32, f32, bool, bool)> = Vec::with_capacity(kids.len());
                for k in &kids {
                    let (w, h) = self.measure(*k);
                    let Some(n) = self.doc.node(*k) else { continue };
                    let (main_mode, cross_mode) = if row {
                        (n.frame.width, n.frame.height)
                    } else {
                        (n.frame.height, n.frame.width)
                    };
                    let (m, x) = if row { (w, h) } else { (h, w) };
                    items.push((*k, m, x, main_mode == SizeMode::Fill, cross_mode == SizeMode::Fill));
                }
                let gaps = c.spacing * items.len().saturating_sub(1) as f32;
                let fixed: f32 = items.iter().filter(|i| !i.3).map(|i| i.1).sum();
                let fills = items.iter().filter(|i| i.3).count();
                let free = (main_len - fixed - gaps).max(0.0);
                let fill_each = if fills > 0 { free / fills as f32 } else { 0.0 };
                for it in items.iter_mut() {
                    if it.3 {
                        it.1 = fill_each;
                    }
                }
                let used: f32 = items.iter().map(|i| i.1).sum::<f32>() + gaps;
                let leftover = (main_len - used).max(0.0);
                let (mut pos, extra_gap) = match (c.justify, fills > 0) {
                    (_, true) | (Justify::Start, _) => (0.0, 0.0),
                    (Justify::Center, _) => (leftover / 2.0, 0.0),
                    (Justify::End, _) => (leftover, 0.0),
                    (Justify::SpaceBetween, _) => {
                        if items.len() > 1 {
                            (0.0, leftover / (items.len() - 1) as f32)
                        } else {
                            (0.0, 0.0)
                        }
                    }
                };
                for (k, m, x, _, cross_fill) in items {
                    let stretch = cross_fill || c.align == Align::Stretch;
                    let cross = if stretch { cross_len } else { x };
                    let off = match c.align {
                        Align::Start | Align::Stretch => 0.0,
                        Align::Center => (cross_len - cross) / 2.0,
                        Align::End => cross_len - cross,
                    };
                    let r = if row {
                        Rect::new(content.x + pos, content.y + off, m, cross)
                    } else {
                        Rect::new(content.x + off, content.y + pos, cross, m)
                    };
                    self.arrange(k, r);
                    pos += m + c.spacing + extra_gap;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::Telemetry;
    use crate::model::*;
    use crate::ops;
    use crate::Color;

    fn run(doc: &Document) -> LayoutResult {
        let t = Telemetry::default();
        let mut c = ExprCache::default();
        layout(doc, 1920.0, 1080.0, &t, &mut c, &mut ApproxMeasurer)
    }

    fn rect_node(doc: &mut Document, parent: Option<NodeId>, w: f32, h: f32) -> NodeId {
        ops::add_node(doc, parent, None, "r", NodeKind::Widget(Widget::Rect), Frame { w, h, ..Default::default() })
    }

    #[test]
    fn anchors_position_relative_to_screen() {
        let mut d = Document::default();
        let id = rect_node(&mut d, None, 100.0, 50.0);
        d.node_mut(id).unwrap().frame.anchor = Anchor::BottomRight;
        d.node_mut(id).unwrap().frame.x = -10.0;
        d.node_mut(id).unwrap().frame.y = -20.0;
        let r = run(&d).rect(id).unwrap();
        assert_eq!(r, Rect::new(1920.0 - 110.0, 1080.0 - 70.0, 100.0, 50.0));
        d.node_mut(id).unwrap().frame.anchor = Anchor::Center;
        d.node_mut(id).unwrap().frame.x = 0.0;
        d.node_mut(id).unwrap().frame.y = 0.0;
        let r = run(&d).rect(id).unwrap();
        assert_eq!(r, Rect::new(910.0, 515.0, 100.0, 50.0));
    }

    #[test]
    fn row_hug_with_padding_spacing_and_fill() {
        let mut d = Document::default();
        let row = ops::add_node(
            &mut d,
            None,
            None,
            "row",
            NodeKind::Container(ContainerProps {
                mode: LayoutMode::Row,
                spacing: 4.0,
                align: Align::Center,
                ..Default::default()
            }),
            Frame {
                width: SizeMode::Hug,
                height: SizeMode::Hug,
                ..Default::default()
            },
        );
        d.node_mut(row).unwrap().style.padding = Insets::all(8.0);
        let a = rect_node(&mut d, Some(row), 10.0, 20.0);
        let b = rect_node(&mut d, Some(row), 30.0, 10.0);
        let l = run(&d);
        assert_eq!(l.rect(row).unwrap(), Rect::new(0.0, 0.0, 8.0 + 10.0 + 4.0 + 30.0 + 8.0, 36.0));
        assert_eq!(l.rect(a).unwrap(), Rect::new(8.0, 8.0, 10.0, 20.0));
        assert_eq!(l.rect(b).unwrap(), Rect::new(22.0, 13.0, 30.0, 10.0));

        // Fixed-width row: a Fill child takes the remaining space.
        let n = d.node_mut(row).unwrap();
        n.frame.width = SizeMode::Fixed;
        n.frame.w = 200.0;
        d.node_mut(b).unwrap().frame.width = SizeMode::Fill;
        let l = run(&d);
        assert_eq!(l.rect(b).unwrap().w, 200.0 - 16.0 - 10.0 - 4.0);
    }

    #[test]
    fn hidden_and_conditional_nodes_take_no_space() {
        let mut d = Document::default();
        let col = ops::add_node(
            &mut d,
            None,
            None,
            "col",
            NodeKind::Container(ContainerProps {
                mode: LayoutMode::Column,
                ..Default::default()
            }),
            Frame {
                width: SizeMode::Hug,
                height: SizeMode::Hug,
                ..Default::default()
            },
        );
        let a = rect_node(&mut d, Some(col), 10.0, 10.0);
        let b = rect_node(&mut d, Some(col), 10.0, 10.0);
        let c = rect_node(&mut d, Some(col), 10.0, 10.0);
        d.node_mut(a).unwrap().hidden = true;
        d.node_mut(b).unwrap().visible_when = Some("gpu.temp > 50".into()); // metric missing
        let l = run(&d);
        assert_eq!(l.rect(col).unwrap().h, 10.0);
        assert_eq!(l.rect(c).unwrap().y, 0.0);
        assert!(!l.is_visible(a) && !l.is_visible(b));
    }

    #[test]
    fn value_widget_reserves_stable_width() {
        let mut d = Document::default();
        let mut t = Telemetry::default();
        t.set("fps", 111.0, Unit::Fps);
        let id = ops::add_node(
            &mut d,
            None,
            None,
            "fps",
            NodeKind::Widget(crate::presets::value_widget("fps", 20.0, Color::WHITE)),
            Frame {
                width: SizeMode::Hug,
                height: SizeMode::Hug,
                ..Default::default()
            },
        );
        let mut c = ExprCache::default();
        let w1 = layout(&d, 100.0, 100.0, &t, &mut c, &mut ApproxMeasurer).rect(id).unwrap().w;
        t.set("fps", 999.0, Unit::Fps);
        let w2 = layout(&d, 100.0, 100.0, &t, &mut c, &mut ApproxMeasurer).rect(id).unwrap().w;
        assert_eq!(w1, w2);
        let l = layout(&d, 100.0, 100.0, &t, &mut c, &mut ApproxMeasurer);
        assert_eq!(l.texts[&id].lines[0].number, "999");
    }

    #[test]
    fn templates() {
        let mut t = Telemetry::default();
        t.set("gpu.temp", 64.4, Unit::Celsius);
        t.set_text("gpu.name", "RTX");
        let mut c = ExprCache::default();
        let mut r = Resolver { metrics: &t, exprs: &mut c };
        assert_eq!(r.template("{gpu.name} {gpu.temp}°"), "RTX 64°");
        assert_eq!(r.template("{gpu.temp:1}"), "64.4");
        assert_eq!(r.template("{gpu.temp * 2:0}"), "129");
        assert_eq!(r.template("{gpu.hotspot}"), "N/A");
        assert_eq!(r.template("open { brace"), "open { brace");
    }
}
