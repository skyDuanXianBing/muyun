mod control;
mod draft;
mod editor;
mod queue;
mod startup;
mod steer;
use super::*;
use crate::detect::AgentState;
use crate::history::delivery::{Proof, Result, Target, STALE};
use std::time::Instant;

impl App {
    pub(crate) fn reserve_desktop_action(
        &mut self,
        method: &Method,
        with_files: bool,
        command: Option<&str>,
    ) -> Result<Instant> {
        self.history.initialize();
        let (write, id, client, expires) = match method {
            Method::TranscriptSubmit(p) => {
                if (!with_files && p.text.trim().is_empty())
                    || !match command {
                        Some(id) => crate::agent_control::slash::syntax(id, &p.text),
                        None => crate::history::delivery::plain_text(&p.text),
                    }
                {
                    return Err("unsupported");
                }
                (true, &p.session_id, &p.client_id, p.expires_at_ms)
            }
            Method::TranscriptQueueRemove(p)
            | Method::TranscriptQueueEdit(p)
            | Method::TranscriptQueueMove(p)
            | Method::TranscriptQueueResume(p) => {
                (true, &p.target.session_id, &p.client_id, p.expires_at_ms)
            }
            Method::TranscriptEnd(p) => {
                if !p.confirm {
                    return Err("needs_confirm");
                }
                (true, &p.target.session_id, &p.client_id, p.expires_at_ms)
            }
            Method::TranscriptAnswer(p) => {
                (true, &p.target.session_id, &p.client_id, p.expires_at_ms)
            }
            Method::TranscriptControl(p) => {
                (true, &p.target.session_id, &p.client_id, p.expires_at_ms)
            }
            Method::HistoryResumeBackground(p) => {
                // Ordinary sends to historical sessions also use this route.
                self.history.exits.check(&p.session_id)?;
                (false, &p.session_id, &p.client_id, p.expires_at_ms)
            }
            _ => return Err("unsupported"),
        };
        self.history.deliveries.reserve(write, id, client, expires)
    }
    pub(crate) fn finish_desktop_action(&mut self, method: &Method, deadline: Instant) {
        let id = match method {
            Method::TranscriptSubmit(p) => &p.session_id,
            Method::TranscriptQueueRemove(p)
            | Method::TranscriptQueueEdit(p)
            | Method::TranscriptQueueMove(p)
            | Method::TranscriptQueueResume(p) => &p.target.session_id,
            Method::TranscriptAnswer(p) => &p.target.session_id,
            Method::TranscriptEnd(p) => &p.target.session_id,
            Method::TranscriptControl(p) => &p.target.session_id,
            Method::HistoryResumeBackground(p) => &p.session_id,
            _ => return,
        };
        self.history.deliveries.finish(id, deadline);
    }
    pub(crate) fn background_inputs(
        &self,
        workspace: &str,
    ) -> Result<(Scope, Vec<Evidence>, Option<std::path::PathBuf>)> {
        #[cfg(test)]
        let root = self.history.test_root.clone();
        #[cfg(not(test))]
        let root = None;
        Ok((self.history_scope(workspace)?, self.history_panes(), root))
    }
    // Only an outstanding first-message lease can affect the readiness
    // shown by pane.get and session.snapshot. Never mutate runtime state.
    pub(in crate::app) fn pending_codex_recap(&self, tid: &TerminalId) -> bool {
        let Some(rev) = self.history.starts.codex_revision(tid.as_str()) else {
            return false;
        };
        self.terminal_runtimes.get(tid).is_some_and(|rt| {
            rt.input_revision() == Some(rev)
                && rt.composer_observer()()
                    .is_some_and(|frame| editor::recap(&frame) == editor::Recap::Dismissible)
        })
    }
    pub(crate) fn submit_target(&self, p: &TranscriptSubmitParams) -> Result<Target> {
        self.submit_stage(p, false)
    }
    fn submit_stage(&self, p: &TranscriptSubmitParams, enter: bool) -> Result<Target> {
        if p.session_id.starts_with("tmp-") {
            return Err("first_message_requires_terminal");
        }
        match self.composer_target(&p.workspace_id, &p.pane_id, &p.terminal_id, true, true) {
            Err("agent_working") if self.background_prompt(p, enter) => {
                let target = self.bound_target(p, false)?;
                if matches!(target.evidence.provider.as_str(), "claude" | "cc101") {
                    Ok(target)
                } else {
                    Err("agent_working")
                }
            }
            result => result,
        }
    }
    pub(crate) fn bound_target(
        &self,
        p: &TranscriptSubmitParams,
        require_idle: bool,
    ) -> Result<Target> {
        if p.session_id.starts_with("tmp-") {
            return Err("first_message_requires_terminal");
        }
        self.composer_target(
            &p.workspace_id,
            &p.pane_id,
            &p.terminal_id,
            require_idle,
            false,
        )
    }
    fn composer_target(
        &self,
        workspace: &str,
        public_pane: &str,
        terminal: &str,
        require_idle: bool,
        allow_recap: bool,
    ) -> Result<Target> {
        let (w, pane) = self.parse_pane_id(public_pane).ok_or(STALE)?;
        let ws = &self.state.workspaces[w];
        let tid = ws.terminal_id(pane).ok_or(STALE)?;
        if tid.as_str() != terminal || ws.id != workspace {
            return Err(STALE);
        }
        let t = self.state.terminals.get(tid).ok_or(STALE)?;
        // Unknown is not working. Force a fresh screen evaluation rather
        // than waiting for the normal detection cache to change.
        let mut state = t.state;
        let recap = allow_recap
            && require_idle
            && state != AgentState::Idle
            && !t.managed_agent_launch_pending()
            && t.effective_agent_label() == Some("codex")
            && self
                .terminal_runtimes
                .get(tid)
                .and_then(|rt| rt.composer_observer()())
                .is_some_and(|frame| editor::recap(&frame) == editor::Recap::Dismissible);
        if recap {
            state = AgentState::Idle
        }
        if require_idle && state == AgentState::Unknown && !t.managed_agent_launch_pending() {
            let runtime = self.terminal_runtimes.get(tid).ok_or(STALE)?;
            let source = t.effective_agent_label().ok_or("status_unknown")?;
            let snapshot = detect(source, &runtime.detection_text());
            if snapshot.visible_blocker || snapshot.state == AgentState::Blocked {
                return Err("blocked");
            }
            if snapshot.visible_working || snapshot.state == AgentState::Working {
                return Err("agent_working");
            }
            if snapshot.visible_idle && !snapshot.skip_state_update {
                state = AgentState::Idle
            }
        }
        if require_idle {
            can_submit(state, t.managed_agent_launch_pending())?;
        }
        let mut evidence = self
            .history_terminal(ws, public_pane.to_owned(), tid, true)
            .ok_or(STALE)?;
        if recap && evidence.provider == "codex" {
            evidence.settled = true
        }
        let runtime = self.terminal_runtimes.get(tid).ok_or(STALE)?;
        Ok(Target {
            foreground: crate::history::delivery::foreground(&evidence).ok_or(STALE)?,
            evidence,
            revision: runtime.input_revision().ok_or(STALE)?,
            #[cfg(test)]
            root: self.history.test_root.clone(),
        })
    }
    pub(crate) fn prediction_settings(
        &mut self,
        id: String,
        p: PredictionSettingsParams,
    ) -> String {
        match self.predictions.configure(p) {
            Some(result) => encode_success(id, result),
            None => encode_error(id, "unavailable", "prediction settings unavailable"),
        }
    }
    pub(crate) fn prediction_response(&mut self, id: String, p: PredictionParams) -> String {
        let result =
            self.read_prediction(p, None)
                .unwrap_or(ResponseResult::TranscriptPrediction {
                    suggestion: None,
                    column: 0,
                    row: 0,
                    cols: 0,
                });
        encode_success(id, result)
    }
    pub(crate) fn accept_prediction(&mut self, p: AcceptPredictionParams) -> bool {
        matches!(
            self.read_prediction(
                PredictionParams {
                    pane_id: p.pane_id,
                    binding: None
                },
                Some(&p.suggestion_id)
            ),
            Some(ResponseResult::TranscriptPredictionQueued { queued: true })
        )
    }
    pub(crate) fn read_prediction(
        &mut self,
        p: PredictionParams,
        accept: Option<&str>,
    ) -> Option<ResponseResult> {
        let (w, pane) = self.parse_pane_id(&p.pane_id)?;
        if self.public_pane_id(w, pane)? != p.pane_id {
            return None;
        }
        let ws = &self.state.workspaces[w];
        let tid = ws.terminal_id(pane)?;
        let t = self.state.terminals.get(tid)?;
        if t.effective_agent_label() != Some("codex")
            || t.managed_agent_launch_pending()
            || p.binding.as_ref().is_some_and(|b| {
                b.workspace_id != ws.id
                    || b.terminal_id != tid.as_str()
                    || b.session_id.len() != 64
                    || b.answer_anchor.as_ref().is_some_and(|a| a.len() != 64)
            })
        {
            return None;
        }
        let e = self.history_terminal(ws, p.pane_id.clone(), tid, true)?;
        let runtime = self.terminal_runtimes.get(tid)?;
        let owner = crate::history::prediction::Owner {
            pane: p.pane_id,
            terminal: tid.to_string(),
            foreground: crate::history::delivery::foreground(&e)?,
            revision: runtime.input_revision()?,
            state_seq: t.last_agent_state_change_seq,
        };
        if p.binding.is_none()
            && runtime
                .scroll_metrics()
                .is_some_and(|m| m.offset_from_bottom != 0)
        {
            return None;
        }
        if t.state == AgentState::Working && accept.is_none() {
            self.predictions.observe(owner, p.binding, true);
            return None;
        }
        if t.state != AgentState::Idle {
            self.predictions.invalidate(tid.as_str());
            return None;
        }
        let seq = runtime.content_seq();
        if !seq.is_multiple_of(2) || runtime.synchronized_output_active() {
            return None;
        }
        let frame = runtime.composer_observer()()?;
        if !runtime.bracketed_paste_enabled()
            || editor::inspect(&frame, "codex", None) != editor::Composer::Empty
        {
            self.predictions.invalidate(tid.as_str());
            return None;
        }
        let status = detect("codex", &runtime.detection_text());
        if runtime.content_seq() != seq
            || runtime.synchronized_output_active()
            || status.visible_blocker
            || status.visible_working
            || status.skip_state_update
            || matches!(status.state, AgentState::Blocked | AgentState::Working)
        {
            self.predictions.invalidate(tid.as_str());
            return None;
        }
        if let Some(id) = accept {
            let text = self.predictions.take(&owner, id)?;
            let body = crate::app::api_helpers::encode_api_text(runtime, &text);
            // A positive reply acknowledges queue ownership only. The PTY
            // actor checks the user-input lease and frame once more at write.
            let _receipt = runtime
                .queue_checked_part(
                    body.into(),
                    owner.foreground,
                    owner.revision,
                    seq,
                    Instant::now() + std::time::Duration::from_millis(450),
                )
                .ok()?;
            return Some(ResponseResult::TranscriptPredictionQueued { queued: true });
        }
        let suggestion = self.predictions.observe(owner, p.binding, false);
        Some(ResponseResult::TranscriptPrediction {
            suggestion,
            column: frame.cursor.x,
            row: frame.cursor.y,
            cols: frame.cols,
        })
    }
    pub(crate) fn begin_suggestion_read(
        &mut self,
        p: &TranscriptSuggestionParams,
    ) -> Option<crate::history::delivery::SuggestionRead> {
        if p.terminal_id.len() > 256
            || ![&p.session_id, &p.answer_anchor]
                .iter()
                .all(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        {
            return None;
        }
        self.history.initialize();
        if !self.history.deliveries.allow_suggestion(&p.terminal_id) {
            return None;
        }
        self.suggestion_read(p)
    }
    pub(crate) fn suggestion_read(
        &self,
        p: &TranscriptSuggestionParams,
    ) -> Option<crate::history::delivery::SuggestionRead> {
        let target = self
            .composer_target(&p.workspace_id, &p.pane_id, &p.terminal_id, true, false)
            .ok()?;
        if !matches!(target.evidence.provider.as_str(), "cc101" | "claude") {
            return None;
        }
        let (w, pane) = self.parse_pane_id(&p.pane_id)?;
        let runtime = self.lookup_runtime_sender(w, pane)?;
        let seq = runtime.content_seq();
        if !seq.is_multiple_of(2) || runtime.synchronized_output_active() {
            return None;
        }
        let frame = runtime.composer_observer()()?;
        let text = editor::suggestion(&frame)?;
        let snapshot = detect("cc101", &runtime.detection_text());
        if snapshot.skip_state_update
            || snapshot.visible_working
            || snapshot.visible_blocker
            || matches!(snapshot.state, AgentState::Working | AgentState::Blocked)
            || runtime.content_seq() != seq
            || runtime.synchronized_output_active()
        {
            return None;
        }
        Some(crate::history::delivery::SuggestionRead { target, text })
    }
    pub(crate) fn send_verified_part(
        &self,
        p: &TranscriptSubmitParams,
        proof: &Proof,
        enter: bool,
        clear: Option<[u8; 32]>,
        mode: crate::history::delivery::InputMode,
        deadline: Instant,
    ) -> Result<(bool, impl FnOnce(&str, &Proof) -> bool + Send + 'static)> {
        use crate::history::delivery::InputMode;
        let after_retract = matches!(mode, InputMode::DismissAfterRetraction);
        let may_dismiss = matches!(mode, InputMode::MayDismiss) || after_retract;
        let resumed = matches!(mode, InputMode::ResumePaste);
        let prior = proof.files.as_ref().and_then(|plan| plan.prior());
        let staged = prior.or_else(|| enter.then_some(p.text.as_str()));
        let undo = matches!(mode, InputMode::UndoAttachment);
        let steering = if let InputMode::Steer(turn) = mode {
            if self.active_turn(p)? != turn {
                return Err(STALE);
            }
            Some(turn)
        } else {
            None
        };
        let mut esc_only = false;
        let target = if steering.is_some() {
            self.bound_target(p, false)?
        } else {
            match self.submit_stage(p, enter) {
                Ok(t) => t,
                Err(_) if may_dismiss && staged.is_some() && proof.is_codex() => {
                    esc_only = true;
                    self.bound_target(p, false)?
                }
                Err(code) => return Err(code),
            }
        };
        if !proof.matches(&target) {
            return Err(STALE);
        }
        let now = target.evidence;
        let (w, pane) = self.parse_pane_id(&p.pane_id).ok_or(STALE)?;
        let runtime = self.lookup_runtime_sender(w, pane).ok_or(STALE)?;
        let seq = runtime.content_seq();
        if !seq.is_multiple_of(2) || runtime.synchronized_output_active() {
            return Err("screen_changing");
        }
        let snapshot = detect(&now.provider, &runtime.detection_text());
        let frame = runtime.composer_observer()();
        if runtime.content_seq() != seq || runtime.synchronized_output_active() {
            return Err("screen_changing");
        }
        let frame = frame.ok_or("screen_changing")?;
        if matches!(now.provider.as_str(), "cc101" | "claude")
            && crate::agent_control::live::model_choice(&frame.plain)
        {
            return Err("blocked");
        }
        let dismiss = if now.provider == "codex" {
            match editor::recap_for(&frame, staged) {
                editor::Recap::Absent => false,
                editor::Recap::Dismissible
                    if may_dismiss && clear.is_none() && !proof.verified_command =>
                {
                    true
                }
                _ => return Err("blocked"),
            }
        } else {
            false
        };
        // With a non-empty editor Codex ignores Esc. Only a pristine
        // first launch may retract this request's exact, unsubmitted line.
        let retract = dismiss && proof.is_first() && prior.is_some();
        if after_retract && (!dismiss || staged.is_some() || !proof.is_first()) {
            return Err("blocked");
        }
        if retract
            && (esc_only
                || !prior.is_some_and(|text| draft::own_chips(&frame, text))
                || deadline.saturating_duration_since(Instant::now())
                    < std::time::Duration::from_secs(3))
        {
            return Err("blocked");
        }
        if esc_only && !dismiss {
            return Err("blocked");
        }
        if !dismiss
            && steering.is_none()
            && now.provider == "codex"
            && self.queue_state(p)?.0 != AgentState::Idle
        {
            // A non-idle exception may authorize Esc only, never text or Enter.
            self.bound_target(p, true)?;
        }
        if !dismiss && (snapshot.visible_blocker || snapshot.state == AgentState::Blocked) {
            return Err("blocked");
        }
        if !dismiss && snapshot.skip_state_update {
            return Err("composer_unrecognized");
        }
        if !dismiss
            && steering.is_none()
            && (snapshot.visible_working || snapshot.state == AgentState::Working)
        {
            return Err("agent_working");
        }
        // A background shell can keep the session busy after the foreground
        // reply. Recheck the actual sequenced frame before both paste and Enter.
        if steering.is_none()
            && matches!(now.provider.as_str(), "claude" | "cc101")
            && self.queue_state(p)?.0 == AgentState::Working
            && !editor::background_only(&frame, &snapshot, enter)
        {
            return Err("agent_working");
        }
        if !runtime.bracketed_paste_enabled() {
            return Err("composer_unrecognized");
        }
        if steering.is_some() {
            steer::check(&frame, &now.provider, &p.text, enter)?;
        }
        if proof.is_first() && first_prompt_blocker(&frame.plain) {
            return Err("blocked");
        }
        if proof
            .files
            .as_ref()
            .is_some_and(|plan| !plan.permits_screen(&frame.plain))
        {
            return Err("unsupported_type");
        }
        if resumed && !staged.is_some_and(|text| editor::focused_paste(&frame, text)) {
            return Err("composer_unrecognized");
        }
        if undo {
            if enter
                || clear.is_some()
                || proof.is_first()
                || now.provider != "codex"
                || !draft::own_chips(&frame, prior.ok_or(STALE)?)
            {
                return Err(STALE);
            }
        } else if let Some(expected) = clear {
            if enter
                || prior.is_some()
                || draft::fingerprint(&frame, p, proof, &now.provider) != Some(expected)
            {
                return Err("terminal_draft");
            }
        } else if !dismiss && (enter || prior.is_some()) {
            if !editor::matches_paste(
                &frame,
                &now.provider,
                prior.unwrap_or(&p.text),
                proof.verified_command,
            ) {
                return Err("composer_unrecognized");
            }
        } else if !dismiss {
            match editor::inspect(&frame, &now.provider, proof.suggestion.as_deref()) {
                editor::Composer::Empty => (),
                editor::Composer::Draft => return Err("terminal_draft"),
                editor::Composer::Unrecognized => return Err("composer_unrecognized"),
            }
        }
        let payload = proof
            .files
            .as_ref()
            .and_then(|plan| plan.part())
            .map_or(p.text.as_str(), |part| part.0);
        // One delimiter dismisses native command completion, without editing
        // the queue text, changing the receipt or pressing any extra keys.
        let delimited;
        let payload = if proof.verified_command && !payload.contains(' ') {
            delimited = format!("{payload} ");
            &delimited
        } else {
            payload
        };
        let (body, submit) = crate::app::api_helpers::encode_api_submission_parts(runtime, payload);
        let bytes = if clear.is_some() || dismiss || undo {
            let key = if dismiss && !retract {
                "escape"
            } else {
                "ctrl+u"
            };
            crate::app::api_helpers::encode_api_keys(runtime, &[key.into()])
                .ok()
                .and_then(|mut keys| keys.pop())
                .ok_or("unsupported")?
        } else if enter {
            submit
        } else {
            body
        };
        if Instant::now() >= deadline {
            return Err("timeout");
        }
        let observe = runtime.composer_observer();
        let rx = runtime
            .queue_checked_part(
                bytes.into(),
                proof.foreground,
                proof.revision,
                seq,
                deadline,
            )
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::WouldBlock {
                    "queue_full"
                } else {
                    "unavailable"
                }
            })?;
        Ok((dismiss, move |text: &str, proof: &Proof| {
            if !matches!(
                rx.recv_timeout(deadline.saturating_duration_since(Instant::now())),
                Ok(Ok(()))
            ) {
                return false;
            }
            if retract {
                return editor::wait_retracted(observe, deadline);
            }
            if dismiss {
                return editor::wait_dismissed(
                    observe,
                    deadline,
                    (!text.is_empty()).then_some(text),
                );
            }
            if undo {
                return draft::wait_empty(observe, deadline);
            }
            if clear.is_some() {
                std::thread::sleep(
                    std::time::Duration::from_millis(180)
                        .min(deadline.saturating_duration_since(Instant::now())),
                );
                return Instant::now() < deadline;
            }
            if steering.is_some() && enter {
                let accepted = steer::receipt(&now.provider, observe, text, deadline);
                return proof.steer_echo(text, deadline, accepted);
            }
            enter
                || editor::wait_for_paste(
                    observe,
                    &now.provider,
                    text,
                    // Leave time for a checked rollback before the original lease ends.
                    if proof.files.is_some() && now.provider == "codex" {
                        deadline
                            .checked_sub(std::time::Duration::from_millis(950))
                            .unwrap_or(deadline)
                    } else {
                        deadline
                    },
                    proof.verified_command,
                )
        }))
    }
}

fn first_prompt_blocker(screen: &str) -> bool {
    // Only an untouched, server-created blank session reaches this gate.
    // Never answer a trust or login challenge on behalf of the caller.
    let plain = screen.to_lowercase();
    [
        "trust this",
        "do you trust",
        "trust the files",
        "trust the contents",
        "trust folder",
        "trust directory",
        "trust project",
        "yes, i trust",
        "sign in with",
        "log in with",
        "login required",
        "sign in to",
        "enter your api key",
        "authenticate to",
        "please log in",
        "/login",
        "connect your account",
    ]
    .iter()
    .any(|p| plain.contains(p))
}

fn detect(source: &str, screen: &str) -> crate::detect::AgentDetection {
    let agent = match source {
        "pi" => crate::detect::Agent::Pi,
        "codex" => crate::detect::Agent::Codex,
        _ => crate::detect::Agent::Claude,
    };
    crate::detect::detect_agent(Some(agent), screen)
}
fn can_submit(state: AgentState, pending: bool) -> Result<()> {
    match state {
        AgentState::Blocked => Err("blocked"),
        AgentState::Idle if !pending => Ok(()),
        AgentState::Working => Err("agent_working"),
        _ => Err("status_unknown"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_prompt_does_not_override_first_launch_trust_or_authentication() {
        for line in [
            "Do you trust the contents of this directory?",
            "Sign in with ChatGPT",
            "Please log in",
            "Enter your API key",
        ] {
            assert!(first_prompt_blocker(&format!("{line}\n─────\n› \n─────")));
        }
        assert!(!first_prompt_blocker("─────\n› \n─────\n? for shortcuts"));
    }
    #[test]
    fn desktop_waiting_is_not_submission_evidence() {
        assert_eq!(can_submit(AgentState::Blocked, false), Err("blocked"));
        assert_eq!(can_submit(AgentState::Working, false), Err("agent_working"));
        assert_eq!(
            can_submit(AgentState::Unknown, false),
            Err("status_unknown")
        );
        assert!(can_submit(AgentState::Idle, true).is_err());
    }
}
