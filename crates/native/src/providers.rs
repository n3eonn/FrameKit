//! External sensor providers for readings Windows does not expose: CPU temperatures and
//! power, AMD/Intel GPU temperatures, GPU hotspot, fans, voltages.
//!
//! * HWiNFO: read-only access to its documented shared memory (`Global\HWiNFO_SENS_SM2`).
//!   Requires HWiNFO running with "Shared Memory Support" enabled.
//! * LibreHardwareMonitor: its WMI namespace `root\LibreHardwareMonitor`. Requires LHM
//!   running (as administrator, so its driver can read the sensors).
//!
//! Both are queried, never written. FrameKit ships no kernel driver of its own.

use std::collections::HashMap;

use framekit_core::metrics::{Availability, Category, SensorInfo, Unit};
use windows::core::{BSTR, PCWSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoInitializeSecurity, CoSetProxyBlanket, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
    RPC_C_AUTHN_LEVEL_DEFAULT, RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Memory::{
    MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, VirtualQuery, FILE_MAP_READ, MEMORY_BASIC_INFORMATION, MEMORY_MAPPED_VIEW_ADDRESS,
};
use windows::Win32::System::Variant::{VariantClear, VARIANT, VT_BSTR, VT_I4, VT_R4, VT_R8, VT_UI4};
use windows::Win32::System::Wmi::{
    IEnumWbemClassObject, IWbemClassObject, IWbemLocator, IWbemServices, WbemLocator, WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY,
};

use crate::util::{OwnedHandle, Wide};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Temp,
    Power,
    Clock,
    Load,
    Fan,
    Volt,
    Other,
}

#[derive(Clone, Debug)]
pub struct Reading {
    /// Stable metric id, e.g. `hw.hwinfo.3.16777216` or `hw.lhm./amdcpu/0/temperature/2`.
    pub id: String,
    pub label: String,
    pub device: String,
    pub kind: Kind,
    pub unit: Unit,
    pub value: f64,
    pub source: &'static str,
}

fn unit_for(kind: Kind, unit_text: &str) -> Unit {
    match kind {
        Kind::Temp => Unit::Celsius,
        Kind::Power => Unit::Watts,
        Kind::Clock => Unit::MHz,
        Kind::Load => Unit::Percent,
        Kind::Fan => {
            if unit_text.contains('%') {
                Unit::Percent
            } else {
                Unit::Rpm
            }
        }
        Kind::Volt => Unit::Volts,
        Kind::Other => {
            if unit_text.contains('%') {
                Unit::Percent
            } else {
                Unit::None
            }
        }
    }
}

// ---------------------------------------------------------------- HWiNFO

const HWINFO_MAP: &str = "Global\\HWiNFO_SENS_SM2";
const HWINFO_SIG: u32 = 0x5369_5748; // "HWiS"

pub struct HwInfo {
    map: Option<(OwnedHandle, MEMORY_MAPPED_VIEW_ADDRESS, usize)>,
    pub status: Availability,
}

unsafe impl Send for HwInfo {}

fn latin1(b: &[u8]) -> String {
    let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
    b[..end].iter().map(|c| *c as char).collect::<String>().trim().to_string()
}

fn rd_u32(b: &[u8], off: usize) -> Option<u32> {
    b.get(off..off + 4).map(|s| u32::from_le_bytes(s.try_into().unwrap_or_default()))
}

fn rd_f64(b: &[u8], off: usize) -> Option<f64> {
    b.get(off..off + 8).map(|s| f64::from_le_bytes(s.try_into().unwrap_or_default()))
}

/// Parses an HWiNFO shared-memory snapshot. Layout from the HWiNFO SDK (packed):
/// header { sig, version, revision, poll_time(i64), sensor_off, sensor_size, sensor_n,
/// reading_off, reading_size, reading_n }, sensor { id, inst, name_orig[128],
/// name_user[128] }, reading { type, sensor_index, reading_id, label_orig[128],
/// label_user[128], unit[16], value, min, max, avg }.
pub fn parse_hwinfo(b: &[u8], out: &mut Vec<Reading>) -> Result<(), String> {
    let sig = rd_u32(b, 0).ok_or("short header")?;
    if sig != HWINFO_SIG {
        return Err(if &b[..4] == b"DEAD" {
            "HWiNFO shared memory is inactive".into()
        } else {
            "bad signature".into()
        });
    }
    let s_off = rd_u32(b, 20).ok_or("header")? as usize;
    let s_size = rd_u32(b, 24).ok_or("header")? as usize;
    let s_n = rd_u32(b, 28).ok_or("header")? as usize;
    let r_off = rd_u32(b, 32).ok_or("header")? as usize;
    let r_size = rd_u32(b, 36).ok_or("header")? as usize;
    let r_n = rd_u32(b, 40).ok_or("header")? as usize;
    if s_size < 264 || r_size < 316 || s_n > 4096 || r_n > 65536 {
        return Err("unexpected element sizes".into());
    }
    let mut sensors = Vec::with_capacity(s_n);
    for i in 0..s_n {
        let o = s_off + i * s_size;
        let e = b.get(o..o + 264).ok_or("sensor out of bounds")?;
        let user = latin1(&e[136..264]);
        sensors.push(if user.is_empty() { latin1(&e[8..136]) } else { user });
    }
    for i in 0..r_n {
        let o = r_off + i * r_size;
        let e = b.get(o..o + 316).ok_or("reading out of bounds")?;
        let ty = rd_u32(e, 0).unwrap_or(0);
        let si = rd_u32(e, 4).unwrap_or(0) as usize;
        let rid = rd_u32(e, 8).unwrap_or(0);
        let user = latin1(&e[140..268]);
        let label = if user.is_empty() { latin1(&e[12..140]) } else { user };
        let unit_text = latin1(&e[268..284]);
        let value = rd_f64(e, 284).unwrap_or(f64::NAN);
        let kind = match ty {
            1 => Kind::Temp,
            2 => Kind::Volt,
            3 => Kind::Fan,
            5 => Kind::Power,
            6 => Kind::Clock,
            7 => Kind::Load,
            _ => Kind::Other,
        };
        if !value.is_finite() || label.is_empty() {
            continue;
        }
        out.push(Reading {
            id: format!("hw.hwinfo.{si}.{rid}"),
            label,
            device: sensors.get(si).cloned().unwrap_or_default(),
            kind,
            unit: unit_for(kind, &unit_text),
            value,
            source: "HWiNFO",
        });
    }
    Ok(())
}

impl HwInfo {
    pub fn new() -> Self {
        Self {
            map: None,
            status: Availability::NeedsProvider("HWiNFO is not running or shared memory support is disabled".into()),
        }
    }

    fn open(&mut self) -> bool {
        let name = Wide::new(HWINFO_MAP);
        let Ok(h) = (unsafe { OpenFileMappingW(FILE_MAP_READ.0, false, name.pcwstr()) }) else {
            return false;
        };
        let h = OwnedHandle(h);
        let view = unsafe { MapViewOfFile(h.0, FILE_MAP_READ, 0, 0, 0) };
        if view.Value.is_null() {
            return false;
        }
        let mut mbi = MEMORY_BASIC_INFORMATION::default();
        let n = unsafe { VirtualQuery(Some(view.Value), &mut mbi, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) };
        if n == 0 || mbi.RegionSize < 64 {
            unsafe {
                let _ = UnmapViewOfFile(view);
            }
            return false;
        }
        self.map = Some((h, view, mbi.RegionSize));
        true
    }

    pub fn poll(&mut self, out: &mut Vec<Reading>) {
        if self.map.is_none() && !self.open() {
            self.status = Availability::NeedsProvider("HWiNFO is not running or shared memory support is disabled".into());
            return;
        }
        let Some((_, view, size)) = &self.map else { return };
        // Copy the snapshot so a concurrent HWiNFO update cannot change it mid-parse.
        let bytes = unsafe { std::slice::from_raw_parts(view.Value as *const u8, *size) }.to_vec();
        let before = out.len();
        match parse_hwinfo(&bytes, out) {
            Ok(()) => self.status = Availability::Available,
            Err(e) => {
                out.truncate(before);
                self.status = Availability::NeedsProvider(format!("HWiNFO: {e}"));
                self.close();
            }
        }
    }

    fn close(&mut self) {
        if let Some((_h, view, _)) = self.map.take() {
            unsafe {
                let _ = UnmapViewOfFile(view);
            }
        }
    }
}

impl Drop for HwInfo {
    fn drop(&mut self) {
        self.close();
    }
}

impl Default for HwInfo {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------- LibreHardwareMonitor

pub struct Lhm {
    svc: Option<IWbemServices>,
    last_try: f64,
    pub status: Availability,
    com: bool,
    hardware: HashMap<String, String>,
}

unsafe impl Send for Lhm {}

fn variant_string(v: &VARIANT) -> Option<String> {
    unsafe {
        let inner = &v.Anonymous.Anonymous;
        if inner.vt == VT_BSTR {
            Some(inner.Anonymous.bstrVal.to_string())
        } else {
            None
        }
    }
}

fn variant_f64(v: &VARIANT) -> Option<f64> {
    unsafe {
        let inner = &v.Anonymous.Anonymous;
        match inner.vt {
            VT_R4 => Some(inner.Anonymous.fltVal as f64),
            VT_R8 => Some(inner.Anonymous.dblVal),
            VT_I4 => Some(inner.Anonymous.lVal as f64),
            VT_UI4 => Some(inner.Anonymous.ulVal as f64),
            _ => None,
        }
    }
}

fn get_prop(obj: &IWbemClassObject, name: &str) -> VARIANT {
    let w = Wide::new(name);
    let mut v = VARIANT::default();
    unsafe {
        let _ = obj.Get(PCWSTR(w.0.as_ptr()), 0, &mut v, None, None);
    }
    v
}

fn take_string(obj: &IWbemClassObject, name: &str) -> Option<String> {
    let mut v = get_prop(obj, name);
    let s = variant_string(&v);
    unsafe {
        let _ = VariantClear(&mut v);
    }
    s
}

fn take_f64(obj: &IWbemClassObject, name: &str) -> Option<f64> {
    let mut v = get_prop(obj, name);
    let s = variant_f64(&v);
    unsafe {
        let _ = VariantClear(&mut v);
    }
    s
}

fn query(svc: &IWbemServices, q: &str, mut f: impl FnMut(&IWbemClassObject)) -> windows::core::Result<()> {
    let e: IEnumWbemClassObject = unsafe { svc.ExecQuery(&BSTR::from("WQL"), &BSTR::from(q), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None)? };
    loop {
        let mut objs: [Option<IWbemClassObject>; 32] = Default::default();
        let mut n = 0u32;
        let hr = unsafe { e.Next(2000, &mut objs, &mut n) };
        for o in objs.iter().take(n as usize).flatten() {
            f(o);
        }
        if hr.is_err() || n == 0 {
            break;
        }
    }
    Ok(())
}

impl Lhm {
    pub fn new() -> Self {
        Self {
            svc: None,
            last_try: f64::NEG_INFINITY,
            status: Availability::NeedsProvider("LibreHardwareMonitor is not running".into()),
            com: false,
            hardware: HashMap::new(),
        }
    }

    fn connect(&mut self) -> windows::core::Result<()> {
        unsafe {
            if !self.com {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let _ = CoInitializeSecurity(
                    None,
                    -1,
                    None,
                    None,
                    RPC_C_AUTHN_LEVEL_DEFAULT,
                    RPC_C_IMP_LEVEL_IMPERSONATE,
                    None,
                    EOAC_NONE,
                    None,
                );
                self.com = true;
            }
            let loc: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
            let svc = loc.ConnectServer(
                &BSTR::from("ROOT\\LibreHardwareMonitor"),
                &BSTR::new(),
                &BSTR::new(),
                &BSTR::new(),
                0,
                &BSTR::new(),
                None,
            )?;
            CoSetProxyBlanket(
                &svc,
                10,
                0,
                PCWSTR::null(),
                RPC_C_AUTHN_LEVEL_CALL,
                RPC_C_IMP_LEVEL_IMPERSONATE,
                None,
                EOAC_NONE,
            )?;
            self.hardware.clear();
            let mut hw = HashMap::new();
            query(&svc, "SELECT Identifier, Name FROM Hardware", |o| {
                if let (Some(id), Some(name)) = (take_string(o, "Identifier"), take_string(o, "Name")) {
                    hw.insert(id, name);
                }
            })?;
            self.hardware = hw;
            self.svc = Some(svc);
        }
        Ok(())
    }

    pub fn poll(&mut self, now: f64, out: &mut Vec<Reading>) {
        if self.svc.is_none() {
            if now - self.last_try < 10.0 {
                return;
            }
            self.last_try = now;
            // Connecting to a missing WMI namespace is expensive system-wide (it caused visible
            // compositor stalls in testing), so only try while LibreHardwareMonitor is running.
            if !process_running("librehardwaremonitor") {
                self.status = Availability::NeedsProvider("LibreHardwareMonitor is not running".into());
                return;
            }
            if let Err(e) = self.connect() {
                self.status = Availability::NeedsProvider(format!("LibreHardwareMonitor WMI namespace not found ({e})"));
                return;
            }
        }
        let Some(svc) = self.svc.clone() else { return };
        let before = out.len();
        let hw = &self.hardware;
        let r = query(&svc, "SELECT Identifier, Name, SensorType, Value, Parent FROM Sensor", |o| {
            let (Some(id), Some(name), Some(ty), Some(v)) = (
                take_string(o, "Identifier"),
                take_string(o, "Name"),
                take_string(o, "SensorType"),
                take_f64(o, "Value"),
            ) else {
                return;
            };
            let parent = take_string(o, "Parent").unwrap_or_default();
            let kind = match ty.as_str() {
                "Temperature" => Kind::Temp,
                "Power" => Kind::Power,
                "Clock" => Kind::Clock,
                "Load" => Kind::Load,
                "Fan" => Kind::Fan,
                "Control" => Kind::Other,
                "Voltage" => Kind::Volt,
                _ => Kind::Other,
            };
            let unit = match (kind, ty.as_str()) {
                (Kind::Other, "Control") => Unit::Percent,
                (k, _) => unit_for(k, ""),
            };
            out.push(Reading {
                id: format!("hw.lhm.{id}"),
                label: name,
                device: hw.get(&parent).cloned().unwrap_or(parent),
                kind,
                unit,
                value: v,
                source: "LibreHardwareMonitor",
            });
        });
        match r {
            Ok(()) => self.status = Availability::Available,
            Err(e) => {
                out.truncate(before);
                self.svc = None;
                self.status = Availability::NeedsProvider(format!("LibreHardwareMonitor stopped responding ({})", e.message()));
            }
        }
    }
}

impl Default for Lhm {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------- mapping

/// Picks the provider reading that best represents a standard metric.
pub fn pick<'a>(readings: &'a [Reading], kind: Kind, device_hint: &[&str], labels: &[&str]) -> Option<&'a Reading> {
    let dev_ok = |r: &Reading| {
        let d = r.device.to_lowercase();
        device_hint.iter().any(|h| d.contains(h))
    };
    for l in labels {
        let l = l.to_lowercase();
        if let Some(r) = readings.iter().find(|r| r.kind == kind && dev_ok(r) && r.label.to_lowercase() == l) {
            return Some(r);
        }
    }
    for l in labels {
        let l = l.to_lowercase();
        if let Some(r) = readings.iter().find(|r| r.kind == kind && dev_ok(r) && r.label.to_lowercase().contains(&l)) {
            return Some(r);
        }
    }
    None
}

pub const CPU_DEV: &[&str] = &["cpu", "ryzen", "intel core", "core i", "core ultra", "amd ", "processor"];
pub const CPU_TEMP: &[&str] = &[
    "CPU Package",
    "CPU (Tctl/Tdie)",
    "Core (Tctl/Tdie)",
    "Tctl/Tdie",
    "CPU Tctl/Tdie",
    "Package",
    "CPU Die (average)",
    "Core Max",
    "CPU",
    "CPU (laptop sensor)",
];
pub const CPU_POWER: &[&str] = &["CPU Package Power", "Package", "CPU PPT", "CPU Package"];

pub fn sensor_info(r: &Reading) -> SensorInfo {
    SensorInfo::new(r.id.clone(), r.label.clone(), Category::Provider, r.source, r.unit).device(r.device.clone())
}

/// True if a process whose executable name starts with `prefix` (lower-case) is running.
pub fn process_running(prefix: &str) -> bool {
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return false;
        };
        let snap = OwnedHandle(snap);
        let mut e = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut ok = Process32FirstW(snap.0, &mut e).is_ok();
        while ok {
            let name = crate::util::from_wide(&e.szExeFile).to_lowercase();
            if name.starts_with(prefix) {
                return true;
            }
            ok = Process32NextW(snap.0, &mut e).is_ok();
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(buf: &mut [u8], off: usize, v: &[u8]) {
        buf[off..off + v.len()].copy_from_slice(v);
    }

    #[test]
    fn parses_synthetic_hwinfo_snapshot() {
        let s_off = 44usize;
        let r_off = s_off + 264;
        let mut b = vec![0u8; r_off + 2 * 316];
        put(&mut b, 0, &HWINFO_SIG.to_le_bytes());
        put(&mut b, 20, &(s_off as u32).to_le_bytes());
        put(&mut b, 24, &264u32.to_le_bytes());
        put(&mut b, 28, &1u32.to_le_bytes());
        put(&mut b, 32, &(r_off as u32).to_le_bytes());
        put(&mut b, 36, &316u32.to_le_bytes());
        put(&mut b, 40, &2u32.to_le_bytes());
        put(&mut b, s_off + 8, b"CPU [#0]: AMD Ryzen 7 9800X3D");
        // reading 0: temperature
        let r0 = r_off;
        put(&mut b, r0, &1u32.to_le_bytes());
        put(&mut b, r0 + 8, &7u32.to_le_bytes());
        put(&mut b, r0 + 12, b"CPU (Tctl/Tdie)");
        put(&mut b, r0 + 268, &[0xB0, b'C']);
        put(&mut b, r0 + 284, &71.5f64.to_le_bytes());
        // reading 1: power with a user label
        let r1 = r_off + 316;
        put(&mut b, r1, &5u32.to_le_bytes());
        put(&mut b, r1 + 8, &9u32.to_le_bytes());
        put(&mut b, r1 + 12, b"CPU Package Power");
        put(&mut b, r1 + 140, b"Pkg W");
        put(&mut b, r1 + 284, &88.0f64.to_le_bytes());
        let mut out = Vec::new();
        parse_hwinfo(&b, &mut out).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].id, "hw.hwinfo.0.7");
        assert_eq!(out[0].unit, Unit::Celsius);
        assert_eq!(out[0].value, 71.5);
        assert_eq!(out[1].label, "Pkg W");
        let t = pick(&out, Kind::Temp, CPU_DEV, CPU_TEMP).unwrap();
        assert_eq!(t.value, 71.5);
        // Truncated buffers are rejected rather than read out of bounds.
        assert!(parse_hwinfo(&b[..r_off + 100], &mut Vec::new()).is_err());
    }
}
