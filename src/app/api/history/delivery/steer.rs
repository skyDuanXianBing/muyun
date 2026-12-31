use super::{editor, AgentState, App, Result, TranscriptSubmitParams, STALE};
use crate::pane::ComposerFrame;
use std::time::{Duration, Instant};
use unicode_width::UnicodeWidthStr;

impl App {
    pub(crate) fn active_turn(&self, p: &TranscriptSubmitParams) -> Result<u64> {
        let (w, key) = self.parse_pane_id(&p.pane_id).ok_or(STALE)?;
        let tid = self.state.workspaces[w].terminal_id(key).ok_or(STALE)?;
        let terminal = self.state.terminals.get(tid).ok_or(STALE)?;
        match terminal.state {
            AgentState::Working => terminal.last_agent_state_change_seq.ok_or("status_unknown"),
            AgentState::Blocked => Err("blocked"),
            _ => Err("unsupported"),
        }
    }
}

pub(super) fn running(screen: &str, source: &str, enter: bool) -> bool {
    let mut rows = screen.lines().rev().map(str::trim);
    let mut queue_hint = false;
    if !rows.by_ref().take(10).any(|s| {
        queue_hint |= s == "tab to queue message"
            || s.strip_prefix("tab to queue message  ")
                .is_some_and(|suffix| suffix.trim_start().starts_with('⚠'));
        s.starts_with("───")
    }) {
        return false;
    }
    let Some(top) = rows.by_ref().find(|s| s.starts_with("──")) else {
        return false;
    };
    match source {
        "pi" => {
            editor::pi_working(top)
                && !rows.find(|s| !s.is_empty()).is_some_and(|s| {
                    s.starts_with('↳') && s.ends_with(" to edit all queued messages")
                })
        }
        "codex" => {
            (!enter || queue_hint)
                && rows.find(|s| !s.is_empty()).is_some_and(|s| {
                    s.starts_with(['•', '◦']) && s.contains("s • esc to interrupt)")
                })
        }
        _ => false,
    }
}
pub(super) fn check(frame: &ComposerFrame, source: &str, text: &str, enter: bool) -> Result<()> {
    if !running(&frame.plain, source, enter) {
        return Err("unsupported");
    }
    if source == "pi"
        && (text.trim() != text
            || text.contains(['\r', '\n', '\t'])
            || text.width() + 16 >= usize::from(frame.cols))
    {
        return Err("unsupported");
    }
    Ok(())
}

fn codex_receipt(screen: &str, text: &str) -> bool {
    let mut rows = screen
        .lines()
        .rev()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if !rows.by_ref().take(8).any(|s| s.starts_with("───")) {
        return false;
    }
    rows.next().is_some_and(|s|s.starts_with('›'))
        &&rows.next().is_some_and(|s|s.starts_with("───"))
        &&rows.next().and_then(|s|s.strip_prefix("↳ "))==Some(text)
        &&rows.next()==Some("• Messages to be submitted after next tool call (press esc to interrupt and send immediately)")
        &&rows.next().is_some_and(|s|s.starts_with(['•','◦'])&&s.contains("s • esc to interrupt)"))
}
pub(super) fn receipt(
    source: &str,
    observe: impl Fn() -> Option<ComposerFrame>,
    text: &str,
    end: Instant,
) -> bool {
    let until = end.min(Instant::now() + Duration::from_millis(1100));
    while Instant::now() < until {
        if let Some(frame) = observe() {
            if source == "codex" && codex_receipt(&frame.plain, text) {
                return true;
            }
            let mut lines = frame.plain.lines().rev().map(str::trim);
            if source == "pi"
                && lines.by_ref().take(12).any(editor::pi_working)
                && lines.by_ref().find(|s| !s.is_empty()).is_some_and(|s| {
                    s.starts_with('↳') && s.ends_with(" to edit all queued messages")
                })
                && lines.next().and_then(|s| s.strip_prefix("Steering: ")) == Some(text)
            {
                return true;
            }
        }
        std::thread::sleep(Duration::from_millis(35))
    }
    false
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_matching_next_tool_witness_is_a_native_steer_receipt() {
        let screen="• Working (3s • esc to interrupt)\n\n• Messages to be submitted after next tool call (press esc to interrupt and send immediately)\n  ↳ demo\n\n────\n› \n────";
        assert!(codex_receipt(screen, "demo"));
        assert!(!codex_receipt(screen, "other"));
        assert!(!codex_receipt(
            &screen.replace("after next tool call", "at end of turn"),
            "demo"
        ));
    }
    #[test]
    fn activity_and_native_queue_hint_must_belong_to_current_editor() {
        let codex =
            "• Working (3s • esc to interrupt)\n\n─────\n› next\n─────\ntab to queue message";
        assert!(running(codex, "codex", true));
        assert!(!running(
            &codex.replace("tab to queue message", ""),
            "codex",
            true
        ));
        assert!(!running(
            &codex.replace("\n\n", "\nconfirm\n"),
            "codex",
            false
        ));
        assert!(running("── ⠋ Working ─────\nnext\n─────", "pi", true));
        assert!(!running(
            "── ⠋ Working ─────\n─────\nnext\n─────",
            "pi",
            true
        ));
        assert!(!running("Steering: old\n↳ Option+Up to edit all queued messages\n── ⠙ Working ─────\nnext\n─────","pi",true));
        assert!(!running(codex, "cc101", true));
    }
}
