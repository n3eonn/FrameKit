//! Measures FrameKit's own overhead: process CPU usage and memory.

use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

pub struct SelfPerf {
    last: Option<(f64, u64)>,
    cores: f64,
}

fn ft(f: FILETIME) -> u64 {
    ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
}

impl SelfPerf {
    pub fn new() -> Self {
        Self {
            last: None,
            cores: std::thread::available_parallelism().map(|n| n.get() as f64).unwrap_or(1.0),
        }
    }

    /// Returns (CPU % of the whole machine, CPU % of one core, working set bytes).
    pub fn sample(&mut self, now: f64) -> (Option<f64>, Option<f64>, Option<u64>) {
        let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        let cpu_total = unsafe { GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) }
            .ok()
            .map(|_| ft(k) + ft(u));
        let mut pct = (None, None);
        if let Some(total) = cpu_total {
            if let Some((t0, c0)) = self.last {
                let dt = now - t0;
                if dt > 0.0 {
                    let busy = total.saturating_sub(c0) as f64 / 1e7; // 100 ns units
                    let one_core = busy / dt * 100.0;
                    pct = (Some(one_core / self.cores), Some(one_core));
                }
            }
            self.last = Some((now, total));
        }
        let mut mc = PROCESS_MEMORY_COUNTERS {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            ..Default::default()
        };
        let mem = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut mc, mc.cb) }
            .ok()
            .map(|_| mc.WorkingSetSize as u64);
        (pct.0, pct.1, mem)
    }
}

impl Default for SelfPerf {
    fn default() -> Self {
        Self::new()
    }
}
