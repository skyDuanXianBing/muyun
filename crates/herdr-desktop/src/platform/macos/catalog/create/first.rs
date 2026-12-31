//! Two separate server capabilities. A provisional session is a display
//! handle only: never send it, even if its terminal matches the new tab.
use super::*;
#[cfg(test)]
mod tests;
use std::sync::{
    mpsc::{self, Receiver},
    Arc, Mutex,
};
use std::time::{SystemTime, UNIX_EPOCH};

/// One unclaimed start per window. The UI thread can revoke it without
/// waiting behind a pane lookup, a reader refresh or a queued service job.
#[derive(Default, Clone)]
pub struct FirstGate(Arc<Mutex<Option<(u64, String)>>>);
impl FirstGate {
    pub fn arm(&self, serial: u64, client: &str) -> bool {
        let mut slot = self.0.lock().expect("first launch");
        if slot.is_some() {
            return false;
        }
        *slot = Some((serial, client.to_owned()));
        true
    }
    pub fn cancel(&self, client: &str) {
        let mut slot = self.0.lock().expect("first launch");
        if slot.as_ref().is_some_and(|(_, id)| id == client) {
            slot.take();
        }
    }
    pub fn reset(&self) {
        self.0.lock().expect("first launch").take();
    }
    fn active(&self, serial: u64) -> bool {
        self.0
            .lock()
            .expect("first launch")
            .as_ref()
            .is_some_and(|(id, _)| *id == serial)
    }
    pub fn take(&self, serial: u64) -> bool {
        let mut slot = self.0.lock().expect("first launch");
        slot.take_if(|(id, _)| *id == serial).is_some()
    }
}

pub(super) const WAIT: Duration = Duration::from_secs(120);
pub(super) struct First {
    token: String,
    client: String,
    ids: Value,
    text: String,
}
fn unknown() -> Value {
    error("start_unknown")
}
fn stopped() -> Value {
    error("start_cancelled")
}

impl Starts {
    pub(super) fn start_images(
        &mut self,
        launch: &Launch,
        job: &Job,
        request: Value,
    ) -> Result<(), Value> {
        let p = &job.params;
        if !self.gate.active(job.id) {
            return Err(stopped());
        }
        let reply = delivery::call(launch, "transcript.start", request).map_err(|e| {
            match e["code"].as_str() {
                Some(
                    "start_failed"
                    | "duplicate_request"
                    | "original_folder_missing"
                    | "unsupported",
                ) => e,
                // No attachments have been sent to the server at start.
                Some("denied") => error("start_failed"),
                _ => unknown(),
            }
        })?;
        if reply["type"] != "transcript_started" || reply["workspace_id"] != p["projectId"] {
            return Err(unknown());
        }
        let field = |k| {
            string(&reply, k, 256)
                .map(str::to_owned)
                .map_err(|_| unknown())
        };
        let now = Instant::now();
        self.pending = Some(Pending {
            page: job.page,
            serial: job.id,
            workspace: field("workspace_id")?,
            source: string(p, "source", 16)?.into(),
            pane: field("pane_id")?,
            tab: field("tab_id")?,
            terminal: Some(field("terminal_id")?),
            next: now,
            until: now + WAIT,
            _guard: None,
            first: Some(First {
                token: field("start_token")?,
                client: string(p, "clientId", 128)?.into(),
                text: p["text"].as_str().ok_or_else(unknown)?.into(),
                ids: p["attachments"].clone(),
            }),
            receipt: None,
        });
        Ok(())
    }
}

impl Pending {
    // This is a navigation hint only, never a writable identity. Re-read both
    // sources after the failure: the initial provisional ID may have become
    // a formal session, disappeared, or been replaced during the write.
    pub(super) fn recovery_terminal(&self, catalog: &mut Catalog) -> Option<String> {
        let terminal = self.terminal.as_deref()?;
        let info = delivery::call(
            catalog.launch.as_ref()?,
            "pane.get",
            json!({"pane_id":self.pane}),
        )
        .ok()?;
        let row = &info["pane"];
        if !self.same_pane(row) || !self.same_source(row) {
            return None;
        }
        if catalog.reader.is_none() {
            catalog.connect().ok()?
        }
        catalog.agents().ok()?;
        let mut matches = catalog.live.agents.iter().filter(|a| {
            a["id"]
                .as_str()
                .and_then(|id| catalog.terminal_binding(id))
                .is_some_and(|b| {
                    b["workspace_id"] == self.workspace
                        && b["pane_id"] == self.pane
                        && b["terminal_id"] == terminal
                })
        });
        let agent = matches.next()?;
        let id = string(agent, "id", 256).ok()?;
        (matches.next().is_none()
            && agent["projectId"] == self.workspace
            && agent["source"] == self.source
            && agent["live"] == true
            && agent["provisional"] == true
            && id.starts_with("tmp-")
            && catalog.live.terminal_only.contains_key(id))
        .then(|| id.to_owned())
    }

    pub(super) fn revoked(&self, gate: &FirstGate) -> bool {
        self.first.is_some() && !gate.active(self.serial)
    }

    pub(super) fn progress(
        &mut self,
        catalog: &mut Catalog,
        resolver: &Resolver,
        gate: &FirstGate,
    ) -> Option<Response> {
        if let Some(rx) = &self.receipt {
            return match rx.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => Some(Err(unknown())),
            };
        }
        if self.revoked(gate) {
            return Some(Err(stopped()));
        }
        let ready = self.check(catalog)?;
        if self.first.is_none() || ready.is_err() {
            return Some(ready);
        }
        let first = self.first.take()?;
        let Some(launch) = catalog.launch.clone() else {
            return Some(Err(unknown()));
        };
        let (tx, rx) = mpsc::sync_channel(1);
        let mut params = json!({"workspace_id":self.workspace,"source":self.source,"pane_id":self.pane,
            "terminal_id":self.terminal,"start_token":first.token,"client_id":first.client,"text":first.text});
        let resolver = resolver.clone();
        let gate = gate.clone();
        let serial = self.serial;
        let until = self.until;
        // No socket waits on the AppKit thread. Do not stall other service
        // work for up to 16 seconds while the server checks the first echo.
        let task = std::thread::Builder::new()
            .name("desktop-first-image".into())
            .spawn(move || {
                let result = (|| {
                    let files = resolver.resolve(&first.ids)?;
                    attachments::verify_batch(&files)?;
                    if files.is_empty() {
                        return Err(error("attachment_expired"));
                    }
                    params["attachments"] = Value::Array(files);
                    if Instant::now() >= until {
                        return Err(unknown());
                    }
                    params["expires_at_ms"] = ((SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map_err(|_| unknown())?
                        .as_millis() as u64)
                        + delivery::first_budget(&params).as_millis() as u64)
                        .into();
                    if !gate.take(serial) {
                        return Err(stopped());
                    }
                    let receipt = delivery::call(&launch, "transcript.submit_first", params)?;
                    if receipt["status"] != "written" {
                        let mut issue = unknown();
                        issue["reason"] = receipt
                            .get("reason")
                            .cloned()
                            .unwrap_or_else(|| "unavailable".into());
                        return Err(issue);
                    }
                    ready
                })();
                let _ = tx.send(result);
            });
        if task.is_err() {
            return Some(Err(error("unavailable")));
        }
        self.receipt = Some(rx);
        None
    }
}

pub(super) type Receipt = Receiver<Response>;
