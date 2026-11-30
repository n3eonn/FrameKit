//! Built-in stroke icons drawn on a 24×24 grid. They are emitted as polylines into the
//! display list, so the editor and the overlay draw them identically.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum IconKind {
    #[default]
    Gpu,
    Cpu,
    Memory,
    Thermometer,
    Bolt,
    Fan,
    Clock,
    Gauge,
    Monitor,
    ArrowDown,
    ArrowUp,
    Disk,
    Network,
    Activity,
}

impl IconKind {
    pub const ALL: [IconKind; 14] = [
        IconKind::Gpu,
        IconKind::Cpu,
        IconKind::Memory,
        IconKind::Thermometer,
        IconKind::Bolt,
        IconKind::Fan,
        IconKind::Clock,
        IconKind::Gauge,
        IconKind::Monitor,
        IconKind::ArrowDown,
        IconKind::ArrowUp,
        IconKind::Disk,
        IconKind::Network,
        IconKind::Activity,
    ];

    pub fn label(self) -> &'static str {
        match self {
            IconKind::Gpu => "GPU",
            IconKind::Cpu => "CPU",
            IconKind::Memory => "Memory",
            IconKind::Thermometer => "Thermometer",
            IconKind::Bolt => "Power",
            IconKind::Fan => "Fan",
            IconKind::Clock => "Clock",
            IconKind::Gauge => "Gauge",
            IconKind::Monitor => "Monitor",
            IconKind::ArrowDown => "Download",
            IconKind::ArrowUp => "Upload",
            IconKind::Disk => "Disk",
            IconKind::Network => "Network",
            IconKind::Activity => "Activity",
        }
    }

    /// Strokes as polylines in 24×24 icon space. `bool` marks closed shapes.
    pub fn strokes(self) -> Vec<(Vec<(f32, f32)>, bool)> {
        let mut s: Vec<(Vec<(f32, f32)>, bool)> = Vec::new();
        let line = |s: &mut Vec<_>, pts: &[(f32, f32)]| s.push((pts.to_vec(), false));
        let rect = |s: &mut Vec<_>, x: f32, y: f32, w: f32, h: f32, r: f32| s.push((round_rect(x, y, w, h, r), true));
        let circle = |s: &mut Vec<_>, cx: f32, cy: f32, r: f32| s.push((arc(cx, cy, r, 0.0, 360.0), true));
        match self {
            IconKind::Gpu => {
                rect(&mut s, 2.0, 6.0, 20.0, 12.0, 2.0);
                circle(&mut s, 9.0, 12.0, 3.0);
                circle(&mut s, 16.5, 12.0, 2.0);
                line(&mut s, &[(5.0, 18.0), (5.0, 21.0)]);
                line(&mut s, &[(9.0, 18.0), (9.0, 21.0)]);
            }
            IconKind::Cpu => {
                rect(&mut s, 5.0, 5.0, 14.0, 14.0, 2.0);
                rect(&mut s, 9.0, 9.0, 6.0, 6.0, 1.0);
                for p in [9.0, 15.0] {
                    line(&mut s, &[(p, 2.0), (p, 5.0)]);
                    line(&mut s, &[(p, 19.0), (p, 22.0)]);
                    line(&mut s, &[(2.0, p), (5.0, p)]);
                    line(&mut s, &[(19.0, p), (22.0, p)]);
                }
            }
            IconKind::Memory => {
                rect(&mut s, 2.0, 7.0, 20.0, 10.0, 1.5);
                for x in [6.0, 10.0, 14.0, 18.0] {
                    line(&mut s, &[(x, 17.0), (x, 20.0)]);
                }
                rect(&mut s, 5.0, 10.0, 4.0, 4.0, 0.5);
                rect(&mut s, 11.0, 10.0, 4.0, 4.0, 0.5);
            }
            IconKind::Thermometer => {
                let mut p = vec![(10.0, 14.5), (10.0, 4.0)];
                p.extend(arc(12.0, 4.0, 2.0, 180.0, 180.0));
                p.push((14.0, 14.5));
                p.extend(arc(12.0, 17.5, 3.6, -56.0, 292.0));
                s.push((p, true));
                line(&mut s, &[(12.0, 9.0), (12.0, 15.0)]);
            }
            IconKind::Bolt => {
                s.push((vec![(13.0, 2.0), (4.0, 14.0), (12.0, 14.0), (11.0, 22.0), (20.0, 10.0), (12.0, 10.0)], true));
            }
            IconKind::Fan => {
                circle(&mut s, 12.0, 12.0, 2.0);
                for k in 0..4 {
                    let a0 = k as f32 * 90.0;
                    let mut p = Vec::new();
                    p.extend(arc(12.0, 12.0, 2.5, a0, 0.0));
                    let c = rot(12.0, 12.0, (12.0, 3.0), a0);
                    p.extend(arc(c.0, c.1, 4.0, a0 + 180.0, 150.0));
                    s.push((p, false));
                }
            }
            IconKind::Clock => {
                circle(&mut s, 12.0, 12.0, 9.5);
                line(&mut s, &[(12.0, 6.5), (12.0, 12.0), (15.5, 14.0)]);
            }
            IconKind::Gauge => {
                s.push((arc(12.0, 14.0, 9.0, 150.0, 240.0), false));
                line(&mut s, &[(12.0, 14.0), (16.5, 9.0)]);
                circle(&mut s, 12.0, 14.0, 1.2);
            }
            IconKind::Monitor => {
                rect(&mut s, 2.0, 3.0, 20.0, 14.0, 2.0);
                line(&mut s, &[(8.0, 21.0), (16.0, 21.0)]);
                line(&mut s, &[(12.0, 17.0), (12.0, 21.0)]);
            }
            IconKind::ArrowDown => {
                line(&mut s, &[(12.0, 4.0), (12.0, 19.0)]);
                line(&mut s, &[(6.0, 13.0), (12.0, 19.0), (18.0, 13.0)]);
            }
            IconKind::ArrowUp => {
                line(&mut s, &[(12.0, 20.0), (12.0, 5.0)]);
                line(&mut s, &[(6.0, 11.0), (12.0, 5.0), (18.0, 11.0)]);
            }
            IconKind::Disk => {
                rect(&mut s, 3.0, 4.0, 18.0, 16.0, 2.0);
                line(&mut s, &[(3.0, 14.0), (21.0, 14.0)]);
                circle(&mut s, 17.0, 17.0, 0.8);
            }
            IconKind::Network => {
                s.push((arc(12.0, 19.0, 15.0, 225.0, 90.0), false));
                s.push((arc(12.0, 19.0, 10.0, 225.0, 90.0), false));
                s.push((arc(12.0, 19.0, 5.0, 225.0, 90.0), false));
                circle(&mut s, 12.0, 19.0, 1.0);
            }
            IconKind::Activity => {
                line(&mut s, &[(2.0, 12.0), (6.0, 12.0), (9.0, 4.0), (15.0, 20.0), (18.0, 12.0), (22.0, 12.0)]);
            }
        }
        s
    }
}

fn rot(cx: f32, cy: f32, p: (f32, f32), deg: f32) -> (f32, f32) {
    let a = deg.to_radians();
    let (dx, dy) = (p.0 - cx, p.1 - cy);
    (cx + dx * a.cos() - dy * a.sin(), cy + dx * a.sin() + dy * a.cos())
}

/// Points along a circular arc. Angles in degrees, 0° = east, clockwise (screen space).
pub fn arc(cx: f32, cy: f32, r: f32, start_deg: f32, sweep_deg: f32) -> Vec<(f32, f32)> {
    let segs = ((sweep_deg.abs() / 6.0).ceil() as usize).clamp(1, 120);
    (0..=segs)
        .map(|i| {
            let a = (start_deg + sweep_deg * i as f32 / segs as f32).to_radians();
            (cx + r * a.cos(), cy + r * a.sin())
        })
        .collect()
}

/// Outline of a rounded rectangle as a closed polyline.
pub fn round_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Vec<(f32, f32)> {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let mut p = Vec::new();
    p.extend(arc(x + w - r, y + r, r, 270.0, 90.0));
    p.extend(arc(x + w - r, y + h - r, r, 0.0, 90.0));
    p.extend(arc(x + r, y + h - r, r, 90.0, 90.0));
    p.extend(arc(x + r, y + r, r, 180.0, 90.0));
    p
}
