//! Sampling and inference never run in the App, rendering, or PTY loops.
//! A fresh visible-client observation is required before a result is released.
mod engine;
mod outcome;
use outcome::{Outcome, Pending};
pub(super) mod policy;
mod settings;
mod transport;
pub(crate) use transport::codex_skills;

use super::{providers::codex, reader};
use crate::api::schema::{
    PredictionBinding, PredictionSettingsParams, ResponseResult, TranscriptHint,
};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        mpsc::{self, Receiver, SyncSender},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::oneshot;

#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct Owner {
    pub pane: String,
    pub terminal: String,
    pub foreground: (u32, u64),
    pub revision: u64,
    pub state_seq: Option<u64>,
}
struct Sample {
    owner: Owner,
    binding: Option<PredictionBinding>,
    working: bool,
    time: Instant,
}
type Stamp = (PathBuf, u64, SystemTime);
struct Reply {
    sample: Sample,
    stamp: Option<Stamp>,
    hint: Option<TranscriptHint>,
}
#[derive(Default)]
pub(crate) struct Service {
    worker: Option<Worker>,
    attempts: Attempts,
    failures: engine::Failures,
    disabled: bool,
    last: HashMap<(String, bool), (Instant, Owner)>,
    hints: HashMap<(String, bool), Reply>,
    consumed: HashMap<String, Instant>,
}
struct Worker {
    tx: SyncSender<Sample>,
    stopping: Arc<std::sync::atomic::AtomicBool>,
    rx: Receiver<Reply>,
    handle: thread::JoinHandle<()>,
}
impl Service {
    pub(crate) fn stop(&mut self) {
        if let Some(w) = self.worker.take() {
            w.stopping.store(true, std::sync::atomic::Ordering::Release);
            drop(w.tx);
            let _ = w.handle.join();
        }
        self.last.clear();
        self.hints.clear();
    }
    pub(crate) fn configure(&mut self, p: PredictionSettingsParams) -> Option<ResponseResult> {
        let changed = p.enabled.is_some() || p.model.is_some();
        let reply = settings::configure(p)?;
        if changed {
            self.stop();
            self.disabled = matches!(
                &reply,
                ResponseResult::TranscriptPredictionSettings { enabled: false, .. }
            );
        }
        Some(reply)
    }
    pub(crate) fn invalidate(&mut self, terminal: &str) {
        self.hints.retain(|(t, _), _| t != terminal);
        self.last.retain(|(t, _), _| t != terminal);
    }
    // Called only for an explicit accept, never from the render or polling path.
    pub(crate) fn take(&mut self, owner: &Owner, id: &str) -> Option<String> {
        let reply = self.hints.get(&(owner.terminal.clone(), false))?;
        let hint = reply.hint.as_ref()?;
        if &reply.sample.owner != owner
            || reply.sample.working
            || reply.sample.time.elapsed() >= Duration::from_millis(1500)
            || hint.id != id
            || self.consumed.contains_key(id)
        {
            return None;
        }
        let rec = codex::prediction_record(owner.foreground.0, owner.foreground.1)?;
        if reply.stamp.as_ref()? != &stamp(&rec.identity.locator)? {
            return None;
        }
        let text = hint.text.clone();
        self.consumed.insert(id.into(), Instant::now());
        self.invalidate(&owner.terminal);
        Some(text)
    }
    pub(crate) fn observe(
        &mut self,
        owner: Owner,
        binding: Option<PredictionBinding>,
        working: bool,
    ) -> Option<TranscriptHint> {
        if self.disabled {
            return None;
        }
        if self.worker.is_none() {
            let (tx, rx) = mpsc::sync_channel(16);
            let (out, input) = mpsc::sync_channel(32);
            let attempts = self.attempts.clone();
            let faults = self.failures.clone();
            let stopping = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let stop = stopping.clone();
            let handle = thread::Builder::new()
                .name("prediction-samples".into())
                .spawn(move || {
                    let Some(model) = settings::selected() else {
                        return;
                    };
                    let Some(engine) = engine::Engine::start(faults) else {
                        return;
                    };
                    let mut observer = Observer {
                        attempts,
                        ..Default::default()
                    };
                    while !stop.load(std::sync::atomic::Ordering::Acquire) {
                        let s = if observer.entries.is_empty() {
                            let Ok(s) = rx.recv() else { break };
                            s
                        } else {
                            match rx.recv_timeout(Duration::from_millis(500)) {
                                Ok(s) => s,
                                Err(mpsc::RecvTimeoutError::Timeout) => {
                                    observer.expire();
                                    continue;
                                }
                                Err(_) => break,
                            }
                        };
                        let hint = observer.sample(&engine, &model, &s);
                        let stamp = hint
                            .as_ref()
                            .and_then(|_| observer.entries.get(&s.owner.terminal))
                            .map(|e| e.stamp.clone());
                        let _ = out.try_send(Reply {
                            sample: s,
                            hint,
                            stamp,
                        });
                    }
                })
                .ok()?;
            self.worker = Some(Worker {
                tx,
                rx: input,
                handle,
                stopping,
            });
        }
        let w = self.worker.as_ref()?;
        let now = Instant::now();
        while let Ok(reply) = w.rx.try_recv() {
            let key = reply.sample.owner.terminal.clone();
            if self
                .last
                .get(&(key.clone(), reply.sample.binding.is_some()))
                .is_some_and(|(_, o)| o == &reply.sample.owner)
            {
                self.hints
                    .insert((key, reply.sample.binding.is_some()), reply);
            }
        }
        self.last
            .retain(|_, (at, _)| now.duration_since(*at) < Duration::from_secs(3));
        self.hints
            .retain(|_, r| now.duration_since(r.sample.time) < Duration::from_millis(1800));
        let key = (owner.terminal.clone(), binding.is_some());
        if self.last.get(&key).is_none_or(|(last, o)| {
            o != &owner || now.duration_since(*last) >= Duration::from_millis(300)
        }) {
            if self.last.len() >= 32 && !self.last.contains_key(&key) {
                return None;
            }
            let sample = Sample {
                owner: owner.clone(),
                binding: binding.clone(),
                working,
                time: now,
            };
            match w.tx.try_send(sample) {
                Ok(()) => {
                    self.last.insert(key.clone(), (now, owner.clone()));
                }
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    self.disabled = true;
                    return None;
                }
                Err(_) => return None,
            }
        }
        self.consumed
            .retain(|_, at| at.elapsed() < Duration::from_secs(60));
        let r = self.hints.get(&key)?;
        if r.hint
            .as_ref()
            .is_some_and(|h| self.consumed.contains_key(&h.id))
        {
            return None;
        }
        (!working && r.sample.owner == owner && r.sample.binding == binding)
            .then(|| r.hint.clone())
            .flatten()
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        self.stop();
    }
}

// Shared across changes to the model or the on/off switch. Claim before
// dispatch, not on success, including cancellation and queue-full outcomes.
#[derive(Default, Clone)]
struct Attempts(Arc<Mutex<HashMap<String, Instant>>>);
impl Attempts {
    fn claim(&self, id: &str, anchor: &str) -> bool {
        let Ok(mut m) = self.0.lock() else {
            return false;
        };
        m.retain(|_, at| at.elapsed() < Duration::from_secs(60));
        m.insert(
            reader::digest(&[id.as_bytes(), anchor.as_bytes()]),
            Instant::now(),
        )
        .is_none()
    }
}
#[derive(Default)]
struct Observer {
    attempts: Attempts,
    entries: HashMap<String, Entry>,
    ignored: HashMap<String, (PathBuf, u64, SystemTime)>,
    warm: Option<(Instant, oneshot::Receiver<Outcome>)>,
}
struct Entry {
    owner: Owner,
    stamp: Stamp,
    anchor: String,
    since: Instant,
    seen: Instant,
    pending: Option<Pending>,
    hint: Option<TranscriptHint>,
}
fn stamp(path: &std::path::Path) -> Option<(PathBuf, u64, SystemTime)> {
    let m = path.symlink_metadata().ok()?;
    m.is_file()
        .then_some((path.into(), m.len(), m.modified().ok()?))
}
fn recent(timestamp: i64) -> bool {
    let Some(now) = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_millis() as i64)
    else {
        return false;
    };
    (0..12000).contains(&now.saturating_sub(timestamp))
}
impl Observer {
    fn expire(&mut self) {
        self.entries
            .retain(|_, e| e.seen.elapsed() < Duration::from_secs(3));
    }
    fn sample(
        &mut self,
        engine: &engine::Engine,
        model: &str,
        s: &Sample,
    ) -> Option<TranscriptHint> {
        if s.time.elapsed() > Duration::from_secs(1) {
            return None;
        }
        let key = &s.owner.terminal;
        self.expire();
        if s.working {
            self.entries.remove(key);
            if self
                .warm
                .as_ref()
                .is_none_or(|(t, _)| t.elapsed() >= Duration::from_secs(30))
            {
                self.warm = Some((Instant::now(), engine.enqueue(model.into(), None)?));
            }
            return None;
        }
        let (pid, start) = s.owner.foreground;
        let rec = codex::prediction_record(pid, start)?;
        let id = reader::session_id("codex", &rec.identity);
        if s.binding
            .as_ref()
            .is_some_and(|b| b.session_id != id || b.answer_anchor.is_none())
        {
            return None;
        }
        let st = stamp(&rec.identity.locator)?;
        if self.ignored.get(key) == Some(&st) {
            return None;
        }
        let valid = self
            .entries
            .get(key)
            .is_some_and(|e| e.owner == s.owner && e.stamp == st);
        if !valid {
            self.entries.remove(key);
            if self.ignored.len() >= 64 {
                self.ignored.clear();
            }
            self.ignored.insert(key.clone(), st.clone());
            if st.2.elapsed().is_ok_and(|t| t > Duration::from_secs(15)) {
                return None;
            }
            let (anchor, finished, context) = reader::completed_codex(&rec)?;
            if !recent(finished)
                || s.time.elapsed() > Duration::from_secs(2)
                || stamp(&rec.identity.locator)? != st
            {
                return None;
            }
            self.ignored.remove(key);
            if s.binding
                .as_ref()
                .is_some_and(|b| b.answer_anchor.as_ref() != Some(&anchor))
            {
                return None;
            }
            if !self.attempts.claim(&id, &anchor) {
                return None;
            }
            let Some(rx) = engine.enqueue(model.into(), Some(context)) else {
                outcome::record(s.time, &Outcome::Error);
                return None;
            };
            let pending = Pending::new(s.time, rx);
            self.entries.insert(
                key.clone(),
                Entry {
                    owner: s.owner.clone(),
                    stamp: st,
                    anchor,
                    since: s.time,
                    seen: s.time,
                    pending: Some(pending),
                    hint: None,
                },
            );
        }
        let entry = self.entries.get_mut(key)?;
        if s.binding
            .as_ref()
            .is_some_and(|b| b.answer_anchor.as_ref() != Some(&entry.anchor))
        {
            return None;
        }
        entry.seen = s.time;
        if let Some(wait) = &mut entry.pending {
            let result = if entry.since.elapsed() >= engine::LIMIT {
                Outcome::Timeout
            } else {
                match wait.rx.try_recv() {
                    Ok(result) => result,
                    Err(oneshot::error::TryRecvError::Closed) => Outcome::Error,
                    Err(oneshot::error::TryRecvError::Empty) => return None,
                }
            };
            entry.hint = wait.finish(result).map(|text| TranscriptHint {
                id: reader::digest(&[key.as_bytes(), id.as_bytes(), entry.anchor.as_bytes()]),
                text,
            });
            entry.pending = None;
        }
        entry.hint.clone()
    }
}

#[test]
fn dual_readers_and_reconfiguration_cannot_retry_a_turn() {
    let desktop = Attempts::default();
    let tui = desktop.clone();
    assert!(desktop.claim("session", "turn"));
    assert!(!tui.claim("session", "turn"));
    assert!(tui.claim("session", "next"));
    assert!(tui.claim("another", "turn"));
    assert!(!desktop.claim("session", "turn"));
}
