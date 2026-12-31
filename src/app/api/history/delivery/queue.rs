use super::{detect, editor, AgentState, App, Proof, Result, TranscriptSubmitParams, STALE};

impl App {
    pub(crate) fn queue_terminal(&self, p: &TranscriptSubmitParams) -> Result<String> {
        let (w, key) = self.parse_pane_id(&p.pane_id).ok_or(STALE)?;
        let ws = &self.state.workspaces[w];
        if ws.id != p.workspace_id {
            return Err(STALE);
        }
        Ok(ws.terminal_id(key).ok_or(STALE)?.as_str().to_string())
    }
    // No process or terminal-content reads on the regular queue timer.
    pub(crate) fn queue_state(&self, p: &TranscriptSubmitParams) -> Result<(AgentState, u64)> {
        let (w, key) = self.parse_pane_id(&p.pane_id).ok_or(STALE)?;
        let ws = &self.state.workspaces[w];
        let tid = ws.terminal_id(key).ok_or(STALE)?;
        if tid.as_str() != p.terminal_id || ws.id != p.workspace_id {
            return Err(STALE);
        }
        let t = self.state.terminals.get(tid).ok_or(STALE)?;
        let revision = self
            .terminal_runtimes
            .get(tid)
            .and_then(|r| r.input_revision())
            .ok_or(STALE)?;
        Ok((t.state, revision))
    }
    // Only a hint to re-enter the normal submission checks. Caller already
    // verified the workspace/terminal pair and that the reported state is busy.
    pub(crate) fn background_prompt(&self, p: &TranscriptSubmitParams, enter: bool) -> bool {
        let Some((w, key)) = self.parse_pane_id(&p.pane_id) else {
            return false;
        };
        let Some(tid) = self.state.workspaces[w].terminal_id(key) else {
            return false;
        };
        let Some(t) = self.state.terminals.get(tid) else {
            return false;
        };
        if t.state != AgentState::Working
            || t.managed_agent_launch_pending()
            || !matches!(
                t.effective_agent_label(),
                Some("claude" | "cc101" | "agent")
            )
        {
            return false;
        }
        self.terminal_runtimes
            .get(tid)
            .and_then(|rt| rt.composer_observer()())
            .is_some_and(|frame| {
                frame.plain.contains("shell")
                    && editor::background_only(&frame, &detect("cc101", &frame.plain), enter)
            })
    }
    pub(crate) fn queue_gate(
        &self,
        p: &TranscriptSubmitParams,
        proof: &Proof,
        check_editor: bool,
    ) -> Result<bool> {
        let target = self.bound_target(p, false)?;
        if !proof.matches(&target) {
            return Err(STALE);
        }
        let (state, _) = self.queue_state(p)?;
        if !check_editor {
            return Ok(state == AgentState::Working);
        }
        if state == AgentState::Blocked {
            return Err("blocked");
        }
        if state == AgentState::Unknown {
            return Err("status_unknown");
        }
        let (w, key) = self.parse_pane_id(&p.pane_id).ok_or(STALE)?;
        let rt = self.lookup_runtime_sender(w, key).ok_or(STALE)?;
        let source = &target.evidence.provider;
        let frame = rt.composer_observer()().ok_or("screen_changing")?;
        let snapshot = detect(source, &frame.plain);
        if matches!(source.as_str(), "cc101" | "claude")
            && crate::agent_control::live::model_choice(&frame.plain)
        {
            return Err("blocked");
        }
        if snapshot.visible_blocker
            || snapshot.state == AgentState::Blocked
            || snapshot.skip_state_update
        {
            return Err("blocked");
        }
        let shell_only = matches!(source.as_str(), "cc101" | "claude")
            && editor::background_only(&frame, &snapshot, false);
        let working = (state == AgentState::Working && !shell_only)
            || snapshot.visible_working
            || snapshot.state == AgentState::Working;
        if !working {
            return Ok(false);
        }
        // Pi replaces the upper rule with a spinner while streaming.
        match editor::inspect(&frame, source, proof.suggestion.as_deref()) {
            editor::Composer::Empty => Ok(true),
            editor::Composer::Draft => Err("terminal_draft"),
            _ => Err("composer_unrecognized"),
        }
    }
}
