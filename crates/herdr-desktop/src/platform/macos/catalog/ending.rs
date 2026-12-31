//! A single-use, window-local confirmation. Never expose a native binding,
//! queue revision, or the text of another chat's pending messages to a menu.
use super::super::{drafts, files::operation_id};
use super::*;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    LazyLock, Mutex,
};
use std::time::{SystemTime, UNIX_EPOCH};

fn stale() -> Value {
    error("binding_stale")
}
fn conflict() -> Value {
    error("conflict")
}
fn down() -> Value {
    error("unavailable")
}

#[derive(Clone)]
pub(super) struct Closed {
    spent: std::sync::Arc<std::sync::atomic::AtomicBool>,
    workspace: String,
    source: String,
    page: u64,
    expires: Instant,
}
pub(super) struct Permit {
    draft: bool,
    ticket: String,
    target: Value,
    page: u64,
    expires: Instant,
    revision: String,
    state: String,
    queued: usize,
}
struct Snapshot {
    draft: bool,
    revision: String,
    state: String,
    waiting: Vec<String>,
}
impl Snapshot {
    fn parse(data: &Value) -> Result<Self, Value> {
        if data["type"] != "transcript_controls" {
            return Err(down());
        }
        let revision = string(data, "queue_revision", 512)
            .map_err(|_| down())?
            .into();
        let state = match data["state"].as_str() {
            Some(s @ ("idle" | "working" | "blocked")) => s,
            _ => return Err(down()),
        };
        let rows = data["queue"]
            .as_array()
            .filter(|q| q.len() <= 8)
            .ok_or_else(down)?;
        let mut waiting = Vec::new();
        let mut ids = HashSet::new();
        for (i, row) in rows.iter().enumerate() {
            if row["delivery"] != "queue" || !ids.insert(string(row, "id", 256)?) {
                return Err(down());
            }
            match row["sending"].as_bool() {
                Some(true) if i == 0 && matches!(state, "working" | "blocked") => continue,
                Some(false) => waiting.push(string(row, "text", 65536)?.to_owned()),
                _ => return Err(down()),
            }
        }
        Ok(Self {
            draft: data["composer"] != "empty",
            revision,
            state: state.into(),
            waiting,
        })
    }
    fn matches(&self, p: &Permit) -> bool {
        // Revisions are per state. On the only permitted transition the
        // server validates the original working token against the live queue.
        (p.draft || !self.draft)
            && self.waiting.len() == p.queued
            && ((self.state == p.state && self.revision == p.revision)
                || (p.state == "working" && self.state == "idle"))
    }
}
impl Permit {
    fn consume(self, job: &Job, now: Instant) -> Result<Self, Value> {
        if job.params["confirm"] != true {
            return Err(error("needs_confirm"));
        }
        if self.page != job.page
            || job.params["sessionId"] != self.target["session_id"]
            || job.params["ticket"] != self.ticket
        {
            return Err(stale());
        }
        if now >= self.expires {
            return Err(conflict());
        }
        Ok(self)
    }
}
// Two windows must never append the same queue concurrently.
static CLOSING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);
impl Closed {
    pub(super) fn matches(&self, page: u64) -> bool {
        self.page == page && self.expires > Instant::now() && !self.spent.load(Ordering::Acquire)
    }
    pub(super) fn consume(&self) {
        self.spent.store(true, Ordering::Release);
    }
}
pub(super) struct Guard(String);
impl Guard {
    pub(super) fn acquire(id: &str) -> Result<Self, Value> {
        if !CLOSING.lock().map_err(|_| down())?.insert(id.into()) {
            return Err(conflict());
        }
        Ok(Self(id.into()))
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        if let Ok(mut set) = CLOSING.lock() {
            set.remove(&self.0);
        }
    }
}

impl Catalog {
    pub(super) fn reference(&mut self, p: &Value) -> Response {
        let id = string(p, "sessionId", 256)?;
        let value = self.call("session.ref", json!({"sessionId":id}))?;
        let mut out = json!({});
        if let Ok(path) = string(&value, "path", 4096) {
            if std::path::Path::new(path).is_absolute() {
                out["path"] = path.into();
            }
        }
        if !id.starts_with("tmp-") {
            if let Ok(native) = string(&value, "nativeId", 512) {
                if !native.contains('/') && !native.chars().any(char::is_control) {
                    out["nativeId"] = native.into();
                }
            }
        }
        Ok(out)
    }
    fn end_snapshot(&mut self, id: &str) -> Result<(Launch, Value, Snapshot), Value> {
        if id.starts_with("tmp-") {
            return Err(error("unsupported"));
        }
        let launch = self.launch.clone().ok_or_else(down)?;
        let methods = Methods::query(&launch);
        methods.require("transcript.end")?;
        methods.require("transcript.controls")?;
        self.agents()?;
        let target = controls::target(self.bound(id).ok_or_else(stale)?)?;
        let raw = delivery::call(&launch, "transcript.controls", target.clone())?;
        Ok((launch, target, Snapshot::parse(&raw)?))
    }
    pub(super) fn end_info(&mut self, job: &Job) -> Response {
        self.ending = None;
        let id = string(&job.params, "sessionId", 256)?;
        let (_, target, snapshot) = self.end_snapshot(id)?;
        let ticket = operation_id();
        let queued = snapshot.waiting.len();
        let view =
            json!({"state":snapshot.state,"queued":queued,"ticket":ticket,"draft":snapshot.draft});
        self.ending = Some(Permit {
            draft: snapshot.draft,
            ticket,
            page: job.page,
            target,
            expires: Instant::now() + Duration::from_secs(60),
            revision: snapshot.revision,
            state: snapshot.state,
            queued,
        });
        Ok(view)
    }
    pub fn end(&mut self, job: &Job, current: &AtomicU64) -> Response {
        let permit = self
            .ending
            .take()
            .ok_or_else(stale)?
            .consume(job, Instant::now())?;
        let id = string(&job.params, "sessionId", 256)?;
        let _guard = Guard::acquire(id)?;
        let (launch, mut target, snapshot) = self.end_snapshot(id)?;
        if target != permit.target || current.load(Ordering::Acquire) != job.page {
            return Err(stale());
        }
        if !snapshot.matches(&permit) || Instant::now() >= permit.expires {
            return Err(conflict());
        }
        let source = self
            .live
            .agents
            .iter()
            .find(|row| row["id"] == id)
            .and_then(|row| row["source"].as_str())
            .filter(|s| matches!(*s, "pi" | "codex") || super::cc(s))
            .ok_or_else(stale)?
            .to_owned();
        let workspace = string(&target, "workspace_id", 256)?.to_owned();
        target["state"] = permit.state.into();
        target["queue_revision"] = permit.revision.into();
        target["confirm"] = true.into();
        target["client_id"] = operation_id().into();
        target["expires_at_ms"] = (SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| down())?
            .as_millis() as u64
            + 10000)
            .into();
        let undo = if snapshot.waiting.is_empty() {
            None
        } else {
            Some(drafts::append(id, snapshot.waiting.join("\n\n"))?)
        };
        let outcome = if current.load(Ordering::Acquire) != job.page {
            Err(stale())
        } else if Instant::now() >= permit.expires {
            Err(conflict())
        } else {
            delivery::call(&launch, "transcript.end", target)
        };
        if let (Some(receipt), Err(issue)) = (undo, &outcome) {
            if issue["code"] != "timeout" {
                drafts::rollback(receipt).map_err(|_| error("timeout"))?;
            }
        }
        let mut reply = outcome?;
        self.recently_closed
            .retain(|_, c| c.expires > Instant::now());
        // A pending exit is not a reopen grant, even after pane removal.
        self.recently_closed.remove(id);
        let eligible = reply["ok"] == true && reply["exiting"] != true;
        reply["reopen"] = eligible.into();
        if eligible {
            self.recently_closed.insert(
                id.into(),
                Closed {
                    spent: Default::default(),
                    workspace,
                    source,
                    page: job.page,
                    expires: Instant::now() + Duration::from_secs(300),
                },
            );
        }
        Ok(reply)
    }

    // The last cc101 container took the reader with it. The client can
    // display its own cached rows, but this is NOT a transcript subscription.
    // Only a successful, same-page end may supply the identity for resume.
    pub(super) fn closed_view(&mut self, job: &Job, id: &str, issue: Value) -> Response {
        if !matches!(
            issue["code"].as_str(),
            Some("not_found" | "unavailable" | "container_unavailable" | "history_unavailable")
        ) || self.bound(id).is_some()
        {
            return Err(issue);
        }
        let Some(c) = self
            .recently_closed
            .get(id)
            .filter(|c| super::cc(&c.source) && c.matches(job.page))
        else {
            return Err(issue);
        };
        let session = json!({"id":id,"source":c.source,"projectId":c.workspace,"live":false});
        let public_binding = format!("{}:{}", job.page, job.id);
        let mut data = json!({"session":session,"messages":[],"seq":0,"binding":public_binding,"resumeOnly":true});
        let panel = self.open_panel(id, &mut data);
        self.view = Some(View {
            session,
            id: id.into(),
            binding: String::new(),
            public_binding,
            seq: 0,
            panel,
        });
        Ok(data)
    }

    pub fn reopen(&mut self, job: &Job, current: &AtomicU64) -> Response {
        let id = string(&job.params, "sessionId", 256)?;
        let _guard = Guard::acquire(id)?;
        let closed = self.recently_closed.get(id).ok_or_else(stale)?;
        if !closed.matches(job.page) || current.load(Ordering::Acquire) != job.page {
            return Err(stale());
        }
        let launch = self.launch.as_ref().ok_or_else(down)?;
        let deadline = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| down())?
            .as_millis() as u64
            + 4500;
        let args = json!({"session_id":id,"workspace_id":closed.workspace,"source":closed.source,
            "client_id":operation_id(),"expires_at_ms":deadline});
        match delivery::call(launch, "history.resume_background", args) {
            Ok(v)
                if v["type"] == "history_opened"
                    && v["workspace_id"] == closed.workspace
                    && matches!(v["disposition"].as_str(), Some("created" | "existing"))
                    && string(&v, "pane_id", 256).is_ok() =>
            {
                closed.consume();
                self.recently_closed.remove(id);
                Ok(json!({"ok":true}))
            }
            Ok(_) => Err(error("timeout")),
            Err(e)
                if matches!(
                    e["code"].as_str(),
                    Some("resume_timeout" | "resume_duplicate")
                ) =>
            {
                Err(error("timeout"))
            }
            Err(e) => Err(error(e["code"].as_str().unwrap_or("resume_failed"))),
        }
    }
}
#[cfg(test)]
mod tests;
