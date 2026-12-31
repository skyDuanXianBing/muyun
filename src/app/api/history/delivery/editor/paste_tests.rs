use super::super::{accepts, TerminalRuntime};
fn screen(s: &str) -> TerminalRuntime {
    TerminalRuntime::test_with_screen_bytes(60, 36, s.as_bytes())
}
fn pasted(source: &str, body: &str, expected: &str) -> bool {
    let marker = match source {
        "pi" => "",
        "cc101" => "❯\u{a0}",
        _ => "› ",
    };
    let serialized = body.replace('\n', if source == "pi" { "\r\n" } else { "\r\n  " });
    let y = body.lines().count().max(1) + 1;
    let s = format!("──────\r\n{marker}{serialized}\r\n──────\r\nstatus\r\nfooter\x1b[{y};4H");
    accepts(&screen(&s), source, expected, None)
}

#[tokio::test]
async fn command_paste_requires_literal_input_and_rejects_other_menus() {
    let sample = |src: &str, body: &str, footer: &str, command: bool| {
        let marker = match src {
            "pi" => "",
            "codex" => "› ",
            _ => "❯\u{a0}",
        };
        let s = format!("──────\r\n{marker}{body}\r\n──────\r\n{footer}\x1b[2;12H");
        let frame = screen(&s).composer_observer()().unwrap();
        super::rendered(&frame, src, "/compact", command).is_some()
    };
    for src in ["pi", "cc101", "codex"] {
        assert!(sample(src, "/compact ", "footer", true));
        assert!(!sample(src, "/compact ", "❯ /compact  choose", true));
        assert!(!sample(
            src,
            "/compact ",
            "Enter to confirm · Esc to cancel",
            true
        ));
        assert!(!sample(src, "/com pact ", "footer", true));
        assert!(!sample(src, "/compact extra", "footer", true));
    }
    let hint = "<optional custom summarization instructions>";
    let shown =
        format!("\x1b[38;2;177;185;249m/compact  \x1b[0m\x1b[38;2;168;168;168m{hint}\x1b[0m");
    assert!(sample("cc101", &shown, "footer", true));
    assert!(!sample("cc101", &shown, "footer", false));
    assert!(!sample("cc101", &shown, "❯ /other", true));
    assert!(!sample(
        "cc101",
        &format!("/compact  {hint}"),
        "footer",
        true
    ));
    assert!(!sample(
        "cc101",
        &shown.replace("optional", "other"),
        "footer",
        true
    ));
}
#[tokio::test]
async fn codex_preview_does_not_require_a_border_or_consume_old_rules() {
    let rt = |body: &str, footer: &str| {
        let screen =
            format!("──────\r\nold reply\r\n\r\n\r\n\r\n\r\n\r\n› {body}\r\n{footer}\x1b[8;13H");
        TerminalRuntime::test_with_screen_bytes(138, 42, screen.as_bytes())
    };
    for text in [
        "[Image #1]",
        "[Image #1] 说明",
        "[Image #1] [Image #2] 说明",
    ] {
        assert!(accepts(&rt(text, "\r\n  GPT-6 Luna"), "codex", text, None));
        assert!(!accepts(
            &rt(text, "\r\n  Enter to select"),
            "codex",
            text,
            None
        ));
        assert!(!accepts(&rt(text, "  continued"), "codex", text, None));
    }
    assert!(!accepts(
        &rt("[Image #1] extra", "\r\n"),
        "codex",
        "[Image #1]",
        None
    ));
    assert!(!accepts(
        &rt("[Image #2]", "\r\n"),
        "codex",
        "[Image #1]",
        None
    ));
    let framed = screen("──────\r\n\r\n\r\n\r\n\r\n› [Image #1]\r\n──────\r\nfooter\x1b[6;13H");
    assert!(accepts(&framed, "codex", "[Image #1]", None));
}
#[tokio::test]
async fn wrapped_pastes_compare_every_nonblank_character() {
    for source in ["pi", "cc101", "codex"] {
        for (shown, expected) in [
            ("first\nsecond", "first\nsecond"),
            ("请看 @src/file.rs\n然后继续", "请看 @src/file.rs 然后继续"),
            ("第一行 😀\nsecond line", "\n第一行\t😀   \nsecond line \n"),
            ("read this\nlong line", "read this long line"),
            ("⛵中英文 hello\nworld 👩‍💻", "⛵中英文 hello world 👩‍💻"),
            ("```rs\n    fn main() {}\n```", "```rs\n\tfn main() {}\n```"),
        ] {
            assert!(pasted(source, shown, expected), "{source} {shown:?}");
        }
        let long = "中文".repeat(70);
        let shown = long
            .chars()
            .collect::<Vec<_>>()
            .chunks(26)
            .map(|s| s.iter().collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(pasted(source, &shown, &long));
        assert!(!pasted(source, "first\nother", "first\nsecond"));
        assert!(!pasted(source, "first\nsecond extra", "first\nsecond"));
        let many = (0..21)
            .map(|n| format!("line{n}"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(pasted(source, &many, &many));
    }
}
#[tokio::test]
async fn transient_or_too_late_paste_never_authorizes_enter() {
    use std::time::{Duration, Instant};
    let rt = screen("──────\r\nhello\r\n──────");
    let count = std::cell::Cell::new(0);
    let observe = rt.composer_observer();
    assert!(!super::wait_for_paste(
        || {
            let n = count.get();
            count.set(n + 1);
            if n == 0 {
                observe()
            } else {
                None
            }
        },
        "pi",
        "hello",
        Instant::now() + Duration::from_millis(210),
        false
    ));
    assert!(!super::wait_for_paste(
        observe,
        "pi",
        "hello",
        Instant::now(),
        false
    ));
}

#[tokio::test]
async fn folded_pastes_are_exact_source_specific_counts() {
    let text = "x\n".repeat(20) + "last";
    for (src, fold) in [
        ("pi", "[paste #1 +21 lines]"),
        ("cc101", "[Pasted text #2 +20 lines]"),
    ] {
        assert!(pasted(src, fold, &text));
        assert!(!pasted(src, fold, &format!("{text}\nmore")));
        assert!(!pasted(src, &format!("{fold} more"), &text));
        assert!(!pasted("codex", fold, &text));
    }
    let body = "测试😀a".repeat(510) + "\nend";
    assert!(pasted("codex", "[Pasted Content 2044 chars]", &body));
    assert!(!pasted("codex", "[Pasted Content 5614 chars]", &body));
    assert!(!pasted("codex", "[Pasted Content 2044 chars] extra", &body));
    assert!(!pasted("pi", "[Pasted Content 2044 chars]", &body));
}

#[tokio::test]
async fn clipped_tail_requires_overflow_and_end_cursor_without_selection() {
    let text = (0..21)
        .map(|n| format!("line{n}"))
        .collect::<Vec<_>>()
        .join("\n");
    let rt = |last: &str, cursor: &str| {
        let s = format!(
            "──────\r\n› line18{}\x1b[2m↑\x1b[0m\r\n  line19\r\n  {last}\r\n──────{cursor}",
            " ".repeat(51)
        );
        screen(&s)
    };
    assert!(accepts(&rt("line20", "\x1b[4;9H"), "codex", &text, None));
    assert!(!accepts(&rt("line20", "\x1b[4;7H"), "codex", &text, None));
    assert!(!accepts(&rt("line21", "\x1b[4;9H"), "codex", &text, None));
    let short = screen("──────\r\n› de\r\n  mo\r\n──────\x1b[3;5H");
    assert!(!accepts(&short, "codex", "x demo", None));
    let menu=screen("Mentions\r\n› suggestion\r\nenter/tab insert · esc close · ↑/↓ select\r\n──────\r\n› @sam\r\n──────\x1b[5;7H");
    assert!(!accepts(&menu, "codex", "@sam", None));
    assert!(!accepts(
        &screen("──────\r\n@sam\r\n──────\r\n❯ sample.txt"),
        "pi",
        "@sam",
        None
    ));
    assert!(!accepts(
        &screen("──────\r\n❯ demo\r\n──────\r\nEsc to cancel\x1b[2;7H"),
        "cc101",
        "demo",
        None
    ));
}
