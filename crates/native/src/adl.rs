//! AMD GPU sensors through ADL (`atiadlxx.dll`, installed with every AMD driver since the
//! Catalyst days): `ADL2_New_QueryPMLogData_Get` reports the power-management log the
//! driver keeps for Adrenalin's own overlay: edge and hotspot temperature, clocks, fan,
//! and power in watts (board power on RDNA3+, ASIC power before), on discrete GPUs and
//! APUs alike. Read-only; no elevation. Loaded from System32 at run time, so FrameKit runs
//! unchanged where it is missing.
//!
//! Layouts follow ADL SDK `adl_structures.h` (and LibreHardwareMonitor's `AtiAdlxx.cs`).

use std::ffi::c_void;

use windows::core::{s, w};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
use windows::Win32::System::Memory::{GetProcessHeap, HeapAlloc, HEAP_ZERO_MEMORY};

const ADL_OK: i32 = 0;
const ADL_MAX_PATH: usize = 256;
pub const PMLOG_MAX_SENSORS: usize = 256;
/// `ADL_ASIC_DISCRETE` (bit 0), `ADL_ASIC_INTEGRATED` (bit 1), `ADL_ASIC_FUSION` (bit 5).
const ASIC_KNOWN: i32 = 1 | 2 | 1 << 5;
const ASIC_INTEGRATED_OR_FUSION: i32 = 2 | 1 << 5;

pub mod sensor {
    pub const CLK_GFXCLK: usize = 1;
    pub const CLK_MEMCLK: usize = 2;
    pub const TEMPERATURE_EDGE: usize = 8;
    pub const TEMPERATURE_MEM: usize = 9;
    pub const FAN_RPM: usize = 14;
    pub const FAN_PERCENTAGE: usize = 15;
    pub const SOC_POWER: usize = 17;
    pub const INFO_ACTIVITY_GFX: usize = 19;
    pub const ASIC_POWER: usize = 23;
    pub const TEMPERATURE_HOTSPOT: usize = 27;
    pub const TEMPERATURE_GFX: usize = 28;
    pub const TEMPERATURE_SOC: usize = 29;
    pub const BOARD_POWER: usize = 73;
}

#[repr(C)]
struct AdapterInfo {
    size: i32,
    adapter_index: i32,
    udid: [u8; ADL_MAX_PATH],
    bus: i32,
    device: i32,
    function: i32,
    vendor_id: i32,
    adapter_name: [u8; ADL_MAX_PATH],
    display_name: [u8; ADL_MAX_PATH],
    present: i32,
    exist: i32,
    driver_path: [u8; ADL_MAX_PATH],
    driver_path_ext: [u8; ADL_MAX_PATH],
    pnp_string: [u8; ADL_MAX_PATH],
    os_display_index: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SingleSensor {
    supported: i32,
    value: i32,
}

#[repr(C)]
struct PmLogOutput {
    size: i32,
    sensors: [SingleSensor; PMLOG_MAX_SENSORS],
}

type MallocCb = unsafe extern "system" fn(i32) -> *mut c_void;
type CreateFn = unsafe extern "C" fn(MallocCb, i32, *mut *mut c_void) -> i32;
type DestroyFn = unsafe extern "C" fn(*mut c_void) -> i32;
type CountFn = unsafe extern "C" fn(*mut c_void, *mut i32) -> i32;
type InfoFn = unsafe extern "C" fn(*mut c_void, *mut AdapterInfo, i32) -> i32;
type AsicFn = unsafe extern "C" fn(*mut c_void, i32, *mut i32, *mut i32) -> i32;
type PmLogFn = unsafe extern "C" fn(*mut c_void, i32, *mut PmLogOutput) -> i32;

unsafe extern "system" fn adl_malloc(size: i32) -> *mut c_void {
    // ADL hands such allocations to the caller; FrameKit never asks for any, so this is only
    // here because ADL requires a callback.
    match unsafe { GetProcessHeap() } {
        Ok(h) => unsafe { HeapAlloc(h, HEAP_ZERO_MEMORY, size.max(0) as usize) },
        Err(_) => std::ptr::null_mut(),
    }
}

/// One AMD adapter as ADL lists it.
#[derive(Clone, Debug)]
pub struct AdlAdapter {
    pub index: i32,
    pub name: String,
    /// `PCI\VEN_1002&DEV_…&SUBSYS_…&REV_…\…`, to match the WDDM adapter.
    pub pnp: String,
    /// ADL reports an integrated / APU ("Fusion") ASIC.
    pub integrated: Option<bool>,
}

pub struct Adl {
    _lib: HMODULE,
    ctx: *mut c_void,
    destroy: DestroyFn,
    pmlog: Option<PmLogFn>,
    pub adapters: Vec<AdlAdapter>,
}

unsafe impl Send for Adl {}

fn cstr(b: &[u8]) -> String {
    let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).trim().to_string()
}

impl Adl {
    pub fn load() -> Result<Self, String> {
        let lib = unsafe { LoadLibraryExW(w!("atiadlxx.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
            .map_err(|_| "atiadlxx.dll not found (no AMD driver)".to_string())?;
        unsafe {
            let create: CreateFn = std::mem::transmute(GetProcAddress(lib, s!("ADL2_Main_Control_Create")).ok_or("ADL2_Main_Control_Create missing")?);
            let destroy: DestroyFn = std::mem::transmute(GetProcAddress(lib, s!("ADL2_Main_Control_Destroy")).ok_or("ADL2_Main_Control_Destroy missing")?);
            let count: CountFn =
                std::mem::transmute(GetProcAddress(lib, s!("ADL2_Adapter_NumberOfAdapters_Get")).ok_or("ADL2_Adapter_NumberOfAdapters_Get missing")?);
            let info: InfoFn = std::mem::transmute(GetProcAddress(lib, s!("ADL2_Adapter_AdapterInfo_Get")).ok_or("ADL2_Adapter_AdapterInfo_Get missing")?);
            let pmlog: Option<PmLogFn> = GetProcAddress(lib, s!("ADL2_New_QueryPMLogData_Get")).map(|f| std::mem::transmute(f));
            let asic: Option<AsicFn> = GetProcAddress(lib, s!("ADL2_Adapter_ASICFamilyType_Get")).map(|f| std::mem::transmute(f));
            let mut ctx = std::ptr::null_mut();
            // 1 = only adapters connected to the system.
            if create(adl_malloc, 1, &mut ctx) != ADL_OK || ctx.is_null() {
                return Err("ADL initialization failed".into());
            }
            let mut adl = Self {
                _lib: lib,
                ctx,
                destroy,
                pmlog,
                adapters: Vec::new(),
            };
            let mut n = 0;
            if count(ctx, &mut n) == ADL_OK && n > 0 && n < 64 {
                let mut buf: Vec<AdapterInfo> = (0..n).map(|_| std::mem::zeroed()).collect();
                for b in buf.iter_mut() {
                    b.size = std::mem::size_of::<AdapterInfo>() as i32;
                }
                if info(ctx, buf.as_mut_ptr(), (std::mem::size_of::<AdapterInfo>() * n as usize) as i32) == ADL_OK {
                    // ADL lists one entry per display output; keep one per GPU.
                    for b in &buf {
                        let pnp = cstr(&b.pnp_string);
                        let up = pnp.to_ascii_uppercase();
                        // Extra outputs of the same GPU carry an `&02`, `&03` … suffix.
                        let dup = adl.adapters.iter().any(|a| {
                            let base = a.pnp.to_ascii_uppercase();
                            up == base || up.starts_with(&format!("{base}&"))
                        });
                        if pnp.is_empty() || !up.contains("VEN_1002") || dup {
                            continue;
                        }
                        let integrated = asic.and_then(|f| {
                            let (mut types, mut valid) = (0, 0);
                            (f(ctx, b.adapter_index, &mut types, &mut valid) == ADL_OK && valid & ASIC_KNOWN != 0)
                                .then_some(types & ASIC_INTEGRATED_OR_FUSION != 0)
                        });
                        adl.adapters.push(AdlAdapter {
                            index: b.adapter_index,
                            name: cstr(&b.adapter_name),
                            pnp,
                            integrated,
                        });
                    }
                }
            }
            Ok(adl)
        }
    }

    /// The ADL adapter whose PnP id matches a WDDM adapter's device instance.
    pub fn find(&self, pnp_instance: &str) -> Option<&AdlAdapter> {
        let want = pnp_instance.to_ascii_uppercase();
        self.adapters.iter().find(|a| a.pnp.to_ascii_uppercase() == want)
    }

    /// The PM log: `Some(values)` indexed by sensor id, `None` where unsupported.
    pub fn pmlog(&self, adapter: i32) -> Option<Vec<Option<i32>>> {
        let f = self.pmlog?;
        let mut out: Box<PmLogOutput> = Box::new(PmLogOutput {
            size: std::mem::size_of::<PmLogOutput>() as i32,
            sensors: [SingleSensor::default(); PMLOG_MAX_SENSORS],
        });
        if unsafe { f(self.ctx, adapter, &mut *out) } != ADL_OK {
            return None;
        }
        Some(out.sensors.iter().map(|s| (s.supported != 0).then_some(s.value)).collect())
    }
}

impl Drop for Adl {
    fn drop(&mut self) {
        unsafe {
            (self.destroy)(self.ctx);
        }
    }
}

/// Decoded AMD readings.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AdlSample {
    pub temp_c: Option<f64>,
    pub hotspot_c: Option<f64>,
    pub mem_temp_c: Option<f64>,
    pub core_clock_mhz: Option<f64>,
    pub mem_clock_mhz: Option<f64>,
    pub power_w: Option<f64>,
    pub fan_rpm: Option<f64>,
    pub fan_pct: Option<f64>,
    pub util: Option<f64>,
}

/// Whether a PM log looks like an APU's: no board edge sensor, but SoC temperature and power.
pub fn looks_integrated(log: &[Option<i32>]) -> bool {
    let has = |i: usize| log.get(i).copied().flatten().is_some();
    !has(sensor::TEMPERATURE_EDGE) && has(sensor::TEMPERATURE_SOC) && has(sensor::SOC_POWER)
}

/// Picks and sanity-checks the readings FrameKit shows from a PM log.
pub fn decode(log: &[Option<i32>], integrated: bool) -> AdlSample {
    let g = |i: usize| log.get(i).copied().flatten().map(|v| v as f64);
    let t = |v: f64| (v > 0.0 && v < 150.0).then_some(v);
    AdlSample {
        temp_c: g(sensor::TEMPERATURE_EDGE).and_then(t).or_else(|| g(sensor::TEMPERATURE_GFX).and_then(t)),
        hotspot_c: g(sensor::TEMPERATURE_HOTSPOT).and_then(t),
        mem_temp_c: g(sensor::TEMPERATURE_MEM).and_then(t),
        core_clock_mhz: g(sensor::CLK_GFXCLK).filter(|v| *v > 0.0 && *v < 10_000.0),
        mem_clock_mhz: g(sensor::CLK_MEMCLK).filter(|v| *v > 0.0 && *v < 30_000.0),
        // On APUs the "ASIC" power is the whole chip (CPU included), not the GPU.
        power_w: g(sensor::BOARD_POWER)
            .filter(|_| !integrated)
            .filter(|v| *v > 0.0)
            .or_else(|| g(sensor::ASIC_POWER).filter(|v| *v > 0.0))
            .filter(|v| *v < 1500.0 && !integrated),
        fan_rpm: g(sensor::FAN_RPM).filter(|v| *v > 0.0 && *v < 20_000.0),
        fan_pct: g(sensor::FAN_PERCENTAGE).filter(|v| (0.0..=100.0).contains(v)),
        util: g(sensor::INFO_ACTIVITY_GFX).filter(|v| (0.0..=100.0).contains(v)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_match_adl_sdk() {
        assert_eq!(std::mem::size_of::<AdapterInfo>(), 1572);
        assert_eq!(std::mem::size_of::<PmLogOutput>(), 4 + 256 * 8);
    }

    #[test]
    fn decodes_and_prefers_board_power() {
        let mut log = vec![None; PMLOG_MAX_SENSORS];
        log[sensor::TEMPERATURE_EDGE] = Some(55);
        log[sensor::TEMPERATURE_HOTSPOT] = Some(71);
        log[sensor::CLK_GFXCLK] = Some(2480);
        log[sensor::ASIC_POWER] = Some(180);
        log[sensor::BOARD_POWER] = Some(214);
        log[sensor::FAN_RPM] = Some(0);
        let s = decode(&log, false);
        assert_eq!(s.temp_c, Some(55.0));
        assert_eq!(s.hotspot_c, Some(71.0));
        assert_eq!(s.core_clock_mhz, Some(2480.0));
        assert_eq!(s.power_w, Some(214.0));
        assert_eq!(s.fan_rpm, None, "0 RPM (zero-fan mode or no fan) is not shown");
        log[sensor::BOARD_POWER] = None;
        assert_eq!(decode(&log, false).power_w, Some(180.0));
        assert_eq!(decode(&log, true).power_w, None, "APU power is the whole chip");
        // APU: no edge temperature, GFX temperature instead.
        let mut apu = vec![None; PMLOG_MAX_SENSORS];
        apu[sensor::TEMPERATURE_GFX] = Some(48);
        assert_eq!(decode(&apu, true).temp_c, Some(48.0));
        // APU-only machine (no hybrid flag, large UMA carve-out): recognized from the log.
        apu[sensor::TEMPERATURE_SOC] = Some(50);
        apu[sensor::SOC_POWER] = Some(12);
        apu[sensor::ASIC_POWER] = Some(30);
        assert!(looks_integrated(&apu));
        assert_eq!(decode(&apu, looks_integrated(&apu)).power_w, None);
        assert!(!looks_integrated(&log), "a discrete card reports its edge temperature");
    }

    #[test]
    fn reads_this_machine() {
        let Ok(adl) = Adl::load() else {
            println!("no ADL");
            return;
        };
        for a in &adl.adapters {
            let log = adl.pmlog(a.index);
            let supported: Vec<(usize, i32)> = log
                .as_ref()
                .map(|l| l.iter().enumerate().filter_map(|(i, v)| v.map(|v| (i, v))).collect())
                .unwrap_or_default();
            println!(
                "{} [{}] integrated={:?} looks={:?}",
                a.name,
                a.index,
                a.integrated,
                log.as_ref().map(|l| looks_integrated(l))
            );
            println!("{} [{}] {}: {:?}", a.name, a.index, a.pnp, supported);
            if let Some(l) = log {
                println!("  {:?}", decode(&l, true));
            }
        }
    }
}
