//! Diagnostic for laptop compatibility: prints what FrameKit can read on this machine
//! without any extra tool. Run it on a laptop (as administrator for the firmware sensors)
//! and attach the output to an issue:
//!
//!   cargo run -p framekit-native --example laptop_probe
//!
//! Only read-only (getter) firmware calls are made; see `oem.rs` for the allow-list.

use framekit_core::metrics::Telemetry;
use framekit_native::gpu::{enumerate_adapters, GpuCollector};
use framekit_native::kmt::{device_power_state, KmtAdapter};
use framekit_native::oem::{LaptopSensors, Maker};
use framekit_native::{emi, power, util};

fn main() {
    let (maker, product) = LaptopSensors::system();
    println!("System:     {maker} / {product}");
    println!("Elevated:   {}", util::is_elevated());
    println!("Battery:    {:?}", power::read_battery());

    let mut p = power::PowerCollector::new();
    let mut tel = Telemetry::default();
    p.sample(&mut tel);
    std::thread::sleep(std::time::Duration::from_millis(300));
    p.sample(&mut tel);
    println!("Power mode: {:?}", tel.texts.get("power.mode"));

    println!("\nGPUs:");
    for a in enumerate_adapters() {
        let k = KmtAdapter::open(a.luid_raw);
        let flags = k.as_ref().map(|k| k.adapter_type()).unwrap_or(0);
        let inst = k.as_ref().and_then(|k| k.pnp_instance());
        let state = inst.as_deref().and_then(device_power_state);
        println!(
            "  {} [{:?}] flags 0x{flags:X} (sleeps when idle: {}) power state {:?}",
            a.name,
            a.vendor,
            framekit_native::kmt::sleeps_when_idle(flags),
            state.map(|s| format!("D{}", s - 1))
        );
    }
    let mut g = GpuCollector::new();
    g.sample(&mut tel);
    for a in &g.adapters {
        let p = format!("gpu{}", a.index);
        let v = |id: &str| tel.values.get(&format!("{p}.{id}")).map(|v| format!("{v:.0}")).unwrap_or_else(|| "N/A".into());
        println!(
            "  gpu{}: state {:?}, temp {}, clock {}, power {} W / {} %, NVML index {:?}",
            a.index,
            tel.texts.get(&format!("{p}.state")),
            v("temp"),
            v("clock"),
            v("power"),
            v("power.pct"),
            a.nvml_index
        );
    }
    if let Some(e) = g.nvml_error() {
        println!("  NVML: {e}");
    }

    let mut m = emi::EnergyMeter::new();
    std::thread::sleep(std::time::Duration::from_millis(500));
    let mut out = Vec::new();
    m.poll("CPU", &mut out);
    println!("\nEnergy meter: {}", if m.available() { "present" } else { "not available" });
    for r in &out {
        println!("  {} = {:.1} W", r.label, r.value);
    }

    let mk = Maker::from_manufacturer(&maker);
    println!("\nFirmware sensors ({}):", mk.name());
    if mk == Maker::Other {
        println!("  no supported laptop maker (MSI, Lenovo, ASUS, Acer, Dell/Alienware, HP)");
        return;
    }
    let mut l = LaptopSensors::for_maker(mk);
    let mut out = Vec::new();
    l.poll(0.0, "CPU", &mut out);
    println!("  status: {:?}", l.status);
    for r in &out {
        println!("  {} [{}] = {:.0}", r.label, r.id, r.value);
    }
}
