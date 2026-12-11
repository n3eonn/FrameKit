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
    D3DKMTCloseAdapter, D3DKMTOpenAdapterFromLuid, D3DKMTQueryAdapterInfo, D3DKMT_ADAPTERTYPE, D3DKMT_ADAPTER_PERFDATA, D3DKMT_ADAPTER_PERFDATACAPS,
    D3DKMT_CLOSEADAPTER, D3DKMT_NODEMETADATA, D3DKMT_NODE_PERFDATA, D3DKMT_OPENADAPTERFROMLUID, D3DKMT_PNP_KEY_HARDWARE, D3DKMT_QUERYADAPTERINFO,
    D3DKMT_QUERY_PHYSICAL_ADAPTER_PNP_KEY, D3DKMT_SEGMENTSIZEINFO, DXGK_ENGINE_TYPE_3D, KMTQAITYPE_ADAPTERPERFDATA, KMTQAITYPE_ADAPTERPERFDATA_CAPS,
    KMTQAITYPE_ADAPTERTYPE, KMTQAITYPE_GETSEGMENTSIZE, KMTQAITYPE_NODEMETADATA, KMTQAITYPE_NODEPERFDATA, KMTQAITYPE_PHYSICALADAPTERPNPKEY,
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

    /// `D3DKMT_ADAPTERTYPE` flags (see [`adapter_flags`]); 0 when not reported.
    pub fn adapter_type(&self) -> u32 {
        let mut t = D3DKMT_ADAPTERTYPE::default();
        if unsafe { query(self.handle, KMTQAITYPE_ADAPTERTYPE, &mut t) } {
            unsafe { t.Anonymous.Value }
        } else {
            0
        }
    }

    /// The PnP device instance id (`PCI\VEN_10DE&DEV_…\4&…`) of physical adapter 0, from
    /// the hardware key path the kernel reports.
    pub fn pnp_instance(&self) -> Option<String> {
        let mut buf = vec![0u16; 1024];
        let mut cch = buf.len() as u32;
        let mut k = D3DKMT_QUERY_PHYSICAL_ADAPTER_PNP_KEY {
            PhysicalAdapterIndex: 0,
            PnPKeyType: D3DKMT_PNP_KEY_HARDWARE,
            pDest: windows::core::PWSTR(buf.as_mut_ptr()),
            pCchDest: &mut cch,
        };
        if !unsafe { query(self.handle, KMTQAITYPE_PHYSICALADAPTERPNPKEY, &mut k) } {
            return None;
        }
        instance_from_key(&crate::util::from_wide(&buf))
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

/// Bits of `D3DKMT_ADAPTERTYPE` (d3dkmthk.h bitfield order).
pub mod adapter_flags {
    pub const HYBRID_DISCRETE: u32 = 1 << 4;
    pub const HYBRID_INTEGRATED: u32 = 1 << 5;
    pub const PARAVIRTUALIZED: u32 = 1 << 7;
    pub const RUNTIME_POWER_MANAGEMENT: u32 = 1 << 13;
}

/// True for a GPU that powers itself off when idle (the dGPU of an Optimus / hybrid
/// laptop): polling it through the driver can wake it and drain the battery.
pub fn sleeps_when_idle(flags: u32) -> bool {
    flags & (adapter_flags::HYBRID_DISCRETE | adapter_flags::RUNTIME_POWER_MANAGEMENT) != 0
}

/// `\Registry\Machine\SYSTEM\ControlSet001\Enum\PCI\VEN_…\4&…` → `PCI\VEN_…\4&…`.
pub fn instance_from_key(key: &str) -> Option<String> {
    let lower = key.to_ascii_lowercase();
    let i = lower.find("\\enum\\")? + 6;
    let mut id = key[i..].trim_end_matches('\\');
    if id.to_ascii_lowercase().ends_with("\\device parameters") {
        id = &id[..id.len() - "\\Device Parameters".len()];
    }
    (!id.is_empty()).then(|| id.to_string())
}

/// Device power state of a PnP device from its cached `DEVPKEY_Device_PowerData`
/// (`CM_POWER_DATA.PD_MostRecentPowerState`: 1 = D0 … 4 = D3). Reading the property does
/// not touch the device, so it is safe on a sleeping GPU.
pub fn device_power_state(instance: &str) -> Option<u32> {
    use windows::Win32::Devices::DeviceAndDriverInstallation::{CM_Get_DevNode_PropertyW, CM_Locate_DevNodeW, CM_LOCATE_DEVNODE_NORMAL, CR_SUCCESS};
    use windows::Win32::Devices::Properties::{DEVPKEY_Device_PowerData, DEVPROPTYPE};
    let w = crate::util::Wide::new(instance);
    let mut dn = 0u32;
    if unsafe { CM_Locate_DevNodeW(&mut dn, w.pcwstr(), CM_LOCATE_DEVNODE_NORMAL) } != CR_SUCCESS {
        return None;
    }
    let mut buf = [0u8; 64];
    let mut size = buf.len() as u32;
    let mut ty = DEVPROPTYPE::default();
    if unsafe { CM_Get_DevNode_PropertyW(dn, &DEVPKEY_Device_PowerData, &mut ty, Some(buf.as_mut_ptr()), &mut size, 0) } != CR_SUCCESS || size < 8 {
        return None;
    }
    let state = u32::from_le_bytes(buf[4..8].try_into().ok()?);
    (1..=4).contains(&state).then_some(state)
}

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

    #[test]
    fn pnp_key_to_instance_and_flags() {
        assert_eq!(
            instance_from_key("\\Registry\\Machine\\SYSTEM\\ControlSet001\\Enum\\PCI\\VEN_10DE&DEV_2C05&SUBSYS_1234\\4&2a&0&0008").as_deref(),
            Some("PCI\\VEN_10DE&DEV_2C05&SUBSYS_1234\\4&2a&0&0008")
        );
        assert_eq!(
            instance_from_key("\\Registry\\Machine\\SYSTEM\\ControlSet001\\Enum\\PCI\\VEN_10DE&DEV_2C05\\ECB1\\Device Parameters").as_deref(),
            Some("PCI\\VEN_10DE&DEV_2C05\\ECB1")
        );
        assert_eq!(instance_from_key("garbage"), None);
        assert!(sleeps_when_idle(adapter_flags::HYBRID_DISCRETE | 1));
        assert!(!sleeps_when_idle(adapter_flags::HYBRID_INTEGRATED | 3));
    }

    #[test]
    fn this_machines_adapters_are_awake() {
        for a in crate::gpu::enumerate_adapters() {
            let Some(k) = KmtAdapter::open(a.luid_raw) else { continue };
            let inst = k.pnp_instance();
            let state = inst.as_deref().and_then(device_power_state);
            println!(
                "{}: type 0x{:X}, instance {:?}, power D{:?}",
                a.name,
                k.adapter_type(),
                inst,
                state.map(|s| s - 1)
            );
            assert!(inst.is_some(), "PnP instance for {}", a.name);
            assert_eq!(state, Some(1), "{} should be in D0 on a desktop", a.name);
        }
    }
}
