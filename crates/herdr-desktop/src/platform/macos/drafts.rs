//! One serial writer for all windows. Disk and fsync never run on AppKit.
use super::{
    service::{error, string, Delivery, Job, Response},
    wake,
};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc::{self, SyncSender},
    Arc, LazyLock, Mutex,
};
mod store;
use store::Store;

type Task = Box<dyn FnOnce(&Store) + Send>;
static WRITER: LazyLock<Option<SyncSender<Task>>> = LazyLock::new(|| {
    let store = Store::local()?;
    let (tx, rx) = mpsc::sync_channel::<Task>(64);
    std::thread::Builder::new()
        .name("desktop-drafts".into())
        .spawn(move || {
            let _ = store.request("prune", &Value::Null);
            for task in rx {
                task(&store)
            }
        })
        .ok()?;
    Some(tx)
});
type Change = (Option<Arc<AtomicU64>>, Value);
static CHANGES: Mutex<Vec<Change>> = Mutex::new(Vec::new());
static READY: AtomicBool = AtomicBool::new(false);
fn changed(origin: Option<Arc<AtomicU64>>, data: Value) {
    CHANGES.lock().expect("draft events").push((origin, data));
    READY.store(true, Ordering::Release);
    wake();
}
pub fn changes() -> Vec<Change> {
    if !READY.swap(false, Ordering::AcqRel) {
        return Vec::new();
    }
    std::mem::take(&mut *CHANGES.lock().expect("draft events"))
}
pub fn enabled() -> bool {
    WRITER.is_some()
}

pub struct Port {
    out: mpsc::Sender<Delivery>,
    inbox: mpsc::Receiver<Delivery>,
    current: Arc<AtomicU64>,
}
impl Port {
    pub fn new(current: Arc<AtomicU64>) -> Self {
        let (out, inbox) = mpsc::channel();
        Self {
            out,
            inbox,
            current,
        }
    }
    pub fn poll(&self) -> Option<Delivery> {
        self.inbox.try_recv().ok()
    }
    pub fn submit(&self, job: Job) -> bool {
        let Some(tx) = WRITER.as_ref() else {
            return false;
        };
        let current = self.current.clone();
        let out = self.out.clone();
        tx.try_send(Box::new(move |store| {
            let reply = store
                .request(&job.method, &job.params)
                .map(|(data, change)| {
                    if let Some(event) = change {
                        changed(Some(current), event)
                    }
                    data
                });
            // A closed/stalled window cannot hold the writer for other pages.
            let _ = out.send(Delivery::Reply(job.page, job.id, reply));
            wake();
        }))
        .is_ok()
    }
}

// Called only by the background catalog owner. All earlier page writes
// are complete before a session.renamed event can reach the page.
pub fn migrate(events: &[Value]) {
    for event in events.iter().filter(|e| e["event"] == "session.renamed") {
        let data = event["data"].clone();
        let _ = request("rename", data);
    }
}
/// The caller must keep the receipt until the close result is known.
pub fn append(session: &str, text: String) -> Response {
    request("append", json!({"sessionId":session,"text":text}))
}
pub fn rollback(receipt: Value) -> Response {
    request("rollback", receipt)
}

fn request(method: &'static str, params: Value) -> Response {
    let (tx, rx) = mpsc::channel();
    WRITER
        .as_ref()
        .ok_or_else(|| error("unavailable"))?
        .send(Box::new(move |store| {
            let result = store.request(method, &params).map(|(data, change)| {
                if let Some(event) = change {
                    changed(None, event)
                }
                data
            });
            let _ = tx.send(result);
        }))
        .map_err(|_| error("unavailable"))?;
    rx.recv().map_err(|_| error("unavailable"))?
}
