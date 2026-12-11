//! Laptop battery and Windows power mode, from documented user-mode APIs (no driver, no
//! elevation): `GetSystemPowerStatus` for charge, AC and battery saver,
//! `CallNtPowerInformation(SystemBatteryState)` for the charge/discharge rate, and
//! `PowerRegisterForEffectivePowerModeNotifications` (Windows 10 1809+, loaded at run time
//! so FrameKit still starts on older builds) for the power mode.
//!
//! Desktops (no system battery) publish nothing.

use std::sync::atomic::{AtomicI32, Ordering};

use framekit_core::metrics::{Category, SensorInfo, Telemetry, Unit};
use windows::Win32::System::Power::{CallNtPowerInformation, GetSystemPowerStatus, SystemBatteryState, SYSTEM_BATTERY_STATE, SYSTEM_POWER_STATUS};

/// Battery state as published.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Battery {
    pub percent: Option<f64>,
    pub on_ac: Option<bool>,
    pub charging: bool,
    /// Watts; positive while charging, negative while discharging.
    pub rate_w: Option<f64>,
    pub seconds_left: Option<f64>,
    pub saver: bool,
}

impl Battery {
    pub fn state_text(&self) -> &'static str {
        match (self.on_ac, self.charging) {
            (_, true) => "Charging",
            (Some(true), false) => "Plugged in",
            (Some(false), false) => "On battery",
            (None, false) => "Unknown",
        }
    }
}

/// Decodes the two Windows structures; `None` when there is no system battery.
pub fn decode(st: &SYSTEM_POWER_STATUS, bs: Option<&SYSTEM_BATTERY_STATE>) -> Option<Battery> {
    if st.BatteryFlag == 128 || st.BatteryFlag == 255 && bs.is_none_or(|b| !b.BatteryPresent) {
        return None;
    }
    if let Some(b) = bs {
        if !b.BatteryPresent {
            return None;
        }
    }
    let mut out = Battery {
        percent: (st.BatteryLifePercent <= 100).then_some(st.BatteryLifePercent as f64),
        on_ac: match st.ACLineStatus {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        },
        charging: st.BatteryFlag != 255 && st.BatteryFlag & 8 != 0,
        rate_w: None,
        seconds_left: (st.BatteryLifeTime != u32::MAX && st.BatteryLifeTime > 0).then_some(st.BatteryLifeTime as f64),
        saver: st.SystemStatusFlag & 1 != 0,
    };
    if let Some(b) = bs {
        out.charging |= b.Charging;
        // Rate is a signed mW value in an unsigned field; 0x80000000 = unknown.
        let rate = b.Rate as i32;
        if rate != i32::MIN && rate != 0 && rate.unsigned_abs() < 500_000 {
            out.rate_w = Some(rate as f64 / 1000.0);
        }
        if out.seconds_left.is_none() && b.Discharging && b.EstimatedTime != u32::MAX && b.EstimatedTime > 0 {
            out.seconds_left = Some(b.EstimatedTime as f64);
        }
        if out.percent.is_none() && b.MaxCapacity > 0 {
            out.percent = Some((b.RemainingCapacity as f64 / b.MaxCapacity as f64 * 100.0).min(100.0));
        }
    }
    Some(out)
}

pub fn read_battery() -> Option<Battery> {
    let mut st = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut st) }.ok()?;
    let mut bs = SYSTEM_BATTERY_STATE::default();
    let ok = unsafe {
        CallNtPowerInformation(
            SystemBatteryState,
            None,
            0,
            Some(&mut bs as *mut _ as *mut _),
            std::mem::size_of::<SYSTEM_BATTERY_STATE>() as u32,
        )
    }
    .is_ok();
    decode(&st, ok.then_some(&bs))
}

/// `EFFECTIVE_POWER_MODE` (powersetting.h); -1 until Windows reported one.
static POWER_MODE: AtomicI32 = AtomicI32::new(-1);

pub fn mode_text(mode: i32) -> Option<&'static str> {
    Some(match mode {
        0 => "Battery saver",
        1 => "Better battery",
        2 => "Balanced",
        3 => "High performance",
        4 => "Best performance",
        5 => "Game mode",
        6 => "Mixed reality",
        _ => return None,
    })
}

unsafe extern "system" fn on_mode(mode: i32, _ctx: *const std::ffi::c_void) {
    POWER_MODE.store(mode, Ordering::Relaxed);
}

type RegisterFn =
    unsafe extern "system" fn(u32, unsafe extern "system" fn(i32, *const std::ffi::c_void), *const std::ffi::c_void, *mut *mut std::ffi::c_void) -> i32;

/// Subscribes to power mode changes once (Windows calls back immediately with the current
/// mode). Silently does nothing where the API does not exist.
fn subscribe_power_mode() {
    use windows::core::s;
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
    let Ok(lib) = (unsafe { LoadLibraryExW(windows::core::w!("powrprof.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }) else {
        return;
    };
    let Some(f) = (unsafe { GetProcAddress(lib, s!("PowerRegisterForEffectivePowerModeNotifications")) }) else {
        return;
    };
    let register: RegisterFn = unsafe { std::mem::transmute(f) };
    let mut handle = std::ptr::null_mut();
    // V2 (1903+) adds Game mode; V1 is the 1809 fallback. The registration lives for the
    // process (the library stays loaded).
    for version in [2u32, 1] {
        if unsafe { register(version, on_mode, std::ptr::null(), &mut handle) } >= 0 {
            return;
        }
    }
}

pub struct PowerCollector {
    subscribed: bool,
    has_battery: bool,
}

impl PowerCollector {
    pub fn new() -> Self {
        Self {
            subscribed: false,
            has_battery: read_battery().is_some(),
        }
    }

    pub fn sample(&mut self, tel: &mut Telemetry) {
        if !self.subscribed {
            self.subscribed = true;
            subscribe_power_mode();
        }
        match mode_text(POWER_MODE.load(Ordering::Relaxed)) {
            Some(m) => tel.set_text("power.mode", m),
            None => {
                tel.texts.remove("power.mode");
            }
        }
        let b = read_battery();
        self.has_battery = b.is_some();
        let set = |tel: &mut Telemetry, id: &str, v: Option<f64>, u: Unit| match v {
            Some(v) => tel.set(id, v, u),
            None => tel.remove(id),
        };
        match b {
            Some(b) => {
                set(tel, "battery.pct", b.percent, Unit::Percent);
                set(tel, "battery.rate", b.rate_w, Unit::Watts);
                // Discharge as a positive number: what the overlay usually wants to show.
                set(tel, "battery.drain", b.rate_w.filter(|r| *r < 0.0).map(|r| -r), Unit::Watts);
                set(tel, "battery.time", b.seconds_left, Unit::Seconds);
                match b.seconds_left {
                    Some(s) => tel.set_text("battery.left", &framekit_core::format::format_duration(s)),
                    None => {
                        tel.texts.remove("battery.left");
                    }
                }
                let mut state = b.state_text().to_string();
                if b.saver {
                    state.push_str(", saver on");
                }
                tel.set_text("battery.state", &state);
            }
            None => {
                for id in ["battery.pct", "battery.rate", "battery.drain", "battery.time"] {
                    tel.remove(id);
                }
                tel.texts.remove("battery.state");
                tel.texts.remove("battery.left");
            }
        }
    }

    pub fn describe(&self, out: &mut Vec<SensorInfo>) {
        out.push(
            SensorInfo::new(
                "power.mode",
                "Windows power mode",
                Category::System,
                "PowerRegisterForEffectivePowerModeNotifications",
                Unit::None,
            )
            .text(),
        );
        if !self.has_battery {
            return;
        }
        let src = "GetSystemPowerStatus / SystemBatteryState";
        out.push(SensorInfo::new("battery.pct", "Battery charge", Category::System, src, Unit::Percent));
        out.push(SensorInfo::new("battery.drain", "Battery discharge power", Category::System, src, Unit::Watts));
        out.push(SensorInfo::new(
            "battery.rate",
            "Battery charge rate (− = discharging)",
            Category::System,
            src,
            Unit::Watts,
        ));
        out.push(SensorInfo::new("battery.time", "Battery time remaining", Category::System, src, Unit::Seconds));
        out.push(SensorInfo::new("battery.left", "Battery time left (hh:mm:ss)", Category::System, src, Unit::None).text());
        out.push(SensorInfo::new("battery.state", "Battery state", Category::System, src, Unit::None).text());
    }
}

impl Default for PowerCollector {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_battery_states() {
        let desktop = SYSTEM_POWER_STATUS {
            ACLineStatus: 1,
            BatteryFlag: 128,
            BatteryLifePercent: 255,
            BatteryLifeTime: u32::MAX,
            ..Default::default()
        };
        assert_eq!(decode(&desktop, None), None);
        let st = SYSTEM_POWER_STATUS {
            ACLineStatus: 0,
            BatteryFlag: 1,
            BatteryLifePercent: 64,
            BatteryLifeTime: 5400,
            SystemStatusFlag: 1,
            ..Default::default()
        };
        let bs = SYSTEM_BATTERY_STATE {
            BatteryPresent: true,
            Discharging: true,
            Rate: (-23_500i32) as u32,
            MaxCapacity: 80_000,
            RemainingCapacity: 51_200,
            ..Default::default()
        };
        let b = decode(&st, Some(&bs)).unwrap();
        assert_eq!(b.percent, Some(64.0));
        assert_eq!(b.on_ac, Some(false));
        assert_eq!(b.rate_w, Some(-23.5));
        assert_eq!(b.seconds_left, Some(5400.0));
        assert!(b.saver);
        assert_eq!(b.state_text(), "On battery");
        // Unknown rate.
        let unknown = SYSTEM_BATTERY_STATE { Rate: 0x8000_0000, ..bs };
        assert_eq!(decode(&st, Some(&unknown)).unwrap().rate_w, None);
        assert_eq!(mode_text(4), Some("Best performance"));
        assert_eq!(mode_text(-1), None);
    }

    #[test]
    fn this_desktop_has_no_battery_but_a_power_mode() {
        let mut p = PowerCollector::new();
        let mut tel = Telemetry::default();
        p.sample(&mut tel);
        std::thread::sleep(std::time::Duration::from_millis(200));
        p.sample(&mut tel);
        println!("battery: {:?}, mode: {:?}", read_battery(), tel.texts.get("power.mode"));
    }
}
