//! The public background route deliberately bypasses focus projection. A
//! checked body and its Enter are separate, expiring queue operations.
#![cfg(unix)]
use super::{api, Checked, HeadlessServer, ServerEvent};
use crate::agent_control::live::FrameResult;
use crate::{
    api::schema::{HistoryOpenParams, Method, ResponseResult, SuccessResponse},
    history::delivery::{self, Proof, Result},
};
use std::{
    sync::{Arc, LazyLock},
    time::Instant,
};

mod first;
enum Step {
    PiPath(Box<first::PiWait>),
    End(Box<Proof>, delivery::ExitWatch),
    Queue(Box<Proof>, Option<[u8; 32]>),
    Live(Box<crate::agent_control::live::Live>),
    Resume(Checked),
    Body(Proof),
    Enter(Proof),
    UndoAttachment(Proof),
    RejectedBlank(Box<Proof>, String, &'static str),
    AttachmentFailed { residue: bool },
    Receipt(bool),
    Suggestion(Option<delivery::SuggestionRead>),
}
#[derive(Clone, Copy, PartialEq)]
enum ControlWrite {
    None,
    Other,
    Navigating,
    Submitted,
    Cancelling,
}

// Mutually exclusive: a draft clear can never accompany attachments.
#[derive(Clone, Copy, PartialEq, Eq)]
enum StagedInput {
    None,
    DraftCleared,
    // A bound attachment body was queued, but Enter has not been queued.
    Attachment,
}
#[derive(Clone, Copy, PartialEq)]
enum Chooser {
    Fresh,
    AwaitEmptyDismissal,
    ResumePaste,
    Done,
}
struct Job {
    msg: api::ApiRequestMessage,
    end: Instant,
    v2: bool,
    waiting: bool,
    control_write: ControlWrite,
    draining: bool,
    command: Option<String>,
    steering: Option<u64>,
    last: Option<[u8; 32]>,
    clear: Option<[u8; 32]>,
    staged: StagedInput,
    chooser: Chooser,
    // Stage name during setting, refusal reason while cancelling a dialog.
    control_reason: Option<&'static str>,
    _permit: tokio::sync::OwnedSemaphorePermit,
}
pub(crate) struct Completion {
    job: Job,
    result: Result<Step>,
}
#[cfg(test)]
impl Completion {
    pub(super) fn mock_tool(&mut self, program: &str) {
        if let Ok(Step::Resume(c)) = &mut self.result {
            c.argv = vec![program.to_owned()];
        }
    }
}
fn rejection(id: String, code: &str, v2: bool) -> String {
    tracing::info!(reason = code, "desktop request refused");
    if code == "original_folder_missing" {
        return crate::api::schema::ReasonErrorResponse::missing_history_folder(id);
    }
    let code = match code {
        "busy" | "queue_full" if v2 => "conflict",
        "agent_working"
        | "terminal_draft"
        | "composer_unrecognized"
        | "screen_changing"
        | "status_unknown"
        | "queue_full"
            if !v2 =>
        {
            "busy"
        }
        _ => code,
    };
    crate::server::client_commands::error_response(id, code, "desktop action not confirmed")
}
fn attachment_failed(id: String, residue: bool) -> String {
    api::schema::ReasonErrorResponse::attachment_failed(id, residue, false)
}
fn fail(msg: &api::ApiRequestMessage, code: &str, v2: bool) {
    let _ = msg
        .respond_to
        .send(rejection(msg.request.id.clone(), code, v2));
}
fn interrupted(
    id: String,
    progress: ControlWrite,
    reason: &str,
    detail: Option<&str>,
    answering: bool,
) -> String {
    let dialog = detail.filter(|_| progress == ControlWrite::Cancelling);
    if matches!(
        progress,
        ControlWrite::Navigating | ControlWrite::Submitted | ControlWrite::Cancelling
    ) {
        let stage = if dialog.is_some() {
            "cancel"
        } else {
            detail.unwrap_or("unknown")
        };
        let committed = progress != ControlWrite::Navigating;
        tracing::info!(stage, reason, committed, "setting interrupted");
        if !committed {
            return serde_json::to_string(&SuccessResponse {
                id,
                result: ResponseResult::TranscriptControl {
                    status: "unchanged".into(),
                    controls: None,
                    reason: Some("terminal_not_clean".into()),
                },
            })
            .unwrap_or_default();
        }
    } else {
        tracing::info!(reason, "control interrupted");
    }
    control_uncertain(id, dialog, answering)
}
fn control_uncertain(id: String, reason: Option<&str>, answering: bool) -> String {
    if answering {
        return serde_json::to_string(&SuccessResponse {
            id,
            result: ResponseResult::TranscriptAnswered {
                status: "uncertain".into(),
            },
        })
        .unwrap_or_default();
    }
    serde_json::to_string(&SuccessResponse {
        id,
        result: ResponseResult::TranscriptControl {
            status: "uncertain".into(),
            reason: reason.map(String::from),
            controls: None,
        },
    })
    .unwrap_or_default()
}
fn suggestion(id: String, suggestion: Option<api::schema::TranscriptHint>) -> String {
    serde_json::to_string(&SuccessResponse {
        id,
        result: ResponseResult::TranscriptSuggestion { suggestion },
    })
    .unwrap_or_default()
}
fn receipt(id: String, written: bool, v2: bool, steer: bool) -> String {
    serde_json::to_string(&SuccessResponse {
        id,
        result: ResponseResult::TranscriptSubmitted {
            delivery: v2.then(|| if steer { "steer".into() } else { "now".into() }),
            queue_id: None,
            status: if steer && written {
                "queued".into()
            } else if written {
                "written".into()
            } else {
                "uncertain".into()
            },
        },
    })
    .unwrap_or_default()
}
impl HeadlessServer {
    pub(in crate::server::headless) fn start_desktop_action(
        &mut self,
        msg: api::ApiRequestMessage,
    ) -> bool {
        self.start_queued_action(msg, None)
    }
    pub(super) fn start_queued_action(
        &mut self,
        mut msg: api::ApiRequestMessage,
        gate: Option<super::queue::Gate>,
    ) -> bool {
        let mut stop = None;
        let mut blocked = false;
        let mut enqueue = false;
        let mut steering = None;
        let changing = matches!(
            msg.request.method,
            Method::TranscriptQueueRemove(_)
                | Method::TranscriptQueueEdit(_)
                | Method::TranscriptQueueMove(_)
                | Method::TranscriptQueueResume(_)
        );
        static SLOTS: LazyLock<Arc<tokio::sync::Semaphore>> =
            LazyLock::new(|| Arc::new(tokio::sync::Semaphore::new(8)));
        let changed = self.drain_all_internal_events_with_forwarding();
        let mut first = None;
        let mut clear = None;
        let mut files = Vec::new();
        let mut command = None;
        if let Method::TranscriptSubmitFirst(p) = &mut msg.request.method {
            first = match self.app.first_lease(p) {
                Ok(lease) => {
                    tracing::info!(stage = "authorized", consumed = true, "first ticket");
                    Some(lease)
                }
                Err(code) => {
                    tracing::info!(
                        reason = code,
                        stage = "ticket",
                        consumed = false,
                        "first request rejected"
                    );
                    fail(&msg, code, true);
                    return changed;
                }
            };
            files = std::mem::take(&mut p.attachments);
            msg.request.method = Method::TranscriptSubmit(api::schema::TranscriptSubmitParams {
                workspace_id: p.workspace_id.clone(),
                pane_id: p.pane_id.clone(),
                terminal_id: p.terminal_id.clone(),
                session_id: p.start_token.clone(),
                client_id: p.client_id.clone(),
                expires_at_ms: p.expires_at_ms,
                text: std::mem::take(&mut p.text),
            });
        }
        let v2 = if let Method::TranscriptSubmitV2(p) = &mut msg.request.method {
            enqueue = p.delivery.as_deref() == Some("queue");
            let steer = p.delivery.as_deref() == Some("steer");
            command = p.command.take();
            if command.is_some() && steer
                || (enqueue || steer || command.is_some())
                    && (p.clear_draft || !p.attachments.is_empty() || p.draft_token.is_some())
                || p.delivery
                    .as_deref()
                    .is_some_and(|d| !matches!(d, "now" | "queue" | "steer"))
            {
                fail(&msg, "unsupported", true);
                return changed;
            }
            if steer {
                match self.app.active_turn(&p.submit) {
                    Ok(turn) => steering = Some(turn),
                    Err(e) => {
                        fail(&msg, e, true);
                        return changed;
                    }
                }
            }
            if p.clear_draft && !p.attachments.is_empty() {
                fail(&msg, "unsupported", true);
                return changed;
            }
            match (p.clear_draft, p.draft_token.as_deref()) {
                (false, None) => {}
                (true, Some(token)) => match self.app.take_draft(token) {
                    Ok(hash) => clear = Some(hash),
                    Err(code) => {
                        fail(&msg, code, true);
                        return changed;
                    }
                },
                _ => {
                    fail(&msg, "needs_confirm", true);
                    return changed;
                }
            }
            files = std::mem::take(&mut p.attachments);
            msg.request.method = Method::TranscriptSubmit(p.submit.clone());
            true
        } else {
            false
        };
        let refreshing = matches!(msg.request.method, Method::TranscriptRefreshControls(_));
        let reading = refreshing || matches!(msg.request.method, Method::TranscriptControls(_));
        let v2 = changing
            || gate.is_some()
            || first.is_some()
            || v2
            || reading
            || matches!(
                msg.request.method,
                Method::TranscriptControl(_)
                    | Method::TranscriptAnswer(_)
                    | Method::TranscriptEnd(_)
            );
        if self.host_shutdown_requested() || self.handoff_in_progress {
            fail(&msg, "unavailable", v2);
            return changed;
        }
        if let Method::TranscriptSuggestion(p) = &msg.request.method {
            // A slow Docker read cannot consume any write permits or reserve
            // a client ID. Only a visible, plausible hint needs identity I/O.
            static READS: LazyLock<Arc<tokio::sync::Semaphore>> =
                LazyLock::new(|| Arc::new(tokio::sync::Semaphore::new(2)));
            let Ok(permit) = READS.clone().try_acquire_owned() else {
                let _ = msg.respond_to.send(suggestion(msg.request.id, None));
                return changed;
            };
            let Some(read) = self.app.begin_suggestion_read(p) else {
                let _ = msg.respond_to.send(suggestion(msg.request.id, None));
                return changed;
            };
            let job = Job {
                msg,
                end: Instant::now() + std::time::Duration::from_secs(2),
                _permit: permit,
                v2: false,
                waiting: false,
                control_write: ControlWrite::None,
                draining: false,
                command: None,
                steering: None,
                last: None,
                clear: None,
                staged: StagedInput::None,
                chooser: Chooser::Fresh,
                control_reason: None,
            };
            self.launch_action(job, false, move |job| {
                let Method::TranscriptSuggestion(p) = &job.msg.request.method else {
                    return Err("unsupported");
                };
                Ok(Step::Suggestion(read.verify(p).then_some(read)))
            });
            return changed;
        }
        // Account discovery cannot consume the permits reserved for
        // delivery, even when several clients refresh at once.
        static PANELS: LazyLock<Arc<tokio::sync::Semaphore>> =
            LazyLock::new(|| Arc::new(tokio::sync::Semaphore::new(6)));
        let slots = if reading { &PANELS } else { &SLOTS };
        let Ok(permit) = Arc::clone(slots).try_acquire_owned() else {
            fail(&msg, "queue_full", v2);
            return changed;
        };
        let prepare = match &msg.request.method {
            Method::HistoryResumeBackground(p) => self
                .app
                .background_inputs(&p.workspace_id)
                .map(|v| (Some(v), None)),
            Method::TranscriptSubmit(p) if enqueue || steering.is_some() => {
                self.app.bound_target(p, false).map(|e| (None, Some(e)))
            }
            Method::TranscriptSubmit(p) if gate.is_none() && self.queues.contains(p) => {
                Err("conflict")
            }
            Method::TranscriptSubmit(p) => self.app.submit_target(p).map(|e| (None, Some(e))),
            method if changing || matches!(method, Method::TranscriptEnd(_)) => {
                crate::agent_control::live::binding(method)
                    .and_then(|p| self.app.bound_target(&p, false))
                    .map(|e| (None, Some(e)))
            }
            Method::TranscriptControls(_)
            | Method::TranscriptRefreshControls(_)
            | Method::TranscriptControl(_)
            | Method::TranscriptAnswer(_) => crate::agent_control::live::binding(
                &msg.request.method,
            )
            .and_then(|p| {
                if matches!(&msg.request.method,Method::TranscriptControl(c) if c.action=="stop") {
                    stop = Some(self.app.active_turn(&p)?);
                }
                let answer = matches!(msg.request.method, Method::TranscriptAnswer(_));
                blocked = (reading || answer) && self.app.blocked_epoch(&p)?.is_some();
                self.app
                    .bound_target(&p, !reading && stop.is_none() && !answer)
            })
            .map(|t| (None, Some(t))),
            _ => Err("unsupported"),
        };
        let (resume, submit) = match prepare {
            Ok(v) => v,
            Err(code) => {
                if first.is_some() {
                    tracing::info!(
                        reason = code,
                        stage = "target",
                        consumed = true,
                        "first request rejected"
                    )
                }
                fail(&msg, code, v2);
                return changed;
            }
        };
        let watch = match submit
            .as_ref()
            .filter(|t| first.is_some() && t.evidence.provider == "codex")
        {
            Some(t) => match self.app.codex_start_observer(t) {
                Ok(w) => Some(w),
                Err(code) => {
                    fail(&msg, code, true);
                    return changed;
                }
            },
            None => None,
        };
        let end = if reading {
            Instant::now() + std::time::Duration::from_secs(if refreshing { 14 } else { 4 })
        } else {
            match self.app.reserve_desktop_action(
                &msg.request.method,
                !files.is_empty(),
                command.as_deref(),
            ) {
                Ok(v) => v,
                Err(code) => {
                    if first.is_some() {
                        tracing::info!(
                            reason = code,
                            stage = "reserve",
                            consumed = true,
                            "first request rejected"
                        )
                    }
                    fail(&msg, code, v2);
                    return changed;
                }
            }
        };
        let closed = self.app.closed_record(&msg.request.method);
        let job = Job {
            control_write: ControlWrite::None,
            draining: gate.is_some(),
            command,
            steering,
            last: None,
            clear,
            staged: StagedInput::None,
            chooser: Chooser::Fresh,
            control_reason: None,
            msg,
            end,
            _permit: permit,
            v2,
            waiting: false,
        };
        self.launch_action(job, false, move |job| {
            if Instant::now() >= job.end {
                return Err("timeout");
            }
            match (&job.msg.request.method, resume, submit) {
                (Method::HistoryResumeBackground(p), Some((scope, panes, root)), _) => {
                    delivery::resume(p, scope, panes, root, closed).map(Step::Resume)
                }
                (Method::TranscriptSubmit(p), _, Some(e)) => {
                    let source = e.evidence.provider.clone();
                    let cwd = job.command.as_ref().map(|_| e.evidence.cwd.clone());
                    let first_tab = first.as_ref().map(|lease| lease.tab.clone());
                    let mut proof = if let Some(lease) = first {
                        if source == "pi" && e.evidence.session.is_none() {
                            return first::PiWait::begin(lease, &e, files, job.end);
                        }
                        if let Some(wait) = watch {
                            if !lease.matches(&e) {
                                return Err(delivery::STALE);
                            }
                            wait(job.end)?;
                        }
                        Proof::check_first(e, &lease)?
                    } else {
                        Proof::check(e, p)?
                    };
                    if let (Some(id), Some(cwd)) = (&job.command, cwd) {
                        crate::agent_control::slash::verify(
                            &source,
                            &cwd,
                            proof.foreground.0,
                            p,
                            id,
                        )?;
                        proof = proof.recheck(p)?;
                        proof.verified_command = true;
                    }
                    if enqueue || gate.is_some() {
                        let last = if let Some(gate) = gate {
                            gate.check(&proof)?
                        } else {
                            proof.turn_result().ok()
                        };
                        return Ok(Step::Queue(Box::new(proof), last));
                    }
                    first::attach(proof, p, &source, &files, first_tab)
                }
                (
                    m @ (Method::TranscriptControl(_)
                    | Method::TranscriptControls(_)
                    | Method::TranscriptRefreshControls(_)
                    | Method::TranscriptAnswer(_)),
                    _,
                    Some(e),
                ) => crate::agent_control::live::Live::begin(m, e, stop, blocked).map(Step::Live),
                (m @ Method::TranscriptEnd(_), _, Some(e)) => {
                    let b = crate::agent_control::live::binding(m)?;
                    let proof = Proof::check(e, &b)?;
                    let watch = delivery::ExitWatch::capture(&proof)?;
                    Ok(Step::End(Box::new(proof), watch))
                }
                (m, _, Some(e)) if changing => {
                    let p = crate::agent_control::live::binding(m)?;
                    Ok(Step::Queue(Box::new(Proof::check(e, &p)?), None))
                }
                _ => Err("unsupported"),
            }
        });
        changed
    }
    fn launch_action(
        &self,
        job: Job,
        started: bool,
        work: impl FnOnce(&Job) -> Result<Step> + Send + 'static,
    ) {
        let v2 = job.v2;
        let steer = job.steering.is_some();
        let answering = matches!(job.msg.request.method, Method::TranscriptAnswer(_));
        let progress = job.control_write;
        let attachment_pending = job.staged == StagedInput::Attachment;
        let control_reason = job.control_reason;
        let sink = self.server_event_tx.clone();
        let reply = job.msg.respond_to.clone();
        let id = job.msg.request.id.clone();
        if std::thread::Builder::new()
            .name("desktop-action".into())
            .spawn(move || {
                let result = work(&job);
                let _ = sink.blocking_send(ServerEvent::HistoryOpenReady {
                    completion: super::Completion::Desktop(Box::new(Completion { job, result })),
                });
            })
            .is_err()
        {
            let response = if progress != ControlWrite::None {
                interrupted(id, progress, "queue_full", control_reason, answering)
            } else if attachment_pending {
                attachment_failed(id, true)
            } else if started {
                receipt(id, false, v2, steer)
            } else {
                rejection(id, "queue_full", v2)
            };
            let _ = reply.send(response);
        }
    }
    pub(super) fn finish_desktop_action(&mut self, completion: Completion) -> bool {
        let Completion { mut job, result } = completion;
        let mut changed = self.drain_all_internal_events_with_forwarding();
        let v2 = job.v2;
        let steer = job.steering.is_some();
        let msg = &job.msg;
        let answering = matches!(msg.request.method, Method::TranscriptAnswer(_));
        let id = msg.request.id.clone();
        let expired =
            Instant::now() >= job.end || self.host_shutdown_requested() || self.handoff_in_progress;
        let result = match result {
            Ok(Step::Queue(proof, last)) if !expired => {
                let outcome = if let Method::TranscriptSubmit(p) = &msg.request.method {
                    if job.draining {
                        job.last = last;
                        Ok(None)
                    } else {
                        self.app.queue_gate(p, &proof, true).and_then(|working| {
                            if working || self.queues.contains(p) {
                                let queue_id = self.queues.enqueue(
                                    p,
                                    proof.foreground,
                                    proof.revision,
                                    last,
                                    job.command.clone(),
                                )?;
                                Ok(Some(ResponseResult::TranscriptSubmitted {
                                    delivery: Some("queue".into()),
                                    status: "queued".into(),
                                    queue_id: Some(queue_id),
                                }))
                            } else {
                                Ok(None)
                            }
                        })
                    }
                } else {
                    let method = &msg.request.method;
                    crate::agent_control::live::binding(method).and_then(|b| {
                        let working = self.app.queue_gate(
                            &b,
                            &proof,
                            matches!(method, Method::TranscriptQueueResume(_)),
                        )?;
                        self.queues.change(
                            method,
                            &b,
                            proof.foreground,
                            proof.revision,
                            working,
                        )?;
                        Ok(Some(ResponseResult::Ok {}))
                    })
                };
                match outcome {
                    Ok(None) => Ok(Step::Body(*proof)),
                    Ok(Some(result)) => {
                        self.app.finish_desktop_action(&msg.request.method, job.end);
                        let _ = msg.respond_to.send(
                            serde_json::to_string(&SuccessResponse { id, result })
                                .unwrap_or_default(),
                        );
                        return changed;
                    }
                    Err(e) => Err(e),
                }
            }
            v => v,
        };
        let response = match result {
            Ok(Step::PiPath(wait)) => {
                let Method::TranscriptSubmit(p) = &msg.request.method else {
                    unreachable!()
                };
                match self.app.submit_target(p) {
                    Ok(target) if !expired => {
                        self.launch_action(job, false, move |job| wait.poll(job, target));
                        return changed;
                    }
                    Err(code) => rejection(id, code, v2),
                    _ => rejection(id, "timeout", v2),
                }
            }
            Ok(Step::End(proof, watch)) if !expired => {
                match self.queues.end_session(
                    &mut self.app,
                    &msg.request.method,
                    &proof,
                    &watch,
                    job.end,
                ) {
                    Ok(()) => {
                        self.app.finish_desktop_action(&msg.request.method, job.end);
                        super::queue::reply_after_close(msg, watch, job.end, job._permit);
                        return true;
                    }
                    Err(reason) => rejection(id, reason, true),
                }
            }
            Ok(Step::Resume(checked)) if !expired => {
                let params = HistoryOpenParams {
                    workspace_id: checked.candidate.scope.workspace_id.clone(),
                    key: checked.candidate.key.clone(),
                };
                changed = true;
                self.app.open_checked_history(id, params, checked, true)
            }
            Ok(Step::Live(mut live)) if !expired => {
                match self.app.control_frame(
                    &msg.request.method,
                    &mut live,
                    &mut self.prompts,
                    job.end,
                ) {
                    Ok(FrameResult::Wait) => {
                        self.launch_action(job, live.started, move |job| {
                            live.after(None, job.end).map(Step::Live)
                        });
                        return changed;
                    }
                    Ok(FrameResult::Complete(mut result)) => {
                        self.queues
                            .show(&self.app, &live.binding, &live.proof, &mut result);
                        serde_json::to_string(&SuccessResponse {
                            id,
                            result: *result,
                        })
                        .unwrap_or_default()
                    }
                    Ok(FrameResult::Sent(ack)) => {
                        if live.stop_turn().is_some() {
                            self.queues.stop(&live.binding)
                        }
                        (job.control_write, job.control_reason) =
                            match (live.setting_progress(), live.cancel_reason) {
                                (Some(_), Some(dialog)) => (ControlWrite::Cancelling, Some(dialog)),
                                (Some((stage, true)), _) => (ControlWrite::Submitted, Some(stage)),
                                (Some((stage, false)), _) => {
                                    (ControlWrite::Navigating, Some(stage))
                                }
                                _ => (ControlWrite::Other, None),
                            };
                        self.launch_action(job, true, move |job| {
                            live.after(Some(ack), job.end).map(Step::Live)
                        });
                        return changed;
                    }
                    Err(code) if job.control_write != ControlWrite::None => {
                        interrupted(id, job.control_write, code, job.control_reason, answering)
                    }
                    Err(code) => rejection(id, code, true),
                }
            }
            other if job.control_write != ControlWrite::None => interrupted(
                id,
                job.control_write,
                other.err().unwrap_or("timeout"),
                job.control_reason,
                answering,
            ),
            Ok(Step::Suggestion(read)) => {
                let Method::TranscriptSuggestion(p) = &msg.request.method else {
                    unreachable!()
                };
                suggestion(
                    id,
                    read.filter(|_| !expired)
                        .and_then(|r| r.finish(self.app.suggestion_read(p)?, p)),
                )
            }
            Ok(Step::RejectedBlank(proof, tab, code)) => {
                if let Method::TranscriptSubmit(p) = &msg.request.method {
                    changed |= !expired && self.app.retire_unused_start(p, &proof, &tab);
                }
                rejection(id, code, v2)
            }
            Ok(Step::AttachmentFailed { residue }) => attachment_failed(id, residue),
            Ok(Step::UndoAttachment(proof))
                if job.staged == StagedInput::Attachment && !expired =>
            {
                let Method::TranscriptSubmit(p) = &msg.request.method else {
                    unreachable!()
                };
                if proof.is_first() {
                    let verified = self.app.first_draft_verified(p, &proof);
                    self.app.finish_desktop_action(&msg.request.method, job.end);
                    let _ =
                        msg.respond_to
                            .send(api::schema::ReasonErrorResponse::attachment_failed(
                                id, true, verified,
                            ));
                    return changed;
                }
                if let Ok((false, confirm)) = self.app.send_verified_part(
                    p,
                    &proof,
                    false,
                    None,
                    delivery::InputMode::UndoAttachment,
                    job.end,
                ) {
                    self.launch_action(job, true, move |_| {
                        Ok(Step::AttachmentFailed {
                            residue: !confirm("", &proof),
                        })
                    });
                    return changed;
                }
                attachment_failed(id, true)
            }
            _ if job.staged == StagedInput::Attachment
                && (expired || matches!(&result, Err(_) | Ok(Step::Receipt(_)))) =>
            {
                attachment_failed(id, true)
            }
            Ok(Step::Receipt(ok)) => receipt(id, ok, v2, steer),
            Ok(Step::Enter(_)) if expired => receipt(id, false, v2, steer),
            Ok(Step::Body(_)) if expired && job.staged == StagedInput::DraftCleared => {
                receipt(id, false, v2, steer)
            }
            Ok(Step::Body(ref p))
                if expired && p.files.as_ref().is_some_and(|f| f.prior().is_some()) =>
            {
                receipt(id, false, v2, steer)
            }
            Ok(_) if expired => rejection(
                id,
                if job.waiting {
                    "screen_changing"
                } else {
                    "timeout"
                },
                v2,
            ),
            Ok(Step::Resume(_) | Step::Live(_) | Step::End(..)) => unreachable!(),
            Ok(stage) => {
                let enter = matches!(stage, Step::Enter(_));
                let proof = match stage {
                    Step::Enter(p) | Step::Body(p) => p,
                    _ => unreachable!(),
                };
                let Method::TranscriptSubmit(p) = &msg.request.method else {
                    unreachable!()
                };
                let started = job.staged != StagedInput::None
                    || enter
                    || proof
                        .files
                        .as_ref()
                        .is_some_and(|plan| plan.prior().is_some());
                // Capture time just before this Enter attempt, not when the
                // desktop request was received or the item joined the queue.
                let compact_start =
                    (enter && proof.is_codex_compact(&p.text)).then(std::time::SystemTime::now);
                match self.app.send_verified_part(
                    p,
                    &proof,
                    enter,
                    job.clear,
                    match job.steering {
                        Some(turn) => delivery::InputMode::Steer(turn),
                        None if job.chooser == Chooser::ResumePaste => {
                            delivery::InputMode::ResumePaste
                        }
                        None if job.chooser == Chooser::AwaitEmptyDismissal => {
                            delivery::InputMode::DismissAfterRetraction
                        }
                        None if job.chooser == Chooser::Fresh
                            && (!started
                                || (proof.is_codex()
                                    && job.staged != StagedInput::DraftCleared
                                    && job.command.is_none())) =>
                        {
                            delivery::InputMode::MayDismiss
                        }
                        None => delivery::InputMode::Ordinary,
                    },
                    job.end,
                ) {
                    Ok((true, confirm)) => {
                        let retract = proof.is_first()
                            && proof.files.as_ref().is_some_and(|f| f.prior().is_some());
                        job.chooser = if retract {
                            Chooser::AwaitEmptyDismissal
                        } else if started && !proof.is_first() {
                            Chooser::ResumePaste
                        } else {
                            Chooser::Done
                        };
                        tracing::info!(
                            stage = if enter {
                                "before_enter"
                            } else if started {
                                "before_part"
                            } else {
                                "before_body"
                            },
                            "codex chooser dismissal"
                        );
                        self.launch_action(job, started, move |job| {
                            let Method::TranscriptSubmit(p) = &job.msg.request.method else {
                                return Err("unsupported");
                            };
                            let expected = proof
                                .files
                                .as_ref()
                                .and_then(|f| f.prior())
                                .unwrap_or(if enter { &p.text } else { "" });
                            if !confirm(expected, &proof) {
                                return if job.staged == StagedInput::Attachment {
                                    Ok(Step::UndoAttachment(proof))
                                } else if started {
                                    Ok(Step::Receipt(false))
                                } else {
                                    Err("blocked")
                                };
                            }
                            if retract {
                                // This path is reachable once per job and only
                                // before Enter. A fresh proof, an observed empty
                                // preview and a separately ACKed Esc are all
                                // required before part zero can be sent again.
                                let mut checked = proof.recheck(p)?;
                                checked
                                    .files
                                    .as_mut()
                                    .ok_or("attachment_expired")?
                                    .restart_cleared_codex()?;
                                return Ok(Step::Body(checked));
                            }
                            // Esc did not consume a part. Revalidate, then resume
                            // exactly the pending stage (never replay the paste).
                            let checked = proof.recheck(p);
                            match checked {
                                Ok(p) => Ok(if enter { Step::Enter(p) } else { Step::Body(p) }),
                                Err(_) if started => Ok(Step::Receipt(false)),
                                Err(e) => Err(e),
                            }
                        });
                        return changed;
                    }
                    Ok((false, confirm)) if job.clear.is_some() => {
                        job.clear = None;
                        job.staged = StagedInput::DraftCleared;
                        self.launch_action(job, true, move |job| {
                            let Method::TranscriptSubmit(p) = &job.msg.request.method else {
                                return Ok(Step::Receipt(false));
                            };
                            if !confirm("", &proof) {
                                return Ok(Step::Receipt(false));
                            }
                            Ok(match proof.recheck(p) {
                                Ok(current) => Step::Body(current),
                                Err(_) => Step::Receipt(false),
                            })
                        });
                        return changed;
                    }
                    Ok((false, confirm)) => {
                        // After Enter reaches the queue a missing ACK is uncertain,
                        // even if it never reaches the terminal. Never retry it.
                        if job.chooser == Chooser::ResumePaste {
                            job.chooser = Chooser::Done;
                        }
                        job.staged = if !enter
                            && proof.files.is_some()
                            && (!proof.is_first() || proof.is_codex())
                        {
                            StagedInput::Attachment
                        } else {
                            StagedInput::None
                        };
                        if job.draining && !enter {
                            self.queues.started(p, job.last)
                        }
                        self.launch_action(job, true, move |job| {
                            Ok(after_write(job, proof, enter, compact_start, confirm))
                        });
                        return changed;
                    }
                    Err("screen_changing") if Instant::now() < job.end => {
                        // Nothing was queued. Sleep off the event loop and repeat
                        // the same expiring proof. Never replay an ACKed part.
                        job.waiting = true;
                        self.launch_action(job, started, move |job| {
                            std::thread::sleep(
                                job.end
                                    .saturating_duration_since(Instant::now())
                                    .min(std::time::Duration::from_millis(55)),
                            );
                            let Method::TranscriptSubmit(p) = &job.msg.request.method else {
                                return Err("unsupported");
                            };
                            if Instant::now() >= job.end {
                                return Ok(if enter {
                                    Step::Enter(proof)
                                } else {
                                    Step::Body(proof)
                                });
                            }
                            match proof.recheck(p) {
                                Ok(proof) => Ok(if enter {
                                    Step::Enter(proof)
                                } else {
                                    Step::Body(proof)
                                }),
                                Err(_) if started => Ok(Step::Receipt(false)),
                                Err(code) => Err(code),
                            }
                        });
                        return changed;
                    }
                    Err("terminal_draft") if !started && v2 && !job.draining => {
                        if let Some(token) = self.app.draft_token(p, &proof) {
                            serde_json::json!({"id":id,"error":{"code":"terminal_draft","message":"terminal contains a draft","clearable":true,"draft_token":token}}).to_string()
                        } else {
                            rejection(id, "terminal_draft", true)
                        }
                    }
                    Err(code) if job.staged == StagedInput::Attachment => {
                        tracing::info!(reason = code, "attachment withheld before enter");
                        self.launch_action(job, true, move |_| Ok(Step::UndoAttachment(proof)));
                        return changed;
                    }
                    Err(code) if started => {
                        tracing::info!(reason = code, "desktop enter withheld");
                        receipt(id, false, v2, steer)
                    }
                    Err(code) => rejection(id, code, v2),
                }
            }
            Err(code) => rejection(id, code, v2),
        };
        self.app.finish_desktop_action(&msg.request.method, job.end);
        let _ = msg.respond_to.send(response);
        changed
    }
}
#[test]
fn attachment_failure_and_unconfirmed_enter_are_distinct() {
    for residue in [false, true] {
        let json = attachment_failed("id".into(), residue);
        let old: api::schema::ErrorResponse = serde_json::from_str(&json).unwrap();
        assert_eq!(old.error.code, "attachment_failed");
        let current: api::schema::ReasonErrorResponse = serde_json::from_str(&json).unwrap();
        assert_eq!(current.error.residue, residue.then_some(true));
        assert_eq!(json.contains("residue"), residue);
    }
    let uncertain: serde_json::Value =
        serde_json::from_str(&receipt("id".into(), false, true, false)).unwrap();
    assert_eq!(uncertain["result"]["status"], "uncertain");
    assert!(uncertain.get("error").is_none());
}
#[test]
fn new_diagnostics_preserve_legacy_refusals() {
    for (verified, status) in [(false, "uncertain"), (true, "queued")] {
        let r: serde_json::Value =
            serde_json::from_str(&receipt("id".into(), verified, true, true)).unwrap();
        assert_eq!(r["result"]["status"], status);
        assert_eq!(r["result"]["delivery"], "steer");
    }
    for code in [
        "agent_working",
        "terminal_draft",
        "composer_unrecognized",
        "screen_changing",
        "status_unknown",
    ] {
        for v2 in [true, false] {
            let reply: serde_json::Value =
                serde_json::from_str(&rejection("test".into(), code, v2)).unwrap();
            assert_eq!(reply["error"]["code"], if v2 { code } else { "busy" });
        }
    }
}
fn after_write(
    job: &Job,
    mut proof: Proof,
    enter: bool,
    compact_start: Option<std::time::SystemTime>,
    confirm: impl FnOnce(&str, &Proof) -> bool,
) -> Step {
    let Method::TranscriptSubmit(p) = &job.msg.request.method else {
        return Step::Receipt(false);
    };
    if enter {
        let ack = confirm(&p.text, &proof);
        if let Some(start) = compact_start {
            return Step::Receipt(ack && proof.compact_echo(start, job.end));
        }
        let ok = ack
            && (job.steering.is_some()
                || proof.echo(
                    proof
                        .files
                        .as_ref()
                        .and_then(|f| f.prior())
                        .unwrap_or(&p.text),
                    job.end,
                ));
        if let Some(files) = proof.files.take() {
            files.sent()
        }
        return Step::Receipt(ok);
    }
    let expected = proof
        .files
        .as_ref()
        .and_then(|f| f.part())
        .map_or(p.text.as_str(), |pair| pair.1);
    let confirmed = confirm(expected, &proof);
    if job.staged == StagedInput::Attachment {
        // The file lease can die independently of the binding. Recheck the
        // latter even on failure so a lost lease cannot strand an owned chip.
        let Some(mut files) = proof.files.take() else {
            return Step::AttachmentFailed { residue: true };
        };
        let more = files.next();
        let Ok(mut current) = proof.recheck(p) else {
            return Step::AttachmentFailed { residue: true };
        };
        let valid = confirmed && files.verify().is_ok();
        current.files = Some(files);
        return if !valid {
            Step::UndoAttachment(current)
        } else if more {
            Step::Body(current)
        } else {
            Step::Enter(current)
        };
    }
    if !confirmed {
        return Step::Receipt(false);
    }
    let more = proof.files.as_mut().is_some_and(|plan| plan.next());
    if Instant::now() >= job.end {
        return Step::Receipt(false);
    }
    match proof.recheck(p) {
        Ok(current) if more => Step::Body(current),
        Ok(current) => Step::Enter(current),
        Err(_) => Step::Receipt(false),
    }
}

#[test]
fn setting_navigation_is_not_a_commit_even_when_worker_times_out() {
    for (phase, status) in [
        (ControlWrite::Navigating, "unchanged"),
        (ControlWrite::Submitted, "uncertain"),
        (ControlWrite::Other, "uncertain"),
    ] {
        let text = interrupted("test".into(), phase, "timeout", Some("command"), false);
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["result"]["status"], status);
        if status == "unchanged" {
            assert_eq!(v["result"]["reason"], "terminal_not_clean")
        }
        assert!(!text.contains("command"));
    }
}
