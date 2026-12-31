use super::{editor, App, Proof, TranscriptSubmitParams};
use crate::pane::ComposerFrame;
use sha2::{Digest, Sha256};

pub(super) fn fingerprint(
    frame: &ComposerFrame,
    p: &TranscriptSubmitParams,
    proof: &Proof,
    source: &str,
) -> Option<[u8; 32]> {
    if editor::inspect(frame, source, proof.suggestion.as_deref()) != editor::Composer::Draft {
        return None;
    }
    let text = editor::erasable(frame, source)?;
    let mut hash = Sha256::new();
    for field in [
        source,
        &p.workspace_id,
        &p.pane_id,
        &p.terminal_id,
        &p.session_id,
        text,
    ] {
        hash.update(field.len().to_le_bytes());
        hash.update(field.as_bytes());
    }
    hash.update(proof.foreground.0.to_le_bytes());
    hash.update(proof.foreground.1.to_le_bytes());
    hash.update(proof.revision.to_le_bytes());
    Some(hash.finalize().into())
}

// Unlike ordinary paste acknowledgement, deletion never accepts folded
// text, whitespace equivalence, clipped tails or multiple logical lines.
// A checked write separately verifies focus, input revision and frame seq.
pub(super) fn own_chips(frame: &ComposerFrame, expected: &str) -> bool {
    use unicode_width::UnicodeWidthStr;
    if !expected.starts_with("[Image #1] ")
        || expected.contains(['\r', '\n'])
        || !editor::matches_paste(frame, "codex", expected, false)
    {
        return false;
    }
    let Some(row) = frame.plain.lines().nth(frame.cursor.y.into()) else {
        return false;
    };
    let Some(input) = row.trim_start().strip_prefix("› ") else {
        return false;
    };
    input.trim_end_matches(' ') == expected.trim_end_matches(' ')
        && usize::from(frame.cursor.x) == row.width() - input.width() + expected.width()
}

pub(super) fn wait_empty(
    observe: impl Fn() -> Option<ComposerFrame>,
    deadline: std::time::Instant,
) -> bool {
    use std::time::{Duration, Instant};
    let end = deadline.min(Instant::now() + Duration::from_millis(650));
    let mut empty = false;
    while Instant::now() < end {
        let now = observe()
            .is_some_and(|f| editor::inspect(&f, "codex", None) == editor::Composer::Empty);
        if now && empty {
            return true;
        }
        empty = now;
        std::thread::sleep(
            Duration::from_millis(70).min(end.saturating_duration_since(Instant::now())),
        );
    }
    false
}

#[tokio::test]
async fn attachment_undo_needs_the_exact_visible_line_end_and_an_empty_ack() {
    use crate::terminal::TerminalRuntime;
    use std::time::{Duration, Instant};
    let screen = |input: &str, x: usize, footer: &str| {
        let body = format!("\r\n\r\n\r\n\r\n› {input}\r\n\r\n{footer}\x1b[5;{x}H");
        TerminalRuntime::test_with_screen_bytes(138, 42, body.as_bytes())
    };
    let matches = |body: &str, x: usize, footer: &str, expected: &str| {
        own_chips(
            &screen(body, x, footer).composer_observer()().unwrap(),
            expected,
        )
    };
    let chips = "[Image #1] ";
    assert!(matches(chips, 14, "status", chips));
    assert!(matches("[Image #1] 你好", 18, "status", "[Image #1] 你好"));
    assert!(!matches(chips, 13, "status", chips));
    assert!(!matches(chips, 14, "Enter to select", chips));
    assert!(!matches("[Image #1] draft", 19, "status", chips));
    assert!(!matches("[Image #1]  a", 16, "status", "[Image #1] a "));
    assert!(!matches("[Image #1] a", 15, "status", "[Image #1]\na"));
    let rt = screen(chips, 14, "status");
    assert!(!wait_empty(
        rt.composer_observer(),
        Instant::now() + Duration::from_millis(5)
    ));
    let cleared = screen("", 3, "status");
    assert!(wait_empty(
        cleared.composer_observer(),
        Instant::now() + Duration::from_secs(1)
    ));
    assert!(!wait_empty(cleared.composer_observer(), Instant::now()));
}

impl App {
    pub(crate) fn draft_token(
        &mut self,
        p: &TranscriptSubmitParams,
        proof: &Proof,
    ) -> Option<String> {
        let t = self.submit_target(p).ok()?;
        if !proof.matches(&t) || proof.is_first() {
            return None;
        }
        let (w, key) = self.parse_pane_id(&p.pane_id)?;
        let f = self.lookup_runtime_sender(w, key)?.composer_observer()()?;
        let d = fingerprint(&f, p, proof, &t.evidence.provider)?;
        self.history.deliveries.issue_draft(d)
    }
    pub(crate) fn take_draft(&mut self, token: &str) -> super::Result<[u8; 32]> {
        self.history.deliveries.consume_draft(token)
    }
}
