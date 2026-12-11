//! Diagnostic: compares the kernel (D3DKMT) GPU perf data with NVML, side by side.
//!
//!   cargo run -p framekit-native --example gpu_kmt [seconds]

use std::time::Duration;

use framekit_core::metrics::Telemetry;
use framekit_native::gpu::GpuCollector;

fn main() {
    let secs: u64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(5);
    let mut g = GpuCollector::new();
    let mut tel = Telemetry::default();
    for _ in 0..secs {
        g.sample(&mut tel);
        for a in &g.adapters {
            let k = g.kmt_sample(a.index);
            let p = format!("gpu{}", a.index);
            let v = |id: &str| tel.values.get(&format!("{p}.{id}")).map(|x| format!("{x:.1}")).unwrap_or("-".into());
            println!(
                "{p} {:<28} nvml={:<5} | kmt temp={:?} power%={:?} fan={:?} core={:?} mem={:?} | published temp={} power%={} clock={} memclock={}",
                a.name,
                a.nvml_index.is_some(),
                k.temp_c,
                k.power_pct,
                k.fan_rpm,
                k.core_clock_mhz.map(|c| c.round()),
                k.mem_clock_mhz.map(|c| c.round()),
                v("temp"),
                v("power.pct"),
                v("clock"),
                v("memclock"),
            );
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}
