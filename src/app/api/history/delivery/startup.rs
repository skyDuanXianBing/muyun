//! Codex can advertise idle while its startup scan is still opening and
//! closing old rollouts. Observe only: this stage has no PTY write handle.
use super::{editor, first_prompt_blocker, App, Result, Target, STALE};
use crate::pane::ComposerFrame;
use std::time::{Duration, Instant};

impl App {
    // Only a pre-write attachment admission failure can reach this point.
    // Recheck the original launch tab in the writer; never close by pane ID alone.
    pub(crate) fn retire_unused_start(
        &mut self,
        p: &super::TranscriptSubmitParams,
        proof: &super::Proof,
        tab: &str,
    ) -> bool {
        if !proof.is_first() || !(proof.is_codex() || proof.is_pi()) || proof.files.is_some() {
            return false;
        }
        let Some((w, key)) = self.parse_pane_id(&p.pane_id) else {
            return false;
        };
        let ws = &self.state.workspaces[w];
        let Some(i) = ws.find_tab_index_for_pane(key) else {
            return false;
        };
        let owned = &ws.tabs[i];
        if self.public_tab_id(w, i).as_deref() != Some(tab)
            || owned.root_pane != key
            || owned.panes.len() != 1
            || owned.custom_name.is_some()
            || i == ws.active_tab_index()
            || self.state.close_pane_would_close_workspace(w, key)
        {
            return false;
        }
        let Some(rt) = self.lookup_runtime_sender(w, key) else {
            return false;
        };
        let seq = rt.content_seq();
        if !seq.is_multiple_of(2) || rt.synchronized_output_active() {
            return false;
        }
        let Some(frame) = rt.composer_observer()() else {
            return false;
        };
        let empty = if proof.is_pi() {
            editor::inspect(&frame, "pi", None) == editor::Composer::Empty
        } else {
            match editor::recap(&frame) {
                editor::Recap::Absent => {
                    editor::inspect(&frame, "codex", None) == editor::Composer::Empty
                }
                editor::Recap::Dismissible => true,
                editor::Recap::Blocked => false,
            }
        };
        if first_prompt_blocker(&frame.plain) || !empty {
            return false;
        }
        if !self.submit_target(p).is_ok_and(|t| proof.matches(&t))
            || rt.content_seq() != seq
            || rt.synchronized_output_active()
        {
            return false;
        }
        self.close_pane(
            String::new(),
            &super::PaneTarget {
                pane_id: p.pane_id.clone(),
            },
        )
        .is_ok()
    }

    // Reached only for an unsubmitted, server-created Codex attachment.
    // A partial chip, clipped suffix or changed binding cannot transfer a draft.
    pub(crate) fn first_draft_verified(
        &self,
        p: &super::TranscriptSubmitParams,
        proof: &super::Proof,
    ) -> bool {
        let Some(plan) = proof.files.as_ref() else {
            return false;
        };
        if !proof.is_first()
            || !proof.is_codex()
            || plan.part().is_some()
            || p.text.trim_end() != p.text
        {
            return false;
        }
        let Some(text) = plan.prior() else {
            return false;
        };
        let Ok(current) = self.bound_target(p, false) else {
            return false;
        };
        if !proof.matches(&current) {
            return false;
        }
        let Some((w, key)) = self.parse_pane_id(&p.pane_id) else {
            return false;
        };
        let Some(rt) = self.lookup_runtime_sender(w, key) else {
            return false;
        };
        let seq = rt.content_seq();
        seq.is_multiple_of(2)
            && !rt.synchronized_output_active()
            && rt.composer_observer()().is_some_and(|frame| {
                editor::focused_paste(&frame, text)
                    || editor::recap_for(&frame, Some(text)) == editor::Recap::Dismissible
            })
            && rt.content_seq() == seq
            && rt.input_revision() == Some(proof.revision)
            && !rt.synchronized_output_active()
    }
    pub(crate) fn codex_start_observer(
        &self,
        target: &Target,
    ) -> Result<impl Fn(Instant) -> Result<()> + Send + 'static> {
        let (w, key) = self.parse_pane_id(&target.evidence.pane).ok_or(STALE)?;
        let observe = self
            .lookup_runtime_sender(w, key)
            .ok_or(STALE)?
            .composer_observer();
        let foreground = target.foreground;
        let pid = target.evidence.pid;
        Ok(move |end| {
            wait_ready(
                &observe,
                || {
                    let (group, stamp) = foreground;
                    if crate::platform::foreground_process_group_id(pid) != Some(group)
                        || crate::platform::process_start_token(group) != Some(stamp)
                    {
                        return Err(STALE);
                    }
                    // Missing or inconsistent FD snapshots are not evidence. Never
                    // reuse a partial one. Proof::check_first still checks every
                    // descriptor, launch option, owner and native lock from scratch.
                    Ok(crate::platform::codex_process(group, stamp).is_some())
                },
                end,
            )
        })
    }
}

fn wait_ready(
    observe: impl Fn() -> Option<ComposerFrame>,
    complete: impl Fn() -> Result<bool>,
    deadline: Instant,
) -> Result<()> {
    let begin = Instant::now();
    // Codex 0.180 showed Recap over five seconds *after* reporting idle.
    // Keep this one-shot image launch empty until the chooser arrives or
    // the grace period ends. Never extend the caller's deadline.
    let end = deadline.min(begin + Duration::from_millis(7600));
    let mut previous = None;
    while Instant::now() < end {
        let ready = match observe() {
            Some(f) if first_prompt_blocker(&f.plain) => return Err("blocked"),
            Some(f) => match editor::recap(&f) {
                editor::Recap::Dismissible => Some(true),
                editor::Recap::Blocked => None,
                editor::Recap::Absent
                    if editor::inspect(&f, "codex", None) == editor::Composer::Empty =>
                {
                    Some(false)
                }
                _ => None,
            },
            None => None,
        };
        let eligible =
            ready.is_some_and(|recap| recap || begin.elapsed() >= Duration::from_millis(6200));
        if eligible && complete()? {
            if previous == ready {
                return Ok(());
            }
            previous = ready;
        } else {
            previous = None
        }
        std::thread::sleep(
            Duration::from_millis(95).min(end.saturating_duration_since(Instant::now())),
        );
    }
    Err("screen_changing")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::TerminalRuntime;
    use std::cell::Cell;
    #[tokio::test]
    async fn first_idle_can_precede_the_chooser_and_closed_fds_reset_readiness() {
        let line = "─".repeat(78);
        let editor = format!("{line}\r\n› \x1b[2mAsk Codex to do anything\x1b[0m\r\n{line}");
        let early = TerminalRuntime::test_with_screen_bytes(
            80,
            16,
            format!("{editor}\x1b[2;3H").as_bytes(),
        );
        let menu=format!("  Your 2026 Codex Recap\r\n\r\n\x1b[1;7m› Watch now\x1b[0m\r\n  Don’t ask again for 2026\r\n\r\n  \x1b[2m↑↓ choose · enter select · esc dismiss · type to continue\x1b[0m\r\n\r\n{editor}\x1b[9;3H");
        let chooser = TerminalRuntime::test_with_screen_bytes(80, 16, menu.as_bytes());
        let clean = early.composer_observer();
        let recap = chooser.composer_observer();
        let frames = Cell::new(0);
        let probes = Cell::new(0);
        let result = wait_ready(
            || {
                frames.set(frames.get() + 1);
                match frames.get() {
                    1 => clean(),
                    2 => None,
                    _ => recap(),
                }
            },
            || {
                probes.set(probes.get() + 1);
                Ok(probes.get() != 2)
            },
            Instant::now() + Duration::from_secs(3),
        );
        assert_eq!(result, Ok(()));
        assert_eq!((frames.get(), probes.get()), (6, 4));
        assert_eq!(
            wait_ready(
                recap,
                || Err(STALE),
                Instant::now() + Duration::from_secs(1)
            ),
            Err(STALE)
        );
    }
    #[tokio::test]
    async fn expired_or_trust_challenges_never_reach_the_process_check() {
        let rt = TerminalRuntime::test_with_screen_bytes(80, 16, b"Trust this folder?");
        let observe = rt.composer_observer();
        assert_eq!(
            wait_ready(&observe, || panic!("unexpected probe"), Instant::now()),
            Err("screen_changing")
        );
        assert_eq!(
            wait_ready(
                &observe,
                || panic!("unexpected probe"),
                Instant::now() + Duration::from_secs(1)
            ),
            Err("blocked")
        );
    }
}
