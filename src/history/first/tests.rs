use super::*;
use serde_json::json;

#[test]
fn first_capability_is_one_shot_exact_bound_and_never_reissued_on_retry() {
    let mut registry = Starts::default();
    let start:TranscriptStartParams=serde_json::from_value(json!({"workspace_id":"w","source":"pi","client_id":"click","shell":"/bin/zsh","cwd":"/tmp"})).unwrap();
    let token = registry.reserve("click").unwrap();
    assert_eq!(registry.reserve("click"), Err("duplicate_request"));
    let lease = || {
        Lease::new(
            &start,
            "pane".into(),
            "tab".into(),
            "terminal".into(),
            17,
            0,
        )
    };
    registry.grant(token.clone(), lease());
    let p:FirstSubmitParams=serde_json::from_value(json!({"workspace_id":"w","source":"pi","client_id":"click","start_token":token,"pane_id":"pane","terminal_id":"terminal","text":"synthetic","expires_at_ms":123,"attachments":[{"name":"test","mime":"image/png","size":10,"path":"/tmp/test"}]})).unwrap();
    assert!(!format!("{p:?}").contains(&token));
    let mut wrong = p.clone();
    wrong.terminal_id = "replaced".into();
    assert_eq!(registry.consume(&wrong).err(), Some(STALE));
    let mut expired = lease();
    expired.until = Instant::now();
    registry.grant("expired".into(), expired);
    let mut old = p.clone();
    old.start_token = "expired".into();
    assert_eq!(registry.consume(&old).err(), Some("timeout"));
    assert!(registry.consume(&p).is_ok());
    assert_eq!(registry.consume(&p).err(), Some(STALE));
    assert_eq!(registry.reserve("click"), Err("duplicate_request"));
}

#[test]
fn codex_readiness_is_scoped_to_an_unconsumed_lease() {
    let mut registry = Starts::default();
    let start:TranscriptStartParams=serde_json::from_value(json!({"workspace_id":"w","source":"codex","client_id":"a","shell":"/bin/zsh","cwd":"/tmp"})).unwrap();
    let token = registry.reserve("a").unwrap();
    registry.grant(
        token.clone(),
        Lease::new(&start, "pane".into(), "tab".into(), "t".into(), 1, 9),
    );
    assert_eq!(registry.codex_revision("other"), None);
    assert_eq!(registry.codex_revision("t"), Some(9));
    let p:FirstSubmitParams=serde_json::from_value(json!({"workspace_id":"w","source":"codex","client_id":"a","start_token":token,"pane_id":"pane","terminal_id":"t","text":"synthetic","expires_at_ms":123,"attachments":[{"name":"test","mime":"image/png","size":10,"path":"/tmp/test"}]})).unwrap();
    assert!(registry.consume(&p).is_ok());
    assert_eq!(registry.codex_revision("t"), None);
}
#[test]
fn no_command_resume_trust_or_unchecked_launch_flags() {
    for bad in [
        ["-c", "projects={}"],
        ["-m", "--help"],
        ["-m", "model;echo"],
        ["-s", "danger-full-access"],
        ["resume", "x"],
        ["-a", "never"],
    ] {
        assert!(!allowed("codex", &bad.map(String::from)))
    }
    assert!(!allowed("cc101", &["--shell".into()]));
    assert!(allowed(
        "pi",
        &["--model", "group/model", "--thinking", "high"].map(String::from)
    ));
    assert!(allowed(
        "codex",
        &["-s", "read-only", "-a", "on-request"].map(String::from)
    ));
}
