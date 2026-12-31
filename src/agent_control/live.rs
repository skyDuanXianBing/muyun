//! One action per verified frame. The App alone can enqueue the resulting
//! keystroke; the next decision requires an ACK and a fresh binding proof.
mod claude;
mod codex;
mod pi;
pub(crate) mod prompt;
mod setting;
pub(crate) use claude::model_choice;
pub(crate) use pi::image_allowed;

use super::Result;
use crate::{
    api::schema::{Method, ResponseResult, TranscriptSubmitParams},
    history::delivery::{Proof, Target},
    pane::ComposerFrame,
};
use serde_json::Value;
use std::{
    sync::mpsc::Receiver,
    time::{Duration, Instant},
};

pub(crate) enum Action {
    Key(&'static str),
    Text(String),
    Done,
    Cancel(&'static str),
    NeedsChoice,
    Unchanged(bool),
    Wait,
}
pub(crate) enum FrameResult {
    Complete(Box<ResponseResult>),
    Sent(Ack),
    Wait,
}
pub(crate) type Ack = Receiver<std::io::Result<()>>;

pub(crate) struct Live {
    pub binding: TranscriptSubmitParams,
    pub proof: Proof,
    pub source: String,
    command: Option<String>,
    pub controls: Value,
    pub started: bool,
    pub writing: bool,
    refreshing: bool,
    pub cancel_reason: Option<&'static str>,
    setting: setting::Guard,
    controller: Controller,
}

enum Controller {
    Answer,
    Stop {
        turn: u64,
        native: bool,
        markers: usize,
        /// Consecutive idle frames whose composer got the sent text back.
        returned: u8,
    },
    Claude(claude::Claude),
    Codex(codex::Codex),
    Pi(pi::Pi, std::sync::Arc<super::catalog::Catalog>),
}

pub(crate) fn binding(method: &Method) -> Result<TranscriptSubmitParams> {
    let t = match method {
        Method::TranscriptControls(t)
        | Method::TranscriptRefreshControls(t)
        | Method::TranscriptSlash(t) => t,
        Method::TranscriptControl(p) => &p.target,
        Method::TranscriptAnswer(p) => &p.target,
        Method::TranscriptEnd(p) => &p.target,
        Method::TranscriptQueueRemove(p)
        | Method::TranscriptQueueEdit(p)
        | Method::TranscriptQueueMove(p)
        | Method::TranscriptQueueResume(p) => &p.target,
        _ => return Err("unsupported"),
    };
    // The verifier uses only the binding. This object cannot pass the
    // nonempty message/client checks in the submission path.
    Ok(TranscriptSubmitParams {
        workspace_id: t.workspace_id.clone(),
        pane_id: t.pane_id.clone(),
        terminal_id: t.terminal_id.clone(),
        session_id: t.session_id.clone(),
        client_id: String::new(),
        expires_at_ms: 0,
        text: String::new(),
    })
}

impl Live {
    pub(crate) fn stop_turn(&self) -> Option<u64> {
        match self.controller {
            Controller::Stop { turn, .. } => Some(turn),
            _ => None,
        }
    }
    /// Claude Code takes an unanswered message back into its composer and
    /// draws no interrupt row. The composer was verified empty before Esc.
    pub(crate) fn text_returned(&mut self, seen: bool) {
        if let Controller::Stop { returned, .. } = &mut self.controller {
            *returned = if seen { returned.saturating_add(1) } else { 0 };
        }
    }
    pub(crate) fn begin(
        method: &Method,
        target: Target,
        stop: Option<u64>,
        blocked: bool,
    ) -> Result<Box<Self>> {
        let source = match target.evidence.provider.as_str() {
            "claude" | "cc101" => "cc101",
            "codex" => "codex",
            "pi" => "pi",
            _ => return Err("unsupported"),
        };
        let binding = binding(method)?;
        let mut recorded = None;
        let panel = matches!(
            method,
            Method::TranscriptControls(_) | Method::TranscriptRefreshControls(_)
        );
        let proof = Proof::check_panel(target, &binding, panel.then_some(&mut recorded))?;
        let command = if blocked {
            proof.pending_command()
        } else {
            None
        };
        if matches!(method, Method::TranscriptAnswer(_)) {
            if !blocked {
                return Err("prompt_changed");
            }
            return Ok(Box::new(Self {
                binding,
                proof,
                source: source.into(),
                command,
                controls: Value::Null,
                started: false,
                writing: true,
                cancel_reason: None,
                setting: Default::default(),
                refreshing: false,
                controller: Controller::Answer,
            }));
        }
        if let Some(turn) = stop {
            let Method::TranscriptControl(p) = method else {
                return Err("unsupported");
            };
            if p.action != "stop"
                || p.confirm
                || p.model.is_some()
                || p.effort.is_some()
                || p.mode.is_some()
            {
                return Err("unsupported");
            }
            return Ok(Box::new(Self {
                binding,
                proof,
                source: source.into(),
                controls: Value::Null,
                started: false,
                writing: true,
                cancel_reason: None,
                command: None,
                setting: Default::default(),
                refreshing: false,
                controller: Controller::Stop {
                    turn,
                    native: false,
                    markers: 0,
                    returned: 0,
                },
            }));
        }
        // The live chooser itself revalidates a write. Do not start a
        // discovery CLI on every ordinary panel read or menu key.
        let force = matches!(method, Method::TranscriptRefreshControls(_));
        let model_source = if source == "cc101" {
            proof.cc_source()?
        } else {
            source
        };
        let (catalog, refreshing) = match super::listing::get(model_source, force) {
            Ok((catalog, _)) => (catalog, false),
            Err(_) if !matches!(method, Method::TranscriptControl(_)) => (
                std::sync::Arc::new(super::catalog::Catalog(Vec::new())),
                false,
            ),
            Err(e) => return Err(e),
        };
        let mut controls = catalog.controls(source);
        controls["can"]["stop"] = true.into();
        controls["can"]["slash"] = true.into();
        if crate::history::attachments::supported(source, proof.foreground.0) {
            controls["can"]["attach"] = serde_json::json!(true)
        }
        if matches!(source, "pi" | "codex") {
            controls["can"]["steer"] = true.into()
        }
        let controller = match source {
            "cc101" => Controller::Claude(claude::Claude::new(
                &mut controls,
                proof.foreground,
                &catalog,
                recorded,
            )),
            "codex" => Controller::Codex(codex::Codex::new(&mut controls, &binding, &proof)?),
            "pi" => Controller::Pi(pi::Pi::Start, catalog),
            _ => return Err("unsupported"),
        };
        let writing = matches!(method, Method::TranscriptControl(_));
        if let Method::TranscriptControl(p) = method {
            if p.action != "set" {
                return Err("unsupported");
            }
            let (kind, id) = choice(p)?;
            let item = controls[kind]["options"]
                .as_array()
                .and_then(|list| list.iter().find(|v| v["id"] == id))
                .ok_or("option_gone")?;
            if item["risky"] == true && !p.confirm {
                return Err("needs_confirm");
            }
        }
        Ok(Box::new(Self {
            binding,
            proof,
            source: source.into(),
            controls,
            started: false,
            cancel_reason: None,
            writing,
            refreshing,
            command,
            setting: Default::default(),
            controller,
        }))
    }
    pub(crate) fn advance(
        &mut self,
        method: &Method,
        frame: &ComposerFrame,
        empty: bool,
    ) -> Result<Action> {
        match &mut self.controller {
            Controller::Answer => Err("prompt_changed"),
            Controller::Stop {
                native,
                markers,
                returned,
                ..
            } => {
                let visible = interrupt_markers(&frame.plain, &self.source);
                if !self.started {
                    *markers = visible;
                    Ok(Action::Key("escape"))
                } else if *returned >= 2 || empty && (*native || visible > *markers) {
                    Ok(Action::Done)
                } else {
                    Ok(Action::Wait)
                }
            }
            Controller::Claude(cc) => cc.step(method, frame, empty, &mut self.controls),
            Controller::Codex(cx) => cx.step(method, frame, empty, &mut self.controls),
            Controller::Pi(pi, catalog) => {
                pi::set_window(&frame.plain, catalog, &mut self.controls);
                pi.step(method, frame, empty, &mut self.controls)
            }
        }
    }
    pub(crate) fn after(mut self: Box<Self>, ack: Option<Ack>, end: Instant) -> Result<Box<Self>> {
        if let Some(ack) = ack {
            ack.recv_timeout(end.saturating_duration_since(Instant::now()))
                .map_err(|_| "timeout")?
                .map_err(|_| "unavailable")?;
        }
        // The cc101 foreground check below already crosses the Docker
        // boundary after each key. A long expanded list must fit inside
        // the same operation deadline. Only shorten the navigation delay:
        // the picker still requires the exact next row and level to appear.
        let wait = if matches!(&self.controller,Controller::Claude(c) if c.phase()=="picker") {
            35
        } else {
            150
        };
        std::thread::sleep(
            Duration::from_millis(wait).min(end.saturating_duration_since(Instant::now())),
        );
        if Instant::now() >= end {
            return Err("timeout");
        }
        self.proof = self.proof.recheck(&self.binding)?;
        if let Controller::Stop { native, .. } = &mut self.controller {
            if self.started && self.source != "cc101" {
                *native = self.proof.turn_result() == Err("stopped")
            }
        }
        Ok(self)
    }
    pub(crate) fn finish(&self, composer: &str) -> ResponseResult {
        if matches!(self.controller, Controller::Answer) {
            ResponseResult::TranscriptAnswered {
                status: "answered".into(),
            }
        } else if self.stop_turn().is_some() {
            ResponseResult::TranscriptControl {
                status: "stopped".into(),
                reason: matches!(&self.controller, Controller::Stop { returned: 2.., .. })
                    .then(|| "text_returned".into()),
                controls: None,
            }
        } else if self.writing {
            ResponseResult::TranscriptControl {
                status: "applied".into(),
                reason: matches!(&self.controller, Controller::Claude(cc) if cc.reread)
                    .then(|| "rereads_history".into()),
                controls: Some(self.controls.clone()),
            }
        } else {
            ResponseResult::TranscriptControls {
                refreshing: self.refreshing,
                controls: self.controls.clone(),
                composer: composer.into(),
                queue: Vec::new(),
                queue_revision: None,
                state: None,
                prompt: None,
                prompt_id: None,
            }
        }
    }
}
pub(super) fn interrupt_markers(screen: &str, source: &str) -> usize {
    screen
        .lines()
        .rev()
        .take(20)
        .filter(|line| match source {
            "pi" => line.trim() == "Operation aborted",
            // Claude Code 2.1.358 marks a stopped answer with a proportion
            // sign, but a stopped tool still uses the old corner.
            "cc101" => line
                .trim()
                .strip_prefix(['⎿', '∷'])
                .is_some_and(|body| body.trim() == "Interrupted · What should Claude do instead?"),
            "codex" => line.trim().starts_with("■ Conversation interrupted"),
            _ => false,
        })
        .count()
}
fn choice(p: &crate::api::schema::TranscriptControlParams) -> Result<(&'static str, &str)> {
    match (p.model.as_deref(), p.effort.as_deref(), p.mode.as_deref()) {
        (Some(v), None, None) => Ok(("model", v)),
        (None, Some(v), None) => Ok(("effort", v)),
        (None, None, Some(v)) => Ok(("mode", v)),
        _ => Err("unsupported"),
    }
}
