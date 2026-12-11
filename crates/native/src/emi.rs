//! CPU power from the Windows Energy Metering Interface, read through its PDH counter set
//! `Energy Meter` (English name; `PdhAddEnglishCounterW` makes it work on localized
//! Windows). Windows 11 exposes the CPU's RAPL counters there through the inbox processor
//! power driver on Intel and AMD, so package and per-core power need neither a driver nor
//! administrator rights. Windows 10 only has it on machines with metering hardware.
//!
//! Instances are channel names such as `rapl_package0_pkg`, `rapl_package0_core3_core`,
//! `rapl_package0_pp0` (cores), `rapl_package0_pp1` (integrated graphics) and
//! `rapl_package0_dram`. `Power` is in milliwatts.

use framekit_core::metrics::Unit;

use crate::pdh::{Counter, Query};
use crate::providers::{Kind, Reading};

pub const SOURCE: &str = "Windows energy meter";

pub struct EnergyMeter {
    q: Option<(Query, Counter)>,
    buf: Vec<(String, f64)>,
}

unsafe impl Send for EnergyMeter {}

/// `(id suffix, label)` for a channel, or `None` for `_Total`.
pub fn channel(name: &str) -> Option<(String, String)> {
    let n = name.to_ascii_lowercase();
    if n == "_total" {
        return None;
    }
    let rest = n.strip_prefix("rapl_package0_").unwrap_or(&n);
    Some(match rest {
        "pkg" => ("pkg".into(), "Package (energy meter)".into()),
        "pp0" => ("pp0".into(), "Cores (energy meter)".into()),
        "pp1" => ("pp1".into(), "Integrated graphics (energy meter)".into()),
        "dram" => ("dram".into(), "DRAM (energy meter)".into()),
        "psys" => ("psys".into(), "Platform (energy meter)".into()),
        r => match r.strip_prefix("core").and_then(|c| c.strip_suffix("_core")).and_then(|c| c.parse::<u32>().ok()) {
            Some(i) => (format!("core{i}"), format!("Core {i} power (energy meter)")),
            None => {
                let id: String = n.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
                (id, name.to_string())
            }
        },
    })
}

impl EnergyMeter {
    pub fn new() -> Self {
        let q = Query::new().and_then(|mut q| {
            let c = q.add("\\Energy Meter(*)\\Power")?;
            q.collect();
            Some((q, c))
        });
        Self { q, buf: Vec::new() }
    }

    pub fn available(&self) -> bool {
        self.q.is_some()
    }

    pub fn poll(&mut self, device: &str, out: &mut Vec<Reading>) {
        let Some((q, c)) = self.q.as_mut() else { return };
        if !q.collect() || !q.array(*c, &mut self.buf) {
            return;
        }
        let mut pkg = false;
        for (name, mw) in &self.buf {
            let Some((id, label)) = channel(name) else { continue };
            let w = mw / 1000.0;
            if !(0.0..2000.0).contains(&w) {
                continue;
            }
            // Multi-die parts can list the socket-wide package counter more than once.
            if id == "pkg" {
                if pkg {
                    continue;
                }
                pkg = true;
            }
            out.push(Reading {
                id: format!("hw.emi.{id}"),
                label,
                device: device.to_string(),
                kind: Kind::Power,
                unit: Unit::Watts,
                value: w,
                source: SOURCE,
            });
        }
    }
}

impl Default for EnergyMeter {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_names() {
        assert_eq!(channel("_Total"), None);
        assert_eq!(channel("rapl_package0_pkg").unwrap().0, "pkg");
        assert_eq!(
            channel("RAPL_Package0_Core7_CORE").unwrap(),
            ("core7".into(), "Core 7 power (energy meter)".into())
        );
        assert_eq!(channel("rapl_package0_pp1").unwrap().0, "pp1");
        assert_eq!(channel("SoC Total").unwrap().0, "soc_total");
    }

    #[test]
    fn reads_this_machine() {
        let mut m = EnergyMeter::new();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let mut out = Vec::new();
        m.poll("CPU", &mut out);
        for r in &out {
            println!("{} {} = {:.2} W", r.id, r.label, r.value);
        }
        if m.available() && !out.is_empty() {
            assert!(out.iter().any(|r| r.id == "hw.emi.pkg"));
        }
    }
}
