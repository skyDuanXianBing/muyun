//! Only the server loop mutates a queue. Text lives in memory and on the
//! private handoff stream; never in snapshots, logs or event broadcasts.
use super::HeadlessServer;
use crate::{
    api::{
        schema::{Method, Request, ResponseResult, TranscriptSubmitParams as Input},
        ApiRequestMessage,
    },
    app::App,
    detect::AgentState,
    history::delivery::{plain_text, Proof, Result, STALE},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Serialize, Deserialize)]
struct Item {
    id: String,
    input: Input,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    command: Option<String>,
}
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Saved {
    items: Vec<Item>,
    foreground: (u32, u64),
    revision: u64,
    pause: Option<String>,
    last: Option<[u8; 32]>,
}
struct Flight {
    receipt: Receiver<String>,
    started: bool,
}
struct Line {
    data: Saved,
    idle: Option<Instant>,
    shell_check: Option<Instant>,
    flight: Option<Flight>,
    approved: bool,
}
mod end;
pub(super) use end::reply_after_close;
#[derive(Default)]
pub(crate) struct Queues {
    end_views: HashMap<String, end::View>,
    lines: HashMap<String, Line>,
    next: Option<Instant>,
}
#[derive(Clone, Copy)]
pub(super) struct Gate {
    last: Option<[u8; 32]>,
    approved: bool,
    revision: u64,
    foreground: (u32, u64),
}
impl Gate {
    pub(super) fn check(self, proof: &Proof) -> Result<Option<[u8; 32]>> {
        if self.foreground != proof.foreground {
            return Err(STALE);
        }
        if self.revision != proof.revision {
            return Err("manual_input");
        }
        self.settled(proof.turn_result())
    }
    fn settled(&self, result: Result<[u8; 32]>) -> Result<Option<[u8; 32]>> {
        if self.approved {
            return Ok(result.ok());
        }
        let token = result?;
        if self.last == Some(token) {
            return Err("status_unknown");
        }
        Ok(Some(token))
    }
}
fn same(a: &Input, b: &Input) -> bool {
    a.session_id == b.session_id
        && a.pane_id == b.pane_id
        && a.workspace_id == b.workspace_id
        && a.terminal_id == b.terminal_id
}
impl Line {
    fn new(data: Saved) -> Self {
        Self {
            data,
            idle: None,
            shell_check: None,
            flight: None,
            approved: false,
        }
    }
    fn pause(&mut self, reason: &str) {
        self.data.pause = Some(reason.into());
        self.idle = None;
        self.approved = false;
    }
    fn collect(&mut self) {
        if let Some(f) = self.flight.as_ref() {
            let reply = match f.receipt.try_recv() {
                Err(TryRecvError::Empty) => return,
                Ok(s) => serde_json::from_str::<Value>(&s).unwrap_or_default(),
                Err(_) => Value::Null,
            };
            if f.started {
                self.data.items.remove(0);
                if reply["result"]["status"] != "written" {
                    self.pause("uncertain")
                }
            } else {
                match reply["error"]["code"].as_str() {
                    Some("agent_working" | "conflict" | "screen_changing") => (),
                    Some(reason) => self.pause(reason),
                    None => self.pause("unavailable"),
                }
            }
            self.flight = None;
            self.idle = None;
        }
    }
    fn poll(&mut self, app: &App, now: Instant) -> Option<(ApiRequestMessage, Gate)> {
        if self.flight.is_some() {
            self.collect();
            return None;
        }
        if self.data.pause.is_some() {
            return None;
        }
        let input = &self.data.items.first()?.input;
        match app.queue_state(input) {
            Err(e) => {
                self.pause(e);
                return None;
            }
            Ok((_, r)) if r != self.data.revision => {
                self.pause("manual_input");
                return None;
            }
            Ok((AgentState::Working, _)) => {
                // Only nonempty queues, at most one frame per second. A
                // completed foreground still needs the normal reply receipt.
                if self.shell_check.is_some_and(|at| now < at) {
                    return None;
                }
                self.shell_check = Some(now + Duration::from_secs(1));
                if !app.background_prompt(input, false) {
                    self.idle = None;
                    self.approved = false;
                    return None;
                }
            }
            Ok((AgentState::Blocked, _)) => {
                self.pause("blocked");
                return None;
            }
            Ok((AgentState::Unknown, _)) => {
                self.pause("status_unknown");
                return None;
            }
            Ok((AgentState::Idle, _)) => (),
        }
        if now.duration_since(*self.idle.get_or_insert(now)) < Duration::from_millis(850) {
            return None;
        }
        let mut p = input.clone();
        p.expires_at_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_millis() as u64
            + 10000;
        p.client_id = crate::platform::new_start_token().ok()?;
        let (tx, rx) = mpsc::channel();
        self.flight = Some(Flight {
            receipt: rx,
            started: false,
        });
        Some((
            ApiRequestMessage {
                request: Request {
                    id: "queue".into(),
                    // A queued command re-enters the v2 validator at dispatch.
                    // Never downgrade a stale command into ordinary text.
                    method: match self.data.items[0].command.clone() {
                        Some(id) => Method::TranscriptSubmitV2(
                            crate::api::schema::TranscriptSubmitV2Params {
                                submit: p,
                                command: Some(id),
                                delivery: None,
                                clear_draft: false,
                                draft_token: None,
                                attachments: vec![],
                            },
                        ),
                        None => Method::TranscriptSubmit(p),
                    },
                },
                respond_to: tx,
                response_write_complete: None,
            },
            Gate {
                last: self.data.last,
                approved: self.approved,
                revision: self.data.revision,
                foreground: self.data.foreground,
            },
        ))
    }
}
impl Queues {
    pub(in crate::server::headless) fn due(&self) -> bool {
        self.next.is_some_and(|t| Instant::now() >= t)
    }
    pub(in crate::server::headless) fn in_flight(&self) -> bool {
        self.lines.values().any(|l| l.flight.is_some())
    }
    pub(in crate::server::headless) fn save(&self) -> Vec<Saved> {
        self.lines.values().map(|l| l.data.clone()).collect()
    }
    pub(in crate::server::headless) fn restore(
        &mut self,
        app: &App,
        rows: Vec<Saved>,
    ) -> std::io::Result<()> {
        let invalid = || std::io::Error::other("cannot restore pending input");
        if rows.iter().map(|q| q.items.len()).sum::<usize>() > 64 {
            return Err(invalid());
        }
        for mut q in rows {
            let first = &q.items.first().ok_or_else(invalid)?.input;
            if q.items.len() > 8
                || q.items.iter().any(|item| {
                    !same(first, &item.input)
                        || !match item.command.as_deref() {
                            Some(id) => crate::agent_control::slash::syntax(id, &item.input.text),
                            None => plain_text(&item.input.text),
                        }
                        || item.input.text.trim().is_empty()
                })
            {
                return Err(invalid());
            }
            let terminal = app.queue_terminal(first).map_err(|_| invalid())?;
            let id = first.session_id.clone();
            for item in &mut q.items {
                item.input.terminal_id.clone_from(&terminal)
            }
            // The new PTY owner has a new input counter. Rebind by exact
            // restored pane and foreground; never inherit an old input lease.
            q.pause.get_or_insert_with(|| "handoff".into());
            if self.lines.insert(id, Line::new(q)).is_some() {
                return Err(invalid());
            }
        }
        Ok(())
    }
    pub(super) fn stop(&mut self, p: &Input) {
        if let Some(line) = self.lines.get_mut(&p.session_id) {
            if same(p, &line.data.items[0].input) {
                line.pause("stopped")
            }
        }
    }
    pub(super) fn contains(&self, p: &Input) -> bool {
        self.lines.contains_key(&p.session_id)
    }
    pub(in crate::server::headless) fn show(
        &mut self,
        app: &App,
        b: &Input,
        proof: &Proof,
        result: &mut ResponseResult,
    ) {
        self.describe_end(app, b, proof, result);
        let ResponseResult::TranscriptControls {
            controls, queue, ..
        } = result
        else {
            return;
        };
        controls["can"]["queue"] = true.into();
        let Some(line) = self.lines.get(&b.session_id) else {
            return;
        };
        if !same(&line.data.items[0].input, b) || proof.foreground != line.data.foreground {
            return;
        }
        for (i, item) in line.data.items.iter().enumerate() {
            queue.push(crate::api::schema::TranscriptQueueEntry {
                id: item.id.clone(),
                client_id: item.input.client_id.clone(),
                delivery: "queue".into(),
                text: item.input.text.clone(),
                removable: i != 0 || line.flight.is_none(),
                sending: i == 0 && line.flight.as_ref().is_some_and(|f| f.started),
                paused_reason: line.data.pause.clone(),
            })
        }
    }
    pub(in crate::server::headless) fn enqueue(
        &mut self,
        p: &Input,
        foreground: (u32, u64),
        revision: u64,
        last: Option<[u8; 32]>,
        command: Option<String>,
    ) -> Result<String> {
        if self
            .lines
            .values()
            .map(|l| l.data.items.len())
            .sum::<usize>()
            >= 64
        {
            return Err("conflict");
        }
        let id = crate::platform::new_start_token().map_err(|_| "unavailable")?;
        let line = self.lines.entry(p.session_id.clone()).or_insert_with(|| {
            Line::new(Saved {
                items: Vec::new(),
                foreground,
                revision,
                last,
                pause: None,
            })
        });
        if line.data.foreground != foreground
            || line
                .data
                .items
                .first()
                .is_some_and(|item| !same(&item.input, p))
        {
            return Err(STALE);
        }
        if line.data.items.len() >= 8 {
            return Err("conflict");
        }
        if line
            .data
            .items
            .iter()
            .any(|item| item.input.client_id == p.client_id)
        {
            return Err("duplicate_request");
        }
        self.end_views.remove(&p.session_id);
        line.data.items.push(Item {
            id: id.clone(),
            input: p.clone(),
            command,
        });
        self.next = Some(Instant::now());
        Ok(id)
    }
    pub(super) fn started(&mut self, p: &Input, last: Option<[u8; 32]>) {
        if let Some(line) = self.lines.get_mut(&p.session_id) {
            if let Some(f) = &mut line.flight {
                f.started = true
            }
            line.data.last = last;
            line.approved = false;
        }
    }
    pub(super) fn change(
        &mut self,
        method: &Method,
        b: &Input,
        foreground: (u32, u64),
        revision: u64,
        working: bool,
    ) -> Result<()> {
        let (Method::TranscriptQueueRemove(p)
        | Method::TranscriptQueueEdit(p)
        | Method::TranscriptQueueMove(p)
        | Method::TranscriptQueueResume(p)) = method
        else {
            return Err("unsupported");
        };
        let line = self.lines.get_mut(&b.session_id).ok_or("queue_gone")?;
        if line.data.foreground != foreground || !same(&line.data.items[0].input, b) {
            return Err(STALE);
        }
        let items = &mut line.data.items;
        let i = items
            .iter()
            .position(|e| e.id == p.queue_id)
            .ok_or("queue_gone")?;
        if line.flight.is_some() && (i == 0 || p.index == Some(0)) {
            return Err("queue_gone");
        }
        match (method, p.text.as_deref(), p.index) {
            (Method::TranscriptQueueRemove(_), None, None) => {
                items.remove(i);
            }
            (Method::TranscriptQueueEdit(_), Some(text), None)
                if items[i].command.is_none() && !text.trim().is_empty() && plain_text(text) =>
            {
                items[i].input.text = text.into()
            }
            (Method::TranscriptQueueMove(_), None, Some(to)) if to < items.len() => {
                let item = items.remove(i);
                items.insert(to, item);
            }
            (Method::TranscriptQueueResume(_), None, None)
                if i == 0 && line.data.pause.is_some() =>
            {
                if working {
                    return Err("agent_working");
                }
                line.data.revision = revision;
                line.data.pause = None;
                line.idle = None;
                line.approved = true;
                self.next = Some(Instant::now());
            }
            _ => return Err("unsupported"),
        }
        self.end_views.remove(&b.session_id);
        if items.is_empty() {
            self.lines.remove(&b.session_id);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
impl HeadlessServer {
    pub(in crate::server::headless) fn poll_transcript_queues(&mut self) {
        if self.handoff_in_progress || self.host_shutdown_requested() {
            return;
        }
        let now = Instant::now();
        let mut ready = Vec::new();
        self.queues.lines.retain(|_, line| {
            if let Some(request) = line.poll(&self.app, now) {
                ready.push(request)
            }
            !line.data.items.is_empty()
        });
        self.queues.next = self
            .queues
            .lines
            .values()
            .any(|l| l.data.pause.is_none() || l.flight.is_some())
            .then(|| now + Duration::from_millis(250));
        for (msg, gate) in ready {
            self.start_queued_action(msg, Some(gate));
        }
    }
}
