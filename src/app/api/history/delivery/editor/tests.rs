use super::*;

fn screen(bytes: &str) -> TerminalRuntime {
    TerminalRuntime::test_with_screen_bytes(80, 16, bytes.as_bytes())
}
#[tokio::test]
async fn shell_only_requires_the_finished_foreground_and_matching_live_footer() {
    use crate::detect::{AgentDetection, AgentState};
    let idle = AgentDetection {
        state: AgentState::Idle,
        skip_state_update: false,
        visible_idle: true,
        visible_blocker: false,
        visible_working: false,
    };
    let done = "✻ Worked for 3s · done 20:12 · 1 shell still running";
    let footer = "⏵⏵ bypass permissions on · 1 shell · ← for agents · ↓ to manage";
    let frame = |summary: &str, body: &str, status: &str| {
        let rt = screen(&format!(
            "{summary}\r\n\r\n──────────\r\n❯ {body}\r\n──────────\r\n{status}\x1b[4;3H"
        ));
        rt.composer_observer()().unwrap()
    };
    let f = frame(done, "", footer);
    assert!(background_only(&f, &idle, false));
    assert!(background_only(
        &frame(done, "typed", "1 shell · ↓ to manage"),
        &idle,
        false
    ));
    assert_eq!(
        inspect(&frame(done, "typed", footer), "cc101", None),
        Composer::Draft
    );
    let staged = screen(&format!("{done}\r\n\r\n──────────\r\n❯\u{a0}typed\r\n──────────\r\n⏵⏵ bypass permissions on · 1 shell\x1b[4;8H"))
        .composer_observer()().unwrap();
    assert!(!background_only(&staged, &idle, false));
    assert!(background_only(&staged, &idle, true));
    assert!(matches_paste(&staged, "cc101", "typed", false));
    assert!(!matches_paste(&staged, "cc101", "different", false));
    assert!(!background_only(
        &frame(done, "typed", "1 shell · esc to interrupt"),
        &idle,
        true
    ));
    for state in [
        AgentDetection {
            visible_working: true,
            ..idle
        },
        AgentDetection {
            visible_blocker: true,
            ..idle
        },
        AgentDetection {
            skip_state_update: true,
            ..idle
        },
        AgentDetection {
            state: AgentState::Working,
            ..idle
        },
    ] {
        assert!(!background_only(&f, &state, false));
        assert!(!background_only(&staged, &state, true));
    }
    for status in [
        "1 shell · ↓ to manage · esc to interrupt",
        "1 shell · ↓ to manage · enter to confirm",
        "2 shells · ↓ to manage",
        "1 shell · ↑/↓ select · ↓ to manage",
        "11% until auto-compact",
    ] {
        assert!(!background_only(&frame(done, "", status), &idle, false));
    }
    for header in [
        "✻ Working…",
        "✻ Compacting conversation…",
        "1 shell still running",
    ] {
        assert!(!background_only(&frame(header, "", footer), &idle, false));
    }
    let reminder = frame("previous image", "", "11% until auto-compact");
    assert_eq!(inspect(&reminder, "cc101", None), Composer::Empty);
}

#[tokio::test]
async fn conversation_about_shortcuts_is_not_an_active_menu() {
    for (source, marker) in [("cc101", "❯"), ("codex", "›"), ("pi", "")] {
        let intro = "Example: esc to cancel / tab to accept / enter to select\r\n";
        let pos = if source == "pi" {
            "\x1b[3;1H"
        } else {
            "\x1b[3;3H"
        };
        let rt = screen(&format!(
            "{intro}──────\r\n{marker} \r\n──────\r\nstatus{pos}"
        ));
        assert!(accepts(&rt, source, "", None), "{source}");
    }
}

#[tokio::test]
async fn footer_hints_and_pasted_transcripts_do_not_authorize_live_choices_or_drafts() {
    let history="Tip: example\r\nDo you want to proceed?\r\n❯ 1. Yes\r\n  2. No\r\nEsc to cancel · Enter to confirm\r\nesc to interrupt\r\nWorking (3s)\r\n──────\r\n› screenshot\r\n──────\r\n";
    for (source, marker) in [("cc101", "❯ "), ("codex", "› "), ("pi", "")] {
        let make = |body: &str, tail: &str| {
            TerminalRuntime::test_with_scrollback_bytes(
                52,
                12,
                1024 * 1024,
                format!(
                    "{}──────\r\n{marker}{body}\r\n──────\r\n{tail}\x1b[{};{}H",
                    history.repeat(4),
                    11 - tail.lines().count(),
                    if source == "pi" { 1 } else { 3 }
                )
                .as_bytes(),
            )
        };
        let idle = make(
            "",
            "Tip: text\r\n2 shells\r\n1 background task\r\n3 tasks\r\nqueued\r\nstatus",
        );
        idle.scroll_up(8);
        let offset = idle.scroll_metrics().unwrap().offset_from_bottom;
        assert!(offset > 0);
        assert!(accepts(&idle, source, "", None), "{source}");
        assert_eq!(idle.scroll_metrics().unwrap().offset_from_bottom, offset);
        for tail in [
            "❯ 1. Yes\r\n  2. No",
            "Esc to cancel · Enter to confirm",
            "Enter to select · Esc to cancel",
        ] {
            assert!(!accepts(&make("", tail), source, "", None));
        }
        for draft in ["draft", "[Image #1]", "[Pasted text #1]"] {
            let frame = make(draft, "footer").composer_observer()().unwrap();
            assert_eq!(inspect(&frame, source, None), Composer::Draft);
        }
    }
}

#[tokio::test]
async fn cc101_suggestion_matches_only_the_empty_composer() {
    let check = |body: &str| {
        let rt = boxed(&format!("❯\u{a0}{body}"), "\x1b[2;3H");
        let frame = rt.composer_observer()().unwrap();
        let result = suggestion(&frame);
        if result.is_some() {
            assert_eq!(inspect(&frame, "cc101", None), Composer::Empty);
        }
        result
    };
    for (body, expected) in [
        ("\x1b[2m只回复两个字：苹果3\x1b[0m", "只回复两个字：苹果3"),
        (
            "\x1b[7m只\x1b[0;2m回复两个字：\r\n  苹果3\x1b[0m",
            "只回复两个字：苹果3",
        ),
        (
            "\x1b[2mcheck this\r\n  example\x1b[0m",
            "check this example",
        ),
    ] {
        assert_eq!(check(body).as_deref(), Some(expected));
    }
    for body in [
        "",
        "真实草稿",
        "\x1b[7mx\x1b[0m",
        "\x1b[2mTry \"edit this\"\x1b[0m",
        "\x1b[2m/help\x1b[0m",
        "x\x1b[2mhint\x1b[0m",
        "\x1b[90mhint\x1b[0m",
        "\x1b[2mhint\x1b[0m\r\n──────\r\nEnter to select",
    ] {
        assert!(check(body).is_none(), "{body:?}");
    }
    assert_eq!(join_rows("exam\n  ple", 4), "example");
}

#[tokio::test]
async fn clear_only_an_unfolded_unattached_single_line_at_the_end() {
    for (source, marker) in [("cc101", "❯ "), ("codex", "› ")] {
        let draft = boxed(&format!("{marker}draft"), "\x1b[2;8H");
        assert_eq!(
            erasable(&draft.composer_observer()().unwrap(), source),
            Some("draft")
        );
        for (text, cursor) in [
            ("draft", "\x1b[2;5H"),
            ("[Image #1]", "\x1b[2;13H"),
            ("/model", "\x1b[2;9H"),
            ("a\r\nb", "\x1b[3;2H"),
            ("a@b", "\x1b[2;6H"),
        ] {
            let rt = boxed(&format!("{marker}{text}"), cursor);
            assert!(erasable(&rt.composer_observer()().unwrap(), source).is_none())
        }
    }
    let pi = boxed("test\x1b[7m \x1b[0m", "\x1b[?25l");
    assert_eq!(
        erasable(&pi.composer_observer()().unwrap(), "pi"),
        Some("test")
    );
}
fn boxed(body: &str, cursor: &str) -> TerminalRuntime {
    screen(&format!("\x1b[38;2;128;128;128m──────\x1b[0m\r\n{body}\r\n\x1b[38;2;128;128;128m──────\x1b[0m\r\nstatus\r\nfooter{cursor}"))
}
#[tokio::test]
async fn pi_visual_caret_and_current_theme_hint_are_both_required() {
    let caret = "\x1b[0m\x1b[7m \x1b[0m";
    let hide = "\x1b[?25l";
    for paint in ["38;2;126;136;142", "38;2;88;78;69"] {
        let prompt = format!("{caret}\x1b[{paint}m建议一\x1b[0m\r\n\x1b[{paint}m建议二\x1b[0m");
        let rt = boxed(&prompt, hide);
        let hint = Some("建议一建议二");
        assert!(accepts(&rt, "pi", "", hint));
        assert!(!accepts(&rt, "pi", "", Some("old")));
        assert!(!accepts(&rt, "pi", "建议一\n建议二", hint));
        assert!(!accepts(&boxed(&prompt, "\x1b[2;4H"), "pi", "", hint));
        let mixed = format!("{caret}\x1b[{paint}m建议一\x1b[0m建议二");
        assert!(!accepts(&boxed(&mixed, hide), "pi", "", hint));
    }
    let faint = format!("{caret}\x1b[2mdemo\x1b[0m");
    assert!(accepts(&boxed(&faint, hide), "pi", "", None));
    assert!(!accepts(&boxed("demo", hide), "pi", "", Some("demo")));
    assert!(!accepts(
        &boxed("demo\x1b[7m \x1b[0m", hide),
        "pi",
        "",
        Some("demo")
    ));
    assert!(!accepts(
        &boxed(&format!("{caret}demo"), hide),
        "pi",
        "",
        Some("demo")
    ));
    assert!(!accepts(&boxed("half", hide), "pi", "", None));
    assert!(accepts(&boxed(" ", hide), "pi", "", None));
    assert!(accepts(
        &boxed("demo\x1b[7m \x1b[0m", hide),
        "pi",
        "demo",
        Some("demo")
    ));
    assert!(!accepts(
        &boxed("demo\x1b[2mnext", hide),
        "pi",
        "demo",
        None
    ));
}

#[tokio::test]
async fn nonbreaking_prompt_separator_occupies_one_cell() {
    for (source, marker) in [("cc101", "❯"), ("codex", "›")] {
        let rt = boxed(&format!("{marker}\u{a0}\x1b[2mNext\x1b[0m"), "\x1b[2;3H");
        assert!(accepts(&rt, source, "", None));
        assert!(accepts(
            &boxed(&format!("{marker}\u{a0}demo"), "\x1b[2;7H"),
            source,
            "demo",
            None
        ));
        assert!(!accepts(
            &boxed(&format!("{marker}\u{a0}demo"), "\x1b[2;3H"),
            source,
            "",
            None
        ));
        assert!(!accepts(
            &boxed(&format!("{marker}\u{2003}demo"), "\x1b[2;7H"),
            source,
            "demo",
            None
        ));
    }
}

#[tokio::test]
async fn claude_and_codex_require_a_faint_hint_at_the_start() {
    for (source, marker) in [("cc101", "❯"), ("codex", "\x1b[1m›\x1b[0m")] {
        let start = "\x1b[2;3H";
        let make = |s: &str, at: &str| boxed(&format!("{marker} {s}"), at);
        let hint = "\x1b[2mTry \"demo\"\x1b[0m";
        let rt = make(hint, start);
        assert!(accepts(&rt, source, "", None));
        assert!(!accepts(&rt, source, "Try \"demo\"", None));
        assert!(!accepts(&make(hint, "\x1b[2;5H"), source, "", None));
        assert!(!accepts(&make("Try \"demo\"", start), source, "", None));
        assert!(!accepts(&make("half", start), source, "", None));
        assert!(accepts(
            &make("\x1b[2mfirst\r\n  second\x1b[0m", start),
            source,
            "",
            None
        ));
        assert!(!accepts(
            &make("\x1b[2mfirst\x1b[0m\r\n  draft", start),
            source,
            "",
            None
        ));
        assert!(!accepts(
            &make("demo\r\n  more", start),
            source,
            "demo",
            None
        ));
        assert!(accepts(&make("demo", "\x1b[2;7H"), source, "demo", None));
        assert!(!accepts(
            &make("demo\x1b[2mnext", start),
            source,
            "demo",
            None
        ));
    }
    let codex = "\x1b[0m\x1b[1m›\x1b[0m \x1b[0m\x1b[2mAsk Codex to do anything\x1b[0m";
    assert!(accepts(&boxed(codex, "\x1b[2;3H"), "codex", "", None));
    assert!(accepts(
        &screen(&format!("{codex}\x1b[1;3H")),
        "codex",
        "",
        None
    ));
    assert!(accepts(&screen("› "), "codex", "", None));
    assert!(accepts(&screen("› demo"), "codex", "demo", None));
    for s in [
        "› other",
        "› \r\ndraft",
        "› \r\n❯ /help",
        "› Ask Codex to do anything",
        "› \r\n\r\n› select",
        "› \r\n\r\nEsc to cancel",
    ] {
        assert!(!accepts(
            &screen(&format!("{s}\x1b[1;3H")),
            "codex",
            "",
            None
        ));
    }
    assert!(!accepts(
        &screen("1. accept\r\n2. reject"),
        "cc101",
        "",
        None
    ));
}

#[tokio::test]
async fn undo_only_the_exact_owned_command_even_with_ten_completion_rows() {
    let draw = |line: &str, pos: usize| {
        let data=format!("──────\r\n❯\u{a0}{line}\r\n──────\r\n  ❯ /model Switch\r\n            model…\r\n{} \x1b[2;{pos}H","    item\r\n".repeat(8));
        let rt = screen(&data);
        rt.composer_observer()().unwrap()
    };
    let f = draw("/model", 9);
    assert!(own_command(&f, "cc101", "/model"));
    assert!(erasable(&f, "cc101").is_none());
    for wrong in [
        draw("/modelx", 10),
        draw("/model", 8),
        draw("\x1b[2m/model\x1b[0m", 9),
        draw("/model\r\nmore", 9),
    ] {
        assert!(!own_command(&wrong, "cc101", "/model"));
    }
}
