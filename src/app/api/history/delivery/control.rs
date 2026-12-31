use super::{editor, App, Method, Result, STALE};
use crate::agent_control::live::{Action, FrameResult, Live};
use std::time::Instant;

impl App {
    pub(crate) fn blocked_epoch(&self, p: &super::TranscriptSubmitParams) -> Result<Option<u64>> {
        let (w, key) = self.parse_pane_id(&p.pane_id).ok_or(STALE)?;
        let tid = self.state.workspaces[w].terminal_id(key).ok_or(STALE)?;
        let t = self.state.terminals.get(tid).ok_or(STALE)?;
        Ok(if t.state == super::AgentState::Blocked {
            t.last_agent_state_change_seq
        } else {
            None
        })
    }
    pub(crate) fn control_frame(
        &self,
        method: &Method,
        live: &mut Live,
        book: &mut crate::agent_control::live::prompt::Book,
        end: Instant,
    ) -> Result<FrameResult> {
        let stop = live.stop_turn();
        let answering = matches!(method, Method::TranscriptAnswer(_));
        let t = self.bound_target(&live.binding, live.writing && stop.is_none() && !answering)?;
        if let Some(turn) = stop {
            if !live.started {
                if self.active_turn(&live.binding)? != turn {
                    return Err(STALE);
                }
            } else {
                match self.queue_state(&live.binding)?.0 {
                    super::AgentState::Idle => (),
                    super::AgentState::Working if self.active_turn(&live.binding)? != turn => {
                        return Err(STALE)
                    }
                    super::AgentState::Blocked => return Err("blocked"),
                    _ => return Ok(FrameResult::Wait),
                }
            }
        }
        if !live.proof.matches(&t) {
            return Err(if answering { "prompt_changed" } else { STALE });
        }
        let (w, pane) = self.parse_pane_id(&live.binding.pane_id).ok_or(STALE)?;
        let runtime = self.lookup_runtime_sender(w, pane).ok_or(STALE)?;
        let seq = runtime.content_seq();
        let changing = if answering {
            "prompt_changed"
        } else {
            "screen_changing"
        };
        // Nothing is written before a stable frame, so a repaint only delays a
        // stop. Refusing it would fail at random while the answer streams.
        let retry = live.setting_progress().is_some() || stop.is_some();
        let setting = live.setting_progress().is_some();
        let Some(frame) = runtime.composer_observer()() else {
            return if retry {
                Ok(FrameResult::Wait)
            } else {
                Err(changing)
            };
        };
        if runtime.content_seq() != seq
            || !seq.is_multiple_of(2)
            || runtime.synchronized_output_active()
        {
            return if retry {
                Ok(FrameResult::Wait)
            } else {
                Err(changing)
            };
        }
        let personal_choice =
            live.source == "cc101" && crate::agent_control::live::model_choice(&frame.plain);
        if personal_choice && live.writing && !live.started {
            return Err("blocked");
        }
        let composer = match editor::inspect(&frame, &live.source, live.proof.suggestion.as_deref())
        {
            editor::Composer::Empty => "empty",
            editor::Composer::Draft => "draft",
            editor::Composer::Unrecognized => "unrecognized",
        };
        if live.writing && !live.started && !answering {
            if composer == "draft" {
                return Err("terminal_draft");
            }
            if composer != "empty" || !runtime.bracketed_paste_enabled() {
                return Err("composer_unrecognized");
            }
            let snapshot = super::detect(&live.source, &frame.plain);
            if snapshot.visible_blocker || snapshot.skip_state_update {
                return Err("blocked");
            }
            if stop.is_some() {
                if !can_interrupt(&live.source, &frame.plain) {
                    return Err("unsupported");
                }
            } else if snapshot.visible_working {
                return Err("agent_working");
            }
        }
        if stop.is_some() && live.started {
            let snapshot = super::detect(&live.source, &frame.plain);
            if snapshot.visible_blocker
                || snapshot.skip_state_update
                || snapshot.visible_working
                || matches!(
                    snapshot.state,
                    super::AgentState::Blocked | super::AgentState::Working
                )
            {
                live.text_returned(false);
                return Ok(FrameResult::Wait);
            }
            let returned = returned_text(&live.source, &frame.plain, composer);
            live.text_returned(returned);
        }
        let epoch = self.blocked_epoch(&live.binding)?;
        let action = if let Method::TranscriptAnswer(p) = method {
            if live.started
                && epoch.is_none()
                && !matches!(
                    self.queue_state(&live.binding)?.0,
                    super::AgentState::Idle | super::AgentState::Working
                )
            {
                return Ok(FrameResult::Wait);
            }
            book.answer(live, p, &frame.plain, epoch)?
        } else if setting {
            let own = live
                .typed_command()
                .is_some_and(|cmd| editor::own_command(&frame, &live.source, cmd));
            live.setting_step(method, &frame, composer == "empty", own, end)?
        } else {
            live.advance(method, &frame, composer == "empty")?
        };
        let bytes = match action {
            Action::Done => {
                let mut result = live.finish(composer);
                if !live.writing {
                    book.project(
                        live,
                        &frame.plain,
                        if personal_choice { None } else { epoch },
                        &mut result,
                    );
                    if personal_choice {
                        if let crate::api::schema::ResponseResult::TranscriptControls {
                            state,
                            ..
                        } = &mut result
                        {
                            *state = Some("blocked".into());
                        }
                    }
                }
                return Ok(FrameResult::Complete(Box::new(result)));
            }
            Action::NeedsChoice => {
                return Ok(FrameResult::Complete(Box::new(
                    crate::api::schema::ResponseResult::TranscriptControl {
                        status: "unchanged".into(),
                        reason: Some("needs_choice".into()),
                        controls: None,
                    },
                )))
            }
            Action::Unchanged(clean) => {
                return Ok(FrameResult::Complete(Box::new(
                    crate::api::schema::ResponseResult::TranscriptControl {
                        status: "unchanged".into(),
                        reason: Some(if clean { "retry" } else { "terminal_not_clean" }.into()),
                        controls: None,
                    },
                )))
            }
            Action::Wait => return Ok(FrameResult::Wait),
            Action::Cancel(reason) => {
                live.cancel_reason = Some(reason);
                crate::app::api_helpers::encode_api_keys(runtime, &["escape".into()])
                    .ok()
                    .and_then(|mut keys| keys.pop())
                    .ok_or("unsupported")?
            }
            Action::Key(key) => {
                crate::app::api_helpers::encode_api_keys(runtime, &[key.to_string()])
                    .ok()
                    .and_then(|mut keys| keys.pop())
                    .ok_or("unsupported")?
            }
            Action::Text(text) if runtime.bracketed_paste_enabled() => {
                crate::app::api_helpers::encode_api_text(runtime, &text)
            }
            _ => return Err("unsupported"),
        };
        if !live.writing || bytes.is_empty() || Instant::now() >= end {
            return Err("timeout");
        }
        let ack = runtime
            .queue_checked_part(
                bytes.into(),
                live.proof.foreground,
                live.proof.revision,
                seq,
                end,
            )
            .map_err(|_| "unavailable")?;
        live.started = true;
        Ok(FrameResult::Sent(ack))
    }
}

fn can_interrupt(source: &str, screen: &str) -> bool {
    if source != "cc101" {
        return super::steer::running(screen, source, false);
    }
    let mut tail = screen.lines().rev().take(10).map(str::trim);
    let mut interrupt = false;
    for row in tail.by_ref() {
        if row.starts_with("───") {
            return interrupt && tail.next().is_some_and(|prompt| prompt.starts_with('❯'));
        }
        // A right-aligned notice such as "auto-compact next" shares this row.
        if row.starts_with(['⏵', '⏸'])
            && row.split('·').any(|key| {
                key.trim_start()
                    .strip_prefix("esc to interrupt")
                    .is_some_and(|rest| rest.trim().is_empty() || rest.starts_with("  "))
            })
        {
            interrupt = true
        }
    }
    false
}
/// The turn is over and its message is back in the composer.
fn returned_text(source: &str, screen: &str, composer: &str) -> bool {
    source == "cc101" && composer == "draft" && !can_interrupt(source, screen)
}
#[cfg(test)]
mod tests {
    use super::{can_interrupt, returned_text};
    #[test]
    fn a_message_taken_back_by_an_early_stop_counts_only_after_the_turn_ended() {
        let idle = "──────\n❯ hello\n──────\n⏵⏵ mode · ← for agents";
        assert!(returned_text("cc101", idle, "draft"));
        assert!(!returned_text("cc101", idle, "empty"));
        assert!(!returned_text("cc101", idle, "unrecognized"));
        assert!(!returned_text("codex", idle, "draft"));
        let working = idle.replace("mode", "mode · esc to interrupt");
        assert!(!returned_text("cc101", &working, "draft"));
    }
    #[test]
    fn stop_requires_the_active_footer_or_working_indicator() {
        let claude = "──────\n❯ \n──────\n⏵⏵ mode · esc to interrupt · ← for agents";
        assert!(can_interrupt("cc101", claude));
        let notice =
            "──────\n❯ \n──────\n⏵⏵ mode (shift+tab to cycle) · esc to interrupt      auto-compact next";
        assert!(can_interrupt("cc101", notice));
        assert!(!can_interrupt(
            "cc101",
            &notice.replace("interrupt  ", "interrupted ")
        ));
        assert!(!can_interrupt(
            "cc101",
            &format!("{claude}\n──────\n❯ \n──────")
        ));
        assert!(!can_interrupt(
            "cc101",
            &claude.replace("interrupt", "cancel")
        ));
        assert!(!can_interrupt("pi", "Operation aborted\n──────\n\n──────"));
    }
}
