use super::*;
use crate::history::reader::{cc101, pi};

#[test]
fn errors_only_expose_allowlisted_source_fragments() {
    for (kind, signal) in [
        ("credits", "402 Insufficient Balance"),
        ("quota", "insufficient_quota"),
        ("auth", "Invalid API Key"),
        ("denied", "permission denied"),
        ("rate_limit", "429"),
        ("timeout", "timed out"),
        ("network", "ECONNRESET"),
        ("overloaded", "overloaded"),
        ("model", "model_not_found"),
        ("context", "context_length_exceeded"),
    ] {
        let block=safe_block(&format!("{signal} request_id=private-402 https://internal.invalid sk-secret alice@example.org /Users/alice session123"));
        assert_eq!(block["kind"], kind);
        assert_eq!(block["detail"], signal);
    }
    assert_eq!(
        safe_block("request_id=abc-402 private precondition"),
        json!({"type":"error"})
    );
}

#[test]
fn pi_retries_are_not_terminal_errors_until_settled() {
    let mut out = Timeline::default();
    let fail = json!({"type":"message","id":"a","message":{"role":"assistant","stopReason":"error","errorMessage":"402 Insufficient Balance","content":[]}});
    pi::append(&mut out, format!("{fail}\n").as_bytes(), 0).unwrap();
    out.settle(&json!({"live":true,"state":"running"}));
    assert!(out.rows.is_empty());
    let success = json!({"type":"message","id":"b","message":{"role":"assistant","stopReason":"stop","content":"ok"}});
    pi::append(&mut out, format!("{success}\n").as_bytes(), 300).unwrap();
    out.settle(&json!({"live":true,"state":"idle"}));
    assert_eq!(out.rows.len(), 1);
    assert_eq!(out.rows[0]["blocks"][0]["md"], "ok");
}

#[test]
fn codex_retry_notice_and_tool_failure_do_not_create_an_error_message() {
    let mut out = Timeline::default();
    let items = [
        json!({"type":"stream_error","message":"HTTP 503"}),
        json!({"type":"error","will_retry":true,"message":"timeout"}),
        json!({"type":"error","message":"HTTP 429 rate limit request_id=secret"}),
    ];
    for (i, item) in items.iter().enumerate() {
        crate::history::reader::codex::apply(
            &mut out,
            [Ok((i, json!({"type":"event_msg","payload":item})))].into_iter(),
            0,
        )
        .unwrap();
        out.settle(&json!({}));
        assert_eq!(out.rows.len(), usize::from(i == 2));
    }
    assert_eq!(out.rows[0]["blocks"][0]["kind"], "rate_limit");
    assert!(!out.rows[0].to_string().contains("secret"));
}

#[test]
fn codex_task_complete_decodes_final_provider_error_once() {
    let mut out = Timeline::default();
    let raw = json!({"type":"task_complete","error":{"message":"HTTP 402 Insufficient Balance https://private.invalid sk-test","codex_error_info":"other"}});
    assert!(super::codex(&mut out, "event", None, &raw));
    out.settle(&json!({}));
    assert_eq!(out.rows.len(), 1);
    let block = &out.rows[0]["blocks"][0];
    assert_eq!(block["kind"], "credits");
    assert!(!block.to_string().contains("private"));
    assert!(!super::codex(
        &mut out,
        "ok",
        None,
        &json!({"type":"task_complete","error":null})
    ));
}

#[test]
fn cc101_uses_native_error_flag_not_text() {
    let rec = crate::history::Record {
        identity: crate::history::Identity {
            id: "test".into(),
            account: "x".into(),
            locator: "demo".into(),
        },
        cwd: "/example".into(),
        fingerprint: 0,
        title: String::new(),
        title_pending: false,
        updated_ms: 0,
    };
    let mut event = json!({"type":"assistant","cwd":"/example","sessionId":"test","message":{"content":[{"type":"text","text":"401 Unauthorized secret"}]}});
    let mut regular = cc101::decode(format!("{event}\n").as_bytes(), &rec).unwrap();
    regular.settle(&json!({}));
    assert_eq!(regular.rows[0]["blocks"][0]["type"], "text");
    event["isApiErrorMessage"] = json!(true);
    let mut out = cc101::decode(format!("{event}\n").as_bytes(), &rec).unwrap();
    out.settle(&json!({}));
    assert_eq!(out.rows[0]["blocks"][0]["kind"], "auth");
    assert!(!out.rows[0].to_string().contains("secret"));
}
