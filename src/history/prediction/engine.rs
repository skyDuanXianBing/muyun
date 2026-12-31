use super::{outcome::Outcome, transport::Host};
use serde_json::Value;
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    thread,
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};

const IDLE: Duration = Duration::from_secs(300);
pub(super) const LIMIT: Duration = Duration::from_secs(12);

#[derive(Clone, Default)]
pub(super) struct Failures(Arc<AtomicUsize>);
impl Failures {
    fn exhausted(&self) -> bool {
        self.0.load(Ordering::Relaxed) >= 3
    }
    fn record(&self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}
struct Request {
    deadline: tokio::time::Instant,
    model: String,
    context: Option<Value>,
    reply: oneshot::Sender<Outcome>,
}

pub(super) struct Engine {
    jobs: mpsc::Sender<Request>,
    quit: Option<oneshot::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}
impl Engine {
    pub(super) fn start(faults: Failures) -> Option<Self> {
        if faults.exhausted() {
            return None;
        }
        let (jobs, rx) = mpsc::channel(1);
        let (quit, stop) = oneshot::channel();
        let thread = thread::Builder::new()
            .name("codex-prediction".into())
            .spawn(move || {
                if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    rt.block_on(serve(rx, stop, faults));
                }
            })
            .ok()?;
        Some(Self {
            jobs,
            quit: Some(quit),
            thread: Some(thread),
        })
    }
    pub(super) fn enqueue(
        &self,
        model: String,
        context: Option<Value>,
    ) -> Option<oneshot::Receiver<Outcome>> {
        let (reply, rx) = oneshot::channel();
        self.jobs
            .try_send(Request {
                model,
                context,
                reply,
                deadline: tokio::time::Instant::now() + LIMIT,
            })
            .ok()?;
        Some(rx)
    }
}
impl Drop for Engine {
    fn drop(&mut self) {
        if let Some(q) = self.quit.take() {
            let _ = q.send(());
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

async fn serve(
    mut jobs: mpsc::Receiver<Request>,
    mut stop: oneshot::Receiver<()>,
    faults: Failures,
) {
    let mut host: Option<Host> = None;
    while !faults.exhausted() {
        let next = tokio::select! {
            biased;
            _=&mut stop=>break,
            job=jobs.recv()=>job,
            _=tokio::time::sleep(IDLE), if host.is_some()=>{
                if let Some(h)=host.take(){h.close().await;}
                continue;
            }
        };
        let Some(mut job) = next else { break };
        if job.reply.is_closed() {
            continue;
        }
        if job.deadline <= tokio::time::Instant::now() {
            let _ = job.reply.send(Outcome::Timeout);
            continue;
        }
        if host.is_none() {
            match Host::start(&job.model) {
                Ok(h) => host = Some(h),
                Err(_) => {
                    faults.record();
                    continue;
                }
            }
        }
        let Some(h) = host.as_mut() else { break };
        let call = async {
            h.prepare(&job.model).await?;
            match job.context {
                None => Ok(Outcome::Empty),
                Some(data) => h.predict(data).await,
            }
        };
        let result = tokio::select! {
            biased;
            _=&mut stop=>break,
            _=job.reply.closed()=>None,
            answer=tokio::time::timeout_at(job.deadline,call)=>Some(answer),
        };
        match result {
            Some(Ok(Ok(text))) => {
                let _ = job.reply.send(text);
            }
            other => {
                let outcome = if matches!(other, Some(Err(_))) {
                    Outcome::Timeout
                } else {
                    Outcome::Error
                };
                let _ = job.reply.send(outcome);
                if let Some(h) = host.take() {
                    h.close().await;
                }
                if matches!(other, Some(Ok(Err(_)))) {
                    faults.record();
                }
            }
        }
    }
    if let Some(h) = host {
        h.close().await;
    }
}
