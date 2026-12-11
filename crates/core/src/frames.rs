//! Frame statistics from measured present-to-present intervals.
//!
//! Definitions (documented in `docs/METRICS.md`):
//! * FPS: 1000 / mean frametime of the frames presented in the last second.
//! * Average FPS: frames / elapsed time since the target was (re)acquired.
//! * 1% / 0.1% low: 1000 / mean of the slowest 1% / 0.1% frametimes within the rolling
//!   window. They need at least 100 / 1000 frames, otherwise they are unavailable.
//! * Frame pacing: mean absolute change between consecutive frametimes in the last second.

use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameStats {
    pub fps: Option<f64>,
    pub avg_fps: Option<f64>,
    pub low1: Option<f64>,
    pub low01: Option<f64>,
    pub frametime: Option<f64>,
    pub avg_frametime: Option<f64>,
    pub pacing: Option<f64>,
    pub frames_in_window: usize,
}

/// Presents older than this (relative to now) mean the target stopped presenting. Larger
/// than the ETW delivery latency so values do not flicker.
pub const STALE_SECS: f64 = 3.0;

/// How often the sorted lows are recomputed.
const LOWS_REFRESH_SECS: f64 = 1.0;

pub struct FrameAnalyzer {
    frames: VecDeque<(f64, f32)>,
    cap: usize,
    window: f64,
    session_frames: u64,
    session_ms: f64,
    last_t: Option<f64>,
    scratch: Vec<f32>,
    /// The 1 % / 0.1 % lows are a whole-window statistic that needs a sort: refreshed about once a
    /// second, not on every 100 ms tick.
    lows_at: f64,
    lows: (Option<f64>, Option<f64>),
}

impl FrameAnalyzer {
    pub fn new(window_secs: f64, cap: usize) -> Self {
        Self {
            frames: VecDeque::with_capacity(cap.min(16384)),
            cap: cap.max(16),
            window: window_secs.max(1.0),
            session_frames: 0,
            session_ms: 0.0,
            last_t: None,
            scratch: Vec::new(),
            lows_at: f64::NEG_INFINITY,
            lows: (None, None),
        }
    }

    pub fn reset(&mut self) {
        self.frames.clear();
        self.session_frames = 0;
        self.session_ms = 0.0;
        self.last_t = None;
        self.lows_at = f64::NEG_INFINITY;
        self.lows = (None, None);
    }

    /// Records a present at time `t` (seconds). Returns the frametime in ms, if there was
    /// a previous present.
    pub fn present(&mut self, t: f64) -> Option<f32> {
        let prev = self.last_t.replace(t);
        let dt = (t - prev?) * 1000.0;
        // Ignore duplicate timestamps and gaps that are clearly pauses (alt-tab, loading).
        if dt <= 0.0 || dt > 5000.0 {
            return None;
        }
        self.session_ms += dt;
        self.session_frames += 1;
        if self.frames.len() == self.cap {
            self.frames.pop_front();
        }
        self.frames.push_back((t, dt as f32));
        Some(dt as f32)
    }

    pub fn stats(&mut self, now: f64) -> FrameStats {
        let from = now - self.window;
        while self.frames.front().is_some_and(|f| f.0 < from) {
            self.frames.pop_front();
        }
        let mut s = FrameStats::default();
        // ETW delivers events in batches up to about a second late, so the "last second" is
        // measured back from the newest present, not from `now`.
        let Some(newest) = self.last_t.filter(|t| now - t <= STALE_SECS) else {
            return s; // not presenting
        };
        let last_sec: Vec<f32> = self.frames.iter().filter(|f| f.0 >= newest - 1.0).map(|f| f.1).collect();
        if last_sec.is_empty() {
            return s;
        }
        let mean = last_sec.iter().map(|v| *v as f64).sum::<f64>() / last_sec.len() as f64;
        s.fps = Some(1000.0 / mean);
        s.frametime = self.frames.iter().rev().take(8).map(|f| f.1 as f64).reduce(|a, b| a + b).map(|sum| {
            let n = self.frames.len().min(8) as f64;
            sum / n
        });
        if last_sec.len() >= 2 {
            let jitter: f64 = last_sec.windows(2).map(|w| (w[1] - w[0]).abs() as f64).sum::<f64>() / (last_sec.len() - 1) as f64;
            s.pacing = Some(jitter);
        }
        if self.session_ms > 0.0 && self.session_frames > 0 {
            s.avg_fps = Some(self.session_frames as f64 * 1000.0 / self.session_ms);
            s.avg_frametime = Some(self.session_ms / self.session_frames as f64);
        }
        let n = self.frames.len();
        s.frames_in_window = n;
        if now - self.lows_at >= LOWS_REFRESH_SECS || now < self.lows_at {
            self.lows_at = now;
            self.lows = (None, None);
            if n >= 100 {
                self.scratch.clear();
                self.scratch.extend(self.frames.iter().map(|f| f.1));
                self.scratch.sort_unstable_by(|a, b| b.total_cmp(a));
                let worst = |k: usize| -> f64 {
                    let k = k.max(1);
                    1000.0 / (self.scratch[..k].iter().map(|v| *v as f64).sum::<f64>() / k as f64)
                };
                self.lows.0 = Some(worst(n / 100));
                if n >= 1000 {
                    self.lows.1 = Some(worst(n / 1000));
                }
            }
        }
        (s.low1, s.low01) = self.lows;
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lows_are_cached_for_a_second_then_refreshed() {
        let mut a = FrameAnalyzer::new(30.0, 8192);
        let mut t = 0.0;
        for _ in 0..300 {
            a.present(t);
            t += 1.0 / 60.0;
        }
        let first = a.stats(t).low1.expect("lows with 300 frames");
        // A burst of slow frames does not change the lows until the cache is a second old.
        for _ in 0..30 {
            t += 0.1;
            a.present(t);
        }
        let soon = a.stats(t - 2.5).low1;
        assert_eq!(soon, Some(first), "within the refresh period the cached value is returned");
        let later = a.stats(t + 2.0).low1.expect("lows");
        assert!(later < first, "after the period the slow frames show up ({later} < {first})");
    }

    #[test]
    fn steady_60fps() {
        let mut a = FrameAnalyzer::new(30.0, 8192);
        let mut t = 0.0;
        for _ in 0..600 {
            a.present(t);
            t += 1.0 / 60.0;
        }
        let s = a.stats(t);
        assert!((s.fps.unwrap() - 60.0).abs() < 0.1);
        assert!((s.avg_fps.unwrap() - 60.0).abs() < 0.1);
        assert!((s.low1.unwrap() - 60.0).abs() < 0.1);
        assert!(s.low01.is_none(), "needs 1000 frames");
        assert!(s.pacing.unwrap() < 0.01);
        assert!((s.frametime.unwrap() - 16.667).abs() < 0.01);
    }

    #[test]
    fn stutter_shows_in_lows() {
        let mut a = FrameAnalyzer::new(30.0, 8192);
        let mut t = 0.0;
        for i in 0..2000 {
            a.present(t);
            t += if i % 100 == 99 { 0.050 } else { 0.010 };
        }
        let s = a.stats(t);
        assert!(s.fps.unwrap() > 80.0);
        assert!((s.low1.unwrap() - 20.0).abs() < 0.5, "{:?}", s.low1);
        assert!((s.low01.unwrap() - 20.0).abs() < 0.5);
    }

    #[test]
    fn stops_when_not_presenting() {
        let mut a = FrameAnalyzer::new(30.0, 8192);
        for i in 0..100 {
            a.present(i as f64 * 0.01);
        }
        assert!(a.stats(1.0).fps.is_some());
        assert_eq!(a.stats(10.0).fps, None);
    }

    #[test]
    fn late_batches_do_not_flicker() {
        // Events arrive up to ~1 s late: at `now` the newest present is 1.2 s old.
        let mut a = FrameAnalyzer::new(30.0, 8192);
        for i in 0..300 {
            a.present(i as f64 * 0.005);
        }
        let newest = 299.0 * 0.005;
        let s = a.stats(newest + 1.2);
        assert!((s.fps.unwrap() - 200.0).abs() < 1.0, "{:?}", s.fps);
        assert_eq!(a.stats(newest + 3.5).fps, None);
    }

    #[test]
    fn long_gaps_are_not_frames() {
        let mut a = FrameAnalyzer::new(30.0, 8192);
        a.present(0.0);
        assert_eq!(a.present(10.0), None);
        assert!(a.present(10.01).is_some());
    }
}
