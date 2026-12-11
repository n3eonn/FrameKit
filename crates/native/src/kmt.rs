//! Vendor-neutral GPU telemetry from the WDDM kernel thunks (`D3DKMTQueryAdapterInfo`), the
//! source Task Manager uses for "GPU temperature".
//!
//! WDDM 2.4+ drivers (Windows 10 1803 and later) may report, per physical adapter:
//! temperature, fan RPM, power draw (as a share of the board's limit, not in watts),
//! memory clock and, per engine node, the core clock. Drivers fill in what they support
//! and leave the rest at zero, so zero means "not reported" and is never published.
//!
//! Units (`d3dkmthk.h`): temperature in deci-°C, power in tenths of a percent, frequencies
//! in Hz. No elevation is needed.

use windows::Wdk::Graphics::Direct3D::{
    D3DKMTCloseAdapter, D3DKMTOpenAdapterFromLuid, D3DKMTQueryAdapterInfo, D3DKMT_ADAPTER_PERFDATA, D3DKMT_ADAPTER_PERFDATACAPS, D3DKMT_CLOSEADAPTER,
    D3DKMT_NODEMETADATA, D3DKMT_NODE_PERFDATA, D3DKMT_OPENADAPTERFROMLUID, D3DKMT_QUERYADAPTERINFO, D3DKMT_SEGMENTSIZEINFO, DXGK_ENGINE_TYPE_3D,
    KMTQAITYPE_ADAPTERPERFDATA, KMTQAITYPE_ADAPTERPERFDATA_CAPS, KMTQAITYPE_GETSEGMENTSIZE, KMTQAITYPE_NODEMETADATA, KMTQAITYPE_NODEPERFDATA,
    KMTQUERYADAPTERINFOTYPE,
};
use windows::Win32::Foundation::LUID;

/// One reading of an adapter. `None` = the driver does not report it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct KmtSample {
    pub temp_c: Option<f64>,
    pub fan_rpm: Option<f64>,
    pub power_pct: Option<f64>,
    pub mem_clock_mhz: Option<f64>,
    pub core_clock_mhz: Option<f64>,
}

impl KmtSample {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The readings the driver reports, e.g. `temp, power%, core clock` (for reports).
    pub fn fields(&self) -> String {
        let all = [
            (self.temp_c.is_some(), "temp"),
            (self.power_pct.is_some(), "power%"),
            (self.fan_rpm.is_some(), "fan"),
            (self.core_clock_mhz.is_some(), "core clock"),
            (self.mem_clock_mhz.is_some(), "mem clock"),
        ];
        let v: Vec<&str> = all.iter().filter(|(on, _)| *on).map(|(_, n)| *n).collect();
        if v.is_empty() {
            "none".into()
        } else {
            v.join(", ")
        }
    }
}

/// Converts the raw driver fields, dropping zeros and implausible values.
pub fn decode(perf: &D3DKMT_ADAPTER_PERFDATA, core_hz: Option<u64>) -> KmtSample {
    let nz = |v: f64| (v > 0.0).then_some(v);
    let temp = nz(perf.Temperature as f64 / 10.0).filter(|t| *t < 150.0);
    KmtSample {
        temp_c: temp,
        fan_rpm: nz(perf.FanRPM as f64).filter(|r| *r < 20_000.0),
        power_pct: nz(perf.Power as f64 / 10.0).filter(|p| *p <= 250.0),
        mem_clock_mhz: nz(perf.MemoryFrequency as f64 / 1e6),
        core_clock_mhz: core_hz.and_then(|h| nz(h as f64 / 1e6)),
    }
}

/// An opened kernel adapter handle.
pub struct KmtAdapter {
    handle: u32,
    /// Engine node whose clock is the "core clock" (the 3D engine, else node 0).
    core_node: Option<u32>,
    /// Upper bound for temperature checks, from the driver's caps (deci-°C → °C).
    pub temp_max: Option<f64>,
}

unsafe fn query<T>(handle: u32, ty: KMTQUERYADAPTERINFOTYPE, data: &mut T) -> bool {
    let mut q = D3DKMT_QUERYADAPTERINFO {
        hAdapter: handle,
        Type: ty,
        pPrivateDriverData: data as *mut T as *mut _,
        PrivateDriverDataSize: std::mem::size_of::<T>() as u32,
    };
    D3DKMTQueryAdapterInfo(&mut q).is_ok()
}

impl KmtAdapter {
    pub fn open(luid: LUID) -> Option<Self> {
        let mut o = D3DKMT_OPENADAPTERFROMLUID {
            AdapterLuid: luid,
            hAdapter: 0,
        };
        if unsafe { D3DKMTOpenAdapterFromLuid(&mut o) }.is_err() || o.hAdapter == 0 {
            return None;
        }
        let mut a = Self {
            handle: o.hAdapter,
            core_node: None,
            temp_max: None,
        };
        let mut caps = D3DKMT_ADAPTER_PERFDATACAPS::default();
        if unsafe { query(a.handle, KMTQAITYPE_ADAPTERPERFDATA_CAPS, &mut caps) } && caps.TemperatureMax > 0 {
            a.temp_max = Some(caps.TemperatureMax as f64 / 10.0);
        }
        a.core_node = a.find_core_node();
        Some(a)
    }

    /// The node ordinal of the first 3D engine. Node count is not exposed directly, so
    /// walk ordinals until the metadata query fails (bounded).
    fn find_core_node(&self) -> Option<u32> {
        let mut first = None;
        for ord in 0..64u32 {
            let mut md = D3DKMT_NODEMETADATA {
                NodeOrdinalAndAdapterIndex: ord,
                ..Default::default()
            };
            if !unsafe { query(self.handle, KMTQAITYPE_NODEMETADATA, &mut md) } {
                break;
            }
            first.get_or_insert(ord);
            let node = md.NodeData;
            let engine = node.EngineType;
            if engine == DXGK_ENGINE_TYPE_3D {
                return Some(ord);
            }
        }
        first
    }

    fn core_hz(&self) -> Option<u64> {
        let node = self.core_node?;
        let mut n = D3DKMT_NODE_PERFDATA {
            NodeOrdinal: node,
            ..Default::default()
        };
        unsafe { query(self.handle, KMTQAITYPE_NODEPERFDATA, &mut n) }.then_some(n.Frequency)
    }

    pub fn sample(&self) -> KmtSample {
        let mut perf = D3DKMT_ADAPTER_PERFDATA::default();
        if !unsafe { query(self.handle, KMTQAITYPE_ADAPTERPERFDATA, &mut perf) } {
            return KmtSample::default();
        }
        let mut s = decode(&perf, self.core_hz());
        if let (Some(t), Some(max)) = (s.temp_c, self.temp_max) {
            if t > max + 20.0 {
                s.temp_c = None;
            }
        }
        s
    }

    /// Dedicated video memory as the kernel sees it (fallback when DXGI reports none).
    pub fn dedicated_bytes(&self) -> Option<u64> {
        let mut seg = D3DKMT_SEGMENTSIZEINFO::default();
        unsafe { query(self.handle, KMTQAITYPE_GETSEGMENTSIZE, &mut seg) }
            .then_some(seg.DedicatedVideoMemorySize)
            .filter(|b| *b > 0)
    }
}

impl Drop for KmtAdapter {
    fn drop(&mut self) {
        let c = D3DKMT_CLOSEADAPTER { hAdapter: self.handle };
        let _ = unsafe { D3DKMTCloseAdapter(&c) };
    }
}

// Opaque kernel handles; queries are thread-safe.
unsafe impl Send for KmtAdapter {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn struct_sizes_match_d3dkmthk() {
        // x64 layouts from d3dkmthk.h (10.0.26100).
        assert_eq!(std::mem::size_of::<D3DKMT_ADAPTER_PERFDATA>(), 64);
        assert_eq!(std::mem::size_of::<D3DKMT_ADAPTER_PERFDATACAPS>(), 40);
        assert_eq!(std::mem::size_of::<D3DKMT_NODE_PERFDATA>(), 56);
    }

    #[test]
    fn decodes_units_and_drops_unreported_fields() {
        let p = D3DKMT_ADAPTER_PERFDATA {
            Temperature: 653,
            FanRPM: 0,
            Power: 412,
            MemoryFrequency: 1_750_000_000,
            ..Default::default()
        };
        let s = decode(&p, Some(2_610_000_000));
        assert_eq!(s.temp_c, Some(65.3));
        assert_eq!(s.fan_rpm, None);
        assert_eq!(s.power_pct, Some(41.2));
        assert_eq!(s.mem_clock_mhz, Some(1750.0));
        assert_eq!(s.core_clock_mhz, Some(2610.0));
        assert!(decode(&D3DKMT_ADAPTER_PERFDATA::default(), None).is_empty());
        // Garbage temperature (e.g. a driver writing Kelvin * 10) is dropped.
        let bad = D3DKMT_ADAPTER_PERFDATA {
            Temperature: 3381,
            ..Default::default()
        };
        assert_eq!(decode(&bad, None).temp_c, None);
    }
}
