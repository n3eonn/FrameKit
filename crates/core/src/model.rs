//! The overlay document: a tree of containers and widgets. The editor edits it, the
//! layout engine positions it, and both the editor canvas and the in-game overlay paint
//! the same display list built from it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::color::Color;
use crate::format::NumberFormat;
use crate::icons::IconKind;

pub type NodeId = u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default, Hash)]
pub enum Anchor {
    #[default]
    TopLeft,
    Top,
    TopRight,
    Left,
    Center,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

impl Anchor {
    pub const ALL: [Anchor; 9] = [
        Anchor::TopLeft,
        Anchor::Top,
        Anchor::TopRight,
        Anchor::Left,
        Anchor::Center,
        Anchor::Right,
        Anchor::BottomLeft,
        Anchor::Bottom,
        Anchor::BottomRight,
    ];

    /// Horizontal and vertical fraction (0, 0.5 or 1) of the anchor point.
    pub fn factors(self) -> (f32, f32) {
        match self {
            Anchor::TopLeft => (0.0, 0.0),
            Anchor::Top => (0.5, 0.0),
            Anchor::TopRight => (1.0, 0.0),
            Anchor::Left => (0.0, 0.5),
            Anchor::Center => (0.5, 0.5),
            Anchor::Right => (1.0, 0.5),
            Anchor::BottomLeft => (0.0, 1.0),
            Anchor::Bottom => (0.5, 1.0),
            Anchor::BottomRight => (1.0, 1.0),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Anchor::TopLeft => "Top left",
            Anchor::Top => "Top",
            Anchor::TopRight => "Top right",
            Anchor::Left => "Left",
            Anchor::Center => "Center",
            Anchor::Right => "Right",
            Anchor::BottomLeft => "Bottom left",
            Anchor::Bottom => "Bottom",
            Anchor::BottomRight => "Bottom right",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SizeMode {
    #[default]
    Fixed,
    /// Size to content.
    Hug,
    /// Take the remaining space of an auto-layout parent.
    Fill,
}

/// Position and size. `x`/`y` are offsets from the anchor point of the parent's content
/// box; the node's own matching anchor point is placed there. With the default top-left
/// anchor this is ordinary top-left positioning.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Frame {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub anchor: Anchor,
    pub width: SizeMode,
    pub height: SizeMode,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 40.0,
            anchor: Anchor::TopLeft,
            width: SizeMode::Fixed,
            height: SizeMode::Fixed,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Insets {
    pub l: f32,
    pub t: f32,
    pub r: f32,
    pub b: f32,
}

impl Insets {
    pub const fn all(v: f32) -> Self {
        Self { l: v, t: v, r: v, b: v }
    }

    pub const fn xy(x: f32, y: f32) -> Self {
        Self { l: x, t: y, r: x, b: y }
    }

    pub fn h(&self) -> f32 {
        self.l + self.r
    }

    pub fn v(&self) -> f32 {
        self.t + self.b
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoxStyle {
    pub background: Option<Color>,
    pub border: Option<Color>,
    pub border_width: f32,
    pub radius: f32,
    /// 0..=1, multiplies everything drawn by the node and its children.
    pub opacity: f32,
    pub padding: Insets,
}

impl Default for BoxStyle {
    fn default() -> Self {
        Self {
            background: None,
            border: None,
            border_width: 1.0,
            radius: 0.0,
            opacity: 1.0,
            padding: Insets::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum LayoutMode {
    #[default]
    Absolute,
    Row,
    Column,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Align {
    #[default]
    Start,
    Center,
    End,
    Stretch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Justify {
    #[default]
    Start,
    Center,
    End,
    SpaceBetween,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ContainerProps {
    pub mode: LayoutMode,
    pub spacing: f32,
    pub align: Align,
    pub justify: Justify,
    pub clip: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

pub const SANS: &str = "Segoe UI";
pub const MONO: &str = "Cascadia Mono";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextStyle {
    pub family: String,
    pub size: f32,
    pub weight: u16,
    pub color: Color,
    pub align: TextAlign,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            family: SANS.into(),
            size: 14.0,
            weight: 400,
            color: Color::hex(0xE6E8EB),
            align: TextAlign::Left,
        }
    }
}

impl TextStyle {
    pub fn new(family: &str, size: f32, weight: u16, color: Color) -> Self {
        Self {
            family: family.into(),
            size,
            weight,
            color,
            align: TextAlign::Left,
        }
    }
}

/// Where a widget's value comes from: a metric id, optionally transformed by an
/// expression in which `x` is the metric value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ValueSource {
    pub metric: String,
    pub expr: Option<String>,
}

impl ValueSource {
    pub fn metric(id: &str) -> Self {
        Self { metric: id.into(), expr: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CompareOp {
    #[default]
    Ge,
    Gt,
    Le,
    Lt,
    Eq,
    Ne,
}

impl CompareOp {
    pub fn test(self, a: f64, b: f64) -> bool {
        match self {
            CompareOp::Ge => a >= b,
            CompareOp::Gt => a > b,
            CompareOp::Le => a <= b,
            CompareOp::Lt => a < b,
            CompareOp::Eq => (a - b).abs() < 1e-9,
            CompareOp::Ne => (a - b).abs() >= 1e-9,
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            CompareOp::Ge => "≥",
            CompareOp::Gt => ">",
            CompareOp::Le => "≤",
            CompareOp::Lt => "<",
            CompareOp::Eq => "=",
            CompareOp::Ne => "≠",
        }
    }

    pub const ALL: [CompareOp; 6] = [CompareOp::Ge, CompareOp::Gt, CompareOp::Le, CompareOp::Lt, CompareOp::Eq, CompareOp::Ne];
}

/// Conditional color. Rules are checked in order; the first match replaces the widget's
/// primary color. If `expr` is set it is used instead of the threshold comparison.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ColorRule {
    pub op: CompareOp,
    pub value: f64,
    pub expr: Option<String>,
    pub color: Color,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum GraphKind {
    #[default]
    Line,
    Area,
    Bars,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scale {
    pub auto: bool,
    pub min: f64,
    pub max: f64,
}

impl Default for Scale {
    fn default() -> Self {
        Self {
            auto: true,
            min: 0.0,
            max: 100.0,
        }
    }
}

impl Scale {
    pub fn fixed(min: f64, max: f64) -> Self {
        Self { auto: false, min, max }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ImageFit {
    #[default]
    Contain,
    Cover,
    Stretch,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Widget {
    Value {
        source: ValueSource,
        format: NumberFormat,
        text: TextStyle,
        /// Unit text size relative to the number.
        unit_scale: f32,
        unit_color: Option<Color>,
        rules: Vec<ColorRule>,
    },
    Text {
        /// Template: `{gpu.temp}` inserts a metric, `{gpu.temp:1}` with one decimal.
        content: String,
        text: TextStyle,
    },
    Graph {
        source: ValueSource,
        kind: GraphKind,
        history_secs: f32,
        color: Color,
        fill: Option<Color>,
        thickness: f32,
        scale: Scale,
        grid_lines: u8,
        grid_color: Color,
        rules: Vec<ColorRule>,
    },
    BarChart {
        /// Metric pattern such as `cpu.core*.util`, or a comma separated id list.
        sources: String,
        color: Color,
        track: Option<Color>,
        gap: f32,
        scale: Scale,
        vertical: bool,
        rules: Vec<ColorRule>,
    },
    Progress {
        source: ValueSource,
        min: f64,
        max: f64,
        color: Color,
        track: Color,
        vertical: bool,
        rules: Vec<ColorRule>,
    },
    Gauge {
        source: ValueSource,
        min: f64,
        max: f64,
        color: Color,
        track: Color,
        thickness: f32,
        /// Total arc in degrees (e.g. 270 for a classic dial).
        sweep: f32,
        rules: Vec<ColorRule>,
    },
    Rect,
    Divider {
        color: Color,
        thickness: f32,
        vertical: bool,
    },
    Image {
        path: String,
        fit: ImageFit,
    },
    Icon {
        icon: IconKind,
        color: Color,
        stroke: f32,
    },
}

impl Widget {
    pub fn type_name(&self) -> &'static str {
        match self {
            Widget::Value { .. } => "Value",
            Widget::Text { .. } => "Text",
            Widget::Graph { kind, .. } => match kind {
                GraphKind::Line => "Line graph",
                GraphKind::Area => "Area graph",
                GraphKind::Bars => "Bar graph",
            },
            Widget::BarChart { .. } => "Bar chart",
            Widget::Progress { .. } => "Progress bar",
            Widget::Gauge { .. } => "Gauge",
            Widget::Rect => "Rectangle",
            Widget::Divider { .. } => "Divider",
            Widget::Image { .. } => "Image",
            Widget::Icon { .. } => "Icon",
        }
    }

    pub fn source(&self) -> Option<&ValueSource> {
        match self {
            Widget::Value { source, .. } | Widget::Graph { source, .. } | Widget::Progress { source, .. } | Widget::Gauge { source, .. } => Some(source),
            _ => None,
        }
    }

    pub fn source_mut(&mut self) -> Option<&mut ValueSource> {
        match self {
            Widget::Value { source, .. } | Widget::Graph { source, .. } | Widget::Progress { source, .. } | Widget::Gauge { source, .. } => Some(source),
            _ => None,
        }
    }

    pub fn rules_mut(&mut self) -> Option<&mut Vec<ColorRule>> {
        match self {
            Widget::Value { rules, .. }
            | Widget::Graph { rules, .. }
            | Widget::BarChart { rules, .. }
            | Widget::Progress { rules, .. }
            | Widget::Gauge { rules, .. } => Some(rules),
            _ => None,
        }
    }

    pub fn text_style_mut(&mut self) -> Option<&mut TextStyle> {
        match self {
            Widget::Value { text, .. } | Widget::Text { text, .. } => Some(text),
            _ => None,
        }
    }

    /// The primary color the widget draws with (target of conditional colors).
    pub fn primary_color_mut(&mut self) -> Option<&mut Color> {
        match self {
            Widget::Value { text, .. } | Widget::Text { text, .. } => Some(&mut text.color),
            Widget::Graph { color, .. }
            | Widget::BarChart { color, .. }
            | Widget::Progress { color, .. }
            | Widget::Gauge { color, .. }
            | Widget::Divider { color, .. }
            | Widget::Icon { color, .. } => Some(color),
            _ => None,
        }
    }

    /// Text-like widgets default to hugging their content.
    pub fn hugs_text(&self) -> bool {
        matches!(self, Widget::Value { .. } | Widget::Text { .. })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum NodeKind {
    Container(ContainerProps),
    Widget(Widget),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: NodeId,
    pub name: String,
    pub kind: NodeKind,
    #[serde(default)]
    pub children: Vec<NodeId>,
    #[serde(default)]
    pub frame: Frame,
    #[serde(default)]
    pub style: BoxStyle,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub hidden: bool,
    /// Expression; the node is only drawn while it evaluates to non-zero.
    #[serde(default)]
    pub visible_when: Option<String>,
}

impl Node {
    pub fn is_container(&self) -> bool {
        matches!(self.kind, NodeKind::Container(_))
    }

    pub fn container(&self) -> Option<&ContainerProps> {
        match &self.kind {
            NodeKind::Container(c) => Some(c),
            _ => None,
        }
    }

    pub fn widget(&self) -> Option<&Widget> {
        match &self.kind {
            NodeKind::Widget(w) => Some(w),
            _ => None,
        }
    }

    pub fn widget_mut(&mut self) -> Option<&mut Widget> {
        match &mut self.kind {
            NodeKind::Widget(w) => Some(w),
            _ => None,
        }
    }

    pub fn type_name(&self) -> &'static str {
        match &self.kind {
            NodeKind::Container(c) => match c.mode {
                LayoutMode::Absolute => "Group",
                LayoutMode::Row => "Row",
                LayoutMode::Column => "Column",
            },
            NodeKind::Widget(w) => w.type_name(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Document {
    /// Reference resolution the layout was designed at; the canvas shows this size.
    pub width: f32,
    pub height: f32,
    pub nodes: BTreeMap<NodeId, Node>,
    /// Top-level nodes, back to front.
    pub roots: Vec<NodeId>,
    pub next_id: NodeId,
    /// Optional screenshot shown behind the canvas while editing.
    pub reference_image: Option<String>,
}

impl Default for Document {
    fn default() -> Self {
        Self {
            width: 1920.0,
            height: 1080.0,
            nodes: BTreeMap::new(),
            roots: Vec::new(),
            next_id: 1,
            reference_image: None,
        }
    }
}

impl Document {
    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(&id)
    }

    pub fn node_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        self.nodes.get_mut(&id)
    }

    pub fn alloc_id(&mut self) -> NodeId {
        let id = self.next_id.max(1);
        self.next_id = id + 1;
        id
    }

    pub fn parent_of(&self, id: NodeId) -> Option<NodeId> {
        self.nodes.values().find(|n| n.children.contains(&id)).map(|n| n.id)
    }

    pub fn siblings(&self, parent: Option<NodeId>) -> &[NodeId] {
        match parent {
            Some(p) => self.nodes.get(&p).map(|n| n.children.as_slice()).unwrap_or(&[]),
            None => &self.roots,
        }
    }

    pub fn siblings_mut(&mut self, parent: Option<NodeId>) -> Option<&mut Vec<NodeId>> {
        match parent {
            Some(p) => self.nodes.get_mut(&p).map(|n| &mut n.children),
            None => Some(&mut self.roots),
        }
    }

    /// All ids in paint order (depth first, back to front).
    pub fn walk(&self) -> Vec<(NodeId, usize)> {
        let mut out = Vec::with_capacity(self.nodes.len());
        fn rec(doc: &Document, ids: &[NodeId], depth: usize, out: &mut Vec<(NodeId, usize)>) {
            for id in ids {
                if let Some(n) = doc.nodes.get(id) {
                    out.push((*id, depth));
                    rec(doc, &n.children, depth + 1, out);
                }
            }
        }
        rec(self, &self.roots, 0, &mut out);
        out
    }

    /// True if `id` is `ancestor` or lies inside it.
    pub fn is_descendant(&self, id: NodeId, ancestor: NodeId) -> bool {
        let mut cur = Some(id);
        let mut guard = 0;
        while let Some(c) = cur {
            if c == ancestor {
                return true;
            }
            cur = self.parent_of(c);
            guard += 1;
            if guard > 256 {
                return false;
            }
        }
        false
    }

    /// Effective lock: locked itself or inside a locked container.
    pub fn is_locked(&self, id: NodeId) -> bool {
        let mut cur = Some(id);
        while let Some(c) = cur {
            if self.nodes.get(&c).is_some_and(|n| n.locked) {
                return true;
            }
            cur = self.parent_of(c);
        }
        false
    }

    /// Removes dangling ids and orphaned nodes so a hand-edited or old file stays usable.
    pub fn repair(&mut self) {
        let ids: std::collections::HashSet<NodeId> = self.nodes.keys().copied().collect();
        self.roots.retain(|id| ids.contains(id));
        let mut seen = std::collections::HashSet::new();
        let mut keep_roots = Vec::new();
        for r in self.roots.clone() {
            if seen.insert(r) {
                keep_roots.push(r);
            }
        }
        self.roots = keep_roots;
        let mut stack: Vec<NodeId> = self.roots.clone();
        while let Some(id) = stack.pop() {
            let Some(n) = self.nodes.get_mut(&id) else { continue };
            if !n.is_container() {
                n.children.clear();
            }
            let mut kids = Vec::new();
            for c in std::mem::take(&mut n.children) {
                if ids.contains(&c) && seen.insert(c) {
                    kids.push(c);
                }
            }
            stack.extend(kids.iter().copied());
            if let Some(n) = self.nodes.get_mut(&id) {
                n.children = kids;
            }
        }
        self.nodes.retain(|id, _| seen.contains(id));
        let max = self.nodes.keys().max().copied().unwrap_or(0);
        if self.next_id <= max {
            self.next_id = max + 1;
        }
        if self.width.is_nan() || self.width < 64.0 {
            self.width = 1920.0;
        }
        if self.height.is_nan() || self.height < 64.0 {
            self.height = 1080.0;
        }
    }
}
