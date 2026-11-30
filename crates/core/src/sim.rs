//! Simulated telemetry for the editor's explicitly labeled "Simulated preview" mode.
//!
//! This is never used by the overlay or in live mode. The telemetry it produces has
//! `simulated = true`, and the editor shows a banner while it is active.

use crate::metrics::{Telemetry, Unit};

pub struct Simulator {
    t: f64,
    seed: u64,
    frame_t: f64,
}

impl Default for Simulator {
    fn default() -> Self {
        Self {
            t: 0.0,
            seed: 0x9E3779B97F4A7C15,
            frame_t: 0.0,
        }
    }
}

impl Simulator {
    fn rand(&mut self) -> f64 {
        // xorshift64*: deterministic, good enough for preview wiggle.
        self.seed ^= self.seed >> 12;
        self.seed ^= self.seed << 25;
        self.seed ^= self.seed >> 27;
        (self.seed.wrapping_mul(0x2545F4914F6CDD1D) >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Advances by `dt` seconds and writes simulated values into `tel`.
    pub fn step(&mut self, tel: &mut Telemetry, dt: f64) {
        self.t += dt;
        let t = self.t;
        tel.simulated = true;
        tel.now = t;
        let wave = |p: f64, a: f64| (t / p).sin() * a;
        let base_ft = 1000.0 / (118.0 + wave(7.0, 14.0));
        while self.frame_t < t {
            let spike = if self.rand() < 0.01 { 2.4 } else { 1.0 };
            let ft = base_ft * spike * (1.0 + (self.rand() - 0.5) * 0.08);
            self.frame_t += ft / 1000.0;
            tel.push_frame(self.frame_t, ft as f32);
        }
        let fps = 1000.0 / base_ft;
        tel.set("fps", fps, Unit::Fps);
        tel.set("fps.avg", 117.0, Unit::Fps);
        tel.set("fps.low1", 74.0 + wave(11.0, 3.0), Unit::Fps);
        tel.set("fps.low01", 48.0 + wave(13.0, 4.0), Unit::Fps);
        tel.set("frametime", base_ft, Unit::Ms);
        tel.set("frametime.avg", 1000.0 / 117.0, Unit::Ms);
        tel.set("frame.pacing", 0.6 + wave(5.0, 0.3), Unit::Ms);
        tel.set_text("gpu.name", "Simulated GPU");
        tel.set("gpu.util", 86.0 + wave(3.0, 9.0), Unit::Percent);
        tel.set("gpu.temp", 66.0 + wave(20.0, 4.0), Unit::Celsius);
        tel.set("gpu.hotspot", 78.0 + wave(20.0, 5.0), Unit::Celsius);
        tel.set("gpu.clock", 2730.0 + wave(4.0, 40.0), Unit::MHz);
        tel.set("gpu.memclock", 14000.0, Unit::MHz);
        tel.set("gpu.vram.used", 9.4 * 1024.0 * 1024.0 * 1024.0, Unit::Bytes);
        tel.set("gpu.vram.total", 16.0 * 1024.0 * 1024.0 * 1024.0, Unit::Bytes);
        tel.set("gpu.vram.pct", 58.75, Unit::Percent);
        tel.set("gpu.power", 241.0 + wave(3.0, 20.0), Unit::Watts);
        tel.set("gpu.fan", 52.0, Unit::Percent);
        tel.set_text("cpu.name", "Simulated CPU");
        tel.set("cpu.util", 34.0 + wave(2.5, 10.0), Unit::Percent);
        for i in 0..16 {
            tel.set(
                &format!("cpu.core{i}.util"),
                (30.0 + wave(1.0 + i as f64 * 0.37, 25.0) + i as f64 * 2.0).clamp(0.0, 100.0),
                Unit::Percent,
            );
        }
        tel.set("cpu.temp", 71.0 + wave(9.0, 4.0), Unit::Celsius);
        tel.set("cpu.clock", 5150.0 + wave(2.0, 60.0), Unit::MHz);
        tel.set("cpu.power", 78.0 + wave(3.0, 12.0), Unit::Watts);
        let gb = 1024.0 * 1024.0 * 1024.0;
        tel.set("ram.used", 14.2 * gb, Unit::Bytes);
        tel.set("ram.total", 32.0 * gb, Unit::Bytes);
        tel.set("ram.avail", 17.8 * gb, Unit::Bytes);
        tel.set("ram.pct", 44.4, Unit::Percent);
        tel.set("disk.read", 12.0 * 1024.0 * 1024.0 * (1.0 + wave(2.0, 0.8)), Unit::BytesPerSec);
        tel.set("disk.write", 2.0 * 1024.0 * 1024.0, Unit::BytesPerSec);
        tel.set("disk.active", 6.0, Unit::Percent);
        tel.set("net.down", 3.1 * 1024.0 * 1024.0 * (1.0 + wave(1.5, 0.6)), Unit::BytesPerSec);
        tel.set("net.up", 240.0 * 1024.0, Unit::BytesPerSec);
        tel.set("sys.session.secs", t, Unit::Seconds);
        tel.set_text("sys.time", "12:34:56");
        tel.set_text("sys.session", &crate::format::format_duration(t));
        tel.record_history();
        tel.seq += 1;
    }
}
