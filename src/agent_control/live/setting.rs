//! Keep a navigation key separate from the key that can change a setting.
//! A redraw never replays input. Cleanup reuses the same checked PTY gate.
use super::{pi::Pi, Action, ComposerFrame, Controller, Duration, Instant, Live, Method, Result};

#[derive(Default)]
pub(super) struct Guard {
    command: Option<String>,
    committed: bool,
    mismatch: Option<Instant>,
    cleanup: Option<&'static str>,
    clean_seen: bool,
}

impl Live {
    fn phase(&self) -> &'static str {
        if self.setting.cleanup.is_some() {
            return "cleanup";
        }
        match &self.controller {
            Controller::Claude(c) => c.phase(),
            Controller::Codex(c) => c.phase(),
            Controller::Pi(p, _) => match p {
                Pi::Start => "start",
                Pi::Enter(_) => "command",
                Pi::Applied => "completion",
                Pi::Verify => "receipt",
            },
            _ => "control",
        }
    }

    pub(crate) fn setting_progress(&self) -> Option<(&'static str, bool)> {
        (self.writing
            && !matches!(
                self.controller,
                Controller::Answer | Controller::Stop { .. }
            ))
        .then(|| (self.phase(), self.setting.committed))
    }
    pub(crate) fn typed_command(&self) -> Option<&str> {
        matches!(self.phase(), "command" | "completion")
            .then_some(self.setting.command.as_deref())
            .flatten()
    }
    fn cancel_target(&self, screen: &str) -> Option<&'static str> {
        match &self.controller {
            Controller::Claude(c) if c.can_cancel(screen) => Some("picker"),
            Controller::Codex(c) => c.can_cancel(screen),
            _ => None,
        }
    }

    pub(crate) fn setting_step(
        &mut self,
        method: &Method,
        frame: &ComposerFrame,
        empty: bool,
        own_line: bool,
        end: Instant,
    ) -> Result<Action> {
        let now = Instant::now();
        if self.setting.cleanup.is_none() {
            match self.advance(method, frame, empty) {
                Ok(action) => {
                    self.setting.mismatch = None;
                    if let Action::Text(text) = &action {
                        self.setting.command = Some(text.clone())
                    }
                    // Stage is now the destination of this key. The server
                    // records this flag only if queue_checked_part succeeds.
                    if matches!(action, Action::Key("s" | "shift+tab"))
                        || matches!(action, Action::Key("enter"))
                            && matches!(self.phase(), "receipt" | "completion")
                    {
                        self.setting.committed = true;
                    }
                    return Ok(action);
                }
                Err(reason)
                    if self.started
                        && (matches!(reason, "option_gone" | "composer_unrecognized")
                            || reason.starts_with("command_")
                            || reason.starts_with("picker_")
                            || reason.starts_with("completion_")
                            || reason.starts_with("receipt_")) =>
                {
                    let stage = self.phase();
                    let first = *self.setting.mismatch.get_or_insert_with(|| {
                        tracing::info!(stage, reason, "setting awaiting redraw");
                        now
                    });
                    let left = end.saturating_duration_since(now);
                    // A PTY write ACK precedes the CLI's first paint. Never
                    // call the old blank frame a successful cleanup.
                    let missing = (stage == "command" && empty) || stage == "receipt";
                    if left > Duration::from_millis(1800)
                        && (missing || now.duration_since(first) < Duration::from_millis(1550))
                    {
                        return Ok(Action::Wait);
                    }
                    tracing::info!(stage, reason, own_line, "setting frame did not settle");
                    if own_line {
                        self.setting.cleanup = Some("command");
                        return Ok(Action::Key("ctrl+u"));
                    }
                    if let Some(kind) = self.cancel_target(&frame.plain) {
                        self.setting.cleanup = Some(kind);
                        return Ok(Action::Key("escape"));
                    }
                    if !empty || self.setting.committed || missing {
                        return Err(reason);
                    }
                    self.setting.cleanup = Some("observe");
                }
                Err(reason) => return Err(reason),
            }
        }
        // Only the inner Codex picker has a second, distinct parent menu.
        if self.setting.cleanup == Some("effort")
            && self.cancel_target(&frame.plain) == Some("model")
        {
            self.setting.cleanup = Some("model");
            return Ok(Action::Key("escape"));
        }
        let clean = empty && self.setting.clean_seen;
        self.setting.clean_seen = empty;
        if !clean && end.saturating_duration_since(now) > Duration::from_millis(550) {
            return Ok(Action::Wait);
        }
        tracing::info!(
            stage = "cleanup",
            reason = if clean { "retry" } else { "terminal_not_clean" },
            "setting stopped"
        );
        if self.setting.committed {
            return Err("option_gone");
        }
        Ok(Action::Unchanged(clean))
    }
}
