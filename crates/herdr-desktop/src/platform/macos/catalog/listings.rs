//! Asynchronous replies on the same private reader that owns session IDs.
//! Never hold the service loop in a list/search round trip. Reader disconnect
//! drops the one-shot senders, so no old cursor can continue on a new pipe.
use super::super::service::Delivery;
use super::*;
use std::sync::mpsc::{Receiver, TryRecvError};

#[derive(Default)]
pub struct Listings(Vec<Pending>);
struct Pending {
    page: u64,
    id: u64,
    reply: Receiver<Response>,
    deadline: Instant,
    params: Value,
    remaining: usize,
    items: Vec<Value>,
}
impl Listings {
    pub fn handles(method: &str) -> bool {
        matches!(
            method,
            "history.list" | "history.search" | "history.archived" | "history.hidden"
        )
    }
    pub fn wait(&self, normal: Duration) -> Duration {
        if self.0.is_empty() {
            normal
        } else {
            normal.min(Duration::from_millis(8))
        }
    }
    pub fn begin(&mut self, c: &mut Catalog, job: Job) -> Option<Delivery> {
        match self.start(c, &job) {
            Ok(None) => None,
            Ok(Some(v)) => Some(Delivery::Reply(job.page, job.id, Ok(v))),
            Err(e) => Some(Delivery::Reply(job.page, job.id, Err(e))),
        }
    }
    fn start(&mut self, c: &mut Catalog, job: &Job) -> Result<Option<Value>, Value> {
        let p = &job.params;
        let mut remaining = 0;
        let mut params = match job.method.as_str() {
            "history.list" => {
                remaining = limit(p, 2000)? as usize;
                let mut params = marks::filters(p)?;
                params["projectId"] = string(p, "projectId", 256)?.into();
                params["limit"] = remaining.min(25).into();
                if let Some(action) = p.get("cc101") {
                    if !matches!(action.as_str(), Some("discover" | "retry"))
                        || !p["cursor"].is_null()
                        || p["archived"] == true
                    {
                        return Err(error("unsupported"));
                    }
                    params["cc101"] = action.clone();
                }
                if remaining <= 25 {
                    remaining = 0;
                } // A single page keeps its cursor.
                params
            }
            "history.archived" | "history.hidden" => {
                if c.tree["projects"].as_array().is_some_and(Vec::is_empty) {
                    return Ok(Some(json!({"items":[],"total":0})));
                }
                json!({"limit":limit(p,2000)?})
            }
            "history.search" => json!({"query":string(p,"query",1024)?}),
            _ => return Err(error("unsupported")),
        };
        if job.method != "history.search" && !p["cursor"].is_null() {
            let max = if job.method == "history.list" {
                1024
            } else {
                256
            };
            params["cursor"] = string(p, "cursor", max)?.into();
        }
        if self.0.len() >= 64 {
            return Err(error("busy"));
        }
        let reader = c.reader.as_mut().ok_or_else(|| error("unavailable"))?;
        super::super::metrics::mark("history_start");
        let reply = reader.begin(&job.method, params.clone())?;
        self.0.push(Pending {
            page: job.page,
            id: job.id,
            reply,
            deadline: Instant::now() + Duration::from_secs(12),
            params,
            remaining,
            items: vec![],
        });
        Ok(None)
    }
    pub fn poll(&mut self, c: &mut Catalog) -> Vec<Delivery> {
        let mut ready = vec![];
        self.0.retain_mut(|job| {
            if job.page != c.page {
                return false;
            }
            let result = match job.reply.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) if Instant::now() < job.deadline => return true,
                Err(TryRecvError::Empty) => Err(error("timeout")),
                Err(TryRecvError::Disconnected) => Err(error("unavailable")),
            };
            let result = match result.and_then(|v| job.advance(c, v)) {
                Ok(None) => return true,
                Ok(Some(v)) => Ok(v),
                Err(e) => Err(e),
            };
            super::super::metrics::mark("history_ready");
            ready.push(Delivery::Reply(job.page, job.id, result));
            false
        });
        ready
    }
}
impl Pending {
    fn advance(&mut self, c: &mut Catalog, mut v: Value) -> Result<Option<Value>, Value> {
        if let Some(rows) = v["items"].as_array() {
            for row in rows.iter().filter(|r| r["source"].as_str().is_some_and(cc)) {
                if let (Some(id), Some(project)) = (row["id"].as_str(), row["projectId"].as_str()) {
                    c.cc101_projects.insert(id.to_owned(), project.to_owned());
                }
            }
        }
        if self.remaining == 0 {
            return Ok(Some(v));
        }
        let rows = v["items"]
            .as_array_mut()
            .ok_or_else(|| error("unavailable"))?;
        let empty = rows.is_empty();
        self.remaining = self.remaining.saturating_sub(rows.len());
        self.items.append(rows);
        if empty || self.remaining == 0 || !v["next"].is_string() {
            v["items"] = Value::Array(std::mem::take(&mut self.items));
            return Ok(Some(v));
        }
        if let Some(obj) = self.params.as_object_mut() {
            obj.remove("cc101");
        }
        self.params["cursor"] = v["next"].take();
        self.params["limit"] = self.remaining.min(25).into();
        self.reply = c
            .reader
            .as_mut()
            .ok_or_else(|| error("unavailable"))?
            .begin("history.list", self.params.clone())?;
        self.deadline = Instant::now() + Duration::from_secs(12);
        Ok(None)
    }
}
