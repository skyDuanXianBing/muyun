use super::*;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);
impl std::io::Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
#[test]
fn one_result_even_on_eviction_and_never_the_candidate() {
    let buf = Capture::default();
    let sink = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(move || sink.clone())
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        for outcome in [
            Outcome::Ok("PRIVATE_CANDIDATE".into()),
            Outcome::Empty,
            Outcome::Echo,
            Outcome::Timeout,
            Outcome::Error,
        ] {
            let (_, rx) = oneshot::channel();
            let mut pending = Pending::new(Instant::now(), rx);
            pending.finish(outcome);
            pending.finish(Outcome::Error);
        }
        let (_, rx) = oneshot::channel();
        drop(Pending::new(Instant::now(), rx));
    });
    let output = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(!output.contains("PRIVATE_CANDIDATE"));
    assert_eq!(output.lines().count(), 6);
    for code in ["ok", "empty", "echo", "timeout", "stale", "error"] {
        let expected = format!("outcome=\"{code}\"");
        assert_eq!(output.matches(&expected).count(), 1, "{output}");
    }
    assert!(output
        .lines()
        .all(|line| line.contains("event=\"codex.prediction.result\"")
            && line.contains("elapsed_ms=")));
}
#[test]
fn blank_and_echo_are_distinguishable() {
    let context = serde_json::json!({"recent":["pick one"],"answer":"Which fruit?"});
    for (sample, want) in [
        ("", "empty"),
        ("“”", "empty"),
        ("Which fruit?", "echo"),
        ("Mango please.", "ok"),
    ] {
        assert_eq!(
            super::super::policy::classify(sample, &context).code(),
            want
        );
    }
}
