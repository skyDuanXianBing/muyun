use super::*;
use crate::api::schema::TranscriptTarget;

fn request(id: &str) -> TranscriptAnswerParams {
    TranscriptAnswerParams {
        target: TranscriptTarget {
            workspace_id: "w".into(),
            session_id: "s".into(),
            pane_id: "p".into(),
            terminal_id: "t".into(),
        },
        client_id: "click".into(),
        expires_at_ms: 0,
        prompt_id: "test".into(),
        option_ids: vec![id.into()],
        text: None,
        cancel: false,
        confirm: false,
    }
}
const SCREEN:&str="Would you like to run the following command?\nEnvironment: local\nReason: inspect\n$ ls -d .\n\n› 1. Yes, proceed (y)\n2. Yes, and don't ask again for commands that start with \x60ls -d .\x60 (p)\n3. No, and tell Codex what to do differently (esc)\n\nPress enter to confirm or esc to cancel";
#[test]
fn reject_incomplete_or_different_approvals() {
    let c = parse::parse("codex", SCREEN, None).unwrap();
    assert_eq!(c.key(&request("once")), Ok("enter"));
    assert_eq!(c.key(&request("remember")), Err("needs_confirm"));
    let mut p = request("remember");
    p.confirm = true;
    assert_eq!(c.key(&p), Ok("p"));
    for bad in [
        SCREEN.replace("› ", ""),
        SCREEN.replace("Reason:", "Login:"),
        SCREEN.replace("Environment: local", "Environment: cloud"),
        SCREEN.replace("› 1.", "1."),
        SCREEN.replace(
            "Press enter to confirm or esc to cancel",
            "Trust this folder?",
        ),
    ] {
        assert!(parse::parse("codex", &bad, None).is_none());
    }
    let c = parse::parse("codex", &SCREEN.replace("$ ls -d .", "$ ls -d …"), None).unwrap();
    assert_eq!(c.key(&p), Err("needs_full_body"));
    assert_eq!(c.key(&request("once")), Err("needs_full_body"));
    assert_eq!(c.key(&request("deny")), Ok("escape"));
    let mut cancel = request("deny");
    cancel.cancel = true;
    assert!(c.key(&cancel).is_err());
    cancel.option_ids.clear();
    assert_eq!(c.key(&cancel), Ok("escape"));
}
#[test]
fn tickets_are_stable_until_evidence_changes_and_one_shot() {
    let mut book = Book::default();
    let a = book.issue("t", [2; 32]).unwrap();
    assert_eq!(book.issue("t", [2; 32]).as_ref(), Some(&a));
    assert_eq!(book.take("t", [3; 32], &a), Err(CHANGED));
    assert_eq!(book.take("t", [2; 32], &a), Ok(()));
    assert_eq!(book.take("t", [2; 32], &a), Err(CHANGED));
    let b = book.issue("t", [3; 32]).unwrap();
    assert_ne!(a, b);
    assert_eq!(book.take("t", [3; 32], &a), Err(CHANGED));
}
#[test]
fn no_card_for_trust_login_or_billing_and_no_approval_for_unverified_elision() {
    for title in ["Trust this folder?", "Sign in", "Purchase credits?"] {
        let screen = SCREEN.replace("Would you like to run the following command?", title);
        for source in ["pi", "cc101", "codex"] {
            assert!(parse::parse(source, &screen, None).is_none())
        }
    }
    let screen = SCREEN.replace("$ ls -d .", "$ ls -d /tests/a-long-folder-name/…");
    let full = "ls -d /tests/a-long-folder-name/child";
    let c = parse::parse("codex", &screen, Some(full)).unwrap();
    assert_eq!(c.view["body"]["text"], full);
    assert_eq!(c.key(&request("once")), Ok("enter"));
    let c = parse::parse("codex", &screen, None).unwrap();
    assert_eq!(c.key(&request("once")), Err("needs_full_body"));
}
#[test]
fn stale_or_too_large_tool_input_cannot_authorize_the_visible_prefix() {
    let c = parse::parse("codex", SCREEN, Some("ls -d .; echo different")).unwrap();
    assert_eq!(c.key(&request("once")), Err("needs_full_body"));
    let c = parse::parse("codex", SCREEN, Some(&"x".repeat(65537))).unwrap();
    assert_eq!(c.key(&request("once")), Err("needs_full_body"));
}
