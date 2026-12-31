//! Diagnostic-only main-thread spans for the isolated window_probe. Keep in
//! the identical measurement overlay on baseline and candidate, not the app.
use serde_json::{json, Value};
use std::{cell::RefCell, collections::BTreeMap, time::Instant};

#[derive(Default)]
struct Bucket {
    count: usize,
    sum: u64,
    max: u64,
    above_4ms: usize,
}
impl Bucket {
    fn add(&mut self, us: u64) {
        self.count += 1;
        self.sum += us;
        self.max = self.max.max(us);
        self.above_4ms += usize::from(us > 4000)
    }
}
#[derive(Default)]
struct Trial {
    wheel_start: Option<Instant>,
    timeline: Vec<(u64, &'static str, i32)>,
    spans: BTreeMap<&'static str, Bucket>,
    paint_starts: Vec<Instant>,
    dirty_rows: usize,
    paints: usize,
    echo: Vec<u64>,
    until_bytes: Vec<u64>,
    after_bytes: Vec<u64>,
    bytes_at: Option<Instant>,
    input: Option<Instant>,
    rows_drawn: usize,
    echo_received: bool,
}
thread_local! { static TRIAL:RefCell<Option<Trial>>=const{RefCell::new(None)}; }
pub fn start() {
    TRIAL.with_borrow_mut(|r| *r = Some(Trial::default()))
}
fn current(f: impl FnOnce(&mut Trial)) {
    TRIAL.with_borrow_mut(|slot| {
        if let Some(r) = slot.as_mut() {
            f(r)
        }
    })
}
impl Trial {
    fn stamp(&mut self, tag: &'static str, value: i32) {
        if let Some(start) = self.wheel_start {
            if self.timeline.len() < 24000 {
                self.timeline
                    .push((start.elapsed().as_micros() as u64, tag, value));
            }
        }
    }
}
pub fn motion(offset: i32) {
    current(|t| t.stamp("offset", offset))
}
pub fn wheel(delta: f64) {
    current(|t| {
        t.wheel_start.get_or_insert_with(Instant::now);
        t.stamp("wheel", delta as i32)
    });
}
pub struct Span(&'static str, Instant);
pub fn span(name: &'static str) -> Span {
    Span(name, Instant::now())
}
impl Drop for Span {
    fn drop(&mut self) {
        let micros = self.1.elapsed().as_micros() as u64;
        current(|r| {
            r.spans.entry(self.0).or_default().add(micros);
            if self.0 == "paint" {
                r.stamp("paint_end", micros as i32);
                r.paints += 1;
                if r.paint_starts.len() < 20000 {
                    r.paint_starts.push(self.1)
                }
                if r.input.is_some() && r.echo_received {
                    if let Some(t) = r.input.take() {
                        r.echo.push(t.elapsed().as_micros() as u64);
                        if let Some(at) = r.bytes_at.take() {
                            r.until_bytes.push((at - t).as_micros() as u64);
                            r.after_bytes.push(at.elapsed().as_micros() as u64);
                        }
                    }
                }
            }
        })
    }
}
pub fn incoming() {
    current(|r| {
        r.stamp("bytes", 0);
        if r.input.is_some() && r.bytes_at.is_none() {
            r.bytes_at = Some(Instant::now())
        }
    })
}
pub fn dirty(count: usize) {
    current(|r| {
        r.stamp("dirty", count as i32);
        r.dirty_rows += count
    })
}
// Only use in a quiet controlled echo fixture: exactly one input in flight;
// a synthetic response marker, not any unrelated output, completes the trip.
pub fn input() {
    current(|r| {
        r.echo_received = false;
        r.input = Some(Instant::now())
    })
}
pub fn row(y: usize, runs: &[crate::vt::Run]) {
    current(|r| {
        r.rows_drawn += 1;
        if y == 0
            && r.input.is_some()
            && runs.iter().any(|run| {
                run.text
                    .contains(&format!("PF-ECHO:{:03}", r.echo.len() + 1))
            })
        {
            r.echo_received = true;
        }
    })
}
pub fn ready() -> bool {
    TRIAL.with_borrow(|s| s.as_ref().is_some_and(|t| t.input.is_none()))
}
fn distribution(mut a: Vec<u64>) -> Value {
    a.sort_unstable();
    let n = a.len();
    if n == 0 {
        return json!({"n":0});
    }
    json!({"n":n,"p50_us":a[n.div_ceil(2)-1],"p95_us":a[(95*n).div_ceil(100)-1],"max_us":a[n-1]})
}
pub fn finish() -> Value {
    let Some(t) = TRIAL.with_borrow_mut(Option::take) else {
        return Value::Null;
    };
    let mut stats = json!({});
    for (key, b) in t.spans {
        stats[key] =
            json!({"count":b.count,"max_us":b.max,"total_us":b.sum,"over_4ms":b.above_4ms});
    }
    let intervals = t
        .paint_starts
        .windows(2)
        .map(|p| (p[1] - p[0]).as_micros() as u64)
        .collect();
    json!({"wheel_timeline":t.timeline,"spans":stats,"drawn_rows":t.rows_drawn,"paints":t.paints,"dirty_rows":t.dirty_rows,
           "paint_intervals":distribution(intervals),"echo_to_paint_end":distribution(t.echo),"input_to_bytes":distribution(t.until_bytes),"bytes_to_paint":distribution(t.after_bytes),"unanswered":t.input.is_some()})
}
