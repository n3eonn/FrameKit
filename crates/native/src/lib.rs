//! Native Windows layer of FrameKit.
//!
//! Threads:
//! * collector (`collector`) — samples sensors, drains ETW present events, computes frame
//!   statistics and publishes [`Telemetry`]. Never touches UI.
//! * ETW consumer (`etw`) — blocking `ProcessTrace` loop feeding present events.
//! * overlay (`overlay`) — owns the click-through overlay window and its Direct2D /
//!   DirectComposition renderer, tracks the target window and handles the global hotkey.
//!
//! The GPUI editor talks to them only through [`Shared`].

pub mod adl;
pub mod autostart;
pub mod collector;
pub mod diag;
pub mod dwrite;
pub mod elevation;
pub mod emi;
pub mod etw;
pub mod gpu;
pub mod kmt;
pub mod oem;
pub mod overlay;
pub mod pawnio;
pub mod pdh;
pub mod perf;
pub mod power;
pub mod providers;
pub mod system;
pub mod targets;
pub mod util;
pub mod wmi;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use framekit_core::capture::Recording;
use framekit_core::metrics::{Availability, Telemetry};
use framekit_core::model::Document;
use framekit_core::profile::{Hotkey, TargetMatch, VisibilityMode};
use parking_lot::{Mutex, RwLock};

/// What the overlay should show, written by the editor.
#[derive(Clone, Debug)]
pub struct OverlayConfig {
    pub enabled: bool,
    pub document: Arc<Document>,
    /// Bumped whenever `document` changes.
    pub revision: u64,
    pub target: Option<TargetMatch>,
    pub auto_detect: bool,
    pub visibility: VisibilityMode,
    pub hz: u32,
    pub hotkey: Hotkey,
    /// Starts/stops a benchmark recording (`None` = no hotkey).
    pub record_hotkey: Option<Hotkey>,
    /// Overlay size: `framekit_core::profile::OVERLAY_AUTO` (0) follows the game resolution,
    /// otherwise a multiplier of the document pixels.
    pub scale: f32,
}

impl Default for OverlayConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            document: Arc::new(Document::default()),
            revision: 0,
            target: None,
            auto_detect: true,
            visibility: VisibilityMode::TargetFocused,
            hz: 30,
            hotkey: Hotkey { modifiers: 6, vk: 0x79 },
            record_hotkey: Some(Hotkey { modifiers: 6, vk: 0x7A }),
            scale: framekit_core::profile::OVERLAY_AUTO,
        }
    }
}

/// What the overlay thread reports back.
#[derive(Clone, Debug, Default)]
pub struct OverlayStatus {
    pub running: bool,
    pub visible: bool,
    pub hidden_by_hotkey: bool,
    pub target_hwnd: Option<isize>,
    pub target_pid: u32,
    pub target_exe: String,
    pub target_title: String,
    /// Client size of the target in physical pixels.
    pub target_size: (i32, i32),
    pub target_dpi: u32,
    pub error: Option<String>,
    pub hotkey_error: Option<String>,
    pub record_hotkey_error: Option<String>,
    /// Measured overlay cost: mean / max CPU time per rendered frame (ms) and frames/s.
    pub render_ms_avg: f64,
    pub render_ms_max: f64,
    pub render_fps: f64,
}

#[derive(Clone, Debug)]
pub struct CollectorConfig {
    pub interval_ms: u32,
    /// Adapter index for `gpu.*`; `None` = automatic (the discrete GPU).
    pub selected_gpu: Option<usize>,
    pub cpu_temp_sensor: Option<String>,
    pub enable_hwinfo: bool,
    pub enable_lhm: bool,
}

impl Default for CollectorConfig {
    fn default() -> Self {
        Self {
            interval_ms: 500,
            selected_gpu: None,
            cpu_temp_sensor: None,
            enable_hwinfo: true,
            enable_lhm: true,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct CollectorStatus {
    pub frames: Option<Availability>,
    pub elevated: bool,
    pub sample_ms: f64,
    /// Processes that presented frames recently (pid, presents/s), busiest first.
    pub presenting: Vec<(u32, u32)>,
    pub gpus: Vec<String>,
    /// One line per adapter for diagnostics: vendor, dedicated memory, NVML index.
    pub gpu_details: Vec<String>,
    /// Why NVML (NVIDIA sensors) is unavailable, if it is.
    pub nvml_error: Option<String>,
    /// The adapter automatic GPU selection uses.
    pub auto_gpu: usize,
    /// Present events received from the overlay targets this run, by provider:
    /// DXGI, D3D9, DxgKrnl.
    pub present_sources: [u64; 3],
    pub hwinfo: Option<Availability>,
    pub lhm: Option<Availability>,
    /// `Ok(())` when PawnIO CPU sensors run, otherwise why not.
    pub pawnio: Option<Result<(), String>>,
    /// Laptop firmware sensors: `(maker and model, status)`; `None` on desktops and
    /// unsupported laptops.
    pub laptop: Option<(String, Availability)>,
}

pub struct Shared {
    pub telemetry: RwLock<Telemetry>,
    pub overlay: RwLock<OverlayConfig>,
    pub status: RwLock<OverlayStatus>,
    pub collector: RwLock<CollectorConfig>,
    pub collector_status: RwLock<CollectorStatus>,
    pub stop: AtomicBool,
    /// Incremented by the hotkey so the editor can react.
    pub hotkey_presses: AtomicU64,
    /// Incremented by the recording hotkey; the editor starts or stops the recording.
    pub record_presses: AtomicU64,
    /// The benchmark recording in progress, fed by the collector thread.
    pub recording: Mutex<Option<Recording>>,
}

impl Shared {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            telemetry: RwLock::new(Telemetry::default()),
            overlay: RwLock::new(OverlayConfig::default()),
            status: RwLock::new(OverlayStatus::default()),
            collector: RwLock::new(CollectorConfig::default()),
            collector_status: RwLock::new(CollectorStatus::default()),
            stop: AtomicBool::new(false),
            hotkey_presses: AtomicU64::new(0),
            record_presses: AtomicU64::new(0),
            recording: Mutex::new(None),
        })
    }

    pub fn stopping(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}
