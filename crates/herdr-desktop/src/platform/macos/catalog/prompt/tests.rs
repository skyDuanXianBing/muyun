use super::*;

fn snapshot() -> Value {
    json!({"prompt_id":"p","controls":{"can":{"answer":true}},
        "prompt":{"id":"p","kind":"approve","title":"run?","cancellable":true,
        "body":{"type":"command","text":"one\ntwo","private":"hidden"},
        "options":[{"id":"once","label":"once","role":"allow"},
            {"id":"remember","label":"always","role":"allow","risky":true},
            {"id":"no","label":"no","role":"deny"}]}})
}

#[test]
fn only_latest_open_in_writable_window_can_authorize_a_live_answer() {
    let a = AnswerAccess::default();
    let worker = a.clone();
    let b = AnswerAccess::default();
    let mut reply = json!({"session":{"id":"s"},"binding":"ticket","canSubmit":true});
    let p = json!({"sessionId":"s","binding":"ticket","canSubmit":true});
    a.begin("s", 1);
    a.begin("s", 2);
    a.opened(1, &reply, false);
    assert_eq!(worker.check(&p).unwrap_err()["code"], "read_only");
    a.opened(2, &reply, false);
    worker.check(&p).unwrap();
    b.begin("s", 2);
    b.opened(2, &reply, true);
    assert_eq!(b.check(&p).unwrap_err()["code"], "read_only");
    assert_eq!(
        worker
            .check(&json!({"sessionId":"s","binding":"old"}))
            .unwrap_err()["code"],
        "binding_stale"
    );
    a.revoke(Some("other"));
    worker.check(&p).unwrap();
    a.revoke(None);
    a.opened(2, &reply, false);
    assert!(worker.check(&p).is_err());
    reply["canSubmit"] = false.into();
    a.begin("s", 3);
    a.opened(3, &reply, false);
    assert_eq!(worker.check(&p).unwrap_err()["code"], "read_only");
}

#[test]
fn risky_and_incomplete_approval_never_default_to_allow() {
    let mut now = snapshot();
    let mut p = json!({"promptId":"p","optionIds":["remember"]});
    let shown = display(&now).unwrap();
    assert!(!shown.to_string().contains("hidden"));
    assert_eq!(
        answer(&p, &shown, &now).unwrap_err()["code"],
        "needs_confirm"
    );
    p["confirm"] = true.into();
    assert_eq!(answer(&p, &shown, &now).unwrap()["confirm"], true);
    now["prompt"]["body"]["truncated"] = true.into();
    assert_eq!(
        answer(&p, &shown, &now).unwrap_err()["code"],
        "prompt_changed"
    );
    let shown = display(&now).unwrap();
    for id in ["remember", "once"] {
        p["optionIds"] = json!([id]);
        assert_eq!(
            answer(&p, &shown, &now).unwrap_err()["code"],
            "needs_full_body"
        );
    }
    assert!(answer(&json!({"promptId":"p","optionIds":["no"]}), &shown, &now).is_ok());
    assert!(answer(&json!({"promptId":"p","cancel":true}), &shown, &now).is_ok());
    p["cancel"] = true.into();
    assert!(answer(&p, &shown, &now).is_err());
    now["prompt"]["options"][1]["id"] = "once".into();
    assert!(display(&now).is_none());
}

#[test]
fn text_stays_with_its_option_and_reader_cannot_restore_a_live_card() {
    let mut now = snapshot();
    now["prompt"]["input"] = json!({"optionId":"no"});
    let shown = display(&now).unwrap();
    for id in ["once", "no"] {
        let p = json!({"promptId":"p","optionIds":[id],"text":"example"});
        assert_eq!(answer(&p, &shown, &now).is_ok(), id == "no");
    }
    let mut panel = Panel {
        target: json!({}),
        methods: Methods::parse(
            &json!({"type":"transcript_capabilities","version":1,"submit":true,"resume_background":true,"controls_version":1,"methods":["transcript.controls","transcript.answer","transcript.submit_v2"]}),
        ),
        ..Default::default()
    };
    assert_eq!(panel.apply(&now)["prompt"], shown);
    let mut reader = now.clone();
    panel.filter_reader(&mut reader);
    assert!(reader.get("prompt").is_none());
    assert_eq!(panel.state["prompt"], shown);
    now["prompt_id"] = Value::Null;
    let patch = panel.apply(&now);
    assert_eq!(patch.get("prompt"), Some(&Value::Null));
    assert_ne!(panel.state["controls"]["can"]["answer"], true);
}
