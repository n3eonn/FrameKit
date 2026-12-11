//! Laptop sensors from the manufacturer's firmware interface: CPU/GPU temperature and fan
//! RPM on gaming laptops, where Windows itself reports neither.
//!
//! Every path is a firmware *getter* exposed through ACPI-WMI (inbox `wmiacpi.sys`), except
//! ASUS, whose firmware is reached through `\\.\ATKACPI` from ASUS's preinstalled system
//! driver (the same call G-Helper uses). FrameKit never calls a setter: each vendor's
//! methods and operation codes are allow-listed below and checked before every call
//! (setters change fan curves, power modes or charge limits and are never needed here).
//!
//! References: Linux `msi-wmi-platform`, `lenovo-wmi-*`, `asus-wmi`, `acer-wmi`,
//! `alienware-wmi-wmax`, `hp-wmi`; LenovoLegionToolkit, G-Helper, OmenMon.
//!
//! Each vendor is only probed when the SMBIOS system manufacturer matches, so a firmware
//! interface that happens to share a GUID with another vendor's is never called.

use framekit_core::metrics::{Availability, Unit};
use windows::Win32::System::Wmi::IWbemServices;

use crate::providers::{Kind, Reading};
use crate::wmi::{self, Arg};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Maker {
    Msi,
    Lenovo,
    Asus,
    Acer,
    Dell,
    Hp,
    Other,
}

impl Maker {
    pub fn from_manufacturer(m: &str) -> Self {
        let m = m.to_ascii_lowercase();
        if m.contains("micro-star") || m.starts_with("msi") {
            Maker::Msi
        } else if m.contains("lenovo") {
            Maker::Lenovo
        } else if m.contains("asustek") || m.starts_with("asus") {
            Maker::Asus
        } else if m.starts_with("acer") {
            Maker::Acer
        } else if m.starts_with("dell") || m.contains("alienware") {
            Maker::Dell
        } else if m.starts_with("hp") || m.contains("hewlett") {
            Maker::Hp
        } else {
            Maker::Other
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Maker::Msi => "MSI",
            Maker::Lenovo => "Lenovo",
            Maker::Asus => "ASUS",
            Maker::Acer => "Acer",
            Maker::Dell => "Dell / Alienware",
            Maker::Hp => "HP",
            Maker::Other => "Other",
        }
    }
}

/// `(class, method)` pairs FrameKit may call. Getters only.
pub const ALLOWED_METHODS: &[(&str, &str)] = &[
    ("MSI_ACPI", "Get_WMI"),
    ("MSI_ACPI", "Get_EC"),
    ("MSI_ACPI", "Get_Temperature"),
    ("MSI_ACPI", "Get_Fan"),
    ("LENOVO_OTHER_METHOD", "GetFeatureValue"),
    ("LENOVO_FAN_METHOD", "Fan_GetCurrentSensorTemperature"),
    ("LENOVO_FAN_METHOD", "Fan_GetCurrentFanSpeed"),
    ("LENOVO_GAMEZONE_DATA", "GetCPUTemp"),
    ("LENOVO_GAMEZONE_DATA", "GetGPUTemp"),
    ("AcerGamingFunction", "GetGamingSysInfo"),
    ("AWCCWmiMethodFunction", "Thermal_Information"),
    ("hpqBIntM", "hpqBIOSInt128"),
];

/// Lenovo `GetFeatureValue` ids: CPU temp, GPU temp, CPU fan, GPU fan.
pub const LENOVO_FEATURES: [u32; 4] = [0x0504_0000, 0x0505_0000, 0x0403_0001, 0x0403_0002];
/// Dell AWCC `Thermal_Information` operations: counts, resource id, temperature, fan RPM.
pub const DELL_OPS: [u8; 4] = [0x02, 0x03, 0x04, 0x05];
/// HP BIOS `CommandType`s: fan count (0x10) and fan levels (0x2D).
pub const HP_QUERIES: [u32; 2] = [0x10, 0x2D];
/// ASUS ATK `DSTS` (device status) devices: CPU fan, GPU fan, mid fan, CPU temp, GPU temp.
pub const ASUS_DEVICES: [u32; 5] = [0x0011_0013, 0x0011_0014, 0x0011_0031, 0x0012_0094, 0x0012_0097];
const ASUS_DSTS: u32 = 0x5354_5344;
const ASUS_IOCTL: u32 = 0x0022_240C;
const HP_SIGN: [u8; 4] = *b"SECU";
const HP_COMMAND_DEFAULT: u32 = 0x20008;

pub fn method_allowed(class: &str, method: &str) -> bool {
    ALLOWED_METHODS.iter().any(|(c, m)| *c == class && *m == method)
}

// ------------------------------------------------------------------ decoders (pure)

fn temp(v: f64) -> Option<f64> {
    (1.0..125.0).contains(&v).then_some(v)
}

fn rpm(v: f64) -> Option<f64> {
    (0.0..12_000.0).contains(&v).then_some(v)
}

/// MSI `Get_Temperature(0)`: status byte, then CPU and GPU °C.
pub fn msi_temps(out: &[u8]) -> Option<(Option<f64>, Option<f64>)> {
    if out.len() < 3 || out[0] == 0 {
        return None;
    }
    Some((temp(out[1] as f64), temp(out[2] as f64)))
}

/// MSI `Get_Fan(0)`: status byte, then up to four big-endian tachometer values;
/// RPM = 480000 / value, 0 = stopped. Slots after the first two are only reported when
/// they turn.
pub fn msi_fans(out: &[u8]) -> Option<Vec<Option<f64>>> {
    if out.len() < 5 || out[0] == 0 {
        return None;
    }
    let mut v = Vec::new();
    for i in 0..4 {
        let Some(b) = out.get(1 + i * 2..3 + i * 2) else { break };
        let raw = u16::from_be_bytes([b[0], b[1]]);
        let r = if raw == 0 { Some(0.0) } else { rpm(480_000.0 / raw as f64) };
        if i >= 2 && raw == 0 {
            break;
        }
        v.push(r);
    }
    Some(v)
}

/// ASUS `DSTS`: the result carries a "present" flag at 0x10000. Fans report hundreds of
/// RPM in the low word; temperatures report °C.
pub fn asus_value(raw: i32, fan: bool) -> Option<f64> {
    let raw = raw as u32;
    if raw & 0x0001_0000 == 0 && !fan {
        return None;
    }
    let v = raw & 0xFFFF;
    if fan {
        (v <= 120).then_some(v as f64 * 100.0)
    } else {
        temp(v as f64)
    }
}

/// Acer `GetGamingSysInfo` result: status in bits 7:0 (0 = ok), value in bits 23:8.
pub fn acer_reading(out: u64) -> Option<u64> {
    (out & 0xFF == 0).then_some((out >> 8) & 0xFFFF)
}

/// Acer supported-sensor bitmap (bits 39:24 of the query-0 result): bit `id - 1`.
pub fn acer_supported(out: u64, sensor: u8) -> bool {
    out & 0xFF == 0 && sensor >= 1 && ((out >> 24) & 0xFFFF) & (1 << (sensor - 1)) != 0
}

/// Dell AWCC `Thermal_Information` failure codes.
pub fn dell_ok(v: u32) -> Option<u32> {
    (v != 0xFFFF_FFFF && v != 0xFFFF_FFFE).then_some(v)
}

/// HP `0x2D` fan levels: hundreds of RPM per fan (CPU, GPU).
pub fn hp_fans(rc: u32, data: &[u8]) -> Option<(f64, f64)> {
    (rc == 0 && data.len() >= 2).then(|| (data[0] as f64 * 100.0, data[1] as f64 * 100.0))
}

// ------------------------------------------------------------------ live access

enum Path {
    /// MSI: instance path and the embedded input class (e.g. `Package_32`).
    Msi {
        path: String,
        param: String,
        class: String,
    },
    Lenovo {
        other: Option<String>,
        fan: Option<String>,
        gamezone: Option<String>,
    },
    Asus,
    Acer {
        path: String,
        supported: u64,
    },
    Dell {
        path: String,
        fans: Vec<u8>,
    },
    Hp {
        path: String,
    },
}

pub struct LaptopSensors {
    pub maker: Maker,
    pub product: String,
    svc: Option<IWbemServices>,
    path: Option<Path>,
    pub status: Availability,
    next_try: f64,
    next_poll: f64,
    cache: Vec<Reading>,
}

unsafe impl Send for LaptopSensors {}

fn reg_bios(value: &str) -> String {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let key = crate::util::Wide::new("HARDWARE\\DESCRIPTION\\System\\BIOS");
    let val = crate::util::Wide::new(value);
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
        return String::new();
    }
    crate::util::from_wide(&buf).trim().to_string()
}

/// True when the machine has a system battery (laptops, handhelds); used so desktop
/// boards from the same makers are never probed.
fn is_portable() -> bool {
    crate::power::read_battery().is_some()
}

fn denied(e: &windows::core::Error) -> bool {
    let c = wmi::code(e);
    c == wmi::E_ACCESS_DENIED || c == windows::Win32::Foundation::E_ACCESSDENIED.0
}

impl LaptopSensors {
    pub fn new() -> Self {
        let manufacturer = reg_bios("SystemManufacturer");
        let product = reg_bios("SystemProductName");
        let maker = if is_portable() {
            Maker::from_manufacturer(&manufacturer)
        } else {
            Maker::Other
        };
        Self {
            maker,
            product,
            svc: None,
            path: None,
            status: Availability::Unsupported("Not a supported laptop".into()),
            next_try: f64::NEG_INFINITY,
            next_poll: f64::NEG_INFINITY,
            cache: Vec::new(),
        }
    }

    /// Like `new`, but for the given maker regardless of the battery check (diagnostics).
    pub fn for_maker(maker: Maker) -> Self {
        Self { maker, ..Self::new() }
    }

    /// The SMBIOS system manufacturer and product name.
    pub fn system() -> (String, String) {
        (reg_bios("SystemManufacturer"), reg_bios("SystemProductName"))
    }

    pub fn applies(&self) -> bool {
        self.maker != Maker::Other
    }

    fn call(&self, path: &str, class: &str, method: &str, args: &[(&str, Arg)]) -> windows::core::Result<windows::Win32::System::Wmi::IWbemClassObject> {
        if !method_allowed(class, method) {
            return Err(windows::core::Error::from_hresult(windows::Win32::Foundation::E_ACCESSDENIED));
        }
        let svc = self
            .svc
            .as_ref()
            .ok_or_else(|| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))?;
        wmi::exec(svc, path, class, method, args)
    }

    /// Finds the vendor's interface. `Err` explains why there is none.
    fn probe(&mut self) -> Result<Path, Availability> {
        if self.maker == Maker::Asus {
            return if asus_dsts(ASUS_DEVICES[3]).is_some() || asus_dsts(ASUS_DEVICES[0]).is_some() {
                Ok(Path::Asus)
            } else {
                Err(Availability::NeedsProvider(
                    "The ASUS system driver (\\\\.\\ATKACPI, installed with MyASUS / Armoury Crate) is not available.".into(),
                ))
            };
        }
        let svc = match wmi::connect("ROOT\\WMI") {
            Ok(s) => s,
            Err(e) => return Err(Availability::Unsupported(format!("WMI unavailable: {}", e.message()))),
        };
        self.svc = Some(svc.clone());
        let first = |class: &str| -> Result<Option<String>, Availability> {
            match wmi::instance_paths(&svc, class) {
                Ok(v) => Ok(v.into_iter().next()),
                Err(e) if denied(&e) => Err(Availability::NeedsElevation(format!(
                    "The {} firmware sensors need administrator rights. Restart FrameKit as administrator.",
                    self.maker.name()
                ))),
                Err(_) => Ok(None),
            }
        };
        match self.maker {
            Maker::Msi => {
                let Some(path) = first("MSI_ACPI")? else {
                    return Err(Availability::NeedsProvider(
                        "MSI's firmware interface is not registered. It is registered by MSI Center (or Dragon Center); install it once (it can be uninstalled afterwards).".into(),
                    ));
                };
                let inputs = wmi::method_inputs(&svc, "MSI_ACPI", "Get_WMI").unwrap_or_default();
                let Some((param, class)) = inputs.into_iter().find_map(|(n, t)| t.strip_prefix("object:").map(|c| (n, c.to_string()))) else {
                    return Err(Availability::Unsupported("Unexpected MSI_ACPI method signature".into()));
                };
                let p = Path::Msi { path, param, class };
                let version = self.msi_call(&p, "Get_WMI", 0).map_err(|e| {
                    if denied(&e) {
                        Availability::NeedsElevation("MSI firmware sensors need administrator rights. Restart FrameKit as administrator.".into())
                    } else {
                        Availability::Unsupported(format!("MSI firmware did not answer: {}", e.message()))
                    }
                })?;
                if version.first().copied().unwrap_or(0) == 0 || version.get(1).copied().unwrap_or(0) < 2 {
                    return Err(Availability::Unsupported(
                        "This MSI laptop uses the older (pre-2020) firmware interface, which FrameKit does not read yet. HWiNFO reads it.".into(),
                    ));
                }
                Ok(p)
            }
            Maker::Lenovo => {
                let other = first("LENOVO_OTHER_METHOD")?;
                let fan = first("LENOVO_FAN_METHOD")?;
                let gamezone = first("LENOVO_GAMEZONE_DATA")?;
                if other.is_none() && fan.is_none() && gamezone.is_none() {
                    return Err(Availability::Unsupported(
                        "No Lenovo gaming firmware interface (Legion / LOQ / IdeaPad Gaming only)".into(),
                    ));
                }
                Ok(Path::Lenovo { other, fan, gamezone })
            }
            Maker::Acer => {
                let Some(path) = first("AcerGamingFunction")? else {
                    return Err(Availability::Unsupported("No Acer gaming firmware interface (Predator / Nitro only)".into()));
                };
                let supported = self.acer_query(&path, 0).unwrap_or(0);
                if !(1..=10).any(|id| acer_supported(supported, id)) {
                    return Err(Availability::Unsupported("This Acer firmware reports no sensors".into()));
                }
                Ok(Path::Acer { path, supported })
            }
            Maker::Dell => {
                let Some(path) = first("AWCCWmiMethodFunction")? else {
                    return Err(Availability::Unsupported("No Alienware/Dell G firmware interface".into()));
                };
                let counts = self.dell_op(&path, 0x02, 0).unwrap_or(0);
                let n_fans = (counts & 0xFF) as u8;
                let fans = (0..n_fans.min(8))
                    .filter_map(|i| self.dell_op(&path, 0x03, i).map(|id| (id & 0xFF) as u8))
                    .collect();
                Ok(Path::Dell { path, fans })
            }
            Maker::Hp => {
                let Some(path) = first("hpqBIntM")? else {
                    return Err(Availability::Unsupported("No HP BIOS WMI interface".into()));
                };
                Ok(Path::Hp { path })
            }
            Maker::Asus | Maker::Other => Err(Availability::Unsupported("Not a supported laptop".into())),
        }
    }

    fn msi_call(&self, p: &Path, method: &str, sub: u8) -> windows::core::Result<Vec<u8>> {
        let Path::Msi { path, param, class } = p else {
            return Err(windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL));
        };
        let svc = self
            .svc
            .as_ref()
            .ok_or_else(|| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))?;
        let data = wmi::spawn(svc, class)?;
        let mut bytes = vec![0u8; 32];
        bytes[0] = sub;
        wmi::put(&data, "Bytes", &Arg::Bytes(bytes))?;
        let out = self.call(path, "MSI_ACPI", method, &[(param.as_str(), Arg::Object(data))])?;
        let obj = wmi::get_object(&out, param).ok_or_else(|| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))?;
        wmi::get_bytes(&obj, "Bytes").ok_or_else(|| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))
    }

    fn acer_query(&self, path: &str, input: u32) -> Option<u64> {
        let out = self
            .call(path, "AcerGamingFunction", "GetGamingSysInfo", &[("gmInput", Arg::U32(input))])
            .ok()?;
        wmi::get_u64(&out, "gmOutput")
    }

    fn dell_op(&self, path: &str, op: u8, arg: u8) -> Option<u32> {
        if !DELL_OPS.contains(&op) {
            return None;
        }
        let packed = op as u32 | (arg as u32) << 8;
        let out = self
            .call(path, "AWCCWmiMethodFunction", "Thermal_Information", &[("arg2", Arg::U32(packed))])
            .ok()?;
        dell_ok(wmi::get_u64(&out, "argr")? as u32)
    }

    fn hp_query(&self, path: &str, command_type: u32) -> Option<(u32, Vec<u8>)> {
        if !HP_QUERIES.contains(&command_type) {
            return None;
        }
        let svc = self.svc.as_ref()?;
        let input = wmi::spawn(svc, "hpqBDataIn").ok()?;
        wmi::put(&input, "Sign", &Arg::Bytes(HP_SIGN.to_vec())).ok()?;
        wmi::put(&input, "Command", &Arg::U32(HP_COMMAND_DEFAULT)).ok()?;
        wmi::put(&input, "CommandType", &Arg::U32(command_type)).ok()?;
        wmi::put(&input, "Size", &Arg::U32(4)).ok()?;
        wmi::put(&input, "hpqBData", &Arg::Bytes(vec![0; 4])).ok()?;
        let out = self.call(path, "hpqBIntM", "hpqBIOSInt128", &[("InData", Arg::Object(input))]).ok()?;
        let data = wmi::get_object(&out, "OutData")?;
        let rc = wmi::get_u64(&data, "rwReturnCode")? as u32;
        Some((rc, wmi::get_bytes(&data, "Data").unwrap_or_default()))
    }

    fn lenovo_u32(&self, path: &str, class: &str, method: &str, arg: Option<(&str, u32)>, out_name: &str) -> Option<u32> {
        if class == "LENOVO_OTHER_METHOD" && !arg.is_some_and(|(_, v)| LENOVO_FEATURES.contains(&v)) {
            return None;
        }
        let args: Vec<(&str, Arg)> = arg.map(|(n, v)| vec![(n, Arg::U32(v))]).unwrap_or_default();
        let out = self.call(path, class, method, &args).ok()?;
        wmi::get_u64(&out, out_name).map(|v| v as u32)
    }

    /// Reads the sensors; `(cpu temp, gpu temp, cpu fan, gpu fan, other fans)`.
    fn read(&self, p: &Path) -> Result<Vec<(&'static str, String, Kind, f64)>, windows::core::Error> {
        let mut v: Vec<(&'static str, String, Kind, f64)> = Vec::new();
        let mut push = |id: &'static str, label: &str, kind: Kind, val: Option<f64>| {
            if let Some(x) = val {
                v.push((id, label.to_string(), kind, x));
            }
        };
        match p {
            Path::Msi { .. } => {
                let t = self.msi_call(p, "Get_Temperature", 0)?;
                if let Some((c, g)) = msi_temps(&t) {
                    push("cpu_temp", "CPU", Kind::Temp, c);
                    push("gpu_temp", "GPU", Kind::Temp, g);
                }
                let f = self.msi_call(p, "Get_Fan", 0)?;
                for (i, r) in msi_fans(&f).unwrap_or_default().into_iter().enumerate() {
                    let (id, label) = match i {
                        0 => ("fan_cpu", "CPU fan"),
                        1 => ("fan_gpu", "GPU fan"),
                        2 => ("fan_3", "Fan 3"),
                        _ => ("fan_4", "Fan 4"),
                    };
                    push(id, label, Kind::Fan, r);
                }
            }
            Path::Lenovo { other, fan, gamezone } => {
                let mut cpu = None;
                let mut gpu = None;
                let mut fans = [None, None];
                if let Some(path) = other {
                    let f = |id| {
                        self.lenovo_u32(path, "LENOVO_OTHER_METHOD", "GetFeatureValue", Some(("IDs", id)), "Value")
                            .map(|x| x as f64)
                    };
                    cpu = f(LENOVO_FEATURES[0]).and_then(temp);
                    gpu = f(LENOVO_FEATURES[1]).and_then(temp);
                    fans = [f(LENOVO_FEATURES[2]).and_then(rpm), f(LENOVO_FEATURES[3]).and_then(rpm)];
                }
                if let Some(path) = fan {
                    let t = |id| {
                        self.lenovo_u32(
                            path,
                            "LENOVO_FAN_METHOD",
                            "Fan_GetCurrentSensorTemperature",
                            Some(("SensorID", id)),
                            "CurrentSensorTemperature",
                        )
                        .and_then(|x| temp(x as f64))
                    };
                    let s = |id| {
                        self.lenovo_u32(path, "LENOVO_FAN_METHOD", "Fan_GetCurrentFanSpeed", Some(("FanID", id)), "CurrentFanSpeed")
                            .and_then(|x| rpm(x as f64))
                    };
                    cpu = cpu.or_else(|| t(3));
                    gpu = gpu.or_else(|| t(4));
                    fans = [fans[0].or_else(|| s(0)), fans[1].or_else(|| s(1))];
                }
                if let Some(path) = gamezone {
                    cpu = cpu.or_else(|| {
                        self.lenovo_u32(path, "LENOVO_GAMEZONE_DATA", "GetCPUTemp", None, "Data")
                            .and_then(|x| temp(x as f64))
                    });
                    gpu = gpu.or_else(|| {
                        self.lenovo_u32(path, "LENOVO_GAMEZONE_DATA", "GetGPUTemp", None, "Data")
                            .and_then(|x| temp(x as f64))
                    });
                }
                push("cpu_temp", "CPU", Kind::Temp, cpu);
                push("gpu_temp", "GPU", Kind::Temp, gpu);
                push("fan_cpu", "CPU fan", Kind::Fan, fans[0]);
                push("fan_gpu", "GPU fan", Kind::Fan, fans[1]);
            }
            Path::Asus => {
                push("cpu_temp", "CPU", Kind::Temp, asus_dsts(ASUS_DEVICES[3]).and_then(|r| asus_value(r, false)));
                push("gpu_temp", "GPU", Kind::Temp, asus_dsts(ASUS_DEVICES[4]).and_then(|r| asus_value(r, false)));
                push("fan_cpu", "CPU fan", Kind::Fan, asus_dsts(ASUS_DEVICES[0]).and_then(|r| asus_value(r, true)));
                push("fan_gpu", "GPU fan", Kind::Fan, asus_dsts(ASUS_DEVICES[1]).and_then(|r| asus_value(r, true)));
                push(
                    "fan_3",
                    "Mid fan",
                    Kind::Fan,
                    asus_dsts(ASUS_DEVICES[2]).and_then(|r| asus_value(r, true)).filter(|r| *r > 0.0),
                );
            }
            Path::Acer { path, supported } => {
                for (id, sensor, label, kind) in [
                    ("cpu_temp", 0x01u8, "CPU", Kind::Temp),
                    ("gpu_temp", 0x0A, "GPU", Kind::Temp),
                    ("fan_cpu", 0x02, "CPU fan", Kind::Fan),
                    ("fan_gpu", 0x06, "GPU fan", Kind::Fan),
                ] {
                    if !acer_supported(*supported, sensor) {
                        continue;
                    }
                    let val = self.acer_query(path, 0x0001 | (sensor as u32) << 8).and_then(acer_reading).map(|x| x as f64);
                    push(id, label, kind, if kind == Kind::Temp { val.and_then(temp) } else { val.and_then(rpm) });
                }
            }
            Path::Dell { path, fans } => {
                push("cpu_temp", "CPU", Kind::Temp, self.dell_op(path, 0x04, 0x01).and_then(|x| temp(x as f64)));
                push("gpu_temp", "GPU", Kind::Temp, self.dell_op(path, 0x04, 0x06).and_then(|x| temp(x as f64)));
                for (i, fan) in fans.iter().enumerate() {
                    let (id, label) = match (*fan, i) {
                        (0x32, _) | (_, 0) => ("fan_cpu", "CPU fan"),
                        (0x33, _) | (_, 1) => ("fan_gpu", "GPU fan"),
                        (_, 2) => ("fan_3", "Fan 3"),
                        _ => ("fan_4", "Fan 4"),
                    };
                    push(id, label, Kind::Fan, self.dell_op(path, 0x05, *fan).and_then(|x| rpm(x as f64)));
                }
            }
            Path::Hp { path } => {
                if let Some((c, g)) = self.hp_query(path, 0x2D).and_then(|(rc, d)| hp_fans(rc, &d)) {
                    push("fan_cpu", "CPU fan", Kind::Fan, rpm(c));
                    push("fan_gpu", "GPU fan", Kind::Fan, rpm(g));
                }
                // Business models: a read-only numeric sensor class (temperatures, fans).
                if let Some(svc) = self.svc.as_ref() {
                    let _ = wmi::query(
                        svc,
                        "SELECT Name, SensorType, CurrentReading, UnitModifier FROM HPBIOS_BIOSNumericSensor",
                        |o| {
                            let (Some(name), Some(ty), Some(raw)) =
                                (wmi::get_string(o, "Name"), wmi::get_u64(o, "SensorType"), wmi::get_u64(o, "CurrentReading"))
                            else {
                                return;
                            };
                            let modifier = wmi::get_u64(o, "UnitModifier").map(|m| m as i32).unwrap_or(0);
                            let val = raw as f64 * 10f64.powi(modifier);
                            let lname = name.to_ascii_lowercase();
                            // CIM SensorType: 2 = temperature, 5 = tachometer.
                            if ty == 2 && lname.contains("cpu") {
                                push("cpu_temp", "CPU", Kind::Temp, temp(val));
                            } else if ty == 5 && lname.contains("cpu") {
                                push("fan_cpu", "CPU fan", Kind::Fan, rpm(val));
                            }
                        },
                    );
                }
            }
        }
        Ok(v)
    }

    pub fn poll(&mut self, now: f64, cpu_device: &str, out: &mut Vec<Reading>) {
        if !self.applies() {
            return;
        }
        if self.path.is_none() {
            if now < self.next_try {
                return;
            }
            self.next_try = now + 30.0;
            let before = self.status.clone();
            match self.probe() {
                Ok(p) => {
                    self.path = Some(p);
                    self.status = Availability::Available;
                }
                Err(a) => self.status = a,
            }
            if self.status != before {
                crate::util::log(format!("Laptop sensors ({} {}): {:?}", self.maker.name(), self.product, self.status));
            }
        }
        // Firmware calls are slow and not reentrant: every 2 s at most, cached in between.
        if let Some(p) = self.path.take() {
            if now >= self.next_poll {
                self.next_poll = now + 2.0;
                match self.read(&p) {
                    Ok(vals) => {
                        let source = match self.maker {
                            Maker::Msi => "MSI firmware (WMI)",
                            Maker::Lenovo => "Lenovo firmware (WMI)",
                            Maker::Asus => "ASUS firmware (ATKACPI)",
                            Maker::Acer => "Acer firmware (WMI)",
                            Maker::Dell => "Alienware/Dell firmware (WMI)",
                            Maker::Hp => "HP firmware (WMI)",
                            Maker::Other => "laptop firmware",
                        };
                        self.cache = vals
                            .into_iter()
                            .map(|(id, label, kind, value)| Reading {
                                id: format!("hw.laptop.{id}"),
                                // "CPU …" so `providers::pick` matches it for cpu.temp.
                                device: if id.starts_with("cpu") || id == "fan_cpu" {
                                    format!("CPU ({cpu_device})")
                                } else {
                                    format!("{} laptop", self.maker.name())
                                },
                                label: if id == "cpu_temp" { "CPU (laptop sensor)".into() } else { label },
                                kind,
                                unit: if kind == Kind::Temp { Unit::Celsius } else { Unit::Rpm },
                                value,
                                source,
                            })
                            .collect();
                    }
                    Err(e) => {
                        crate::util::log(format!("Laptop sensor read failed: {}", e.message()));
                        if denied(&e) {
                            self.status = Availability::NeedsElevation(format!("The {} firmware sensors need administrator rights.", self.maker.name()));
                        }
                        self.cache.clear();
                        self.next_try = now + 30.0;
                        return; // drop the path; probe again later
                    }
                }
            }
            self.path = Some(p);
        }
        out.extend(self.cache.iter().cloned());
    }
}

impl Default for LaptopSensors {
    fn default() -> Self {
        Self::new()
    }
}

/// One ASUS `DSTS` (device status) read through the ATK driver; `None` when the driver or
/// the device is absent. Only the allow-listed device ids are ever passed.
fn asus_dsts(device: u32) -> Option<i32> {
    use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
    use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
    use windows::Win32::System::IO::DeviceIoControl;
    if !ASUS_DEVICES.contains(&device) {
        return None;
    }
    let h = unsafe {
        CreateFileW(
            windows::core::w!("\\\\.\\ATKACPI"),
            (GENERIC_READ | GENERIC_WRITE).0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
    }
    .ok()?;
    let h = crate::util::OwnedHandle(h);
    let mut inbuf = [0u8; 16];
    inbuf[0..4].copy_from_slice(&ASUS_DSTS.to_le_bytes());
    inbuf[4..8].copy_from_slice(&8u32.to_le_bytes());
    inbuf[8..12].copy_from_slice(&device.to_le_bytes());
    let mut outbuf = [0u8; 16];
    let mut n = 0u32;
    unsafe {
        DeviceIoControl(
            h.0,
            ASUS_IOCTL,
            Some(inbuf.as_ptr() as *const _),
            16,
            Some(outbuf.as_mut_ptr() as *mut _),
            16,
            Some(&mut n),
            None,
        )
    }
    .ok()?;
    Some(i32::from_le_bytes(outbuf[0..4].try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_getters_are_allowed() {
        for (class, method) in ALLOWED_METHODS {
            let m = method.to_ascii_lowercase();
            assert!(!m.starts_with("set") && !m.contains("_set") && !m.contains("control"), "{class}.{method}");
        }
        // MSI: getters are the odd method ids; their Set_* twins must never appear.
        for m in [
            "Set_EC",
            "Set_Fan",
            "Set_Temperature",
            "Set_Data",
            "Set_Device",
            "Set_AP",
            "Set_Power",
            "Set_WMI",
            "Get_Debug",
            "Get_Data",
        ] {
            assert!(!method_allowed("MSI_ACPI", m), "{m}");
        }
        assert!(!method_allowed("AWCCWmiMethodFunction", "Thermal_Control"));
        assert!(!method_allowed("hpqBIntM", "hpqBIOSInt0"));
        // HP: 0x2E sets the fan levels, 0x1A/0x27 change modes.
        assert!(!HP_QUERIES.contains(&0x2E) && !HP_QUERIES.contains(&0x1A) && !HP_QUERIES.contains(&0x27));
        // Dell: only read operations.
        assert!(DELL_OPS.iter().all(|op| (0x02..=0x05).contains(op)));
        // ASUS: the method is DSTS ("device status", read); never DEVS (set).
        assert_eq!(ASUS_DSTS.to_le_bytes(), *b"DSTS");
    }

    #[test]
    fn makers() {
        assert_eq!(Maker::from_manufacturer("Micro-Star International Co., Ltd."), Maker::Msi);
        assert_eq!(Maker::from_manufacturer("LENOVO"), Maker::Lenovo);
        assert_eq!(Maker::from_manufacturer("ASUSTeK COMPUTER INC."), Maker::Asus);
        assert_eq!(Maker::from_manufacturer("Acer"), Maker::Acer);
        assert_eq!(Maker::from_manufacturer("Alienware"), Maker::Dell);
        assert_eq!(Maker::from_manufacturer("Dell Inc."), Maker::Dell);
        assert_eq!(Maker::from_manufacturer("HP"), Maker::Hp);
        assert_eq!(Maker::from_manufacturer("Gigabyte Technology Co., Ltd."), Maker::Other);
    }

    #[test]
    fn decoders() {
        // MSI: status, CPU 68 °C, GPU 61 °C.
        assert_eq!(msi_temps(&[1, 68, 61, 0]), Some((Some(68.0), Some(61.0))));
        assert_eq!(msi_temps(&[0, 68, 61]), None, "status 0 = failure");
        assert_eq!(msi_temps(&[1, 70, 0]), Some((Some(70.0), None)), "dGPU off reads 0");
        // MSI fans: 480000 / 0x0078 (120) = 4000 RPM; second fan stopped.
        let f = msi_fans(&[1, 0x00, 0x78, 0x00, 0x00, 0, 0, 0, 0]).unwrap();
        assert_eq!(f, vec![Some(4000.0), Some(0.0)]);
        // ASUS: present flag + 42 °C; fan 35 -> 3500 RPM.
        assert_eq!(asus_value(0x0001_002A, false), Some(42.0));
        assert_eq!(asus_value(0x0000_002A, false), None);
        assert_eq!(asus_value(0x0001_0023, true), Some(3500.0));
        assert_eq!(asus_value(0x0001_00FF, true), None);
        // Acer: status 0, value 0x0F3C (3900) in bits 23:8.
        assert_eq!(acer_reading(0x0F3C << 8), Some(3900));
        assert_eq!(acer_reading((0x0F3C << 8) | 1), None);
        let supported = (0b10_0010_0011u64) << 24; // ids 1, 2, 6, 10
        assert!(acer_supported(supported, 1) && acer_supported(supported, 2) && acer_supported(supported, 6) && acer_supported(supported, 10));
        assert!(!acer_supported(supported, 3));
        assert_eq!(dell_ok(0xFFFF_FFFF), None);
        assert_eq!(dell_ok(55), Some(55));
        assert_eq!(hp_fans(0, &[0x21, 0x2A, 0]), Some((3300.0, 4200.0)));
        assert_eq!(hp_fans(3, &[0x21, 0x2A]), None);
    }

    #[test]
    fn desktop_is_not_probed() {
        let mut l = LaptopSensors::new();
        let mut out = Vec::new();
        l.poll(0.0, "CPU", &mut out);
        println!("maker {:?} product {:?} status {:?}", l.maker, l.product, l.status);
        if crate::power::read_battery().is_none() {
            assert!(!l.applies());
            assert!(out.is_empty());
        }
    }
}
