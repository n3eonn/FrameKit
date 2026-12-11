//! Primitive widget defaults, smart widgets (editable groups of primitives) and the
//! built-in layout presets.

use crate::color::Color;
use crate::format::NumberFormat;
use crate::icons::IconKind;
use crate::model::*;
use crate::ops;

pub const ACCENT: Color = Color::hex(0x4ADE80);
pub const CARD_BG: Color = Color::rgba(14, 16, 19, 0xE0);
pub const CARD_BORDER: Color = Color::rgba(255, 255, 255, 0x18);
pub const LABEL: Color = Color::hex(0x8B929C);
pub const TEXT: Color = Color::hex(0xE6E8EB);
pub const DIM: Color = Color::hex(0x5D646E);
pub const TRACK: Color = Color::rgba(255, 255, 255, 0x16);
pub const WARN: Color = Color::hex(0xFBBF24);
pub const HOT: Color = Color::hex(0xF87171);
pub const BLUE: Color = Color::hex(0x60A5FA);
pub const VIOLET: Color = Color::hex(0xA78BFA);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Primitive {
    Value,
    Text,
    LineGraph,
    AreaGraph,
    BarChart,
    Progress,
    Gauge,
    Rect,
    Divider,
    Image,
    Icon,
    Container,
    Row,
    Column,
}

impl Primitive {
    pub const ALL: [Primitive; 14] = [
        Primitive::Value,
        Primitive::Text,
        Primitive::LineGraph,
        Primitive::AreaGraph,
        Primitive::BarChart,
        Primitive::Progress,
        Primitive::Gauge,
        Primitive::Rect,
        Primitive::Divider,
        Primitive::Image,
        Primitive::Icon,
        Primitive::Container,
        Primitive::Row,
        Primitive::Column,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Primitive::Value => "Numeric value",
            Primitive::Text => "Text",
            Primitive::LineGraph => "Line graph",
            Primitive::AreaGraph => "Area graph",
            Primitive::BarChart => "Bar chart",
            Primitive::Progress => "Progress bar",
            Primitive::Gauge => "Circular gauge",
            Primitive::Rect => "Rectangle",
            Primitive::Divider => "Divider",
            Primitive::Image => "Image",
            Primitive::Icon => "Icon",
            Primitive::Container => "Container",
            Primitive::Row => "Row (auto layout)",
            Primitive::Column => "Column (auto layout)",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Smart {
    Gpu,
    Cpu,
    Frames,
    Memory,
    CompactBar,
    Temperatures,
    Network,
    Battery,
}

impl Smart {
    pub const ALL: [Smart; 8] = [
        Smart::Gpu,
        Smart::Cpu,
        Smart::Frames,
        Smart::Memory,
        Smart::CompactBar,
        Smart::Temperatures,
        Smart::Network,
        Smart::Battery,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Smart::Gpu => "GPU card",
            Smart::Cpu => "CPU card",
            Smart::Frames => "FPS & frametime card",
            Smart::Memory => "Memory card",
            Smart::CompactBar => "Compact performance bar",
            Smart::Temperatures => "Temperature card",
            Smart::Network => "Network card",
            Smart::Battery => "Battery card (laptops)",
        }
    }
}

pub fn value_widget(metric: &str, size: f32, color: Color) -> Widget {
    Widget::Value {
        source: ValueSource::metric(metric),
        format: NumberFormat::default(),
        text: TextStyle::new(MONO, size, 600, color),
        unit_scale: 0.6,
        unit_color: None,
        rules: Vec::new(),
    }
}

pub fn graph_widget(metric: &str, color: Color, kind: GraphKind) -> Widget {
    Widget::Graph {
        source: ValueSource::metric(metric),
        kind,
        history_secs: 30.0,
        color,
        fill: None,
        thickness: 1.5,
        scale: Scale::default(),
        grid_lines: 0,
        grid_color: Color::rgba(255, 255, 255, 0x10),
        rules: Vec::new(),
    }
}

fn hug() -> Frame {
    Frame {
        width: SizeMode::Hug,
        height: SizeMode::Hug,
        ..Default::default()
    }
}

fn fixed(w: f32, h: f32) -> Frame {
    Frame { w, h, ..Default::default() }
}

/// Default frame and node for a primitive dropped onto the canvas.
pub fn primitive(p: Primitive) -> (String, NodeKind, Frame, BoxStyle) {
    let mut style = BoxStyle::default();
    let (kind, frame) = match p {
        Primitive::Value => (NodeKind::Widget(value_widget("fps", 28.0, TEXT)), hug()),
        Primitive::Text => (
            NodeKind::Widget(Widget::Text {
                content: "Label".into(),
                text: TextStyle::new(SANS, 13.0, 500, LABEL),
            }),
            hug(),
        ),
        Primitive::LineGraph => (NodeKind::Widget(graph_widget("frametime", ACCENT, GraphKind::Line)), fixed(220.0, 56.0)),
        Primitive::AreaGraph => (NodeKind::Widget(graph_widget("gpu.util", ACCENT, GraphKind::Area)), fixed(220.0, 56.0)),
        Primitive::BarChart => (
            NodeKind::Widget(Widget::BarChart {
                sources: "cpu.core*.util".into(),
                color: ACCENT,
                track: Some(TRACK),
                gap: 2.0,
                scale: Scale::default(),
                vertical: true,
                rules: vec![ColorRule {
                    op: CompareOp::Ge,
                    value: 90.0,
                    expr: None,
                    color: WARN,
                }],
            }),
            fixed(200.0, 40.0),
        ),
        Primitive::Progress => {
            style.radius = 3.0;
            (
                NodeKind::Widget(Widget::Progress {
                    source: ValueSource::metric("gpu.util"),
                    min: 0.0,
                    max: 100.0,
                    color: ACCENT,
                    track: TRACK,
                    vertical: false,
                    rules: Vec::new(),
                }),
                fixed(180.0, 6.0),
            )
        }
        Primitive::Gauge => (
            NodeKind::Widget(Widget::Gauge {
                source: ValueSource::metric("gpu.util"),
                min: 0.0,
                max: 100.0,
                color: ACCENT,
                track: TRACK,
                thickness: 6.0,
                sweep: 270.0,
                rules: Vec::new(),
            }),
            fixed(64.0, 64.0),
        ),
        Primitive::Rect => {
            style.background = Some(CARD_BG);
            style.radius = 8.0;
            (NodeKind::Widget(Widget::Rect), fixed(200.0, 100.0))
        }
        Primitive::Divider => (
            NodeKind::Widget(Widget::Divider {
                color: CARD_BORDER,
                thickness: 1.0,
                vertical: false,
            }),
            fixed(200.0, 9.0),
        ),
        Primitive::Image => (
            NodeKind::Widget(Widget::Image {
                path: String::new(),
                fit: ImageFit::Contain,
            }),
            fixed(64.0, 64.0),
        ),
        Primitive::Icon => (
            NodeKind::Widget(Widget::Icon {
                icon: IconKind::Gpu,
                color: ACCENT,
                stroke: 1.75,
            }),
            fixed(20.0, 20.0),
        ),
        Primitive::Container | Primitive::Row | Primitive::Column => {
            let mode = match p {
                Primitive::Row => LayoutMode::Row,
                Primitive::Column => LayoutMode::Column,
                _ => LayoutMode::Absolute,
            };
            style.background = Some(CARD_BG);
            style.border = Some(CARD_BORDER);
            style.radius = 8.0;
            style.padding = Insets::all(10.0);
            let frame = if mode == LayoutMode::Absolute { fixed(240.0, 120.0) } else { hug() };
            (
                NodeKind::Container(ContainerProps {
                    mode,
                    spacing: 8.0,
                    align: if mode == LayoutMode::Absolute { Align::Start } else { Align::Center },
                    ..Default::default()
                }),
                frame,
            )
        }
    };
    (p.label().to_string(), kind, frame, style)
}

/// Builds node trees inside a document.
struct B<'a> {
    doc: &'a mut Document,
}

impl B<'_> {
    fn node(&mut self, parent: Option<NodeId>, name: &str, kind: NodeKind, frame: Frame, style: BoxStyle) -> NodeId {
        let id = ops::add_node(self.doc, parent, None, name, kind, frame);
        self.doc.node_mut(id).expect("added").style = style;
        id
    }

    fn container(&mut self, parent: Option<NodeId>, name: &str, mode: LayoutMode, spacing: f32, align: Align, frame: Frame) -> NodeId {
        self.node(
            parent,
            name,
            NodeKind::Container(ContainerProps {
                mode,
                spacing,
                align,
                ..Default::default()
            }),
            frame,
            BoxStyle::default(),
        )
    }

    fn card(&mut self, parent: Option<NodeId>, name: &str, width: f32) -> NodeId {
        let id = self.container(
            parent,
            name,
            LayoutMode::Column,
            8.0,
            Align::Stretch,
            Frame {
                w: width,
                height: SizeMode::Hug,
                ..Default::default()
            },
        );
        let n = self.doc.node_mut(id).expect("card");
        n.style = BoxStyle {
            background: Some(CARD_BG),
            border: Some(CARD_BORDER),
            border_width: 1.0,
            radius: 8.0,
            opacity: 1.0,
            padding: Insets::all(12.0),
        };
        id
    }

    fn row(&mut self, parent: NodeId, name: &str, spacing: f32, align: Align) -> NodeId {
        self.container(
            Some(parent),
            name,
            LayoutMode::Row,
            spacing,
            align,
            Frame {
                width: SizeMode::Fill,
                height: SizeMode::Hug,
                ..Default::default()
            },
        )
    }

    fn text(&mut self, parent: NodeId, name: &str, content: &str, size: f32, weight: u16, color: Color) -> NodeId {
        self.node(
            Some(parent),
            name,
            NodeKind::Widget(Widget::Text {
                content: content.into(),
                text: TextStyle::new(SANS, size, weight, color),
            }),
            hug(),
            BoxStyle::default(),
        )
    }

    fn value(&mut self, parent: NodeId, name: &str, metric: &str, size: f32, color: Color, unit_scale: f32) -> NodeId {
        let mut w = value_widget(metric, size, color);
        if let Widget::Value {
            unit_scale: us, unit_color, ..
        } = &mut w
        {
            *us = unit_scale;
            *unit_color = Some(LABEL);
        }
        self.node(Some(parent), name, NodeKind::Widget(w), hug(), BoxStyle::default())
    }

    fn icon(&mut self, parent: NodeId, icon: IconKind, color: Color, size: f32) -> NodeId {
        self.node(
            Some(parent),
            icon.label(),
            NodeKind::Widget(Widget::Icon { icon, color, stroke: 1.75 }),
            fixed(size, size),
            BoxStyle::default(),
        )
    }

    fn header(&mut self, card: NodeId, icon: IconKind, title: &str) -> NodeId {
        let r = self.row(card, "Header", 6.0, Align::Center);
        self.icon(r, icon, ACCENT, 14.0);
        self.text(r, "Title", title, 11.0, 600, LABEL);
        r
    }

    #[allow(clippy::too_many_arguments)]
    fn graph(&mut self, parent: NodeId, name: &str, metric: &str, kind: GraphKind, color: Color, h: f32, fill_width: bool) -> NodeId {
        let mut f = fixed(160.0, h);
        if fill_width {
            f.width = SizeMode::Fill;
        }
        self.node(Some(parent), name, NodeKind::Widget(graph_widget(metric, color, kind)), f, BoxStyle::default())
    }

    /// A small label-over-value stat that shares a row evenly with its siblings.
    fn stat(&mut self, row: NodeId, label: &str, metric: &str, rules: Vec<ColorRule>) -> NodeId {
        let col = self.container(
            Some(row),
            label,
            LayoutMode::Column,
            2.0,
            Align::Start,
            Frame {
                width: SizeMode::Fill,
                height: SizeMode::Hug,
                ..Default::default()
            },
        );
        self.text(col, "Label", label, 10.0, 600, DIM);
        let v = self.value(col, "Value", metric, 13.0, TEXT, 0.8);
        if let Some(Widget::Value { rules: r, .. }) = self.doc.node_mut(v).and_then(|n| n.widget_mut()) {
            *r = rules;
        }
        col
    }

    fn divider(&mut self, parent: NodeId) -> NodeId {
        self.node(
            Some(parent),
            "Divider",
            NodeKind::Widget(Widget::Divider {
                color: CARD_BORDER,
                thickness: 1.0,
                vertical: false,
            }),
            Frame {
                h: 1.0,
                width: SizeMode::Fill,
                ..Default::default()
            },
            BoxStyle::default(),
        )
    }
}

fn temp_rules() -> Vec<ColorRule> {
    vec![
        ColorRule {
            op: CompareOp::Ge,
            value: 85.0,
            expr: None,
            color: HOT,
        },
        ColorRule {
            op: CompareOp::Ge,
            value: 75.0,
            expr: None,
            color: WARN,
        },
    ]
}

fn low_fps_rules() -> Vec<ColorRule> {
    vec![
        ColorRule {
            op: CompareOp::Lt,
            value: 30.0,
            expr: None,
            color: HOT,
        },
        ColorRule {
            op: CompareOp::Lt,
            value: 50.0,
            expr: None,
            color: WARN,
        },
    ]
}

/// Inserts a smart widget at `(x, y)` inside `parent`. Returns the root group.
pub fn insert_smart(doc: &mut Document, parent: Option<NodeId>, kind: Smart, x: f32, y: f32) -> NodeId {
    let mut b = B { doc };
    let root = match kind {
        Smart::Gpu => {
            let c = b.card(parent, "GPU card", 268.0);
            let h = b.header(c, IconKind::Gpu, "{gpu.name}");
            let _ = h;
            let main = b.row(c, "Utilization", 12.0, Align::End);
            b.value(main, "GPU utilization", "gpu.util", 30.0, TEXT, 0.5);
            b.graph(main, "Utilization graph", "gpu.util", GraphKind::Area, ACCENT, 36.0, true);
            b.divider(c);
            let r1 = b.row(c, "Stats", 8.0, Align::Start);
            b.stat(r1, "TEMP", "gpu.temp", temp_rules());
            b.stat(r1, "POWER", "gpu.power", vec![]);
            b.stat(r1, "CLOCK", "gpu.clock", vec![]);
            let r2 = b.row(c, "Stats 2", 8.0, Align::Start);
            b.stat(r2, "VRAM", "gpu.vram.used", vec![]);
            b.stat(r2, "FAN", "gpu.fan", vec![]);
            b.stat(r2, "MEM CLK", "gpu.memclock", vec![]);
            c
        }
        Smart::Cpu => {
            let c = b.card(parent, "CPU card", 268.0);
            b.header(c, IconKind::Cpu, "{cpu.name}");
            let main = b.row(c, "Utilization", 12.0, Align::End);
            b.value(main, "CPU utilization", "cpu.util", 30.0, TEXT, 0.5);
            b.graph(main, "Utilization graph", "cpu.util", GraphKind::Area, BLUE, 36.0, true);
            let (name, kind, mut frame, style) = primitive(Primitive::BarChart);
            frame.width = SizeMode::Fill;
            frame.h = 24.0;
            let bars = b.node(Some(c), "Per-core load", kind, frame, style);
            let _ = name;
            if let Some(Widget::BarChart { color, .. }) = b.doc.node_mut(bars).and_then(|n| n.widget_mut()) {
                *color = BLUE;
            }
            b.divider(c);
            let r1 = b.row(c, "Stats", 8.0, Align::Start);
            b.stat(r1, "TEMP", "cpu.temp", temp_rules());
            b.stat(r1, "CLOCK", "cpu.clock", vec![]);
            b.stat(r1, "POWER", "cpu.power", vec![]);
            c
        }
        Smart::Frames => {
            let c = b.card(parent, "Frames card", 268.0);
            b.header(c, IconKind::Activity, "FRAMES");
            let main = b.row(c, "FPS", 12.0, Align::End);
            let fps = b.value(main, "FPS", "fps", 36.0, ACCENT, 0.4);
            if let Some(Widget::Value { rules, .. }) = b.doc.node_mut(fps).and_then(|n| n.widget_mut()) {
                *rules = low_fps_rules();
            }
            let side = b.container(
                Some(main),
                "Lows",
                LayoutMode::Row,
                8.0,
                Align::End,
                Frame {
                    width: SizeMode::Fill,
                    height: SizeMode::Hug,
                    ..Default::default()
                },
            );
            b.stat(side, "AVG", "fps.avg", vec![]);
            b.stat(side, "1% LOW", "fps.low1", low_fps_rules());
            b.stat(side, "0.1% LOW", "fps.low01", low_fps_rules());
            let g = b.graph(c, "Frametime graph", "frametime", GraphKind::Line, ACCENT, 44.0, true);
            if let Some(Widget::Graph {
                history_secs,
                grid_lines,
                thickness,
                ..
            }) = b.doc.node_mut(g).and_then(|n| n.widget_mut())
            {
                *history_secs = 10.0;
                *grid_lines = 2;
                *thickness = 1.25;
            }
            let r = b.row(c, "Frametime", 8.0, Align::Start);
            b.stat(r, "FRAMETIME", "frametime", vec![]);
            b.stat(r, "PACING", "frame.pacing", vec![]);
            c
        }
        Smart::Memory => {
            let c = b.card(parent, "Memory card", 268.0);
            b.header(c, IconKind::Memory, "MEMORY");
            let main = b.row(c, "Used", 6.0, Align::End);
            b.value(main, "RAM used", "ram.used", 26.0, TEXT, 0.5);
            let tot = b.text(main, "Total", "/ {ram.total}", 12.0, 500, LABEL);
            let _ = tot;
            let (_, kind, mut frame, style) = primitive(Primitive::Progress);
            frame.width = SizeMode::Fill;
            let p = b.node(Some(c), "RAM usage", kind, frame, style);
            if let Some(Widget::Progress { source, color, rules, .. }) = b.doc.node_mut(p).and_then(|n| n.widget_mut()) {
                *source = ValueSource::metric("ram.pct");
                *color = VIOLET;
                *rules = vec![ColorRule {
                    op: CompareOp::Ge,
                    value: 90.0,
                    expr: None,
                    color: HOT,
                }];
            }
            let r = b.row(c, "Stats", 8.0, Align::Start);
            b.stat(r, "AVAILABLE", "ram.avail", vec![]);
            b.stat(r, "USAGE", "ram.pct", vec![]);
            b.stat(r, "VRAM", "gpu.vram.used", vec![]);
            c
        }
        Smart::Battery => {
            let c = b.card(parent, "Battery card", 268.0);
            b.header(c, IconKind::Bolt, "BATTERY");
            let main = b.row(c, "Charge", 6.0, Align::End);
            b.value(main, "Charge", "battery.pct", 26.0, TEXT, 0.5);
            b.text(main, "State", "{battery.state}", 12.0, 500, LABEL);
            let (_, kind, mut frame, style) = primitive(Primitive::Progress);
            frame.width = SizeMode::Fill;
            let p = b.node(Some(c), "Charge bar", kind, frame, style);
            if let Some(Widget::Progress { source, color, rules, .. }) = b.doc.node_mut(p).and_then(|n| n.widget_mut()) {
                *source = ValueSource::metric("battery.pct");
                *color = ACCENT;
                // Low charge turns the bar amber, then red (the charge is the thing to watch).
                *rules = vec![
                    ColorRule {
                        op: CompareOp::Le,
                        value: 10.0,
                        expr: None,
                        color: HOT,
                    },
                    ColorRule {
                        op: CompareOp::Le,
                        value: 25.0,
                        expr: None,
                        color: WARN,
                    },
                ];
            }
            b.text(c, "Time left", "{battery.left} left  ·  {power.mode}", 11.0, 500, LABEL);
            let r = b.row(c, "Stats", 8.0, Align::Start);
            b.stat(r, "DRAIN", "battery.drain", vec![]);
            b.stat(r, "CPU", "cpu.power", vec![]);
            b.stat(r, "GPU", "gpu.power", vec![]);
            c
        }
        Smart::CompactBar => {
            let bar = b.container(parent, "Performance bar", LayoutMode::Row, 14.0, Align::Center, hug());
            if let Some(n) = b.doc.node_mut(bar) {
                n.style = BoxStyle {
                    background: Some(CARD_BG),
                    border: Some(CARD_BORDER),
                    border_width: 1.0,
                    radius: 6.0,
                    opacity: 1.0,
                    padding: Insets::xy(10.0, 6.0),
                };
            }
            let items: [(&str, &str, Color, Vec<ColorRule>); 7] = [
                ("FPS", "fps", ACCENT, low_fps_rules()),
                ("MS", "frametime", TEXT, vec![]),
                ("GPU", "gpu.util", TEXT, vec![]),
                ("°", "gpu.temp", TEXT, temp_rules()),
                ("CPU", "cpu.util", TEXT, vec![]),
                ("°", "cpu.temp", TEXT, temp_rules()),
                ("RAM", "ram.used", TEXT, vec![]),
            ];
            for (label, metric, color, rules) in items {
                let it = b.container(Some(bar), label, LayoutMode::Row, 4.0, Align::Center, hug());
                if label != "°" {
                    b.text(it, "Label", label, 10.0, 700, if metric == "fps" { ACCENT } else { DIM });
                }
                let v = b.value(it, "Value", metric, 14.0, color, 0.75);
                if let Some(Widget::Value { rules: r, .. }) = b.doc.node_mut(v).and_then(|n| n.widget_mut()) {
                    *r = rules;
                }
            }
            bar
        }
        Smart::Temperatures => {
            let c = b.card(parent, "Temperature card", 268.0);
            b.header(c, IconKind::Thermometer, "TEMPERATURES");
            let r = b.row(c, "Gauges", 8.0, Align::Start);
            for (label, metric) in [("GPU", "gpu.temp"), ("HOTSPOT", "gpu.hotspot"), ("CPU", "cpu.temp")] {
                let col = b.container(
                    Some(r),
                    label,
                    LayoutMode::Column,
                    4.0,
                    Align::Center,
                    Frame {
                        width: SizeMode::Fill,
                        height: SizeMode::Hug,
                        ..Default::default()
                    },
                );
                let (_, kind, frame, style) = primitive(Primitive::Gauge);
                let g = b.node(Some(col), "Gauge", kind, Frame { w: 56.0, h: 56.0, ..frame }, style);
                if let Some(Widget::Gauge { source, max, rules, .. }) = b.doc.node_mut(g).and_then(|n| n.widget_mut()) {
                    *source = ValueSource::metric(metric);
                    *max = 100.0;
                    *rules = temp_rules();
                }
                let v = b.value(col, "Value", metric, 14.0, TEXT, 0.75);
                if let Some(Widget::Value { rules, .. }) = b.doc.node_mut(v).and_then(|n| n.widget_mut()) {
                    *rules = temp_rules();
                }
                b.text(col, "Label", label, 10.0, 600, DIM);
            }
            c
        }
        Smart::Network => {
            let c = b.card(parent, "Network card", 268.0);
            b.header(c, IconKind::Network, "NETWORK");
            for (icon, metric, color, name) in [
                (IconKind::ArrowDown, "net.down", ACCENT, "Download"),
                (IconKind::ArrowUp, "net.up", BLUE, "Upload"),
            ] {
                let r = b.row(c, name, 8.0, Align::Center);
                b.icon(r, icon, color, 14.0);
                let v = b.value(r, name, metric, 14.0, TEXT, 0.75);
                if let Some(n) = b.doc.node_mut(v) {
                    n.frame.width = SizeMode::Fixed;
                    n.frame.w = 86.0;
                }
                b.graph(r, "Graph", metric, GraphKind::Area, color, 22.0, true);
            }
            c
        }
    };
    if let Some(n) = b.doc.node_mut(root) {
        n.frame.x = x;
        n.frame.y = y;
    }
    root
}

/// A named starting layout for new profiles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutPreset {
    Empty,
    MinimalFps,
    CompactBar,
    Detailed,
    Graphs,
}

impl LayoutPreset {
    pub const ALL: [LayoutPreset; 5] = [
        LayoutPreset::MinimalFps,
        LayoutPreset::CompactBar,
        LayoutPreset::Detailed,
        LayoutPreset::Graphs,
        LayoutPreset::Empty,
    ];

    pub fn label(self) -> &'static str {
        match self {
            LayoutPreset::Empty => "Empty",
            LayoutPreset::MinimalFps => "Minimal FPS",
            LayoutPreset::CompactBar => "Compact performance bar",
            LayoutPreset::Detailed => "Detailed hardware",
            LayoutPreset::Graphs => "Graph overlay",
        }
    }

    pub fn build(self, width: f32, height: f32) -> Document {
        let mut doc = Document {
            width,
            height,
            ..Default::default()
        };
        match self {
            LayoutPreset::Empty => {}
            LayoutPreset::MinimalFps => {
                let mut b = B { doc: &mut doc };
                let pill = b.container(
                    None,
                    "FPS",
                    LayoutMode::Row,
                    4.0,
                    Align::Center,
                    Frame {
                        x: 16.0,
                        y: 16.0,
                        width: SizeMode::Hug,
                        height: SizeMode::Hug,
                        ..Default::default()
                    },
                );
                if let Some(n) = b.doc.node_mut(pill) {
                    n.style.background = Some(Color::rgba(10, 12, 14, 0xB0));
                    n.style.radius = 6.0;
                    n.style.padding = Insets::xy(8.0, 4.0);
                }
                let v = b.value(pill, "FPS", "fps", 22.0, ACCENT, 0.5);
                if let Some(Widget::Value { rules, .. }) = b.doc.node_mut(v).and_then(|n| n.widget_mut()) {
                    *rules = low_fps_rules();
                }
            }
            LayoutPreset::CompactBar => {
                let bar = insert_smart(&mut doc, None, Smart::CompactBar, 0.0, 12.0);
                if let Some(n) = doc.node_mut(bar) {
                    n.frame.anchor = Anchor::Top;
                }
            }
            LayoutPreset::Detailed => {
                let col = {
                    let mut b = B { doc: &mut doc };
                    b.container(
                        None,
                        "Hardware",
                        LayoutMode::Column,
                        8.0,
                        Align::Stretch,
                        Frame {
                            x: 16.0,
                            y: 16.0,
                            width: SizeMode::Hug,
                            height: SizeMode::Hug,
                            ..Default::default()
                        },
                    )
                };
                for s in [Smart::Frames, Smart::Gpu, Smart::Cpu, Smart::Memory] {
                    insert_smart(&mut doc, Some(col), s, 0.0, 0.0);
                }
            }
            LayoutPreset::Graphs => {
                let col = {
                    let mut b = B { doc: &mut doc };
                    let col = b.card(None, "Graphs", 320.0);
                    if let Some(n) = b.doc.node_mut(col) {
                        n.frame.anchor = Anchor::TopRight;
                        n.frame.x = -16.0;
                        n.frame.y = 16.0;
                    }
                    col
                };
                let mut b = B { doc: &mut doc };
                for (title, metric, color, kind, secs) in [
                    ("FRAMETIME  {frametime:1} ms", "frametime", ACCENT, GraphKind::Line, 10.0),
                    ("FPS  {fps}", "fps", ACCENT, GraphKind::Area, 60.0),
                    ("GPU  {gpu.util}%", "gpu.util", Color::hex(0x34D399), GraphKind::Area, 60.0),
                    ("CPU  {cpu.util}%", "cpu.util", BLUE, GraphKind::Area, 60.0),
                ] {
                    b.text(col, "Title", title, 10.0, 600, LABEL);
                    let g = b.graph(col, "Graph", metric, kind, color, 40.0, true);
                    if let Some(Widget::Graph { history_secs, grid_lines, .. }) = b.doc.node_mut(g).and_then(|n| n.widget_mut()) {
                        *history_secs = secs;
                        *grid_lines = 2;
                    }
                }
            }
        }
        doc
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expr::ExprCache;
    use crate::layout::{layout, ApproxMeasurer};
    use crate::metrics::Telemetry;

    #[test]
    fn every_smart_widget_is_an_editable_group_that_lays_out() {
        for s in Smart::ALL {
            let mut d = Document::default();
            let root = insert_smart(&mut d, None, s, 10.0, 10.0);
            assert!(d.node(root).unwrap().is_container(), "{s:?}");
            assert!(d.nodes.len() > 3, "{s:?} should be made of primitives");
            let l = layout(&d, 1920.0, 1080.0, &Telemetry::default(), &mut ExprCache::default(), &mut ApproxMeasurer);
            let r = l.rect(root).unwrap();
            assert!(r.w > 50.0 && r.h > 20.0, "{s:?} {r:?}");
            for id in d.nodes.keys() {
                assert!(l.rect(*id).is_some(), "{s:?} node {id} not laid out");
            }
        }
    }

    #[test]
    fn presets_build() {
        for p in LayoutPreset::ALL {
            let d = p.build(2560.0, 1440.0);
            assert_eq!(d.width, 2560.0);
            if p != LayoutPreset::Empty {
                assert!(!d.roots.is_empty());
            }
        }
    }

    #[test]
    fn smart_widget_children_can_be_replaced() {
        let mut d = Document::default();
        let root = insert_smart(&mut d, None, Smart::Gpu, 0.0, 0.0);
        // Find the big utilization value and retarget it to temperature.
        let id = d.nodes.values().find(|n| n.name == "GPU utilization").map(|n| n.id).unwrap();
        d.node_mut(id).unwrap().widget_mut().unwrap().source_mut().unwrap().metric = "gpu.temp".into();
        let graph = d.nodes.values().find(|n| n.name == "Utilization graph").map(|n| n.id).unwrap();
        ops::remove(&mut d, graph);
        assert!(d.node(graph).is_none());
        assert!(d.node(root).is_some());
    }
}
