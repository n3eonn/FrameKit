//! Prints each GPU sensor's live value and source after two samples.
use framekit_core::metrics::Telemetry;
use framekit_native::gpu::GpuCollector;

fn main() {
    let mut g = GpuCollector::new();
    let mut tel = Telemetry::default();
    g.sample(&mut tel);
    std::thread::sleep(std::time::Duration::from_millis(600));
    g.sample(&mut tel);
    let mut s = Vec::new();
    g.describe(&mut s);
    for si in s {
        let v = tel
            .values
            .get(&si.id)
            .map(|v| format!("{v:.1}"))
            .or_else(|| tel.texts.get(&si.id).cloned())
            .unwrap_or_else(|| "N/A".into());
        println!("{:<18} {:>10}  {}", si.id, v, si.source);
    }
}
