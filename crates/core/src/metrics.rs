//! Metric identifiers, units, sensor descriptions and the shared telemetry store.
//!
//! Metric ids are dotted strings (`gpu.util`, `cpu.core3.clock`, `fps.low1`). Collectors
//! write measured values only: a metric that is not in the store is unavailable and is
//! rendered as `N/A`, never as zero.

use std::collections::{HashMap, VecDeque};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum Unit {
    #[default]
    None,
    Percent,
    Celsius,
    MHz,
    Bytes,
    BytesPerSec,
    Watts,
    Fps,
    Ms,
    Rpm,
    Seconds,
    Volts,
}

impl Unit {
    pub fn default_decimals(self) -> u8 {
        match self {
            Unit::Ms | Unit::Volts => 1,
            Unit::Bytes | Unit::BytesPerSec => 1,
            _ => 0,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Unit::None => "",
            Unit::Percent => "%",
            Unit::Celsius => "°C",
            Unit::MHz => "MHz",
            Unit::Bytes => "B",
            Unit::BytesPerSec => "B/s",
            Unit::Watts => "W",
            Unit::Fps => "FPS",
            Unit::Ms => "ms",
            Unit::Rpm => "RPM",
            Unit::Seconds => "s",
            Unit::Volts => "V",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Category {
    Frames,
    Gpu,
    Cpu,
    Memory,
    Disk,
    Network,
    System,
    Provider,
}

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Category::Frames => "Frames",
            Category::Gpu => "GPU",
            Category::Cpu => "CPU",
            Category::Memory => "Memory",
            Category::Disk => "Disk",
            Category::Network => "Network",
            Category::System => "System",
            Category::Provider => "External provider",
        }
    }
}

/// Why a sensor does or does not produce values.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Availability {
    Available,
    /// The hardware or driver does not expose this reading.
    Unsupported(String),
    /// The reading exists but FrameKit needs administrator rights (or a group membership).
    NeedsElevation(String),
    /// The reading needs an external sensor provider such as HWiNFO or LibreHardwareMonitor.
    NeedsProvider(String),
    /// Supported, but no value has been measured yet (e.g. no game is presenting frames).
    Waiting(String),
}

impl Availability {
    pub fn is_available(&self) -> bool {
        matches!(self, Availability::Available)
    }

    pub fn short(&self) -> &'static str {
        match self {
            Availability::Available => "Live",
            Availability::Unsupported(_) => "Unsupported",
            Availability::NeedsElevation(_) => "Needs admin",
            Availability::NeedsProvider(_) => "Needs provider",
            Availability::Waiting(_) => "Waiting",
        }
    }

    pub fn reason(&self) -> &str {
        match self {
            Availability::Available => "",
            Availability::Unsupported(s) | Availability::NeedsElevation(s) | Availability::NeedsProvider(s) | Availability::Waiting(s) => s,
        }
    }
}

/// One entry of the sensor browser.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SensorInfo {
    pub id: String,
    pub label: String,
    pub category: Category,
    /// Which API produced the reading (`NVML`, `PDH`, `DXGI`, `ETW`, `HWiNFO`, ...).
    pub source: String,
    pub unit: Unit,
    pub device: Option<String>,
    pub availability: Availability,
    /// Text-valued sensor (model names, clock).
    pub text: bool,
}

impl SensorInfo {
    pub fn new(id: impl Into<String>, label: impl Into<String>, category: Category, source: &str, unit: Unit) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            category,
            source: source.to_string(),
            unit,
            device: None,
            availability: Availability::Available,
            text: false,
        }
    }

    pub fn device(mut self, d: impl Into<String>) -> Self {
        self.device = Some(d.into());
        self
    }

    pub fn text(mut self) -> Self {
        self.text = true;
        self
    }

    pub fn availability(mut self, a: Availability) -> Self {
        self.availability = a;
        self
    }
}

/// Bounded time series. Timestamps are seconds since the telemetry epoch.
#[derive(Clone, Debug)]
pub struct History {
    samples: VecDeque<(f64, f32)>,
    cap: usize,
}

impl History {
    pub fn new(cap: usize) -> Self {
        Self {
            samples: VecDeque::with_capacity(cap.min(4096)),
            cap: cap.max(2),
        }
    }

    pub fn push(&mut self, t: f64, v: f32) {
        if self.samples.len() == self.cap {
            self.samples.pop_front();
        }
        self.samples.push_back((t, v));
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    pub fn clear(&mut self) {
        self.samples.clear();
    }

    pub fn last(&self) -> Option<(f64, f32)> {
        self.samples.back().copied()
    }

    /// Samples newer than `now - secs`, oldest first.
    pub fn since(&self, now: f64, secs: f64) -> impl Iterator<Item = (f64, f32)> + '_ {
        let from = now - secs;
        let start = self.samples.partition_point(|s| s.0 < from);
        self.samples.range(start..).copied()
    }

    pub fn iter(&self) -> impl Iterator<Item = (f64, f32)> + '_ {
        self.samples.iter().copied()
    }
}

/// Read access to metric values, used by expressions and the display list builder.
pub trait MetricSource {
    fn value(&self, id: &str) -> Option<f64>;
    fn text(&self, id: &str) -> Option<&str>;
    fn history(&self, id: &str) -> Option<&History>;
    fn unit(&self, id: &str) -> Unit;
    /// Seconds on the same clock as history timestamps.
    fn now(&self) -> f64;
    /// Ids matching `prefix*suffix` (for grouped bar charts such as `cpu.core*.util`), in natural order.
    fn matching(&self, pattern: &str) -> Vec<String>;
}

/// Latest values, histories and the sensor catalog. Written by the collector thread,
/// read by the overlay renderer and the editor.
#[derive(Clone, Debug, Default)]
pub struct Telemetry {
    pub values: HashMap<String, f64>,
    pub texts: HashMap<String, String>,
    pub units: HashMap<String, Unit>,
    pub sensors: Vec<SensorInfo>,
    pub history: HashMap<String, History>,
    pub now: f64,
    pub seq: u64,
    /// True only for the editor's labeled simulated preview.
    pub simulated: bool,
    /// Non-fatal collector problems to show in the UI.
    pub notices: Vec<String>,
}

pub const HISTORY_CAP: usize = 1200;
pub const FRAME_HISTORY_CAP: usize = 4096;

impl Telemetry {
    pub fn set(&mut self, id: &str, v: f64, unit: Unit) {
        if !v.is_finite() {
            return;
        }
        if let Some(slot) = self.values.get_mut(id) {
            *slot = v;
        } else {
            self.values.insert(id.to_string(), v);
            self.units.insert(id.to_string(), unit);
        }
    }

    pub fn set_text(&mut self, id: &str, s: &str) {
        match self.texts.get_mut(id) {
            Some(slot) if slot == s => {}
            Some(slot) => {
                slot.clear();
                slot.push_str(s);
            }
            None => {
                self.texts.insert(id.to_string(), s.to_string());
            }
        }
    }

    pub fn remove(&mut self, id: &str) {
        self.values.remove(id);
    }

    /// Appends the current value of every numeric metric to its history.
    pub fn record_history(&mut self) {
        let now = self.now;
        for (k, v) in &self.values {
            if k == "frametime" {
                continue; // per-frame series is recorded by the frame collector
            }
            match self.history.get_mut(k) {
                Some(h) => h.push(now, *v as f32),
                None => {
                    let mut h = History::new(HISTORY_CAP);
                    h.push(now, *v as f32);
                    self.history.insert(k.clone(), h);
                }
            }
        }
    }

    pub fn push_frame(&mut self, t: f64, ms: f32) {
        self.history
            .entry("frametime".to_string())
            .or_insert_with(|| History::new(FRAME_HISTORY_CAP))
            .push(t, ms);
    }

    pub fn sensor(&self, id: &str) -> Option<&SensorInfo> {
        self.sensors.iter().find(|s| s.id == id)
    }
}

impl MetricSource for Telemetry {
    fn value(&self, id: &str) -> Option<f64> {
        self.values.get(id).copied()
    }

    fn text(&self, id: &str) -> Option<&str> {
        self.texts.get(id).map(|s| s.as_str())
    }

    fn history(&self, id: &str) -> Option<&History> {
        self.history.get(id)
    }

    fn unit(&self, id: &str) -> Unit {
        if let Some(u) = self.units.get(id) {
            return *u;
        }
        catalog_unit(id)
    }

    fn now(&self) -> f64 {
        self.now
    }

    fn matching(&self, pattern: &str) -> Vec<String> {
        let Some((pre, post)) = pattern.split_once('*') else {
            return if self.values.contains_key(pattern) {
                vec![pattern.to_string()]
            } else {
                Vec::new()
            };
        };
        let mut out: Vec<(u64, String)> = self
            .values
            .keys()
            .filter_map(|k| {
                let mid = k.strip_prefix(pre)?.strip_suffix(post)?;
                let n: u64 = mid.parse().ok()?;
                Some((n, k.clone()))
            })
            .collect();
        out.sort();
        out.into_iter().map(|(_, k)| k).collect()
    }
}

/// A standard metric offered in the editor's data-source picker.
#[derive(Clone, Copy, Debug)]
pub struct CatalogEntry {
    pub id: &'static str,
    pub label: &'static str,
    pub category: Category,
    pub unit: Unit,
    pub text: bool,
}

const fn m(id: &'static str, label: &'static str, category: Category, unit: Unit) -> CatalogEntry {
    CatalogEntry {
        id,
        label,
        category,
        unit,
        text: false,
    }
}

const fn t(id: &'static str, label: &'static str, category: Category) -> CatalogEntry {
    CatalogEntry {
        id,
        label,
        category,
        unit: Unit::None,
        text: true,
    }
}

/// Standard metrics. `gpu.*` refers to the GPU selected in settings; `gpu0.*`, `gpu1.*`
/// address a specific adapter.
pub const CATALOG: &[CatalogEntry] = &[
    m("fps", "FPS", Category::Frames, Unit::Fps),
    m("fps.avg", "Average FPS", Category::Frames, Unit::Fps),
    m("fps.low1", "1% low FPS", Category::Frames, Unit::Fps),
    m("fps.low01", "0.1% low FPS", Category::Frames, Unit::Fps),
    m("frametime", "Frametime", Category::Frames, Unit::Ms),
    m("frametime.avg", "Average frametime", Category::Frames, Unit::Ms),
    m("frame.pacing", "Frame pacing (jitter)", Category::Frames, Unit::Ms),
    t("gpu.name", "GPU model", Category::Gpu),
    t("gpu.state", "GPU power state (on / off)", Category::Gpu),
    m("gpu.util", "GPU utilization", Category::Gpu, Unit::Percent),
    m("gpu.temp", "GPU temperature", Category::Gpu, Unit::Celsius),
    m("gpu.hotspot", "GPU hotspot temperature", Category::Gpu, Unit::Celsius),
    m("gpu.memtemp", "GPU memory temperature", Category::Gpu, Unit::Celsius),
    m("gpu.clock", "GPU core clock", Category::Gpu, Unit::MHz),
    m("gpu.memclock", "GPU memory clock", Category::Gpu, Unit::MHz),
    m("gpu.vram.used", "VRAM used", Category::Gpu, Unit::Bytes),
    m("gpu.vram.total", "VRAM capacity", Category::Gpu, Unit::Bytes),
    m("gpu.vram.pct", "VRAM usage", Category::Gpu, Unit::Percent),
    m("gpu.power", "GPU power", Category::Gpu, Unit::Watts),
    m("gpu.power.pct", "GPU power (% of limit)", Category::Gpu, Unit::Percent),
    m("gpu.fan", "GPU fan speed", Category::Gpu, Unit::Percent),
    m("gpu.fan.rpm", "GPU fan RPM", Category::Gpu, Unit::Rpm),
    t("cpu.name", "CPU model", Category::Cpu),
    m("cpu.util", "CPU utilization", Category::Cpu, Unit::Percent),
    m("cpu.core*.util", "Per-core utilization", Category::Cpu, Unit::Percent),
    m("cpu.temp", "CPU package temperature", Category::Cpu, Unit::Celsius),
    m("cpu.core*.temp", "Per-core temperature", Category::Cpu, Unit::Celsius),
    m("cpu.ccd*.temp", "Per-CCD temperature", Category::Cpu, Unit::Celsius),
    m("cpu.clock", "CPU clock (average)", Category::Cpu, Unit::MHz),
    m("cpu.core*.clock", "Per-core clock", Category::Cpu, Unit::MHz),
    m("cpu.power", "CPU package power", Category::Cpu, Unit::Watts),
    m("fan.cpu.rpm", "CPU fan (laptop)", Category::Cpu, Unit::Rpm),
    m("fan.gpu.rpm", "GPU fan (laptop)", Category::Gpu, Unit::Rpm),
    m("ram.used", "RAM used", Category::Memory, Unit::Bytes),
    m("ram.avail", "RAM available", Category::Memory, Unit::Bytes),
    m("ram.total", "RAM capacity", Category::Memory, Unit::Bytes),
    m("ram.pct", "RAM usage", Category::Memory, Unit::Percent),
    m("disk.read", "Disk read", Category::Disk, Unit::BytesPerSec),
    m("disk.write", "Disk write", Category::Disk, Unit::BytesPerSec),
    m("disk.active", "Disk active time", Category::Disk, Unit::Percent),
    m("net.down", "Network download", Category::Network, Unit::BytesPerSec),
    m("net.up", "Network upload", Category::Network, Unit::BytesPerSec),
    t("sys.time", "System time", Category::System),
    t("sys.session", "Session duration", Category::System),
    m("sys.session.secs", "Session seconds", Category::System, Unit::Seconds),
    m("battery.pct", "Battery charge", Category::System, Unit::Percent),
    m("battery.drain", "Battery discharge power", Category::System, Unit::Watts),
    m("battery.rate", "Battery charge rate", Category::System, Unit::Watts),
    m("battery.time", "Battery time remaining", Category::System, Unit::Seconds),
    t("battery.left", "Battery time left", Category::System),
    t("battery.state", "Battery state", Category::System),
    t("power.mode", "Windows power mode", Category::System),
];

pub fn catalog_entry(id: &str) -> Option<&'static CatalogEntry> {
    if let Some(e) = CATALOG.iter().find(|e| e.id == id) {
        return Some(e);
    }
    // gpu0.util -> gpu.util ; cpu.core3.util -> cpu.core*.util
    let normalized = normalize_id(id);
    CATALOG.iter().find(|e| e.id == normalized)
}

/// Maps device-specific ids onto their catalog pattern.
pub fn normalize_id(id: &str) -> String {
    let mut out = String::with_capacity(id.len());
    for (i, part) in id.split('.').enumerate() {
        if i > 0 {
            out.push('.');
        }
        let digits_at = part.find(|c: char| c.is_ascii_digit());
        match digits_at {
            Some(pos) if part[pos..].chars().all(|c| c.is_ascii_digit()) && pos > 0 => {
                out.push_str(&part[..pos]);
                if i == 0 {
                    // gpu0 -> gpu
                } else {
                    out.push('*');
                }
            }
            _ => out.push_str(part),
        }
    }
    out
}

pub fn catalog_unit(id: &str) -> Unit {
    catalog_entry(id).map(|e| e.unit).unwrap_or_default()
}

pub fn metric_label(id: &str) -> String {
    match catalog_entry(id) {
        Some(e) => e.label.to_string(),
        None => id.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_is_bounded_and_windowed() {
        let mut h = History::new(4);
        for i in 0..10 {
            h.push(i as f64, i as f32);
        }
        assert_eq!(h.len(), 4);
        let recent: Vec<f32> = h.since(9.0, 1.5).map(|s| s.1).collect();
        assert_eq!(recent, vec![8.0, 9.0]);
    }

    #[test]
    fn missing_metrics_are_none() {
        let t = Telemetry::default();
        assert_eq!(t.value("gpu.temp"), None);
    }

    #[test]
    fn non_finite_values_are_dropped() {
        let mut t = Telemetry::default();
        t.set("x", f64::NAN, Unit::None);
        assert_eq!(t.value("x"), None);
    }

    #[test]
    fn matching_sorts_numerically() {
        let mut t = Telemetry::default();
        for i in [10, 2, 1] {
            t.set(&format!("cpu.core{i}.util"), 1.0, Unit::Percent);
        }
        assert_eq!(t.matching("cpu.core*.util"), vec!["cpu.core1.util", "cpu.core2.util", "cpu.core10.util"]);
    }

    #[test]
    fn normalize_device_ids() {
        assert_eq!(normalize_id("gpu1.temp"), "gpu.temp");
        assert_eq!(normalize_id("cpu.core12.clock"), "cpu.core*.clock");
        assert_eq!(catalog_unit("gpu0.vram.used"), Unit::Bytes);
    }
}
