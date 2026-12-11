//! CPU temperature and power through PawnIO, the signed, scriptable kernel driver that
//! LibreHardwareMonitor uses (https://pawnio.eu). FrameKit ships no driver of its own.
//!
//! PawnIO runs small signed modules; FrameKit uses the official `AMDFamily17` (Zen 1–5,
//! families 17h–1Ah) and `IntelMSR` modules, which only allow-list read access to the
//! thermal and RAPL registers used here. Formulas follow LibreHardwareMonitor's
//! `Amd17Cpu.cs` / `IntelCpu.cs` (and Linux `k10temp`).
//!
//! Requirements: the PawnIO driver installed, the two module files present, and an
//! elevated FrameKit process.

use std::path::PathBuf;

use framekit_core::metrics::Unit;
use windows::core::HSTRING;
use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use windows::Win32::System::IO::DeviceIoControl;

use crate::providers::{Kind, Reading};
use crate::util::{sha256_hex, OwnedHandle};

const DEVICE_TYPE: u32 = 41394 << 16;
const IOCTL_PIO_LOAD_BINARY: u32 = DEVICE_TYPE | (0x821 << 2);
const IOCTL_PIO_EXECUTE_FN: u32 = DEVICE_TYPE | (0x841 << 2);
const FN_NAME_LENGTH: usize = 32;

pub const MODULES_RELEASE: &str = "0.2.12";
pub const MODULES_URL: &str = "https://github.com/namazso/PawnIO.Modules/releases/download/0.2.12/release_0_2_12.zip";
pub const DRIVER_RELEASE: &str = "2.2.0";
const DRIVER_URL: &str = "https://github.com/namazso/PawnIO.Setup/releases/download/2.2.0/PawnIO_setup.exe";
const DRIVER_SHA256: &str = "1f519a22e47187f70a1379a48ca604981c4fcf694f4e65b734aaa74a9fba3032";

/// One PawnIO executor with one loaded module.
pub struct PawnIo {
    dev: OwnedHandle,
}

unsafe impl Send for PawnIo {}

impl PawnIo {
    pub fn open(module: &[u8]) -> Result<Self, String> {
        let path = HSTRING::from(r"\\?\GLOBALROOT\Device\PawnIO");
        let h = unsafe {
            CreateFileW(
                &path,
                (GENERIC_READ | GENERIC_WRITE).0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        }
        .map_err(|e| match e.code().0 as u32 {
            0x80070002 | 0x80070003 => "PawnIO driver is not installed".to_string(),
            0x80070005 => "PawnIO needs FrameKit to run as administrator".to_string(),
            _ => format!("PawnIO unavailable: {}", e.message()),
        })?;
        let me = Self { dev: OwnedHandle(h) };
        let mut ret = 0u32;
        unsafe {
            DeviceIoControl(
                me.dev.0,
                IOCTL_PIO_LOAD_BINARY,
                Some(module.as_ptr() as *const _),
                module.len() as u32,
                None,
                0,
                Some(&mut ret),
                None,
            )
        }
        .map_err(|e| format!("PawnIO rejected the module: {}", e.message()))?;
        Ok(me)
    }

    pub fn execute(&self, name: &str, input: &[u64], out_len: usize) -> Result<Vec<u64>, String> {
        let mut inbuf = vec![0u8; FN_NAME_LENGTH + input.len() * 8];
        let n = name.len().min(FN_NAME_LENGTH - 1);
        inbuf[..n].copy_from_slice(&name.as_bytes()[..n]);
        for (i, v) in input.iter().enumerate() {
            inbuf[FN_NAME_LENGTH + i * 8..FN_NAME_LENGTH + i * 8 + 8].copy_from_slice(&v.to_le_bytes());
        }
        let mut out = vec![0u64; out_len];
        let mut ret = 0u32;
        unsafe {
            DeviceIoControl(
                self.dev.0,
                IOCTL_PIO_EXECUTE_FN,
                Some(inbuf.as_ptr() as *const _),
                inbuf.len() as u32,
                Some(out.as_mut_ptr() as *mut _),
                (out.len() * 8) as u32,
                Some(&mut ret),
                None,
            )
        }
        .map_err(|e| format!("{name}: {}", e.message()))?;
        Ok(out)
    }

    pub fn read_msr(&self, msr: u32) -> Result<u64, String> {
        Ok(self.execute("ioctl_read_msr", &[msr as u64], 1)?[0])
    }

    pub fn read_smn(&self, offset: u32) -> Result<u32, String> {
        Ok(self.execute("ioctl_read_smn", &[offset as u64], 1)?[0] as u32)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vendor {
    Amd { family: u32, model: u32 },
    Intel,
    Other,
}

pub fn cpu_vendor() -> Vendor {
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::__cpuid;
        let v = __cpuid(0);
        let mut id = [0u8; 12];
        id[..4].copy_from_slice(&v.ebx.to_le_bytes());
        id[4..8].copy_from_slice(&v.edx.to_le_bytes());
        id[8..].copy_from_slice(&v.ecx.to_le_bytes());
        let f = __cpuid(1).eax;
        let base_family = (f >> 8) & 0xF;
        let family = if base_family == 0xF { base_family + ((f >> 20) & 0xFF) } else { base_family };
        let model = ((f >> 4) & 0xF) | (((f >> 16) & 0xF) << 4);
        match &id {
            b"AuthenticAMD" => Vendor::Amd { family, model },
            b"GenuineIntel" => Vendor::Intel,
            _ => Vendor::Other,
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    Vendor::Other
}

/// Where module files are looked up: next to the executable, then `%APPDATA%\FrameKit\pawnio`.
pub fn module_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(d) = std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.join("pawnio"))) {
        v.push(d);
    }
    v.push(crate::util::app_dir().join("pawnio"));
    v
}

fn find_module(name: &str) -> Option<Vec<u8>> {
    module_dirs().iter().find_map(|d| find_in(d, name)).and_then(|p| std::fs::read(p).ok())
}

/// `dir/name`, or `dir/*/name` (release zips nest files in folders).
fn find_in(dir: &std::path::Path, name: &str) -> Option<PathBuf> {
    let direct = dir.join(name);
    if direct.is_file() {
        return Some(direct);
    }
    std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path().join(name)).find(|p| p.is_file())
}

/// True on Windows on ARM (also when FrameKit itself runs emulated as x64).
pub fn is_arm64_host() -> bool {
    use windows::Win32::System::SystemInformation::{IMAGE_FILE_MACHINE, IMAGE_FILE_MACHINE_ARM64};
    use windows::Win32::System::Threading::{GetCurrentProcess, IsWow64Process2};
    let (mut process, mut native) = (IMAGE_FILE_MACHINE::default(), IMAGE_FILE_MACHINE::default());
    unsafe { IsWow64Process2(GetCurrentProcess(), &mut process, Some(&mut native)) }.is_ok() && native == IMAGE_FILE_MACHINE_ARM64
}

fn reg_dword(key: &str, value: &str) -> Option<u32> {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD};
    let (k, v) = (HSTRING::from(key), HSTRING::from(value));
    let mut d = 0u32;
    let mut size = 4u32;
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &k,
            &v,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut d as *mut u32 as *mut _),
            Some(&mut size),
        )
    }
    .is_ok()
    .then_some(d)
}

/// Whether Memory integrity (HVCI, Windows Security → Core isolation) is on.
pub fn memory_integrity_on() -> bool {
    reg_dword(
        r"SYSTEM\CurrentControlSet\Control\DeviceGuard\Scenarios\HypervisorEnforcedCodeIntegrity",
        "Enabled",
    ) == Some(1)
}

/// Explains why an installed PawnIO driver is not running.
pub fn not_running_reason() -> String {
    let mut s = "PawnIO is installed but its driver is not running. Restart Windows once after installing it.".to_string();
    if memory_integrity_on() {
        s.push_str(
            " Memory integrity (Windows Security → Device security → Core isolation) is on; if the driver still does not start, Windows is blocking it there.",
        );
    }
    s
}

pub fn driver_installed() -> bool {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let key = HSTRING::from(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO");
    let val = HSTRING::from("DisplayVersion");
    let mut buf = [0u16; 64];
    let mut size = (buf.len() * 2) as u32;
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &key,
            &val,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
    }
    .is_ok()
}

/// RAII lock of the system-wide PCI config mutex shared with other monitoring tools.
struct PciLock(Option<windows::Win32::Foundation::HANDLE>);

impl PciLock {
    fn acquire() -> Self {
        unsafe {
            let Ok(m) = CreateMutexW(None, false, &HSTRING::from(r"Global\Access_PCI")) else {
                return Self(None);
            };
            let r = WaitForSingleObject(m, 10);
            if r == WAIT_OBJECT_0 || r == WAIT_ABANDONED {
                Self(Some(m))
            } else {
                let _ = windows::Win32::Foundation::CloseHandle(m);
                Self(None)
            }
        }
    }

    fn held(&self) -> bool {
        self.0.is_some()
    }
}

impl Drop for PciLock {
    fn drop(&mut self) {
        if let Some(m) = self.0 {
            unsafe {
                let _ = ReleaseMutex(m);
                let _ = windows::Win32::Foundation::CloseHandle(m);
            }
        }
    }
}

// AMD Zen (families 17h–1Ah).
const F17H_M01H_THM_TCON_CUR_TMP: u32 = 0x0005_9800;
const F17H_CCD_TEMP_VALID: u32 = 0x800;
const F17H_TEMP_RANGE_SEL_MASK: u32 = 0x80000;
const F17H_TEMP_TJ_SEL_MASK: u32 = 0x30000;
const AMD_MSR_PWR_UNIT: u32 = 0xC001_0299;
const AMD_MSR_PKG_ENERGY_STAT: u32 = 0xC001_029B;

// Intel.
const IA32_PACKAGE_THERM_STATUS: u32 = 0x1B1;
const IA32_TEMPERATURE_TARGET: u32 = 0x1A2;
const MSR_RAPL_POWER_UNIT: u32 = 0x606;
const MSR_PKG_ENERGY_STATUS: u32 = 0x611;

/// Converts the Zen THM_TCON_CUR_TMP register to °C (CUR_TEMP in bits 31:21, 0.125 °C
/// steps, −49 °C when the range-select flag is set).
pub fn zen_tctl(raw: u32) -> f64 {
    let offset_flag = raw & F17H_TEMP_RANGE_SEL_MASK != 0 || raw & F17H_TEMP_TJ_SEL_MASK == F17H_TEMP_TJ_SEL_MASK;
    let t = (raw >> 21) as f64 * 0.125;
    if offset_flag {
        t - 49.0
    } else {
        t
    }
}

/// Intel package temperature from IA32_PACKAGE_THERM_STATUS: TjMax minus the digital
/// readout in bits 22:16. Unlike the per-core IA32_THERM_STATUS this register has no
/// "reading valid" bit (bit 31 is reserved and reads 0), so none is checked.
pub fn intel_package_temp(status: u32, tjmax: f64) -> Option<f64> {
    let t = tjmax - ((status >> 16) & 0x7F) as f64;
    (t > 0.0 && t < 150.0).then_some(t)
}

/// Tctl → Tdie offset for the few models that report an inflated Tctl (k10temp table).
pub fn zen_tctl_offset(cpu_name: &str) -> f64 {
    if ["1600X", "1700X", "1800X"].iter().any(|m| cpu_name.contains(m)) {
        -20.0
    } else if cpu_name.contains("Threadripper 19") || cpu_name.contains("Threadripper 29") {
        -27.0
    } else if cpu_name.contains("2700X") {
        -10.0
    } else {
        0.0
    }
}

/// The first CCD temperature register and the number of CCD slots for a Zen CPU, keyed on
/// family *and* model exactly like Linux `k10temp_probe` (the same model number means
/// different parts in different families, e.g. 19h/44h Rembrandt vs 1Ah/44h Granite Ridge).
/// `None` for parts without CCD registers (e.g. Strix Point, Krackan, Strix Halo): those
/// still report Tctl.
pub fn zen_ccd_layout(family: u32, model: u32) -> Option<(u32, usize)> {
    let (offset, n) = match (family, model) {
        (0x17, 0x01 | 0x08 | 0x11 | 0x18) => (0x154, 4),
        (0x17, 0x31 | 0x47 | 0x60 | 0x68 | 0x71) => (0x154, 8),
        (0x17, 0xA0..=0xAF) => (0x300, 8),
        (0x19, 0x00..=0x01 | 0x08 | 0x21 | 0x50..=0x5F) => (0x154, 8),
        (0x19, 0x40..=0x4F) => (0x300, 8),
        (0x19, 0x60..=0x7F) => (0x308, 8),
        (0x19, 0x10..=0x1F | 0xA0..=0xAF) => (0x300, 12),
        (0x1A, 0x00..=0x1F) => (0x1F0, 16),
        (0x1A, 0x40..=0x4F) => (0x308, 8),
        _ => return None,
    };
    Some((F17H_M01H_THM_TCON_CUR_TMP + offset, n))
}

/// Converts a CCD temperature register to °C (k10temp: bits 10:0 in 0.125 °C steps minus
/// 49 °C), `None` when the CCD is absent (valid bit 11 clear, or an all-ones read).
pub fn zen_ccd(raw: u32) -> Option<f64> {
    if raw == u32::MAX || raw & F17H_CCD_TEMP_VALID == 0 {
        return None;
    }
    let t = (raw & 0x7FF) as f64 * 0.125 - 49.0;
    (t > -40.0 && t < 125.0).then_some(t)
}

pub struct CpuSensors {
    io: PawnIo,
    vendor: Vendor,
    cpu_name: String,
    energy_unit: f64,
    last_energy: Option<(f64, u32)>,
    tjmax: f64,
    ccd: Option<(u32, usize)>,
}

impl CpuSensors {
    /// Opens PawnIO with the right module for this CPU.
    pub fn new(cpu_name: &str) -> Result<Self, String> {
        if is_arm64_host() {
            return Err(
                "Windows on ARM: the PawnIO driver only exists for x64 PCs. CPU power comes from the Windows energy meter; for CPU temperature use HWiNFO"
                    .into(),
            );
        }
        if !driver_installed() {
            return Err("PawnIO driver is not installed".into());
        }
        let vendor = cpu_vendor();
        let module = match vendor {
            Vendor::Amd { family, .. } if (0x17..=0x1A).contains(&family) => "AMDFamily17.bin",
            Vendor::Amd { family, .. } => return Err(format!("AMD family {family:X}h is not supported (Zen or newer required)")),
            Vendor::Intel => "IntelMSR.bin",
            Vendor::Other => return Err("Unsupported CPU vendor".into()),
        };
        let blob = find_module(module).ok_or_else(|| format!("PawnIO module {module} is missing"))?;
        let io = PawnIo::open(&blob).map_err(|e| if e == "PawnIO driver is not installed" { not_running_reason() } else { e })?;
        let mut s = Self {
            io,
            vendor,
            cpu_name: cpu_name.to_string(),
            energy_unit: 0.0,
            last_energy: None,
            tjmax: 100.0,
            ccd: None,
        };
        match vendor {
            Vendor::Amd { family, model } => {
                let pu = s.io.read_msr(AMD_MSR_PWR_UNIT)? as u32;
                s.energy_unit = 0.5f64.powi(((pu >> 8) & 0x1F) as i32);
                s.ccd = zen_ccd_layout(family, model);
            }
            Vendor::Intel => {
                // The package temperature is required; RAPL energy (power) is optional.
                s.io.read_msr(IA32_PACKAGE_THERM_STATUS)?;
                if let Ok(pu) = s.io.read_msr(MSR_RAPL_POWER_UNIT) {
                    s.energy_unit = 1.0 / (1u64 << ((pu as u32 >> 8) & 0x1F)) as f64;
                }
                if let Ok(t) = s.io.read_msr(IA32_TEMPERATURE_TARGET) {
                    let v = ((t >> 16) & 0xFF) as f64;
                    if v > 0.0 {
                        s.tjmax = v;
                    }
                }
            }
            Vendor::Other => {}
        }
        Ok(s)
    }

    pub fn poll(&mut self, now: f64, out: &mut Vec<Reading>) -> Result<(), String> {
        let dev = self.cpu_name.clone();
        let mut push = |label: &str, id: &str, kind: Kind, unit: Unit, value: f64| {
            out.push(Reading {
                id: format!("hw.pawnio.{id}"),
                label: label.to_string(),
                device: dev.clone(),
                kind,
                unit,
                value,
                source: "PawnIO",
            });
        };
        match self.vendor {
            Vendor::Amd { .. } => {
                let lock = PciLock::acquire();
                if lock.held() {
                    let raw = self.io.read_smn(F17H_M01H_THM_TCON_CUR_TMP)?;
                    let t = zen_tctl(raw);
                    let off = zen_tctl_offset(&self.cpu_name);
                    if off < 0.0 {
                        push("CPU (Tctl)", "tctl", Kind::Temp, Unit::Celsius, t);
                        push("Core (Tctl/Tdie)", "tdie", Kind::Temp, Unit::Celsius, t + off);
                    } else {
                        push("Core (Tctl/Tdie)", "tctl", Kind::Temp, Unit::Celsius, t);
                    }
                    if let Some((base, n)) = self.ccd {
                        let mut temps = Vec::new();
                        for i in 0..n {
                            if let Ok(raw) = self.io.read_smn(base + i as u32 * 4) {
                                if let Some(c) = zen_ccd(raw) {
                                    push(&format!("CCD{} (Tdie)", i + 1), &format!("ccd{}", i + 1), Kind::Temp, Unit::Celsius, c);
                                    temps.push(c);
                                }
                            }
                        }
                        if temps.len() > 1 {
                            push(
                                "CCDs Max (Tdie)",
                                "ccdmax",
                                Kind::Temp,
                                Unit::Celsius,
                                temps.iter().copied().fold(f64::MIN, f64::max),
                            );
                        }
                    }
                }
                drop(lock);
                let e = self.io.read_msr(AMD_MSR_PKG_ENERGY_STAT)? as u32;
                if let Some(w) = self.power(now, e) {
                    push("Package", "power", Kind::Power, Unit::Watts, w);
                }
            }
            Vendor::Intel => {
                let st = self.io.read_msr(IA32_PACKAGE_THERM_STATUS)? as u32;
                if let Some(t) = intel_package_temp(st, self.tjmax) {
                    push("CPU Package", "package", Kind::Temp, Unit::Celsius, t);
                }
                // Some laptops lock RAPL; keep the temperature when energy is unreadable.
                if self.energy_unit > 0.0 {
                    if let Ok(e) = self.io.read_msr(MSR_PKG_ENERGY_STATUS) {
                        if let Some(w) = self.power(now, e as u32) {
                            push("CPU Package Power", "power", Kind::Power, Unit::Watts, w);
                        }
                    }
                }
            }
            Vendor::Other => {}
        }
        Ok(())
    }

    fn power(&mut self, now: f64, energy: u32) -> Option<f64> {
        let prev = self.last_energy.replace((now, energy));
        let (t0, e0) = prev?;
        let dt = now - t0;
        if dt < 0.01 {
            return None;
        }
        let delta = energy.wrapping_sub(e0) as f64;
        let w = self.energy_unit * delta / dt;
        (w.is_finite() && (0.0..2000.0).contains(&w)).then_some(w)
    }
}

/// Downloads the official signed PawnIO modules (LGPL-2.1) into `%APPDATA%\FrameKit\pawnio`
/// using the curl.exe and tar.exe that ship with Windows. Called only from an explicit
/// user action in Settings.
pub fn download_modules() -> Result<PathBuf, String> {
    use std::os::windows::process::CommandExt;
    let dir = crate::util::app_dir().join("pawnio");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let zip = dir.join(format!("PawnIO.Modules-{MODULES_RELEASE}.zip"));
    let ok = std::process::Command::new("curl.exe")
        .args(["-L", "--fail", "--silent", "--show-error", "-o"])
        .arg(&zip)
        .arg(MODULES_URL)
        .creation_flags(0x0800_0000)
        .output()
        .map_err(|e| format!("curl.exe: {e}"))?;
    if !ok.status.success() {
        return Err(format!("Download failed: {}", String::from_utf8_lossy(&ok.stderr).trim()));
    }
    // Extract into an empty folder (Windows' tar.exe refuses to overwrite existing files),
    // then keep only the modules FrameKit loads and the license.
    let tmp = dir.join("extract.tmp");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let ok = std::process::Command::new("tar.exe")
        .arg("-xf")
        .arg(&zip)
        .arg("-C")
        .arg(&tmp)
        .creation_flags(0x0800_0000)
        .output()
        .map_err(|e| format!("tar.exe: {e}"));
    let _ = std::fs::remove_file(&zip);
    let extracted = match ok {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => Err(format!("Extracting failed: {}", String::from_utf8_lossy(&o.stderr).trim())),
        Err(e) => Err(e),
    }
    .and_then(|()| {
        for name in ["AMDFamily17.bin", "IntelMSR.bin", "COPYING"] {
            if let Some(src) = find_in(&tmp, name) {
                std::fs::copy(&src, dir.join(name)).map_err(|e| format!("Saving {name} failed: {e}"))?;
            }
        }
        Ok(())
    });
    let _ = std::fs::remove_dir_all(&tmp);
    extracted?;
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.ends_with(".bin") && name != "AMDFamily17.bin" && name != "IntelMSR.bin" {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    if find_module("AMDFamily17.bin").is_none() && find_module("IntelMSR.bin").is_none() {
        return Err("The download did not contain the expected modules".into());
    }
    Ok(dir)
}

pub fn modules_present() -> bool {
    find_module("AMDFamily17.bin").is_some() || find_module("IntelMSR.bin").is_some()
}

/// Downloads the official signed PawnIO installer, checks it against the pinned SHA-256 and
/// starts it (with a UAC prompt when FrameKit is not elevated). The user confirms the
/// installation in the installer's own window. Blocking: call it off the UI thread.
///
/// winget is deliberately not used: on many PCs its source is broken or missing
/// (e.g. `0x8a15000f`, "data required by the source is missing").
pub fn start_driver_install() -> Result<(), String> {
    let setup = download_driver_installer()?;
    run_elevated(&setup)
}

pub fn download_driver_installer() -> Result<PathBuf, String> {
    use std::os::windows::process::CommandExt;
    let dir = crate::util::app_dir().join("pawnio");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let setup = dir.join(format!("PawnIO_setup-{DRIVER_RELEASE}.exe"));
    if std::fs::read(&setup).ok().is_some_and(|b| sha256_hex(&b).as_deref() == Some(DRIVER_SHA256)) {
        return Ok(setup);
    }
    let part = dir.join(format!("PawnIO_setup-{DRIVER_RELEASE}.part"));
    let out = std::process::Command::new("curl.exe")
        .args(["-L", "--fail", "--silent", "--show-error", "--retry", "2", "-o"])
        .arg(&part)
        .arg(DRIVER_URL)
        .creation_flags(0x0800_0000)
        .output()
        .map_err(|e| format!("curl.exe: {e}"))?;
    if !out.status.success() {
        let _ = std::fs::remove_file(&part);
        return Err(format!(
            "Downloading PawnIO failed: {}. You can also install it manually from pawnio.eu.",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let bytes = std::fs::read(&part).map_err(|e| e.to_string())?;
    if sha256_hex(&bytes).as_deref() != Some(DRIVER_SHA256) {
        let _ = std::fs::remove_file(&part);
        return Err("The downloaded PawnIO installer does not match the expected checksum; it was not started.".into());
    }
    std::fs::rename(&part, &setup).map_err(|e| e.to_string())?;
    Ok(setup)
}

/// Starts `exe` with the "runas" verb: a UAC prompt unless FrameKit is already elevated.
fn run_elevated(exe: &std::path::Path) -> Result<(), String> {
    use windows::core::w;
    use windows::Win32::UI::Shell::{ShellExecuteExW, SHELLEXECUTEINFOW};
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let file = HSTRING::from(exe.as_os_str());
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        lpVerb: w!("runas"),
        lpFile: windows::core::PCWSTR(file.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut info) }.map_err(|e| {
        if e.code().0 as u32 == 0x8007_04C7 {
            "The PawnIO installation was cancelled".to_string()
        } else {
            format!("Could not start the PawnIO installer: {}", e.message())
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zen_conversions() {
        // 70 °C without offset: 70 / 0.125 = 560 -> bits 31:21.
        assert_eq!(zen_tctl(560 << 21), 70.0);
        // Range-select set: reported value minus 49.
        assert_eq!(zen_tctl((560 << 21) | F17H_TEMP_RANGE_SEL_MASK), 21.0);
        assert_eq!(zen_tctl((560 << 21) | F17H_TEMP_TJ_SEL_MASK), 21.0);
        // CCD: valid bit 11 plus (raw & 0x7FF) * 0.125 - 49 -> 60 °C = 0x800 | 872.
        assert_eq!(zen_ccd(0x800 | 872), Some(60.0));
        assert_eq!(zen_ccd(872), None, "valid bit (bit 11) required");
        assert_eq!(zen_ccd(u32::MAX), None);
        assert_eq!(zen_ccd(0), None);
        // Same model number, different family, different registers.
        assert_eq!(zen_ccd_layout(0x19, 0x44), Some((0x59B00, 8)), "Rembrandt");
        assert_eq!(zen_ccd_layout(0x1A, 0x44), Some((0x59B08, 8)), "Granite Ridge");
        assert_eq!(zen_ccd_layout(0x19, 0x61), Some((0x59B08, 8)), "Raphael");
        assert_eq!(zen_ccd_layout(0x19, 0x74), Some((0x59B08, 8)), "Phoenix");
        assert_eq!(zen_ccd_layout(0x17, 0x60), Some((0x59954, 8)), "Renoir");
        assert_eq!(zen_ccd_layout(0x19, 0x50), Some((0x59954, 8)), "Cezanne");
        assert_eq!(zen_ccd_layout(0x1A, 0x02), Some((0x599F0, 16)), "Turin");
        assert_eq!(zen_ccd_layout(0x1A, 0x24), None, "Strix Point: Tctl only");
        assert_eq!(zen_ccd_layout(0x1A, 0x70), None, "Strix Halo: Tctl only");
        assert_eq!(zen_tctl_offset("AMD Ryzen 7 1700X Eight-Core Processor"), -20.0);
        assert_eq!(zen_tctl_offset("AMD Ryzen 7 9800X3D 8-Core Processor"), 0.0);
    }

    #[test]
    fn intel_package_temperature() {
        // i7-13620H: TjMax 100 °C, readout 38 -> 62 °C; bit 31 is never set on this MSR.
        assert_eq!(intel_package_temp(38 << 16, 100.0), Some(62.0));
        assert_eq!(intel_package_temp((38 << 16) | 0x8000_0000, 100.0), Some(62.0));
        assert_eq!(intel_package_temp(0, 100.0), Some(100.0));
    }

    #[test]
    fn sha256_known_vector() {
        assert_eq!(
            sha256_hex(b"abc").as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
    }

    #[test]
    fn ioctl_codes_match_pawnio() {
        assert_eq!(IOCTL_PIO_LOAD_BINARY, 0xA1B2_2084);
        assert_eq!(IOCTL_PIO_EXECUTE_FN, 0xA1B2_2104);
    }

    #[test]
    fn detects_this_cpu() {
        assert_ne!(cpu_vendor(), Vendor::Other);
        assert!(!is_arm64_host());
        println!("memory integrity: {}", memory_integrity_on());
    }
}
