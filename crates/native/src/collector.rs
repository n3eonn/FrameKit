//! The sensor thread. Samples hardware at the configured interval, drains ETW present
//! events ten times per second, and publishes everything into `Shared::telemetry`.
//! Values that cannot be measured are absent (displayed as N/A), never invented.

use std::collections::HashMap;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use framekit_core::format::format_duration;
use framekit_core::frames::FrameAnalyzer;
use framekit_core::metrics::{Availability, Category, SensorInfo, Telemetry, Unit, FRAME_HISTORY_CAP};

use crate::etw::{EtwState, FrameCapture, PresentEvent, PresentFilter, PresentSource};
use crate::gpu::GpuCollector;
use crate::perf::SelfPerf;
use crate::providers::{self, HwInfo, Kind, Lhm, Reading};
use crate::system::SystemCollector;
use crate::util::{is_elevated, now};
use crate::Shared;

const FRAME_TICK: Duration = Duration::from_millis(100);

const ELEVATION_HELP: &str = "Frame timing uses Event Tracing for Windows, which needs administrator rights. Restart FrameKit as administrator, or add your account to the \"Performance Log Users\" group and sign in again.";

fn normalize(s: &str) -> String {
    s.to_lowercase()
        .replace("(tm)", "")
        .replace("(r)", "")
        .replace(['®', '™'], "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn pick_for_device<'a>(readings: &'a [Reading], kind: Kind, device: &str, labels: &[&str]) -> Option<&'a Reading> {
    let dev = normalize(device);
    let candidates: Vec<&Reading> = readings.iter().filter(|r| r.kind == kind && normalize(&r.device).contains(&dev)).collect();
    for l in labels {
        let l = l.to_lowercase();
        if let Some(r) = candidates.iter().find(|r| r.label.to_lowercase() == l) {
            return Some(r);
        }
    }
    for l in labels {
        let l = l.to_lowercase();
        if let Some(r) = candidates.iter().find(|r| r.label.to_lowercase().contains(&l)) {
            return Some(r);
        }
    }
    None
}

struct State {
    gpu: GpuCollector,
    system: SystemCollector,
    hwinfo: HwInfo,
    pawn: Option<crate::pawnio::CpuSensors>,
    pawn_status: Result<(), String>,
    pawn_retry: f64,
    lhm: Lhm,
    emi: crate::emi::EnergyMeter,
    power: crate::power::PowerCollector,
    laptop: crate::oem::LaptopSensors,
    etw: Option<FrameCapture>,
    etw_state: EtwState,
    etw_retry: f64,
    filter: PresentFilter,
    analyzer: FrameAnalyzer,
    events: Vec<PresentEvent>,
    counts: HashMap<u32, (u32, u32)>,
    rate_acc: HashMap<u32, (u32, u32)>,
    rate_t: f64,
    /// Target present events by source since the last status write (DXGI, D3D9, DxgKrnl).
    source_acc: [u64; 3],
    presents: Vec<f64>,
    target_pid: u32,
    session_start: f64,
    perf: SelfPerf,
    work: Telemetry,
    readings: Vec<Reading>,
    sensors: Vec<SensorInfo>,
    last_describe: f64,
    last_sample: f64,
}

pub fn spawn(shared: Arc<Shared>) -> JoinHandle<()> {
    std::thread::Builder::new()
        .name("framekit-collector".into())
        .spawn(move || {
            crate::util::lower_thread_priority();
            run(shared)
        })
        .expect("spawn collector")
}

fn start_etw() -> (Option<FrameCapture>, EtwState) {
    match FrameCapture::start() {
        Ok(c) => (Some(c), EtwState::Running),
        Err(e) => {
            crate::util::log(format!("ETW frame capture unavailable: {e:?}"));
            (None, e)
        }
    }
}

fn run(shared: Arc<Shared>) {
    let (etw, etw_state) = start_etw();
    let t0 = now();
    let mut s = State {
        gpu: GpuCollector::new(),
        system: SystemCollector::new(),
        hwinfo: HwInfo::new(),
        pawn: None,
        pawn_status: Err("Starting".into()),
        pawn_retry: f64::NEG_INFINITY,
        lhm: Lhm::new(),
        emi: crate::emi::EnergyMeter::new(),
        power: crate::power::PowerCollector::new(),
        laptop: crate::oem::LaptopSensors::new(),
        etw,
        etw_state,
        etw_retry: t0 + 30.0,
        filter: PresentFilter::default(),
        analyzer: FrameAnalyzer::new(60.0, FRAME_HISTORY_CAP * 4),
        events: Vec::new(),
        counts: HashMap::new(),
        rate_acc: HashMap::new(),
        rate_t: t0,
        source_acc: [0; 3],
        presents: Vec::new(),
        target_pid: 0,
        session_start: t0,
        perf: SelfPerf::new(),
        work: Telemetry::default(),
        readings: Vec::new(),
        sensors: Vec::new(),
        last_describe: f64::NEG_INFINITY,
        last_sample: f64::NEG_INFINITY,
    };
    {
        let mut st = shared.collector_status.write();
        st.elevated = is_elevated();
        st.gpus = s.gpu.adapters.iter().map(|a| a.name.clone()).collect();
        st.auto_gpu = s.gpu.preferred();
        st.gpu_details = s
            .gpu
            .adapters
            .iter()
            .map(|a| {
                format!(
                    "{:?}, {} MB dedicated, NVML {}, WDDM perf data: {}",
                    a.vendor,
                    a.dedicated / (1024 * 1024),
                    a.nvml_index.map_or("no".to_string(), |i| format!("#{i}")),
                    s.gpu.kmt_sample(a.index).fields()
                )
            })
            .collect();
        st.nvml_error = s.gpu.nvml_error().map(str::to_string);
    }
    // One diagnostics block per start, so a log from another PC shows what failed.
    crate::util::log(format!(
        "FrameKit {} start: elevated={} frames={:?} pawnio_driver={} pawnio_modules={}",
        env!("CARGO_PKG_VERSION"),
        is_elevated(),
        s.etw_state,
        crate::pawnio::driver_installed(),
        crate::pawnio::modules_present()
    ));
    for a in &s.gpu.adapters {
        crate::util::log(format!(
            "  gpu{}: {} ({:?}, {} MB dedicated, nvml={:?})",
            a.index,
            a.name,
            a.vendor,
            a.dedicated / (1024 * 1024),
            a.nvml_index
        ));
    }
    if let Some(e) = s.gpu.nvml_error() {
        crate::util::log(format!("  NVML unavailable: {e}"));
    }
    crate::util::log(format!("  automatic GPU: gpu{}", s.gpu.preferred()));
    while !shared.stopping() {
        let tick = now();
        frames_tick(&shared, &mut s, tick);
        let interval_ms = shared.collector.read().interval_ms;
        if tick - s.last_sample >= interval_ms as f64 / 1000.0 - 0.01 {
            let cfg = shared.collector.read().clone();
            s.last_sample = tick;
            let started = now();
            sample(&shared, &mut s, tick, &cfg);
            let ms = (now() - started) * 1000.0;
            shared.collector_status.write().sample_ms = ms;
        }
        let spent = now() - tick;
        let wait = FRAME_TICK.as_secs_f64() - spent;
        if wait > 0.0 {
            std::thread::sleep(Duration::from_secs_f64(wait));
        }
    }
    if let Some(mut e) = s.etw.take() {
        e.stop();
    }
}

fn frames_tick(shared: &Shared, s: &mut State, t: f64) {
    if s.etw.is_none() && matches!(s.etw_state, EtwState::Failed(_)) && t > s.etw_retry {
        let (e, st) = start_etw();
        s.etw = e;
        s.etw_state = st;
        s.etw_retry = t + 30.0;
    }
    let pid = shared.status.read().target_pid;
    if pid != s.target_pid {
        s.target_pid = pid;
        s.filter.reset();
        s.analyzer.reset();
        s.session_start = t;
        let mut tel = shared.telemetry.write();
        if let Some(h) = tel.history.get_mut("frametime") {
            h.clear();
        }
    }
    let Some(etw) = s.etw.as_ref() else { return };
    etw.set_target(pid);
    etw.drain(&mut s.events, &mut s.counts);
    for e in &s.events {
        s.source_acc[match e.source {
            PresentSource::Dxgi => 0,
            PresentSource::D3d9 => 1,
            PresentSource::Kernel => 2,
        }] += 1;
    }
    for (p, (rt, k)) in s.counts.drain() {
        let acc = s.rate_acc.entry(p).or_insert((0, 0));
        acc.0 += rt;
        acc.1 += k;
    }
    if t - s.rate_t >= 1.0 {
        let dt = t - s.rate_t;
        let mut v: Vec<(u32, u32)> = s
            .rate_acc
            .drain()
            // A DXGI game also produces kernel events; take the larger count, not the sum.
            .map(|(p, (rt, k))| (p, (rt.max(k) as f64 / dt).round() as u32))
            .filter(|(_, r)| *r >= 5)
            .collect();
        v.sort_by_key(|p| std::cmp::Reverse(p.1));
        v.truncate(16);
        {
            let mut st = shared.collector_status.write();
            st.presenting = v;
            for (total, n) in st.present_sources.iter_mut().zip(s.source_acc) {
                *total += n;
            }
        }
        s.source_acc = [0; 3];
        s.rate_t = t;
    }
    s.events.sort_by(|a, b| a.t.total_cmp(&b.t));
    if s.filter.filter(&s.events, &mut s.presents) {
        s.analyzer.reset();
    }
    let mut frametimes: Vec<(f64, f32)> = Vec::with_capacity(s.presents.len());
    for &pt in &s.presents {
        if let Some(ft) = s.analyzer.present(pt) {
            frametimes.push((pt, ft));
        }
    }
    let st = s.analyzer.stats(t);
    // Nothing presenting and nothing published: no telemetry write (it blocks the overlay's readers).
    if frametimes.is_empty() && st.fps.is_none() && !shared.telemetry.read().values.contains_key("fps") {
        return;
    }
    if !frametimes.is_empty() {
        if let Some(rec) = shared.recording.lock().as_mut() {
            for &(pt, ft) in &frametimes {
                rec.frame(pt, ft);
            }
        }
    }
    let mut tel = shared.telemetry.write();
    // Only signal a change (which makes the overlay redraw) when something did change.
    let before = tel.values.get("fps").copied();
    let changed = !frametimes.is_empty() || before != st.fps;
    for (pt, ft) in frametimes {
        tel.push_frame(pt, ft);
    }
    let set = |tel: &mut Telemetry, id: &str, v: Option<f64>, u: Unit| match v {
        Some(v) => tel.set(id, v, u),
        None => tel.remove(id),
    };
    set(&mut tel, "fps", st.fps, Unit::Fps);
    set(&mut tel, "fps.avg", st.avg_fps.filter(|_| st.fps.is_some()), Unit::Fps);
    set(&mut tel, "fps.low1", st.low1.filter(|_| st.fps.is_some()), Unit::Fps);
    set(&mut tel, "fps.low01", st.low01.filter(|_| st.fps.is_some()), Unit::Fps);
    set(&mut tel, "frametime", st.frametime, Unit::Ms);
    set(&mut tel, "frametime.avg", st.avg_frametime.filter(|_| st.fps.is_some()), Unit::Ms);
    set(&mut tel, "frame.pacing", st.pacing, Unit::Ms);
    if changed {
        tel.now = t;
        tel.seq += 1;
    }
}

fn frame_sensors(s: &State, out: &mut Vec<SensorInfo>) {
    let avail = match &s.etw_state {
        EtwState::Running => {
            if s.target_pid == 0 {
                Availability::Waiting("Select a target window or game.".into())
            } else {
                Availability::Available
            }
        }
        EtwState::NeedsElevation => Availability::NeedsElevation(ELEVATION_HELP.into()),
        EtwState::Failed(e) => Availability::Unsupported(format!("ETW session failed: {e}")),
    };
    for (id, label, unit) in [
        ("fps", "FPS", Unit::Fps),
        ("fps.avg", "Average FPS (since target acquired)", Unit::Fps),
        ("fps.low1", "1% low FPS (60 s window)", Unit::Fps),
        ("fps.low01", "0.1% low FPS (60 s window)", Unit::Fps),
        ("frametime", "Frametime", Unit::Ms),
        ("frametime.avg", "Average frametime", Unit::Ms),
        ("frame.pacing", "Frame pacing (mean frametime change)", Unit::Ms),
    ] {
        out.push(SensorInfo::new(id, label, Category::Frames, "ETW (DXGI/D3D9/DxgKrnl)", unit).availability(avail.clone()));
    }
}

fn sample(shared: &Shared, s: &mut State, t: f64, cfg: &crate::CollectorConfig) {
    s.gpu.target_pid = shared.status.read().target_pid;
    s.gpu.sample(&mut s.work);
    s.system.sample(&mut s.work, t);
    s.power.sample(&mut s.work);
    s.readings.clear();
    // Built-in CPU temperature/power via PawnIO (retried, e.g. after the driver was installed).
    if s.pawn.is_none() && t >= s.pawn_retry {
        s.pawn_retry = t + 15.0;
        let name = s.work.texts.get("cpu.name").cloned().unwrap_or_default();
        let before = s.pawn_status.clone();
        match crate::pawnio::CpuSensors::new(&name) {
            Ok(p) => {
                s.pawn = Some(p);
                s.pawn_status = Ok(());
            }
            Err(e) => s.pawn_status = Err(e),
        }
        if s.pawn_status != before {
            crate::util::log(format!("PawnIO CPU sensors ({name}): {:?}", s.pawn_status));
        }
    }
    if let Some(p) = s.pawn.as_mut() {
        if let Err(e) = p.poll(t, &mut s.readings) {
            crate::util::log(format!("PawnIO read failed: {e}"));
            s.pawn = None;
            s.pawn_status = Err(e);
        }
    }
    if cfg.enable_hwinfo {
        s.hwinfo.poll(&mut s.readings);
    }
    if cfg.enable_lhm {
        s.lhm.poll(t, &mut s.readings);
    }
    // Windows energy meter: CPU power without a driver. Pushed last, so PawnIO and the
    // external providers win the label match in `providers::pick`.
    let cpu_dev = s.work.texts.get("cpu.name").cloned().unwrap_or_else(|| "CPU".into());
    s.emi.poll(&cpu_dev, &mut s.readings);
    // Laptop firmware sensors (CPU/GPU temperature, fans) on supported gaming laptops.
    s.laptop.poll(t, &cpu_dev, &mut s.readings);
    for (metric, id) in [("fan.cpu.rpm", "hw.laptop.fan_cpu"), ("fan.gpu.rpm", "hw.laptop.fan_gpu")] {
        match s.readings.iter().find(|r| r.id == id) {
            Some(r) => {
                let v = r.value;
                s.work.set(metric, v, Unit::Rpm);
            }
            None => s.work.remove(metric),
        }
    }
    // Provider readings are addressable directly...
    s.work.values.retain(|k, _| !k.starts_with("hw."));
    for r in &s.readings {
        s.work.set(&r.id, r.value, r.unit);
    }
    // ...and fill standard metrics Windows cannot provide.
    let mut provided: Vec<(String, &'static str)> = Vec::new();
    let cpu_temp = match &cfg.cpu_temp_sensor {
        Some(id) => s.readings.iter().find(|r| &r.id == id),
        None => providers::pick(&s.readings, Kind::Temp, providers::CPU_DEV, providers::CPU_TEMP),
    };
    match cpu_temp {
        Some(r) => {
            s.work.set("cpu.temp", r.value, Unit::Celsius);
            provided.push(("cpu.temp".into(), r.source));
        }
        None => s.work.remove("cpu.temp"),
    }
    match providers::pick(&s.readings, Kind::Power, providers::CPU_DEV, providers::CPU_POWER) {
        Some(r) => {
            s.work.set("cpu.power", r.value, Unit::Watts);
            provided.push(("cpu.power".into(), r.source));
        }
        None => s.work.remove("cpu.power"),
    }
    let core_temps: Vec<f64> = s
        .readings
        .iter()
        .filter(|r| r.kind == Kind::Temp && providers::CPU_DEV.iter().any(|d| r.device.to_lowercase().contains(d)))
        .filter(|r| {
            let l = r.label.to_lowercase();
            (l.starts_with("core ") || l.starts_with("cpu core #")) && !l.contains("max") && !l.contains("average") && !l.contains("tctl")
        })
        .map(|r| r.value)
        .collect();
    s.work.values.retain(|k, _| !(k.starts_with("cpu.core") && k.ends_with(".temp")));
    s.work.values.retain(|k, _| !(k.starts_with("cpu.ccd") && k.ends_with(".temp")));
    let ccds: Vec<(String, f64)> = s
        .readings
        .iter()
        .filter_map(|r| {
            r.id.strip_prefix("hw.pawnio.ccd")
                .and_then(|n| n.parse::<u32>().ok())
                .map(|n| (format!("cpu.ccd{}.temp", n.saturating_sub(1)), r.value))
        })
        .collect();
    for (id, v) in ccds {
        s.work.set(&id, v, Unit::Celsius);
    }
    for (i, v) in core_temps.iter().enumerate() {
        s.work.set(&format!("cpu.core{i}.temp"), *v, Unit::Celsius);
    }
    for a in &s.gpu.adapters {
        let p = format!("gpu{}", a.index);
        let nv = a.nvml_index.is_some();
        let mut fill = |metric: &str, kind: Kind, labels: &[&str], unit: Unit, only_without_nvml: bool| {
            if only_without_nvml && nv {
                return;
            }
            let id = format!("{p}.{metric}");
            // Without a provider reading, keep what `GpuCollector::sample` set this tick
            // (NVML, kernel perf data or AMD ADL), which also clears what it lacks.
            if let Some(r) = pick_for_device(&s.readings, kind, &a.name, labels) {
                s.work.set(&id, r.value, unit);
                provided.push((id, r.source));
            }
        };
        fill(
            "hotspot",
            Kind::Temp,
            &["GPU Hot Spot Temperature", "GPU Hot Spot", "GPU Hotspot", "Hot Spot", "Junction"],
            Unit::Celsius,
            false,
        );
        fill("temp", Kind::Temp, &["GPU Temperature", "GPU Core", "GPU Edge", "GPU"], Unit::Celsius, true);
        fill("clock", Kind::Clock, &["GPU Clock", "GPU Core"], Unit::MHz, true);
        fill("memclock", Kind::Clock, &["GPU Memory Clock", "GPU Memory"], Unit::MHz, true);
        fill(
            "power",
            Kind::Power,
            &["Total Board Power", "GPU Power", "GPU Package Power", "Total Graphics Power", "GPU ASIC Power"],
            Unit::Watts,
            true,
        );
        fill("fan.rpm", Kind::Fan, &["GPU Fan", "Fan"], Unit::Rpm, true);
    }
    // `gpu.*` aliases the selected adapter.
    s.work.values.retain(|k, _| !k.starts_with("gpu."));
    s.work.texts.retain(|k, _| !k.starts_with("gpu."));
    // An explicit choice wins; otherwise the GPU the game renders on, then the likely one.
    let sel = cfg
        .selected_gpu
        .filter(|i| *i < s.gpu.adapters.len())
        .or(s.gpu.game_adapter)
        .unwrap_or_else(|| s.gpu.preferred());
    let pre = format!("gpu{sel}.");
    let aliased: Vec<(String, f64)> = s
        .work
        .values
        .iter()
        .filter_map(|(k, v)| k.strip_prefix(&pre).map(|rest| (format!("gpu.{rest}"), *v)))
        .collect();
    for (k, v) in aliased {
        let u = s.work.units.get(&format!("{pre}{}", &k[4..])).copied().unwrap_or_default();
        s.work.set(&k, v, u);
    }
    for key in ["name", "state"] {
        if let Some(n) = s.work.texts.get(&format!("{pre}{key}")).cloned() {
            s.work.set_text(&format!("gpu.{key}"), &n);
        }
    }
    // Session, own overhead.
    let session = t - s.session_start;
    s.work.set("sys.session.secs", session, Unit::Seconds);
    s.work.set_text("sys.session", &format_duration(session));
    let (cpu_machine, cpu_core, mem) = s.perf.sample(t);
    if let Some(c) = cpu_machine {
        s.work.set("framekit.cpu", c, Unit::Percent);
    }
    if let Some(c) = cpu_core {
        s.work.set("framekit.cpu.core", c, Unit::Percent);
    }
    if let Some(m) = mem {
        s.work.set("framekit.mem", m as f64, Unit::Bytes);
    }

    // Sensor catalog (rebuilt every few seconds; cheap but not free).
    let rebuild = t - s.last_describe > 5.0 || s.sensors.is_empty();
    if rebuild {
        s.last_describe = t;
        let mut sensors = std::mem::take(&mut s.sensors);
        sensors.clear();
        frame_sensors(s, &mut sensors);
        s.gpu.describe(&mut sensors);
        s.system.describe(&mut sensors);
        s.power.describe(&mut sensors);
        if s.laptop.applies() {
            let src = format!("{} firmware", s.laptop.maker.name());
            for (id, label, cat) in [("fan.cpu.rpm", "CPU fan", Category::Cpu), ("fan.gpu.rpm", "GPU fan", Category::Gpu)] {
                sensors.push(SensorInfo::new(id, label, cat, &src, Unit::Rpm).availability(s.laptop.status.clone()));
            }
        }
        for r in &s.readings {
            sensors.push(providers::sensor_info(r));
        }
        s.sensors = sensors;
        if let Err(e) = &s.pawn_status {
            let a = if e.contains("administrator") {
                Availability::NeedsElevation(format!("{e}. Restart FrameKit as administrator."))
            } else {
                Availability::NeedsProvider(format!(
                    "{e}. Settings → Sensors → Set up CPU sensors installs the signed PawnIO driver (or run HWiNFO / LibreHardwareMonitor)."
                ))
            };
            for si in s.sensors.iter_mut().filter(|x| x.id == "cpu.temp" || x.id == "cpu.power") {
                si.availability = a.clone();
            }
        }
        s.sensors.push(SensorInfo::new(
            "framekit.cpu",
            "FrameKit CPU usage (of all cores)",
            Category::System,
            "GetProcessTimes",
            Unit::Percent,
        ));
        s.sensors.push(SensorInfo::new(
            "framekit.cpu.core",
            "FrameKit CPU usage (of one core)",
            Category::System,
            "GetProcessTimes",
            Unit::Percent,
        ));
        s.sensors.push(SensorInfo::new(
            "framekit.mem",
            "FrameKit working set",
            Category::System,
            "GetProcessMemoryInfo",
            Unit::Bytes,
        ));
    }
    for (id, src) in &provided {
        if let Some(si) = s.sensors.iter_mut().find(|x| &x.id == id) {
            si.availability = Availability::Available;
            si.source = (*src).to_string();
        }
    }
    {
        let mut st = shared.collector_status.write();
        st.frames = Some(match &s.etw_state {
            EtwState::Running => Availability::Available,
            EtwState::NeedsElevation => Availability::NeedsElevation(ELEVATION_HELP.into()),
            EtwState::Failed(e) => Availability::Unsupported(e.clone()),
        });
        st.hwinfo = cfg.enable_hwinfo.then(|| s.hwinfo.status.clone());
        st.lhm = cfg.enable_lhm.then(|| s.lhm.status.clone());
        st.pawnio = Some(s.pawn_status.clone());
        st.laptop = s
            .laptop
            .applies()
            .then(|| (format!("{} {}", s.laptop.maker.name(), s.laptop.product), s.laptop.status.clone()));
    }

    // Publish. Frame metrics are owned by `frames_tick`; keep them.
    let mut tel = shared.telemetry.write();
    let keep: Vec<(String, f64)> = ["fps", "fps.avg", "fps.low1", "fps.low01", "frametime", "frametime.avg", "frame.pacing"]
        .iter()
        .filter_map(|k| tel.values.get(*k).map(|v| (k.to_string(), *v)))
        .collect();
    tel.values.clone_from(&s.work.values);
    for (k, v) in keep {
        tel.values.insert(k, v);
    }
    for (k, u) in &s.work.units {
        if !tel.units.contains_key(k) {
            tel.units.insert(k.clone(), *u);
        }
    }
    tel.texts.clone_from(&s.work.texts);
    if rebuild {
        tel.sensors.clone_from(&s.sensors);
    } else {
        for (id, src) in &provided {
            if let Some(si) = tel.sensors.iter_mut().find(|x| &x.id == id) {
                si.availability = Availability::Available;
                si.source = (*src).to_string();
            }
        }
    }
    tel.now = t;
    tel.simulated = false;
    tel.record_history();
    if let Some(rec) = shared.recording.lock().as_mut() {
        rec.sample(t, &*tel);
    }
    tel.seq += 1;
    drop(tel);
}
