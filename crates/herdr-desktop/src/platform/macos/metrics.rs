//! Opt-in aggregate draw timings. No screen, input, or session data is logged.
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        OnceLock,
    },
    time::{Duration, Instant},
};

static START: OnceLock<Instant> = OnceLock::new();
static SAMPLING: AtomicBool = AtomicBool::new(false);
pub(super) fn start() {
    if std::env::var_os("DESKTOP_PROBE_STARTUP").is_some() {
        let _ = START.set(Instant::now());
        SAMPLING.store(true, Ordering::Release);
        mark("host");
    }
}
pub(super) fn mark(stage: &'static str) {
    if SAMPLING.load(Ordering::Acquire) {
        if let Some(start) = START.get() {
            eprintln!("startup {}_us={}", stage, start.elapsed().as_micros());
            if stage == "history_ready" {
                SAMPLING.store(false, Ordering::Release)
            }
        }
    }
}
#[derive(Default)]
pub struct Frames {
    count: u64,
    sum: Duration,
    max: Duration,
    over_budget: u64,
    last: Option<Instant>,
    intervals_us: Vec<u64>,
}
impl Frames {
    pub fn record(&mut self, start: Instant) {
        let d = start.elapsed();
        if let Some(last) = self.last.replace(start) {
            if self.intervals_us.len() < 10000 {
                self.intervals_us
                    .push(start.duration_since(last).as_micros() as u64)
            }
        }
        self.count += 1;
        self.sum += d;
        self.max = self.max.max(d);
        self.over_budget += u64::from(d > Duration::from_micros(16667));
    }
    pub fn report(mut self) {
        if !self.intervals_us.is_empty() {
            self.intervals_us.sort_unstable();
            let n = self.intervals_us.len();
            eprintln!(
                "desktop intervals: count={} p50_us={} p95_us={}",
                n,
                self.intervals_us[n / 2],
                self.intervals_us[(n * 95).div_ceil(100) - 1]
            );
        }
        if self.count != 0 {
            eprintln!(
                "desktop draw: frames={} mean_ms={:.3} max_ms={:.3} over_16.67ms={}",
                self.count,
                self.sum.as_secs_f64() * 1000. / self.count as f64,
                self.max.as_secs_f64() * 1000.,
                self.over_budget
            );
        }
    }
}
