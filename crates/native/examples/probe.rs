//! Diagnostic: prints live sensor values and availability, and optionally shows the
//! overlay on a monitor.
//!
//!   cargo run -p framekit-native --example probe            sensors only
//!   cargo run -p framekit-native --example probe -- overlay show the Detailed preset on monitor 1 for 15 s
//!   cargo run -p framekit-native --example probe -- frames <exe>  frame stats for a running app
//!   REC=1 REC_SHOT=badge.png ... -- overlay 5                  also show (and capture) the REC badge

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use framekit_core::metrics::MetricSource;
use framekit_core::presets::LayoutPreset;
use framekit_core::profile::{TargetMatch, VisibilityMode};
use framekit_native::{collector, overlay, targets, util, Shared};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let shared = Shared::new();
    let c = collector::spawn(shared.clone());
    let o = overlay::spawn(shared.clone());
    println!("elevated: {}", util::is_elevated());

    match args.first().map(|s| s.as_str()) {
        Some("overlay") => {
            if std::env::var("NO_LHM").is_ok() {
                shared.collector.write().enable_lhm = false;
            }
            if std::env::var("NO_HWINFO").is_ok() {
                shared.collector.write().enable_hwinfo = false;
            }
            let m = targets::list_monitors();
            println!("monitors: {:?}", m);
            {
                let mut cfg = shared.overlay.write();
                let mut doc = LayoutPreset::Detailed.build(m[0].rect.w as f32, m[0].rect.h as f32);
                // Put the stack top-right so it does not cover the terminal.
                if let Some(root) = doc.roots.first().copied() {
                    let n = doc.node_mut(root).unwrap();
                    n.frame.anchor = framekit_core::model::Anchor::TopRight;
                    n.frame.x = -24.0;
                    n.frame.y = 24.0;
                }
                cfg.document = Arc::new(doc);
                cfg.revision += 1;
                cfg.enabled = true;
                cfg.visibility = VisibilityMode::Always;
                cfg.target = Some(TargetMatch {
                    monitor: Some(0),
                    ..Default::default()
                });
            }
            if std::env::var("REC").is_ok() {
                // Show the recording badge (top center).
                *shared.recording.lock() = Some(framekit_core::capture::Recording::new("probe", util::now()));
            }
            std::thread::sleep(Duration::from_secs(3));
            if let (Ok(path), true) = (std::env::var("REC_SHOT"), std::env::var("REC").is_ok()) {
                let r = m[0].rect;
                let cap = targets::IRect {
                    x: r.x + r.w / 2 - 160,
                    y: r.y,
                    w: 320,
                    h: 80,
                };
                println!("badge capture: {:?}", framekit_native::diag::capture_png(cap, &path));
                // After stopping, the badge must disappear (the dirty region covers it).
                *shared.recording.lock() = None;
                std::thread::sleep(Duration::from_millis(1500));
                let after = path.replace(".png", "-after.png");
                println!("badge after stop: {:?}", framekit_native::diag::capture_png(cap, &after));
            }
            let r = m[0].rect;
            let probe = (r.x + r.w - 150, r.y + 100);
            println!(
                "window under overlay card at {:?}: {}",
                probe,
                framekit_native::diag::window_class_at(probe.0, probe.1)
            );
            if let Some(path) = args.get(2) {
                let cap = targets::IRect {
                    x: r.x + r.w - 340,
                    y: r.y,
                    w: 340,
                    h: 1000.min(r.h),
                };
                println!("capture: {:?}", framekit_native::diag::capture_png(cap, path));
            }
            let secs: u64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(15);
            if let Some(hz) = args.get(3).and_then(|s| s.parse::<u32>().ok()) {
                shared.overlay.write().hz = hz;
            }
            if std::env::var("STRESS").is_ok() {
                // Force a full re-layout and redraw at the overlay rate (worst case).
                let s2 = shared.clone();
                std::thread::spawn(move || {
                    while !s2.stopping() {
                        s2.overlay.write().revision += 1;
                        std::thread::sleep(Duration::from_millis(5));
                    }
                });
            }
            let mut perf = framekit_native::perf::SelfPerf::new();
            perf.sample(util::now());
            let (mut avg_sum, mut max_ms, mut n) = (0.0, 0.0f64, 0);
            for _ in 0..secs {
                std::thread::sleep(Duration::from_secs(1));
                let st = shared.status.read().clone();
                println!(
                    "visible={} size={:?} render avg={:.3}ms max={:.3}ms fps={:.1} err={:?}",
                    st.visible, st.target_size, st.render_ms_avg, st.render_ms_max, st.render_fps, st.error
                );
                if st.render_fps > 0.0 {
                    avg_sum += st.render_ms_avg;
                    max_ms = max_ms.max(st.render_ms_max);
                    n += 1;
                }
            }
            let (machine, core, mem) = perf.sample(util::now());
            println!(
                "SUMMARY overlay render {:.3} ms avg, {:.3} ms max; process CPU {:.2}% of one core ({:.3}% of machine); working set {:.1} MB",
                avg_sum / n.max(1) as f64,
                max_ms,
                core.unwrap_or(0.0),
                machine.unwrap_or(0.0),
                mem.unwrap_or(0) as f64 / 1048576.0
            );
        }
        Some("frames") => {
            let exe = args.get(1).cloned().unwrap_or_default();
            shared.overlay.write().target = Some(TargetMatch {
                exe: exe.clone(),
                ..Default::default()
            });
            for _ in 0..10 {
                std::thread::sleep(Duration::from_secs(1));
                let st = shared.status.read().clone();
                let t = shared.telemetry.read();
                println!(
                    "target={} pid={} fps={:?} ft={:?} low1={:?} pacing={:?} presenting={:?} frames={:?}",
                    st.target_exe,
                    st.target_pid,
                    t.value("fps"),
                    t.value("frametime"),
                    t.value("fps.low1"),
                    t.value("frame.pacing"),
                    shared.collector_status.read().presenting,
                    shared.collector_status.read().frames
                );
                println!("  pawnio={:?} elevated={}", shared.collector_status.read().pawnio, util::is_elevated());
            }
        }
        _ => {
            std::thread::sleep(Duration::from_millis(2500));
            let t = shared.telemetry.read();
            let mut keys: Vec<_> = t.values.keys().filter(|k| !k.starts_with("cpu.core")).cloned().collect();
            keys.sort();
            for k in keys {
                println!("{k:28} = {:.2}", t.values[&k]);
            }
            for (k, v) in &t.texts {
                println!("{k:28} = {v}");
            }
            println!("cores: {}", t.matching("cpu.core*.util").len());
            println!("--- sensors ({})", t.sensors.len());
            for s in t.sensors.iter().filter(|s| !s.id.starts_with("cpu.core")) {
                println!(
                    "{:22} {:10} {:28} {}",
                    s.id,
                    s.availability.short(),
                    s.source,
                    s.availability.reason().chars().take(70).collect::<String>()
                );
            }
            let cs = shared.collector_status.read();
            println!("collector sample: {:.2} ms, hwinfo={:?} lhm={:?}", cs.sample_ms, cs.hwinfo, cs.lhm);
            println!(
                "windows: {:?}",
                targets::list_windows(&[]).iter().map(|w| (&w.exe_name, w.likely_game)).collect::<Vec<_>>()
            );
        }
    }
    shared.stop.store(true, Ordering::SeqCst);
    let _ = c.join();
    let _ = o.join();
}
