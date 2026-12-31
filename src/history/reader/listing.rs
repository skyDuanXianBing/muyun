//! Keep slow catalog I/O off the single owner of the open transcript.
//! The bounded work queue never blocks input; completed scans wake that same
//! owner through the existing input channel, even with no live subscription.
use super::*;
use std::sync::mpsc::{self, SyncSender};

#[derive(Deserialize)]
pub(super) struct Request {
    id: String,
    method: String,
    params: Value,
}

pub(super) type Job = (Request, catalog::Scan);
pub(super) enum Input {
    Line(Vec<u8>),
    Finished(Request, Result<catalog::Scan>),
    Sources(Value),
    Closed,
}

pub(super) fn worker(done: SyncSender<Input>) -> io::Result<SyncSender<Job>> {
    let (tx, rx) = mpsc::sync_channel::<Job>(64);
    std::thread::Builder::new()
        .name("history-scan".into())
        .spawn(move || {
            let mut worker = Catalog::default();
            for (q, plan) in rx {
                let result = plan.run(&mut worker, &q.method, &q.params);
                if done.send(Input::Finished(q, result)).is_err() {
                    break;
                }
            }
        })?;
    Ok(tx)
}

impl Reader {
    pub(super) fn dispatch(&mut self, input: Input, scans: &SyncSender<Job>) -> Option<Value> {
        let (id, result) = match input {
            Input::Closed => return None,
            Input::Sources(sources) => {
                self.events
                    .push(json!({"event":"sources.changed","data":{"sources":sources}}));
                return None;
            }
            Input::Finished(q, result) => {
                let response =
                    result.and_then(|scan| self.catalog.install(scan, &q.method, &q.params));
                (q.id, response)
            }
            Input::Line(line) => {
                let Ok(q) = serde_json::from_slice::<Request>(&line) else {
                    return Some(error("", "unsupported"));
                };
                if q.id.is_empty() || q.id.len() > 128 || !q.params.is_object() {
                    return Some(error("", "unsupported"));
                }
                if catalog::listing(&q.method) {
                    let id = q.id.clone();
                    return scans
                        .try_send((q, self.catalog.plan()))
                        .err()
                        .map(|_| error(&id, "busy"));
                }
                (q.id, self.request(&q.method, &q.params))
            }
        };
        Some(match result {
            Ok(value) => json!({"id":id,"ok":true,"result":value}),
            Err(code) => error(&id, code),
        })
    }
}
