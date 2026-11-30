//! CPU, memory, disk, network and clock metrics from Windows APIs.
//!
//! CPU utilization and effective clock use the same counters as Task Manager
//! (`% Processor Utility`, `% Processor Performance` × `Processor Frequency`).
//! Windows does not expose CPU temperature or package power through supported APIs;
//! those need an external provider (see `providers`).

use std::collections::HashMap;

use framekit_core::metrics::{Availability, Category, SensorInfo, Telemetry, Unit};
use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
use windows::Win32::System::SystemInformation::{GetLocalTime, GlobalMemoryStatusEx, MEMORYSTATUSEX};

use crate::pdh::{Counter, Query};
use crate::util::{from_wide, Wide};

pub fn cpu_name() -> Option<String> {
    let key = Wide::new("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0");
    let val = Wide::new("ProcessorNameString");
    let mut buf = [0u16; 256];
    let mut size = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.pcwstr(),
            val.pcwstr(),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
    };
    if r.is_err() {
        return None;
    }
    let s = from_wide(&buf);
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    (!s.is_empty()).then_some(s)
}

/// "0,7" -> 7 (group-relative index made global by the caller); "_Total" -> None.
fn core_index(inst: &str, group_sizes: &mut HashMap<u32, u32>) -> Option<(u32, u32)> {
    let (g, i) = inst.split_once(',')?;
    let g: u32 = g.parse().ok()?;
    let i: u32 = i.parse().ok()?;
    let e = group_sizes.entry(g).or_insert(0);
    *e = (*e).max(i + 1);
    Some((g, i))
}

pub struct SystemCollector {
    query: Option<Query>,
    util_all: Option<Counter>,
    perf_all: Option<Counter>,
    freq_all: Option<Counter>,
    disk_read: Option<Counter>,
    disk_write: Option<Counter>,
    disk_idle: Option<Counter>,
    cpu_name: Option<String>,
    scratch: Vec<(String, f64)>,
    freq: HashMap<String, f64>,
    net_prev: Option<(f64, u64, u64)>,
    pub cores: usize,
}

impl SystemCollector {
    pub fn new() -> Self {
        let mut query = Query::new();
        let mut add = |p: &str| query.as_mut().and_then(|q| q.add(p));
        let util_all = add("\\Processor Information(*)\\% Processor Utility");
        let perf_all = add("\\Processor Information(*)\\% Processor Performance");
        let freq_all = add("\\Processor Information(*)\\Processor Frequency");
        let disk_read = add("\\PhysicalDisk(_Total)\\Disk Read Bytes/sec");
        let disk_write = add("\\PhysicalDisk(_Total)\\Disk Write Bytes/sec");
        let disk_idle = add("\\PhysicalDisk(_Total)\\% Idle Time");
        if let Some(q) = query.as_mut() {
            q.collect();
        }
        Self {
            query,
            util_all,
            perf_all,
            freq_all,
            disk_read,
            disk_write,
            disk_idle,
            cpu_name: cpu_name(),
            scratch: Vec::new(),
            freq: HashMap::new(),
            net_prev: None,
            cores: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
        }
    }

    pub fn describe(&self, out: &mut Vec<SensorInfo>) {
        let cpu = self.cpu_name.clone().unwrap_or_else(|| "CPU".into());
        let pdh = |id: &str, label: &str, unit: Unit, ok: bool| {
            SensorInfo::new(id, label, Category::Cpu, "PDH", unit).device(cpu.clone()).availability(if ok {
                Availability::Available
            } else {
                Availability::Unsupported("Performance counter unavailable".into())
            })
        };
        out.push(
            SensorInfo::new("cpu.name", "CPU model", Category::Cpu, "Registry", Unit::None)
                .device(cpu.clone())
                .text(),
        );
        out.push(pdh("cpu.util", "Total utilization", Unit::Percent, self.util_all.is_some()));
        out.push(pdh("cpu.clock", "Effective clock (average)", Unit::MHz, self.perf_all.is_some()));
        for i in 0..self.cores {
            out.push(pdh(
                &format!("cpu.core{i}.util"),
                &format!("Thread {i} utilization"),
                Unit::Percent,
                self.util_all.is_some(),
            ));
            out.push(pdh(
                &format!("cpu.core{i}.clock"),
                &format!("Thread {i} effective clock"),
                Unit::MHz,
                self.perf_all.is_some(),
            ));
        }
        let prov = || {
            Availability::NeedsProvider(
                "Windows has no supported CPU temperature/power API. Run HWiNFO (shared memory enabled) or LibreHardwareMonitor as administrator.".into(),
            )
        };
        out.push(
            SensorInfo::new("cpu.temp", "Package temperature", Category::Cpu, "provider", Unit::Celsius)
                .device(cpu.clone())
                .availability(prov()),
        );
        out.push(
            SensorInfo::new("cpu.power", "Package power", Category::Cpu, "provider", Unit::Watts)
                .device(cpu.clone())
                .availability(prov()),
        );
        let mem = |id: &str, label: &str, unit: Unit| SensorInfo::new(id, label, Category::Memory, "GlobalMemoryStatusEx", unit);
        out.push(mem("ram.used", "RAM used", Unit::Bytes));
        out.push(mem("ram.avail", "RAM available", Unit::Bytes));
        out.push(mem("ram.total", "RAM capacity", Unit::Bytes));
        out.push(mem("ram.pct", "RAM usage", Unit::Percent));
        let disk = |id: &str, label: &str, unit: Unit, ok: bool| {
            SensorInfo::new(id, label, Category::Disk, "PDH (PhysicalDisk)", unit).availability(if ok {
                Availability::Available
            } else {
                Availability::Unsupported("Disk counters unavailable (disabled with diskperf?)".into())
            })
        };
        out.push(disk("disk.read", "Read rate (all disks)", Unit::BytesPerSec, self.disk_read.is_some()));
        out.push(disk("disk.write", "Write rate (all disks)", Unit::BytesPerSec, self.disk_write.is_some()));
        out.push(disk("disk.active", "Active time (all disks)", Unit::Percent, self.disk_idle.is_some()));
        out.push(SensorInfo::new(
            "net.down",
            "Download (physical adapters)",
            Category::Network,
            "GetIfTable2",
            Unit::BytesPerSec,
        ));
        out.push(SensorInfo::new(
            "net.up",
            "Upload (physical adapters)",
            Category::Network,
            "GetIfTable2",
            Unit::BytesPerSec,
        ));
        out.push(SensorInfo::new("sys.time", "System time", Category::System, "GetLocalTime", Unit::None).text());
        out.push(SensorInfo::new("sys.session", "Session duration", Category::System, "FrameKit", Unit::None).text());
        out.push(SensorInfo::new(
            "sys.session.secs",
            "Session duration (seconds)",
            Category::System,
            "FrameKit",
            Unit::Seconds,
        ));
    }

    pub fn sample(&mut self, tel: &mut Telemetry, now: f64) {
        if let Some(n) = &self.cpu_name {
            tel.set_text("cpu.name", n);
        }
        if let Some(q) = self.query.as_mut() {
            q.collect();
            let mut groups = HashMap::new();
            // Utilization per logical processor.
            if let Some(c) = self.util_all {
                if q.array(c, &mut self.scratch) {
                    let mut items: Vec<((u32, u32), f64)> = Vec::new();
                    for (inst, v) in &self.scratch {
                        if inst == "_Total" {
                            tel.set("cpu.util", v.clamp(0.0, 100.0), Unit::Percent);
                        } else if let Some(k) = core_index(inst, &mut groups) {
                            items.push((k, *v));
                        }
                    }
                    items.sort_by_key(|(k, _)| *k);
                    for (i, (_, v)) in items.iter().enumerate() {
                        tel.set(&format!("cpu.core{i}.util"), v.clamp(0.0, 100.0), Unit::Percent);
                    }
                }
            }
            // Effective clock = base frequency × % performance.
            if let (Some(pc), Some(fc)) = (self.perf_all, self.freq_all) {
                if q.array(fc, &mut self.scratch) {
                    self.freq.clear();
                    self.freq.extend(self.scratch.drain(..));
                }
                if q.array(pc, &mut self.scratch) {
                    let mut items: Vec<((u32, u32), f64)> = Vec::new();
                    for (inst, perf) in &self.scratch {
                        let Some(base) = self.freq.get(inst).copied().filter(|f| *f > 0.0) else {
                            continue;
                        };
                        let mhz = base * perf / 100.0;
                        if inst == "_Total" {
                            tel.set("cpu.clock", mhz, Unit::MHz);
                        } else if let Some(k) = core_index(inst, &mut groups) {
                            items.push((k, mhz));
                        }
                    }
                    items.sort_by_key(|(k, _)| *k);
                    for (i, (_, v)) in items.iter().enumerate() {
                        tel.set(&format!("cpu.core{i}.clock"), *v, Unit::MHz);
                    }
                }
            }
            if let Some(v) = self.disk_read.and_then(|c| q.value(c)) {
                tel.set("disk.read", v, Unit::BytesPerSec);
            }
            if let Some(v) = self.disk_write.and_then(|c| q.value(c)) {
                tel.set("disk.write", v, Unit::BytesPerSec);
            }
            if let Some(v) = self.disk_idle.and_then(|c| q.value(c)) {
                tel.set("disk.active", (100.0 - v).clamp(0.0, 100.0), Unit::Percent);
            }
        }
        // Memory.
        let mut ms = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        if unsafe { GlobalMemoryStatusEx(&mut ms) }.is_ok() {
            let total = ms.ullTotalPhys as f64;
            let avail = ms.ullAvailPhys as f64;
            tel.set("ram.total", total, Unit::Bytes);
            tel.set("ram.avail", avail, Unit::Bytes);
            tel.set("ram.used", total - avail, Unit::Bytes);
            if total > 0.0 {
                tel.set("ram.pct", (total - avail) / total * 100.0, Unit::Percent);
            }
        }
        // Network: sum of physical, connected interfaces.
        if let Some((rx, tx)) = net_totals() {
            if let Some((t0, rx0, tx0)) = self.net_prev {
                let dt = now - t0;
                if dt > 0.05 {
                    tel.set("net.down", rx.saturating_sub(rx0) as f64 / dt, Unit::BytesPerSec);
                    tel.set("net.up", tx.saturating_sub(tx0) as f64 / dt, Unit::BytesPerSec);
                }
            }
            self.net_prev = Some((now, rx, tx));
        }
        // Clock.
        let st = unsafe { GetLocalTime() };
        let time = format!("{:02}:{:02}:{:02}", st.wHour, st.wMinute, st.wSecond);
        tel.set_text("sys.time", &time);
    }
}

impl Default for SystemCollector {
    fn default() -> Self {
        Self::new()
    }
}

fn net_totals() -> Option<(u64, u64)> {
    unsafe {
        let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if GetIfTable2(&mut table).is_err() || table.is_null() {
            return None;
        }
        let t = &*table;
        let rows = std::slice::from_raw_parts(t.Table.as_ptr(), t.NumEntries as usize);
        let (mut rx, mut tx) = (0u64, 0u64);
        for r in rows {
            // Bit 0 of InterfaceAndOperStatusFlags = HardwareInterface.
            let hardware = r.InterfaceAndOperStatusFlags._bitfield & 1 != 0;
            let up = r.OperStatus == IfOperStatusUp;
            if hardware && up && r.Type != 24 {
                rx += r.InOctets;
                tx += r.OutOctets;
            }
        }
        FreeMibTable(table as *const _);
        Some((rx, tx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_instances() {
        let mut g = HashMap::new();
        assert_eq!(core_index("0,7", &mut g), Some((0, 7)));
        assert_eq!(core_index("_Total", &mut g), None);
        assert_eq!(core_index("0,_Total", &mut g), None);
    }

    #[test]
    fn reads_real_system_values() {
        let mut c = SystemCollector::new();
        let mut t = Telemetry::default();
        std::thread::sleep(std::time::Duration::from_millis(300));
        c.sample(&mut t, 1.0);
        assert!(t.values.get("ram.total").copied().unwrap_or(0.0) > 1e9);
        assert!(t.values.contains_key("cpu.util"), "{:?}", t.values.keys().collect::<Vec<_>>());
        assert!(t.values.contains_key("cpu.core0.util"));
        assert!(t.texts.contains_key("cpu.name"));
    }
}
