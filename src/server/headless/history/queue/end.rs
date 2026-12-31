//! An end confirmation refers to the exact, already verified queue shown by
//! controls. No saved prompts or credentials in the revision, even in memory.
use super::{same, AgentState, App, Input, Method, Proof, Queues, ResponseResult, Result, STALE};
use std::time::Instant;

// Do not block rendering while the PTY owner reaps its child. Keep the
// existing operation permit until this short, observational wait ends.
// A failed observer must never turn a completed close into a refusal that
// would cause the desktop to undo its saved queue.
pub(in crate::server::headless::history) fn reply_after_close(
    msg: &crate::api::ApiRequestMessage,
    watch: crate::history::delivery::ExitWatch,
    deadline: Instant,
    permit: tokio::sync::OwnedSemaphorePermit,
) {
    use crate::api::schema::SuccessResponse;
    use std::time::Duration;
    let success = serde_json::to_string(&SuccessResponse {
        id: msg.request.id.clone(),
        result: ResponseResult::Ok {},
    })
    .unwrap_or_default();
    if watch.gone() {
        let _ = msg.respond_to.send(success);
        return;
    }
    let respond = msg.respond_to.clone();
    let id = msg.request.id.clone();
    let until = deadline.min(Instant::now() + Duration::from_secs(4));
    if std::thread::Builder::new()
        .name("history-end-receipt".into())
        .spawn(move || {
            let _permit = permit;
            let mut next_check = Instant::now() + Duration::from_millis(250);
            while Instant::now() < until {
                if watch.gone() {
                    let _ = respond.send(success);
                    return;
                }
                if Instant::now() >= next_check {
                    watch.observe();
                    next_check = Instant::now() + Duration::from_millis(400);
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            let _ = respond.send(pending_exit(id));
        })
        .is_err()
    {
        let _ = msg.respond_to.send(pending_exit(msg.request.id.clone()));
    }
}

fn pending_exit(id: String) -> String {
    tracing::info!(
        reason = "still_exiting",
        "pane closed; process exit not yet verified"
    );
    crate::server::client_commands::error_response(
        id,
        "still_exiting",
        "pane closed; process exit not yet verified",
    )
}

#[derive(PartialEq)]
struct Snapshot {
    terminal: String,
    pane: String,
    workspace: String,
    foreground: (u32, u64),
    input: u64,
    // Enqueue, edit, move, resume and remove explicitly invalidate a view.
    // The drain path can independently start or consume its head, or pause.
    head: Option<String>,
    pause: Option<String>,
    sending: bool,
}

pub(super) struct View {
    snapshot: Snapshot,
    // A poll reflecting working -> idle must not revoke an open prompt.
    revisions: std::collections::HashMap<&'static str, String>,
}

fn class(state: AgentState, sending: bool) -> Result<&'static str> {
    match state {
        AgentState::Blocked => Ok("blocked"),
        AgentState::Working => Ok("working"),
        _ if sending => Ok("working"),
        AgentState::Idle => Ok("idle"),
        AgentState::Unknown => Err("conflict"),
    }
}
fn compatible(expected: &str, current: &str) -> bool {
    expected == current || (expected == "working" && current == "idle")
}
impl Queues {
    fn snapshot(&self, b: &Input, foreground: (u32, u64), input: u64) -> Result<Snapshot> {
        let line = self.lines.get(&b.session_id);
        if let Some(l) = line {
            if l.data.foreground != foreground
                || !l
                    .data
                    .items
                    .first()
                    .is_some_and(|item| same(&item.input, b))
            {
                return Err(STALE);
            }
        }
        Ok(Snapshot {
            terminal: b.terminal_id.clone(),
            pane: b.pane_id.clone(),
            workspace: b.workspace_id.clone(),
            foreground,
            input,
            head: line.map(|l| l.data.items[0].id.clone()),
            pause: line.and_then(|l| l.data.pause.clone()),
            sending: line
                .and_then(|l| l.flight.as_ref())
                .is_some_and(|f| f.started),
        })
    }

    pub(super) fn describe_end(
        &mut self,
        app: &App,
        b: &Input,
        proof: &Proof,
        result: &mut ResponseResult,
    ) {
        let ResponseResult::TranscriptControls {
            queue_revision,
            state,
            ..
        } = result
        else {
            return;
        };
        let Ok(snapshot) = self.snapshot(b, proof.foreground, proof.revision) else {
            return;
        };
        let Ok((live, revision)) = app.queue_state(b) else {
            return;
        };
        if revision != proof.revision {
            return;
        }
        // Never issue a close ticket for a contradictory snapshot: the
        // current frame can reveal a choice before agent detection does.
        if state.as_deref() == Some("blocked") && live != AgentState::Blocked {
            return;
        }
        let Ok(current) = class(live, snapshot.sending) else {
            return;
        };
        if self
            .end_views
            .get(&b.session_id)
            .is_none_or(|v| v.snapshot != snapshot)
        {
            if self.end_views.len() >= 1024 {
                self.end_views.clear()
            }
            self.end_views.insert(
                b.session_id.clone(),
                View {
                    snapshot,
                    revisions: Default::default(),
                },
            );
        }
        let Some(view) = self.end_views.get_mut(&b.session_id) else {
            return;
        };
        if !view.revisions.contains_key(current) {
            let Ok(token) = crate::platform::new_start_token() else {
                return;
            };
            view.revisions.insert(current, token);
        }
        *queue_revision = view.revisions.get(current).cloned();
        *state = Some(current.to_owned());
    }

    pub(in crate::server::headless::history) fn end_session(
        &mut self,
        app: &mut App,
        method: &Method,
        proof: &Proof,
        watch: &crate::history::delivery::ExitWatch,
        deadline: Instant,
    ) -> Result<()> {
        let Method::TranscriptEnd(p) = method else {
            return Err("unsupported");
        };
        if !p.confirm {
            return Err("needs_confirm");
        }
        let b = crate::agent_control::live::binding(method)?;
        let view = self.end_views.get(&b.session_id).ok_or("conflict")?;
        let actual = self.snapshot(&b, proof.foreground, proof.revision)?;
        if view.revisions.get(p.state.as_str()) != Some(&p.queue_revision)
            || view.snapshot != actual
        {
            return Err("conflict");
        }
        // These calls and removal all execute synchronously on the queue's
        // only writer. Even the fallback tab creation cannot run a queue tick.
        app.end_verified_session(&b, proof, watch, deadline, |s| {
            if compatible(&p.state, class(s, actual.sending)?) {
                Ok(())
            } else {
                Err("conflict")
            }
        })?;
        self.lines.remove(&b.session_id);
        self.end_views.remove(&b.session_id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reservation_is_not_yet_sending_and_start_invalidates_saved_snapshot() {
        let b = Input {
            session_id: "f".repeat(64),
            workspace_id: "w".into(),
            pane_id: "p".into(),
            terminal_id: "t".into(),
            client_id: "a".into(),
            expires_at_ms: 0,
            text: "sample".into(),
        };
        let mut q = Queues::default();
        let fg = (42, 1);
        q.enqueue(&b, fg, 0, None, None).unwrap();
        let before = q.snapshot(&b, fg, 0).unwrap();
        let (_tx, receipt) = std::sync::mpsc::channel();
        q.lines.get_mut(&b.session_id).unwrap().flight = Some(super::super::Flight {
            receipt,
            started: false,
        });
        assert!(before == q.snapshot(&b, fg, 0).unwrap());
        assert!(!before.sending);
        q.started(&b, None);
        let after = q.snapshot(&b, fg, 0).unwrap();
        assert!(after.sending && before != after);
        assert!(matches!(q.snapshot(&b, (42, 2), 0), Err(STALE)));
    }
    #[test]
    fn only_completed_work_can_reduce_the_confirmed_impact() {
        for before in ["idle", "working", "blocked"] {
            for now in ["idle", "working", "blocked"] {
                assert_eq!(
                    compatible(before, now),
                    before == now || (before, now) == ("working", "idle")
                );
            }
        }
        assert_eq!(class(AgentState::Unknown, false), Err("conflict"));
        assert_eq!(class(AgentState::Idle, true), Ok("working"));
        assert_eq!(class(AgentState::Blocked, true), Ok("blocked"));
    }
}
