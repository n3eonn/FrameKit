//! Benchmark recordings: every frametime plus the key sensors at the sensor rate, from start
//! to stop, written as CSV with a summary.
//!
//! Lows follow the overlay's definitions (see `frames`) but over the whole recording:
//! 1% / 0.1% low = 1000 / mean of the slowest 1% / 0.1% of frametimes. A value that was
//! never measured stays empty in the CSV and `N/A` in the summary, never zero.

use std::fmt::Write as _;
use std::io::{self, Write};

use crate::display::DrawCmd;
use crate::layout::Rect;
use crate::metrics::MetricSource;
use crate::model::SANS;
use crate::Color;

/// Metrics written per sample, in column order.
pub const COLUMNS: &[&str] = &[
    "fps",
    "frametime",
    "gpu.util",
    "gpu.temp",
    "gpu.clock",
    "gpu.power",
    "gpu.power.pct",
    "gpu.vram.used",
    "cpu.util",
    "cpu.temp",
    "cpu.clock",
    "cpu.power",
    "ram.used",
];

/// Frames beyond this are not kept (about 3 h at 240 FPS); the summary still counts them.
pub const MAX_FRAMES: usize = 3_000_000;
/// Samples beyond this are not kept (about 14 h at 500 ms).
pub const MAX_SAMPLES: usize = 100_000;

#[derive(Clone, Debug)]
pub struct Recording {
    /// What was recorded, e.g. the game's executable.
    pub label: String,
    pub start: f64,
    /// `(t, frametime ms)` relative to `start`.
    frames: Vec<(f64, f32)>,
    /// `(t, values in COLUMNS order)` relative to `start`.
    samples: Vec<(f64, Vec<Option<f64>>)>,
    frame_count: u64,
    frame_ms_sum: f64,
    last_t: f64,
}

/// Aggregates shown when a recording stops.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub label: String,
    pub duration: f64,
    pub frames: u64,
    pub avg_fps: Option<f64>,
    pub low1: Option<f64>,
    pub low01: Option<f64>,
    /// Worst single frame (ms).
    pub max_frametime: Option<f64>,
    /// Frames that took more than twice the median frametime (visible hitches).
    pub stutters: u64,
    /// `(metric, average, maximum)` over the samples that had a value.
    pub metrics: Vec<(&'static str, Option<f64>, Option<f64>)>,
}

impl Recording {
    pub fn new(label: impl Into<String>, start: f64) -> Self {
        Self {
            label: label.into(),
            start,
            frames: Vec::new(),
            samples: Vec::new(),
            frame_count: 0,
            frame_ms_sum: 0.0,
            last_t: start,
        }
    }

    pub fn elapsed(&self) -> f64 {
        (self.last_t - self.start).max(0.0)
    }

    pub fn frame_count(&self) -> u64 {
        self.frame_count
    }

    /// One present-to-present interval at absolute time `t`. Frames from before the start
    /// (ETW delivers late) are ignored.
    pub fn frame(&mut self, t: f64, ms: f32) {
        if t < self.start || !ms.is_finite() || ms <= 0.0 {
            return;
        }
        self.frame_count += 1;
        self.frame_ms_sum += ms as f64;
        if self.frames.len() < MAX_FRAMES {
            self.frames.push((t - self.start, ms));
        }
    }

    /// The sensors at absolute time `t`.
    pub fn sample(&mut self, t: f64, src: &impl MetricSource) {
        self.last_t = self.last_t.max(t);
        if self.samples.len() >= MAX_SAMPLES {
            return;
        }
        let row = COLUMNS.iter().map(|id| src.value(id).filter(|v| v.is_finite())).collect();
        self.samples.push(((t - self.start).max(0.0), row));
    }

    pub fn summary(&self) -> Summary {
        let mut s = Summary {
            label: self.label.clone(),
            duration: self.elapsed(),
            frames: self.frame_count,
            ..Default::default()
        };
        if self.frame_count > 0 && self.frame_ms_sum > 0.0 {
            s.avg_fps = Some(self.frame_count as f64 * 1000.0 / self.frame_ms_sum);
        }
        let mut ft: Vec<f32> = self.frames.iter().map(|f| f.1).collect();
        ft.sort_by(|a, b| b.total_cmp(a)); // slowest first
        let low = |share: f64, min_frames: usize| {
            if ft.len() < min_frames {
                return None;
            }
            let n = ((ft.len() as f64 * share).ceil() as usize).max(1);
            let mean = ft[..n].iter().map(|v| *v as f64).sum::<f64>() / n as f64;
            Some(1000.0 / mean)
        };
        s.low1 = low(0.01, 100);
        s.low01 = low(0.001, 1000);
        s.max_frametime = ft.first().map(|v| *v as f64);
        if !ft.is_empty() {
            let median = ft[ft.len() / 2] as f64;
            s.stutters = ft.iter().take_while(|v| **v as f64 > median * 2.0).count() as u64;
        }
        s.metrics = COLUMNS
            .iter()
            .enumerate()
            .filter(|(_, id)| !matches!(**id, "fps" | "frametime"))
            .map(|(i, id)| {
                let vals: Vec<f64> = self.samples.iter().filter_map(|r| r.1[i]).collect();
                let avg = (!vals.is_empty()).then(|| vals.iter().sum::<f64>() / vals.len() as f64);
                let max = vals.iter().copied().reduce(f64::max);
                (*id, avg, max)
            })
            .collect();
        s
    }

    /// `time_s,<COLUMNS…>`, one row per sensor sample.
    pub fn write_samples_csv(&self, mut w: impl Write) -> io::Result<()> {
        writeln!(w, "time_s,{}", COLUMNS.join(","))?;
        let mut line = String::new();
        for (t, row) in &self.samples {
            line.clear();
            let _ = write!(line, "{t:.3}");
            for v in row {
                line.push(',');
                if let Some(v) = v {
                    let _ = write!(line, "{}", trim(*v));
                }
            }
            writeln!(w, "{line}")?;
        }
        Ok(())
    }

    /// `time_s,frametime_ms`, one row per frame (PresentMon's MsBetweenPresents).
    pub fn write_frames_csv(&self, mut w: impl Write) -> io::Result<()> {
        writeln!(w, "time_s,frametime_ms")?;
        for (t, ms) in &self.frames {
            writeln!(w, "{t:.4},{ms:.3}")?;
        }
        Ok(())
    }
}

/// Rounds to 3 decimals without trailing zeros (bytes stay integers).
fn trim(v: f64) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".into()
    } else {
        s.to_string()
    }
}

impl Summary {
    /// `(label, value)` rows for display, values formatted.
    pub fn rows(&self) -> Vec<(String, String)> {
        let na = || "N/A".to_string();
        let f0 = |v: Option<f64>| v.map(|v| format!("{v:.0}")).unwrap_or_else(na);
        let mut out = vec![
            ("Duration".into(), format_duration(self.duration)),
            ("Frames".into(), self.frames.to_string()),
            ("Average FPS".into(), self.avg_fps.map(|v| format!("{v:.1}")).unwrap_or_else(na)),
            ("1% low".into(), f0(self.low1)),
            ("0.1% low".into(), f0(self.low01)),
            ("Worst frame".into(), self.max_frametime.map(|v| format!("{v:.1} ms")).unwrap_or_else(na)),
            ("Stutters (>2× median)".into(), if self.frames > 0 { self.stutters.to_string() } else { na() }),
        ];
        for (id, avg, max) in &self.metrics {
            let Some((label, unit, scale)) = metric_display(id) else { continue };
            if avg.is_none() {
                continue;
            }
            let fmt = |v: Option<f64>| v.map(|v| format!("{:.0}{unit}", v * scale)).unwrap_or_else(na);
            out.push((label.to_string(), format!("avg {} · max {}", fmt(*avg), fmt(*max))));
        }
        out
    }

    pub fn to_text(&self) -> String {
        let mut s = format!("FrameKit recording: {}\n\n", self.label);
        for (k, v) in self.rows() {
            let _ = writeln!(s, "{k:<24}{v}");
        }
        s
    }
}

fn metric_display(id: &str) -> Option<(&'static str, &'static str, f64)> {
    Some(match id {
        "gpu.util" => ("GPU load", "%", 1.0),
        "gpu.temp" => ("GPU temperature", "°C", 1.0),
        "gpu.clock" => ("GPU clock", " MHz", 1.0),
        "gpu.power" => ("GPU power", " W", 1.0),
        "gpu.power.pct" => ("GPU power (of limit)", "%", 1.0),
        "gpu.vram.used" => ("VRAM used", " MB", 1.0 / (1024.0 * 1024.0)),
        "cpu.util" => ("CPU load", "%", 1.0),
        "cpu.temp" => ("CPU temperature", "°C", 1.0),
        "cpu.clock" => ("CPU clock", " MHz", 1.0),
        "cpu.power" => ("CPU power", " W", 1.0),
        "ram.used" => ("RAM used", " MB", 1.0 / (1024.0 * 1024.0)),
        _ => return None,
    })
}

/// The "● REC 1:23" pill the overlay draws at the top center while recording, in pixels
/// of a `width`-wide surface scaled by `scale`.
pub fn rec_badge(width: f32, scale: f32, elapsed: f64) -> Vec<DrawCmd> {
    let s = scale.max(0.5);
    let (w, h) = (96.0 * s, 26.0 * s);
    let x = ((width - w) / 2.0).max(0.0);
    let y = 8.0 * s;
    vec![
        DrawCmd::Rect {
            rect: Rect::new(x, y, w, h),
            radius: h / 2.0,
            fill: Some(Color::rgba(12, 12, 14, 200)),
            stroke: Some((Color::rgba(239, 68, 68, 220), 1.0 * s)),
        },
        DrawCmd::Rect {
            rect: Rect::new(x + 11.0 * s, y + h / 2.0 - 4.5 * s, 9.0 * s, 9.0 * s),
            radius: 4.5 * s,
            fill: Some(Color::rgba(239, 68, 68, 255)),
            stroke: None,
        },
        DrawCmd::Text {
            x: x + 27.0 * s,
            baseline: y + h / 2.0 + 4.5 * s,
            text: format!("REC {}", format_duration(elapsed)),
            family: SANS.to_string(),
            size: 13.0 * s,
            weight: 600,
            color: Color::rgba(245, 245, 247, 255),
        },
    ]
}

pub fn format_duration(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::{Telemetry, Unit};

    #[test]
    fn summary_over_a_synthetic_run() {
        let mut r = Recording::new("game.exe", 100.0);
        // Frames before the start are ignored.
        r.frame(99.0, 10.0);
        // 990 frames at 10 ms and 10 hitches at 50 ms.
        let mut t = 100.0;
        for i in 0..1000 {
            let ms = if i % 100 == 0 { 50.0 } else { 10.0 };
            t += ms as f64 / 1000.0;
            r.frame(t, ms);
        }
        let mut tel = Telemetry::default();
        tel.set("gpu.temp", 60.0, Unit::Celsius);
        r.sample(100.5, &tel);
        tel.set("gpu.temp", 70.0, Unit::Celsius);
        r.sample(t, &tel);
        let s = r.summary();
        assert_eq!(s.frames, 1000);
        assert!((s.avg_fps.unwrap() - 1000.0 / 10.4).abs() < 1e-9);
        assert_eq!(s.low1, Some(20.0)); // slowest 10 frames are the 50 ms hitches
        assert_eq!(s.low01, Some(20.0));
        assert_eq!(s.max_frametime, Some(50.0));
        assert_eq!(s.stutters, 10);
        let gpu = s.metrics.iter().find(|m| m.0 == "gpu.temp").unwrap();
        assert_eq!((gpu.1, gpu.2), (Some(65.0), Some(70.0)));
        let cpu = s.metrics.iter().find(|m| m.0 == "cpu.temp").unwrap();
        assert_eq!((cpu.1, cpu.2), (None, None));
        assert!((s.duration - 10.4).abs() < 1e-6);
    }

    #[test]
    fn lows_need_enough_frames() {
        let mut r = Recording::new("x", 0.0);
        for i in 0..50 {
            r.frame(i as f64 * 0.01 + 0.01, 10.0);
        }
        let s = r.summary();
        assert_eq!(s.low1, None);
        assert_eq!(s.low01, None);
        assert!(s.rows().iter().any(|(k, v)| k == "1% low" && v == "N/A"));
        assert_eq!(Recording::new("empty", 0.0).summary().avg_fps, None);
    }

    #[test]
    fn csv_leaves_missing_values_empty() {
        let mut r = Recording::new("x", 10.0);
        let mut tel = Telemetry::default();
        tel.set("fps", 144.0, Unit::Fps);
        tel.set("ram.used", 8_589_934_592.0, Unit::Bytes);
        r.sample(11.25, &tel);
        r.frame(11.0, 6.944);
        let mut out = Vec::new();
        r.write_samples_csv(&mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        let mut lines = text.lines();
        assert_eq!(lines.next().unwrap(), format!("time_s,{}", COLUMNS.join(",")));
        assert_eq!(lines.next().unwrap(), "1.250,144,,,,,,,,,,,,8589934592");
        let mut out = Vec::new();
        r.write_frames_csv(&mut out).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "time_s,frametime_ms\n1.0000,6.944\n");
        assert_eq!(format_duration(3725.0), "1:02:05");
        assert_eq!(format_duration(65.4), "1:05");
    }
}
