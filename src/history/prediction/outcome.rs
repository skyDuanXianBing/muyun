//! Exactly one terminal outcome per claimed prediction, never for prewarming.
//! The observer owns the timer, so eviction and late delivery are visible too.
#[cfg(test)]
mod tests;
use std::time::Instant;
use tokio::sync::oneshot;

pub(super) enum Outcome {
    Ok(String),
    Empty,
    Echo,
    Timeout,
    Stale,
    Error,
}
impl Outcome {
    pub(super) fn code(&self) -> &'static str {
        match self {
            Self::Ok(_) => "ok",
            Self::Empty => "empty",
            Self::Echo => "echo",
            Self::Timeout => "timeout",
            Self::Stale => "stale",
            Self::Error => "error",
        }
    }
}
pub(super) struct Pending {
    start: Instant,
    pub rx: oneshot::Receiver<Outcome>,
    logged: bool,
}
impl Pending {
    pub fn new(start: Instant, rx: oneshot::Receiver<Outcome>) -> Self {
        Self {
            start,
            rx,
            logged: false,
        }
    }
    pub fn finish(&mut self, result: Outcome) -> Option<String> {
        if self.logged {
            return None;
        }
        self.logged = true;
        record(self.start, &result);
        if let Outcome::Ok(text) = result {
            Some(text)
        } else {
            None
        }
    }
}
impl Drop for Pending {
    fn drop(&mut self) {
        if !self.logged {
            self.finish(Outcome::Stale);
        }
    }
}
pub(super) fn record(start: Instant, result: &Outcome) {
    tracing::info!(
        event = "codex.prediction.result",
        subsystem = "prediction",
        outcome = result.code(),
        elapsed_ms = start.elapsed().as_millis() as u64,
        "prediction finished"
    );
}
