use super::*;
use crate::terminal::TerminalRuntime;
fn fixture() -> String {
    let line = "─".repeat(78);
    format!("  Your 2026 Codex Recap\r\n\r\n\x1b[1;7m› Watch now\x1b[0m\r\n  Don’t ask again for 2026\r\n\r\n  \x1b[2m↑↓ choose · enter select · esc dismiss · type to continue\x1b[0m\r\n\r\n{line}\r\n› \x1b[2mAsk Codex to do anything\x1b[0m\r\n{line}\x1b[9;3H")
}
fn frame(bytes: &str) -> ComposerFrame {
    let rt = TerminalRuntime::test_with_screen_bytes(80, 16, bytes.as_bytes());
    rt.composer_observer()().unwrap()
}
#[tokio::test]
async fn only_selected_native_recap_with_both_hints_and_an_empty_composer_can_be_dismissed() {
    let screen = fixture();
    assert_eq!(recap(&frame(&screen)), Recap::Dismissible);
    for changed in [
        screen.replace("esc dismiss", "esc back"),
        screen.replace("type to continue", "enter to continue"),
        screen.replace("Watch now", "Update now"),
        screen.replace("Don’t ask again for 2026", "Don’t ask again for 2025"),
        screen.replace("1;7m", "1m"),
        screen.replace("\x1b[2mAsk Codex to do anything", "draft"),
        screen.replace("\x1b[2mAsk Codex to do anything", "[Image #1]"),
    ] {
        assert_ne!(recap(&frame(&changed)), Recap::Dismissible);
    }
    for notice in [
        "Trust this folder?",
        "Sign in with ChatGPT",
        "Update available",
        "Buy credits",
        "Usage limit reached",
    ] {
        let mut f = frame(&screen);
        f.plain = format!("{notice}\n{}", f.plain);
        f.ansi = format!("{notice}\n{}", f.ansi);
        assert_eq!(recap(&f), Recap::Blocked)
    }
}
#[tokio::test]
async fn stuck_chooser_or_new_draft_cannot_authorize_followup_input() {
    let screen = fixture();
    let empty = screen
        .split("\r\n")
        .skip(7)
        .collect::<Vec<_>>()
        .join("\r\n")
        .replace("9;3H", "2;3H");
    let check = |s: &str| {
        wait_dismissed(
            || Some(frame(s)),
            Instant::now() + Duration::from_millis(190),
            None,
        )
    };
    assert!(check(&empty));
    assert!(!check(&screen));
    assert!(!check(
        &empty.replace("\x1b[2mAsk Codex to do anything", "draft")
    ));
}

#[tokio::test]
async fn a_late_chooser_only_allows_escape_then_the_exact_pending_stage() {
    let empty = fixture();
    assert_eq!(recap_for(&frame(&empty), None), Recap::Dismissible);
    for text in ["[Image #1] ", "[Image #1] answer", "plain text"] {
        let padding = if text.starts_with('[') {
            "\r\n\r\n\r\n\r\n"
        } else {
            ""
        };
        let y = if padding.is_empty() { 9 } else { 13 };
        let x = 3 + text.len();
        let s = empty
            .replace(
                "› \x1b[2mAsk Codex to do anything\x1b[0m",
                &format!("{padding}› {text}"),
            )
            .replace("9;3H", &format!("{y};{x}H"));
        let f = frame(&s);
        assert_eq!(recap(&f), Recap::Blocked);
        assert_eq!(recap_for(&f, Some(text)), Recap::Dismissible);
        assert_eq!(recap_for(&f, Some("wrong")), Recap::Blocked);
        assert_eq!(
            recap_for(&frame(&s.replace("esc dismiss", "esc exit")), Some(text)),
            Recap::Blocked
        );
        let clean = s
            .split("\r\n")
            .skip(7)
            .collect::<Vec<_>>()
            .join("\r\n")
            .replace(&format!("{y};{x}H"), &format!("{};{x}H", y - 7));
        let check = |v: &str| {
            wait_dismissed(
                || Some(frame(v)),
                Instant::now() + Duration::from_millis(165),
                Some(text),
            )
        };
        assert!(check(&clean));
        assert!(!check(&s));
        assert!(!check(&clean.replace(text, "different")));
        assert!(!check(&format!("{clean}\x1b[?25l")));
    }
}

#[tokio::test]
async fn retraction_needs_two_empty_frames_with_no_image_preview_and_the_same_chooser() {
    let clean = fixture();
    let preview = clean
        .replace("› \x1b[2mAsk Codex", "\r\n\r\n\r\n\r\n› \x1b[2mAsk Codex")
        .replace("9;3H", "13;3H");
    let text = clean.replace("\x1b[2mAsk Codex to do anything", "[Image #1] left");
    let gone = clean.replace("esc dismiss", "esc exit");
    for (input, expected) in [
        (&clean, true),
        (&preview, false),
        (&text, false),
        (&gone, false),
    ] {
        assert_eq!(
            wait_retracted(
                || Some(frame(input)),
                Instant::now() + Duration::from_millis(145)
            ),
            expected
        );
    }
    let once = std::cell::Cell::new(true);
    assert!(!wait_retracted(
        || once.replace(false).then(|| frame(&clean)),
        Instant::now() + Duration::from_millis(180)
    ));
}
