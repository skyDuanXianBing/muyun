//! End only the confirmed agent pane. This runs on the event loop, after
//! source-specific native proof on a worker; there is no terminal keystroke.
use super::*;
use crate::{
    detect::AgentState,
    history::delivery::{ExitWatch, Proof, Result, STALE},
};
use std::time::Instant;
const LAUNCH: &str = "history_launch_failed";

struct Spare {
    pane: PaneTarget,
    terminal: TerminalId,
}

impl App {
    pub(crate) fn closed_record(
        &self,
        method: &crate::api::schema::Method,
    ) -> Option<crate::history::delivery::ClosedRecord> {
        let crate::api::schema::Method::HistoryResumeBackground(p) = method else {
            return None;
        };
        if !crate::history::is_cc(&p.source) {
            return None;
        }
        self.history.exits.record(&p.session_id, &p.workspace_id)
    }

    fn check_end(
        &self,
        b: &TranscriptSubmitParams,
        proof: &Proof,
        deadline: Instant,
        check: &impl Fn(AgentState) -> Result<()>,
    ) -> Result<()> {
        if Instant::now() >= deadline {
            return Err("timeout");
        }
        let current = self.bound_target(b, false)?;
        if !proof.matches(&current) {
            return Err(STALE);
        }
        let (state, _) = self.queue_state(b)?;
        check(state)
    }

    pub(crate) fn end_verified_session(
        &mut self,
        b: &TranscriptSubmitParams,
        proof: &Proof,
        watch: &ExitWatch,
        deadline: Instant,
        check: impl Fn(AgentState) -> Result<()>,
    ) -> Result<()> {
        self.check_end(b, proof, deadline, &check)?;
        self.history.exits.before_close(&b.session_id)?;
        let (w, key) = self.parse_pane_id(&b.pane_id).ok_or(STALE)?;
        let spare = if self.state.close_pane_would_close_workspace(w, key) {
            let cwd = self
                .launch_cwd_for_pane_in_workspace(w, key)
                .filter(|p| p.is_absolute() && p.is_dir())
                .ok_or(LAUNCH)?;
            Some(self.open_end_spare(w, &cwd)?)
        } else {
            None
        };
        let result = (|| {
            if self.state.close_pane_would_close_workspace(w, key) {
                return Err(LAUNCH);
            }
            // A spawn can take time. Re-read the binding, foreground start
            // token, input generation and state immediately before removal.
            self.check_end(b, proof, deadline, &check)?;
            self.close_pane(
                String::new(),
                &PaneTarget {
                    pane_id: b.pane_id.clone(),
                },
            )
            .map_err(|_| STALE)
        })();
        if result.is_ok() {
            self.history.exits.closed(&b.session_id, watch.clone());
        } else if let Some(spare) = spare {
            self.discard_end_spare(&spare)
        }
        result
    }

    fn open_end_spare(&mut self, w: usize, cwd: &Path) -> Result<Spare> {
        let before = self.state.workspaces[w].tabs.len();
        let workspace_id = self.public_workspace_id(w);
        self.handle_tab_create(
            String::new(),
            TabCreateParams {
                workspace_id: Some(workspace_id),
                cwd: Some(cwd.to_str().ok_or(LAUNCH)?.into()),
                label: None,
                focus: false,
                env: Default::default(),
            },
        );
        // tab.create appends exactly one single-pane tab on success. No
        // other mutation can interleave here; never infer ownership by title.
        let ws = &self.state.workspaces[w];
        let key = ws.tabs.get(before).ok_or(LAUNCH)?.root_pane;
        let spare = Spare {
            pane: PaneTarget {
                pane_id: self.public_pane_id(w, key).ok_or(LAUNCH)?,
            },
            terminal: ws.terminal_id(key).ok_or(LAUNCH)?.clone(),
        };
        let ready = self
            .terminal_runtimes
            .get(&spare.terminal)
            .is_some_and(|runtime| {
                runtime.input_revision() == Some(0)
                    && runtime
                        .child_pid()
                        .is_some_and(crate::platform::process_exists)
                    && self
                        .state
                        .terminals
                        .get(&spare.terminal)
                        .is_some_and(|t| t.cwd == cwd)
            });
        if !ready {
            self.discard_end_spare(&spare);
            return Err(LAUNCH);
        }
        Ok(spare)
    }

    fn discard_end_spare(&mut self, spare: &Spare) {
        let Some((w, key)) = self.parse_pane_id(&spare.pane.pane_id) else {
            return;
        };
        if self.state.workspaces[w].terminal_id(key) == Some(&spare.terminal)
            && !self.state.close_pane_would_close_workspace(w, key)
            && self
                .terminal_runtimes
                .get(&spare.terminal)
                .and_then(|r| r.input_revision())
                == Some(0)
        {
            let _ = self.close_pane(String::new(), &spare.pane);
        }
    }
}
