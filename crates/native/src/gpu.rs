//! GPU sensors.
//!
//! * Adapters come from DXGI (name, vendor, LUID, dedicated VRAM capacity).
//! * NVIDIA: NVML (`nvml.dll`, shipped with the driver) for utilization, temperature,
//!   clocks, VRAM, power and fan.
//! * All vendors: the WDDM performance counters `GPU Engine` and `GPU Adapter Memory`
//!   give utilization (computed like Task Manager) and dedicated VRAM usage.
//! * All vendors with WDDM 2.4+ drivers: temperature, fan RPM, power share and core/memory
//!   clocks from the kernel adapter perf data (see `kmt`). NVML wins where both exist.
//! * HWiNFO / LibreHardwareMonitor readings override these (watts, hotspot); see `providers`.

use std::collections::HashMap;

use framekit_core::metrics::{Availability, Category, SensorInfo, Telemetry, Unit};
use nvml_wrapper::enum_wrappers::device::{Clock, TemperatureSensor};
use nvml_wrapper::Nvml;
use windows::Win32::Foundation::LUID;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE};

use crate::kmt::{KmtAdapter, KmtSample};
use crate::pdh::{Counter, Query};
use crate::util::from_wide;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vendor {
    Nvidia,
    Amd,
    Intel,
    Other,
}

impl Vendor {
    fn from_id(id: u32) -> Self {
        match id {
            0x10DE => Vendor::Nvidia,
            0x1002 | 0x1022 => Vendor::Amd,
            0x8086 => Vendor::Intel,
            _ => Vendor::Other,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Adapter {
    pub index: usize,
    pub name: String,
    pub vendor: Vendor,
    /// `0xHHHHHHHH_0xLLLLLLLL`, as used in WDDM counter instance names.
    pub luid: String,
    pub dedicated: u64,
    pub nvml_index: Option<u32>,
    pub luid_raw: LUID,
    /// PnP device instance (for the device power state), from the kernel.
    pub pnp: Option<String>,
    /// Powers off when idle (hybrid-laptop dGPU): never polled through the driver while off.
    pub sleeps: bool,
    /// A paravirtualized GPU (Hyper-V GPU-P, WSL-style guests): vendor libraries do not work.
    pub paravirtual: bool,
    /// An integrated GPU (shares the CPU package; its "chip power" includes the CPU).
    pub integrated: bool,
}

pub fn enumerate_adapters() -> Vec<Adapter> {
    let mut out = Vec::new();
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return out;
    };
    let mut i = 0;
    while let Ok(a) = unsafe { factory.EnumAdapters1(i) } {
        i += 1;
        let Ok(d) = (unsafe { a.GetDesc1() }) else { continue };
        if d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 || d.VendorId == 0x1414 {
            continue; // software / Microsoft Basic Render Driver
        }
        let luid = format!("0x{:08X}_0x{:08X}", d.AdapterLuid.HighPart as u32, d.AdapterLuid.LowPart);
        if out.iter().any(|x: &Adapter| x.luid == luid) {
            continue;
        }
        out.push(Adapter {
            index: out.len(),
            name: from_wide(&d.Description).trim().to_string(),
            vendor: Vendor::from_id(d.VendorId),
            luid,
            dedicated: d.DedicatedVideoMemory as u64,
            nvml_index: None,
            luid_raw: d.AdapterLuid,
            pnp: None,
            sleeps: false,
            paravirtual: false,
            integrated: false,
        });
    }
    out
}

/// See [`GpuCollector::preferred`]: NVML-capable first, then non-Intel, then most VRAM.
fn preferred_adapter(adapters: &[Adapter]) -> usize {
    adapters
        .iter()
        .max_by_key(|a| (a.nvml_index.is_some(), a.vendor != Vendor::Intel, a.dedicated, std::cmp::Reverse(a.index)))
        .map(|a| a.index)
        .unwrap_or(0)
}

/// Loads NVML by absolute path: System32 (DCH drivers), then the NVSMI folder of older
/// "standard" and OEM laptop drivers, which is not on PATH. The bare-name search comes
/// last; an absolute path avoids picking up a stray `nvml.dll` from the working directory.
fn init_nvml() -> Result<Nvml, String> {
    let sys = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let pf = std::env::var_os("ProgramW6432")
        .or_else(|| std::env::var_os("ProgramFiles"))
        .unwrap_or_else(|| "C:\\Program Files".into());
    let candidates = [
        std::path::Path::new(&sys).join("System32\\nvml.dll"),
        std::path::Path::new(&pf).join("NVIDIA Corporation\\NVSMI\\nvml.dll"),
    ];
    let mut first = None;
    for path in candidates.iter().filter(|p| p.is_file()) {
        match Nvml::builder().lib_path(path.as_os_str()).init() {
            Ok(n) => return Ok(n),
            Err(e) => {
                first.get_or_insert_with(|| format!("{}: {e}", path.display()));
            }
        }
    }
    match Nvml::init() {
        Ok(n) => Ok(n),
        Err(e) => Err(first.unwrap_or_else(|| e.to_string())),
    }
}

/// Whether a GPU in device power state `state` (1 = D0) counts as powered off.
pub fn is_off(state: Option<u32>) -> bool {
    state.is_some_and(|s| s > 1)
}

/// The adapter (by LUID) a process renders on: the one with the most engine utilization
/// over that process's `GPU Engine` instances, if any is above 0.5 %.
pub fn busiest_luid_for_pid(instances: &[(String, f64)], pid: u32) -> Option<&str> {
    if pid == 0 {
        return None;
    }
    let prefix = format!("pid_{pid}_");
    let mut sums: Vec<(&str, f64)> = Vec::new();
    for (inst, v) in instances.iter().filter(|(i, _)| i.starts_with(&prefix)) {
        let Some(l) = luid_of(inst) else { continue };
        match sums.iter_mut().find(|(x, _)| *x == l) {
            Some(e) => e.1 += v,
            None => sums.push((l, *v)),
        }
    }
    sums.into_iter().filter(|(_, v)| *v > 0.5).max_by(|a, b| a.1.total_cmp(&b.1)).map(|(l, _)| l)
}

/// One NVML reading. A reading the GPU answers with NotSupported (fan on laptops, power on
/// some mobile parts) is remembered and not asked again.
fn nv<T>(
    unsupported: &mut std::collections::HashSet<(usize, &'static str)>,
    adapter: usize,
    field: &'static str,
    f: impl FnOnce() -> Result<T, nvml_wrapper::error::NvmlError>,
) -> Option<T> {
    if unsupported.contains(&(adapter, field)) {
        return None;
    }
    match f() {
        Ok(v) => Some(v),
        Err(nvml_wrapper::error::NvmlError::NotSupported | nvml_wrapper::error::NvmlError::FailedToLoadSymbol(_)) => {
            unsupported.insert((adapter, field));
            None
        }
        Err(_) => None,
    }
}

fn luid_of(instance: &str) -> Option<&str> {
    // pid_1234_luid_0x00000000_0x0000D1C2_phys_0_eng_3_engtype_3D
    let s = instance.find("luid_")? + 5;
    instance.get(s..s + 21)
}

fn engine_of(instance: &str) -> Option<&str> {
    let s = instance.find("_eng_")? + 5;
    let rest = &instance[s..];
    let e = rest.find('_').unwrap_or(rest.len());
    Some(&rest[..e])
}

pub struct GpuCollector {
    pub adapters: Vec<Adapter>,
    nvml: Option<Nvml>,
    nvml_error: Option<String>,
    query: Option<Query>,
    engine: Option<Counter>,
    dedicated: Option<Counter>,
    scratch: Vec<(String, f64)>,
    per_engine: HashMap<(String, String), f64>,
    /// Kernel adapter handles, one per adapter (`None` where it could not be opened).
    kmt: Vec<Option<KmtAdapter>>,
    /// AMD ADL (power-management log) and each adapter's ADL index.
    adl: Option<crate::adl::Adl>,
    /// ADL index and whether ADL calls it an integrated ASIC.
    adl_index: Vec<Option<(i32, Option<bool>)>>,
    /// The last ADL reading per adapter (for the sensor catalog).
    adl_last: Vec<crate::adl::AdlSample>,
    /// NVML not loaded yet because the NVIDIA GPU was powered off (loading it would wake it).
    nvml_deferred: bool,
    /// NVML readings that returned NotSupported, per adapter; not asked again.
    unsupported: std::collections::HashSet<(usize, &'static str)>,
    /// Device power state per adapter this tick (1 = D0); `None` = unknown.
    pub power_state: Vec<Option<u32>>,
    /// The process whose GPU `game_adapter` tracks (the overlay target).
    pub target_pid: u32,
    /// The adapter the target renders on, from per-process engine counters.
    pub game_adapter: Option<usize>,
}

/// Matches NVML devices to DXGI adapters by name, or by memory size when there is one.
fn attach_nvml(n: &Nvml, adapters: &mut [Adapter]) {
    let count = n.device_count().unwrap_or(0);
    let mut used = Vec::new();
    for a in adapters.iter_mut().filter(|a| a.vendor == Vendor::Nvidia && !a.paravirtual) {
        for i in 0..count {
            if used.contains(&i) {
                continue;
            }
            let Ok(d) = n.device_by_index(i) else { continue };
            let name = d.name().unwrap_or_default();
            let total = d.memory_info().map(|m| m.total).unwrap_or(0);
            let same_name = !name.is_empty() && (a.name.contains(&name) || name.contains(&a.name));
            let same_mem = total > 0 && a.dedicated > 0 && total.abs_diff(a.dedicated) < 512 * 1024 * 1024;
            if same_name || (count == 1 && same_mem) {
                a.nvml_index = Some(i);
                used.push(i);
                break;
            }
        }
    }
}

impl GpuCollector {
    pub fn new() -> Self {
        let mut adapters = enumerate_adapters();
        let kmt: Vec<Option<KmtAdapter>> = adapters.iter().map(|a| KmtAdapter::open(a.luid_raw)).collect();
        for (a, k) in adapters.iter_mut().zip(&kmt) {
            let Some(k) = k else { continue };
            if a.dedicated == 0 {
                if let Some(b) = k.dedicated_bytes() {
                    a.dedicated = b;
                }
            }
            let flags = k.adapter_type();
            a.sleeps = crate::kmt::sleeps_when_idle(flags);
            a.paravirtual = flags & crate::kmt::adapter_flags::PARAVIRTUALIZED != 0;
            a.integrated = flags & crate::kmt::adapter_flags::HYBRID_INTEGRATED != 0 || a.dedicated < 1 << 30;
            a.pnp = k.pnp_instance();
        }
        let power_state: Vec<Option<u32>> = adapters.iter().map(|a| a.pnp.as_deref().and_then(crate::kmt::device_power_state)).collect();
        // Loading NVML opens every NVIDIA GPU; on a hybrid laptop with the dGPU powered off
        // that would wake it. Wait until it is on (see `sample`).
        let nvidia_asleep = adapters
            .iter()
            .zip(&power_state)
            .any(|(a, s)| a.vendor == Vendor::Nvidia && a.sleeps && is_off(*s));
        let has_nvidia = adapters.iter().any(|a| a.vendor == Vendor::Nvidia && !a.paravirtual);
        let (nvml, nvml_error, nvml_deferred) = if !has_nvidia {
            (None, Some("No NVIDIA GPU".to_string()), false)
        } else if nvidia_asleep {
            (None, Some("Waiting for the NVIDIA GPU to power on".to_string()), true)
        } else {
            match init_nvml() {
                Ok(n) => (Some(n), None, false),
                Err(e) => (None, Some(e), false),
            }
        };
        if let Some(n) = &nvml {
            attach_nvml(n, &mut adapters);
        }
        let has_amd = adapters.iter().any(|a| a.vendor == Vendor::Amd && !a.paravirtual);
        let adl = if has_amd {
            match crate::adl::Adl::load() {
                Ok(a) => Some(a),
                Err(e) => {
                    crate::util::log(format!("AMD ADL unavailable: {e}"));
                    None
                }
            }
        } else {
            None
        };
        let adl_index: Vec<Option<(i32, Option<bool>)>> = adapters
            .iter()
            .map(|a| {
                let adl = adl.as_ref()?;
                (a.vendor == Vendor::Amd).then_some(())?;
                adl.find(a.pnp.as_deref()?).map(|x| (x.index, x.integrated))
            })
            .collect();
        let n_adapters = adapters.len();
        let mut query = Query::new();
        let (engine, dedicated) = match query.as_mut() {
            Some(q) => (
                q.add("\\GPU Engine(*)\\Utilization Percentage"),
                q.add("\\GPU Adapter Memory(*)\\Dedicated Usage"),
            ),
            None => (None, None),
        };
        if let Some(q) = query.as_mut() {
            q.collect();
        }
        Self {
            adapters,
            nvml,
            nvml_error,
            query,
            engine,
            dedicated,
            scratch: Vec::new(),
            per_engine: HashMap::new(),
            kmt,
            nvml_deferred,
            adl,
            adl_index,
            adl_last: vec![Default::default(); n_adapters],
            unsupported: Default::default(),
            power_state,
            target_pid: 0,
            game_adapter: None,
        }
    }

    /// The adapter `gpu.*` follows when the user has not chosen one: the GPU games render
    /// on. On laptops (NVIDIA Optimus, AMD hybrid) DXGI lists the integrated GPU first
    /// because it drives the display, so adapter 0 is usually the wrong choice.
    pub fn preferred(&self) -> usize {
        preferred_adapter(&self.adapters)
    }

    /// Kernel (D3DKMT) perf data of adapter `index`; empty when unavailable.
    pub fn kmt_sample(&self, index: usize) -> KmtSample {
        self.kmt.get(index).and_then(|k| k.as_ref()).map(KmtAdapter::sample).unwrap_or_default()
    }

    pub fn nvml_error(&self) -> Option<&str> {
        self.nvml_error.as_deref()
    }

    pub fn describe(&self, out: &mut Vec<SensorInfo>) {
        for a in &self.adapters {
            let p = format!("gpu{}", a.index);
            let dev = a.name.clone();
            let nv = a.nvml_index.is_some();
            // Sampled now (the catalog is rebuilt every few seconds), so a GPU that woke up
            // since start is described correctly.
            let off = a.sleeps && is_off(self.power_state[a.index]);
            let seen = if off { KmtSample::default() } else { self.kmt_sample(a.index) };
            // `kmt`: whether the kernel perf data reported this reading for the adapter.
            let nv_or = |id: &str, label: &str, unit: Unit, other: Availability, kmt: bool| {
                let source = if nv {
                    "NVML"
                } else if kmt {
                    "D3DKMT (WDDM)"
                } else {
                    "—"
                };
                let s = SensorInfo::new(format!("{p}.{id}"), label, Category::Gpu, source, unit).device(dev.clone());
                if nv || kmt {
                    s
                } else {
                    s.availability(other)
                }
            };
            let provider = || {
                Availability::NeedsProvider("This GPU's driver does not report it to Windows. Run HWiNFO (shared memory enabled) or LibreHardwareMonitor and pick the sensor in the sensor browser.".into())
            };
            out.push(
                SensorInfo::new(format!("{p}.name"), "GPU model", Category::Gpu, "DXGI", Unit::None)
                    .device(dev.clone())
                    .text(),
            );
            out.push(
                SensorInfo::new(
                    format!("{p}.state"),
                    "Power state (on / off)",
                    Category::Gpu,
                    "PnP device power data",
                    Unit::None,
                )
                .device(dev.clone())
                .text(),
            );
            out.push(
                SensorInfo::new(
                    format!("{p}.util"),
                    "Utilization",
                    Category::Gpu,
                    if nv { "NVML" } else { "PDH (GPU Engine)" },
                    Unit::Percent,
                )
                .device(dev.clone())
                .availability(if nv || self.engine.is_some() {
                    Availability::Available
                } else {
                    Availability::Unsupported("GPU Engine performance counters unavailable".into())
                }),
            );
            out.push(nv_or("temp", "Temperature", Unit::Celsius, provider(), seen.temp_c.is_some()));
            out.push(
                SensorInfo::new(format!("{p}.hotspot"), "Hotspot temperature", Category::Gpu, "—", Unit::Celsius)
                    .device(dev.clone())
                    .availability(Availability::NeedsProvider(
                        "NVML/WDDM do not expose hotspot temperature. Available through HWiNFO or LibreHardwareMonitor.".into(),
                    )),
            );
            out.push(nv_or("clock", "Core clock", Unit::MHz, provider(), seen.core_clock_mhz.is_some()));
            out.push(nv_or("memclock", "Memory clock", Unit::MHz, provider(), seen.mem_clock_mhz.is_some()));
            out.push(
                SensorInfo::new(
                    format!("{p}.vram.used"),
                    "VRAM used",
                    Category::Gpu,
                    if nv { "NVML" } else { "PDH (GPU Adapter Memory)" },
                    Unit::Bytes,
                )
                .device(dev.clone()),
            );
            out.push(
                SensorInfo::new(
                    format!("{p}.vram.total"),
                    "VRAM capacity",
                    Category::Gpu,
                    if nv { "NVML" } else { "DXGI" },
                    Unit::Bytes,
                )
                .device(dev.clone()),
            );
            out.push(SensorInfo::new(format!("{p}.vram.pct"), "VRAM usage", Category::Gpu, "derived", Unit::Percent).device(dev.clone()));
            out.push(nv_or("power", "Power", Unit::Watts, provider(), false));
            out.push(nv_or("power.pct", "Power (% of limit)", Unit::Percent, provider(), seen.power_pct.is_some()));
            out.push(nv_or("fan", "Fan speed", Unit::Percent, provider(), false));
            out.push(nv_or("fan.rpm", "Fan RPM", Unit::Rpm, provider(), seen.fan_rpm.is_some()));
            out.push(
                SensorInfo::new(format!("{p}.memtemp"), "Memory temperature", Category::Gpu, "—", Unit::Celsius)
                    .device(dev.clone())
                    .availability(provider()),
            );
            // Readings AMD's ADL reports for this adapter.
            let adl = self.adl_last.get(a.index).copied().unwrap_or_default();
            for (id, has) in [
                ("temp", adl.temp_c.is_some()),
                ("hotspot", adl.hotspot_c.is_some()),
                ("memtemp", adl.mem_temp_c.is_some()),
                ("clock", adl.core_clock_mhz.is_some()),
                ("memclock", adl.mem_clock_mhz.is_some()),
                ("power", adl.power_w.is_some()),
                ("fan.rpm", adl.fan_rpm.is_some()),
                ("fan", adl.fan_pct.is_some()),
            ] {
                if !has {
                    continue;
                }
                let full = format!("{p}.{id}");
                if let Some(si) = out.iter_mut().find(|s| s.id == full) {
                    si.availability = Availability::Available;
                    si.source = "AMD ADL".into();
                }
            }
        }
        if self.adapters.iter().any(|a| a.vendor == Vendor::Nvidia && a.nvml_index.is_none()) {
            if let Some(e) = &self.nvml_error {
                crate::util::log(format!("NVML unavailable: {e}"));
            }
        }
    }

    pub fn sample(&mut self, tel: &mut Telemetry) {
        // Device power state first: it is read from the PnP cache and never wakes a GPU.
        for (i, a) in self.adapters.iter().enumerate() {
            self.power_state[i] = a.pnp.as_deref().and_then(crate::kmt::device_power_state);
        }
        if self.nvml_deferred {
            let still_off = self
                .adapters
                .iter()
                .zip(&self.power_state)
                .any(|(a, s)| a.vendor == Vendor::Nvidia && a.sleeps && is_off(*s));
            if !still_off {
                self.nvml_deferred = false;
                match init_nvml() {
                    Ok(n) => {
                        attach_nvml(&n, &mut self.adapters);
                        self.nvml = Some(n);
                        self.nvml_error = None;
                    }
                    Err(e) => self.nvml_error = Some(e),
                }
            }
        }
        // WDDM counters (all vendors).
        let mut wddm_util: HashMap<&str, f64> = HashMap::new();
        let mut wddm_mem: HashMap<String, f64> = HashMap::new();
        if let Some(q) = self.query.as_mut() {
            q.collect();
            if let Some(c) = self.engine {
                self.per_engine.clear();
                if q.array(c, &mut self.scratch) {
                    for (inst, v) in &self.scratch {
                        if let (Some(l), Some(e)) = (luid_of(inst), engine_of(inst)) {
                            *self.per_engine.entry((l.to_string(), e.to_string())).or_insert(0.0) += *v;
                        }
                    }
                    // Which GPU the overlay target renders on (sticky while it is idle).
                    if let Some(l) = busiest_luid_for_pid(&self.scratch, self.target_pid) {
                        self.game_adapter = self.adapters.iter().position(|a| a.luid == l);
                    } else if self.target_pid == 0 {
                        self.game_adapter = None;
                    }
                }
            }
            if let Some(c) = self.dedicated {
                if q.array(c, &mut self.scratch) {
                    for (inst, v) in &self.scratch {
                        if let Some(l) = luid_of(inst) {
                            *wddm_mem.entry(l.to_string()).or_insert(0.0) += *v;
                        }
                    }
                }
            }
        }
        for ((l, _), v) in &self.per_engine {
            let e = wddm_util.entry(l.as_str()).or_insert(0.0);
            *e = e.max(*v);
        }
        for a in &self.adapters {
            let p = format!("gpu{}", a.index);
            tel.set_text(&format!("{p}.name"), &a.name);
            let mut vram_used = wddm_mem.get(&a.luid).copied();
            let mut vram_total = (a.dedicated > 0).then_some(a.dedicated as f64);
            let mut util = wddm_util.get(a.luid.as_str()).map(|u| u.min(100.0));
            let set = |tel: &mut Telemetry, id: &str, v: Option<f64>, u: Unit| match v {
                Some(v) => tel.set(&format!("{p}.{id}"), v, u),
                None => tel.remove(&format!("{p}.{id}")),
            };
            // A powered-off hybrid dGPU: no driver queries (they would wake it). Utilization
            // and memory come from the kernel scheduler counters, which are safe.
            let off = a.sleeps && is_off(self.power_state[a.index]);
            tel.set_text(&format!("{p}.state"), if off { "off" } else { "on" });
            if off {
                for id in ["temp", "hotspot", "memtemp", "clock", "memclock", "power", "power.pct", "fan", "fan.rpm"] {
                    set(tel, id, None, Unit::None);
                }
                set(tel, "util", Some(0.0), Unit::Percent);
                set(tel, "vram.used", vram_used, Unit::Bytes);
                set(tel, "vram.total", vram_total, Unit::Bytes);
                continue;
            }
            if let (Some(n), Some(i)) = (self.nvml.as_ref(), a.nvml_index) {
                if let Ok(d) = n.device_by_index(i) {
                    let un = &mut self.unsupported;
                    let k = a.index;
                    if let Some(u) = nv(un, k, "util", || d.utilization_rates()) {
                        util = Some(u.gpu as f64);
                    }
                    set(
                        tel,
                        "temp",
                        nv(un, k, "temp", || d.temperature(TemperatureSensor::Gpu)).map(|v| v as f64),
                        Unit::Celsius,
                    );
                    set(tel, "clock", nv(un, k, "clock", || d.clock_info(Clock::Graphics)).map(|v| v as f64), Unit::MHz);
                    set(
                        tel,
                        "memclock",
                        nv(un, k, "memclock", || d.clock_info(Clock::Memory)).map(|v| v as f64),
                        Unit::MHz,
                    );
                    let power_mw = nv(un, k, "power", || d.power_usage());
                    let limit_mw = nv(un, k, "limit", || d.enforced_power_limit()).filter(|l| *l > 0);
                    // Suspended laptop GPUs have reported absurd draws (hundreds of watts).
                    let power_mw = power_mw.filter(|p| limit_mw.is_none_or(|l| (*p as f64) < l as f64 * 1.5));
                    set(tel, "power", power_mw.map(|mw| mw as f64 / 1000.0), Unit::Watts);
                    let pct = power_mw.zip(limit_mw).map(|(p, l)| p as f64 / l as f64 * 100.0);
                    set(tel, "power.pct", pct, Unit::Percent);
                    // Laptop GPUs have no NVML fan (the embedded controller drives the fans).
                    set(tel, "fan", nv(un, k, "fan", || d.fan_speed(0)).map(|v| v as f64), Unit::Percent);
                    set(tel, "fan.rpm", nv(un, k, "fan.rpm", || d.fan_speed_rpm(0)).map(|v| v as f64), Unit::Rpm);
                    if let Some(m) = nv(un, k, "memory", || d.memory_info()) {
                        vram_used = Some(m.used as f64);
                        vram_total = Some(m.total as f64);
                    }
                }
            }
            if a.nvml_index.is_none() {
                // Kernel perf data for everything NVML does not cover. Provider readings
                // (HWiNFO/LHM) are applied after this in the collector and take precedence.
                let k = self.kmt_sample(a.index);
                set(tel, "temp", k.temp_c, Unit::Celsius);
                set(tel, "clock", k.core_clock_mhz, Unit::MHz);
                set(tel, "memclock", k.mem_clock_mhz, Unit::MHz);
                set(tel, "power.pct", k.power_pct, Unit::Percent);
                set(tel, "fan.rpm", k.fan_rpm, Unit::Rpm);
                // Watts come from ADL or a provider; clear them so a provider that stops
                // (HWiNFO's free shared memory ends after 12 h) does not leave a stale value.
                set(tel, "power", None, Unit::Watts);
                set(tel, "fan", None, Unit::Percent);
            }
            // AMD: the driver's power-management log (edge/hotspot temperature, clocks,
            // watts, fan) overrides the kernel perf data where it reports a value.
            let adl = match (self.adl.as_ref(), self.adl_index[a.index]) {
                (Some(adl), Some((i, asic_integrated))) => adl
                    .pmlog(i)
                    .map(|l| {
                        // ADL's ASIC type when the driver reports it; else the hybrid flag or the PM
                        // log's shape (APU-only handhelds and laptops have no hybrid flag and may
                        // carve out several GB of "dedicated" memory).
                        let integrated = asic_integrated.unwrap_or(a.integrated || crate::adl::looks_integrated(&l));
                        crate::adl::decode(&l, integrated)
                    })
                    .unwrap_or_default(),
                _ => Default::default(),
            };
            self.adl_last[a.index] = adl;
            set(tel, "hotspot", adl.hotspot_c, Unit::Celsius);
            set(tel, "memtemp", adl.mem_temp_c, Unit::Celsius);
            let mut over = |id: &str, v: Option<f64>, u: Unit| {
                if v.is_some() {
                    set(tel, id, v, u);
                }
            };
            over("temp", adl.temp_c, Unit::Celsius);
            over("clock", adl.core_clock_mhz, Unit::MHz);
            over("memclock", adl.mem_clock_mhz, Unit::MHz);
            over("power", adl.power_w, Unit::Watts);
            over("fan.rpm", adl.fan_rpm, Unit::Rpm);
            over("fan", adl.fan_pct, Unit::Percent);
            set(tel, "util", util, Unit::Percent);
            set(tel, "vram.used", vram_used, Unit::Bytes);
            set(tel, "vram.total", vram_total, Unit::Bytes);
            let pct = match (vram_used, vram_total) {
                (Some(u), Some(t)) if t > 0.0 => Some(u / t * 100.0),
                _ => None,
            };
            set(tel, "vram.pct", pct, Unit::Percent);
        }
    }
}

impl Default for GpuCollector {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter(index: usize, vendor: Vendor, dedicated_mb: u64, nvml: Option<u32>) -> Adapter {
        Adapter {
            index,
            name: String::new(),
            vendor,
            luid: String::new(),
            dedicated: dedicated_mb << 20,
            nvml_index: nvml,
            luid_raw: LUID::default(),
            pnp: None,
            sleeps: false,
            paravirtual: false,
            integrated: false,
        }
    }

    #[test]
    fn automatic_gpu_prefers_the_discrete_one() {
        // Optimus laptop (e.g. i7-13620H + RTX 4060 Laptop): DXGI lists the Intel iGPU first.
        let laptop = [adapter(0, Vendor::Intel, 128, None), adapter(1, Vendor::Nvidia, 8188, Some(0))];
        assert_eq!(preferred_adapter(&laptop), 1);
        // Same laptop if NVML failed to load: still the NVIDIA (non-Intel, more VRAM).
        let no_nvml = [adapter(0, Vendor::Intel, 128, None), adapter(1, Vendor::Nvidia, 8188, None)];
        assert_eq!(preferred_adapter(&no_nvml), 1);
        // Desktop with an AMD iGPU listed second.
        let desktop = [adapter(0, Vendor::Nvidia, 16000, Some(0)), adapter(1, Vendor::Amd, 512, None)];
        assert_eq!(preferred_adapter(&desktop), 0);
        // Intel Arc dedicated + Intel iGPU: the one with VRAM.
        let arc = [adapter(0, Vendor::Intel, 128, None), adapter(1, Vendor::Intel, 16000, None)];
        assert_eq!(preferred_adapter(&arc), 1);
        assert_eq!(preferred_adapter(&[]), 0);
    }

    #[test]
    fn parses_wddm_instance_names() {
        let i = "pid_1234_luid_0x00000000_0x0000D1C2_phys_0_eng_3_engtype_3D";
        assert_eq!(luid_of(i), Some("0x00000000_0x0000D1C2"));
        assert_eq!(engine_of(i), Some("3"));
        assert_eq!(luid_of("luid_0x00000000_0x0000D1C2_phys_0"), Some("0x00000000_0x0000D1C2"));
    }

    #[test]
    fn finds_the_gpu_a_process_renders_on() {
        let i = |pid: u32, luid: &str, eng: u32, v: f64| (format!("pid_{pid}_luid_{luid}_phys_0_eng_{eng}_engtype_3D"), v);
        let igpu = "0x00000000_0x0000AAAA";
        let dgpu = "0x00000000_0x0000BBBB";
        let rows = vec![i(10, igpu, 0, 3.0), i(10, dgpu, 0, 40.0), i(10, dgpu, 1, 5.0), i(20, igpu, 0, 90.0)];
        assert_eq!(busiest_luid_for_pid(&rows, 10), Some(dgpu));
        assert_eq!(busiest_luid_for_pid(&rows, 20), Some(igpu));
        assert_eq!(busiest_luid_for_pid(&rows, 30), None);
        assert_eq!(busiest_luid_for_pid(&rows, 0), None);
        // pid 1 must not match pid 10.
        assert_eq!(busiest_luid_for_pid(&rows, 1), None);
        assert!(is_off(Some(4)) && !is_off(Some(1)) && !is_off(None));
    }
}
