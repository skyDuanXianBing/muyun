use super::*;
use crate::history::Checked;

// This message's Debug implementation intentionally excludes all private history evidence.
mod delivery;
#[cfg(unix)]
pub(crate) mod queue;
pub(crate) enum Completion {
    Open(Box<Legacy>),
    #[cfg(unix)]
    Desktop(Box<delivery::Completion>),
}
pub(crate) struct Legacy {
    msg: api::ApiRequestMessage,
    lease: Option<(u64, u64)>,
    started: Instant,
    result: Result<Checked, &'static str>,
    _slot: tokio::sync::OwnedSemaphorePermit,
}
#[cfg(test)]
impl Completion {
    pub(super) fn mock_tool(&mut self, program: &str) {
        // Never execute a session tool in server tests.
        match self {
            Self::Open(legacy) => {
                if let Ok(checked) = &mut legacy.result {
                    checked.argv = vec![program.into()];
                }
            }
            #[cfg(unix)]
            Self::Desktop(work) => work.mock_tool(program),
        }
    }
}
impl std::fmt::Debug for Completion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HistoryOpenCompletion")
    }
}
impl HeadlessServer {
    pub(super) fn start_history_open(
        &mut self,
        msg: api::ApiRequestMessage,
        client: Option<u64>,
    ) -> bool {
        static SLOTS: std::sync::LazyLock<Arc<tokio::sync::Semaphore>> =
            std::sync::LazyLock::new(|| Arc::new(tokio::sync::Semaphore::new(8)));
        let changed = self.drain_all_internal_events_with_forwarding();
        let id = msg.request.id.clone();
        let tx = msg.respond_to.clone();
        let fail = |code| {
            let _ = tx.send(crate::server::client_commands::error_response(
                id.clone(),
                code,
                "refresh session history and retry",
            ));
            changed
        };
        if self.host_shutdown_requested() {
            return fail("server_unavailable");
        }
        let api::schema::Method::HistoryOpen(params) = &msg.request.method else {
            return fail("invalid_params");
        };
        let Ok(slot) = SLOTS.clone().try_acquire_owned() else {
            return fail("endpoint_busy");
        };
        let (candidate, panes) = match self.app.prepare_history_open(params) {
            Ok(work) => work,
            Err(code) => return fail(code),
        };
        let lease = client.and_then(|cid| {
            self.clients
                .get(&cid)
                .map(|c| (cid, c.shell_projection_revision))
        });
        let events = self.server_event_tx.clone();
        let started = Instant::now();
        if std::thread::Builder::new()
            .name("history-open".into())
            .spawn(move || {
                let result = candidate.check(panes);
                let _ = events.blocking_send(ServerEvent::HistoryOpenReady {
                    completion: Completion::Open(Box::new(Legacy {
                        msg,
                        lease,
                        started,
                        result,
                        _slot: slot,
                    })),
                });
            })
            .is_err()
        {
            return fail("history_unavailable");
        }
        changed
    }
    pub(super) fn finish_history_open(&mut self, work: Completion) -> bool {
        let work = match work {
            Completion::Open(old) => *old,
            #[cfg(unix)]
            Completion::Desktop(action) => return self.finish_desktop_action(*action),
        };
        let Legacy {
            msg,
            lease,
            started,
            result,
            ..
        } = work;
        let fail = |code| {
            let _ = msg
                .respond_to
                .send(crate::server::client_commands::error_response(
                    msg.request.id.clone(),
                    code,
                    "refresh session history and retry",
                ));
            false
        };
        if started.elapsed() > Duration::from_secs(3) {
            return fail("history_stale");
        }
        if self.host_shutdown_requested() || self.handoff_in_progress {
            return fail("server_unavailable");
        }
        if let Some((cid, rev)) = lease {
            if !self.clients.get(&cid).is_some_and(|c| {
                c.is_active_shell_client()
                    && c.shell_projection_revision == rev
                    && c.shell_endpoint_command_surface_revision == Some(rev)
            }) {
                return fail("surface_inactive");
            }
        }
        let checked = match result {
            Ok(v) => v,
            Err(code) => {
                if matches!(code, "history_stale" | "original_folder_missing") {
                    if let api::schema::Method::HistoryOpen(p) = &msg.request.method {
                        self.app.refresh_history_open(p);
                    }
                }
                if code == "original_folder_missing" {
                    let _ = msg.respond_to.send(
                        api::schema::ReasonErrorResponse::missing_history_folder(
                            msg.request.id.clone(),
                        ),
                    );
                    return false;
                }
                return fail(code);
            }
        };
        self.app.set_checked_history(Some(checked));
        let changed = if let Some((cid, _)) = lease {
            let original = self.default_shell_target();
            let changed = self.handle_client_shell_api_request(cid, msg);
            if self.foreground_client_id != Some(cid) {
                if let Some(t) = original {
                    self.app
                        .state
                        .switch_workspace_tab(t.workspace_index, t.tab_index);
                }
            }
            changed
        } else {
            self.handle_public_api_request(msg)
        };
        self.app.set_checked_history(None);
        changed
    }
}
