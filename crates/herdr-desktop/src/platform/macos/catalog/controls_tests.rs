use super::*;
fn methods(names: &[&str]) -> Methods {
    Methods::parse(
        &json!({"type":"transcript_capabilities","version":1,"submit":true,"resume_background":true,"controls_version":1,"methods":names}),
    )
}
#[test]
fn reader_tasks_are_read_only_and_survive_live_picker_updates() {
    let mut p = Panel::default();
    let mut v = json!({"controls":{"can":{"tasks":true}},"tasks":[{"id":"a".repeat(64),"kind":"agent","state":"running","title":"check","sessionId":"private","raw":"private"}]});
    p.filter_reader(&mut v);
    assert_eq!(v["controls"]["can"], json!({"tasks":true}));
    assert_eq!(v["tasks"][0]["title"], "check");
    assert!(!v.to_string().contains("private"));
    p.apply(&json!({"controls":{"can":{}}}));
    assert_eq!(p.state["controls"]["can"]["tasks"], true);
    let mut clear = json!({"controls":{"can":{}},"tasks":[]});
    p.filter_reader(&mut clear);
    assert_ne!(clear["controls"]["can"]["tasks"], true);
}

#[test]
fn first_images_require_both_methods_and_do_not_unlock_existing_sessions() {
    let mut names = vec!["transcript.launch_options", "transcript.source_controls"];
    let raw = json!({"can":{}});
    for name in ["transcript.start", "transcript.submit_first"] {
        assert_ne!(methods(&names).project(&raw, true)["can"]["attach"], true);
        names.push(name);
    }
    let m = methods(&names);
    assert_eq!(m.project(&raw, true)["can"]["attach"], true);
    assert_ne!(
        m.project(&json!({"can":{"attach":false}}), true)["can"]["attach"],
        true
    );
    assert_ne!(m.project(&raw, false)["can"]["attach"], true);
    assert_ne!(
        methods(&names[1..]).project(&raw, true)["can"]["attach"],
        true
    );
}
#[test]
fn capabilities_are_an_intersection_and_operator_tokens_never_reach_webkit() {
    let mut v = json!({"controls":{"model":{"settable":true,"current":"a","options":[{"id":"a","label":"A"}]},"can":{"queue":true,"attach":true,"answer":true,"slash":true,"stop":true},"draft_token":"secret"},"draft_token":"secret","prompt":{"id":"a"},"queue":[{"id":"q","removable":true}]});
    let mut panel = Panel {
        target: json!({"session_id":"s"}),
        methods: methods(&["transcript.controls", "transcript.submit_v2"]),
        ..Default::default()
    };
    panel.filter_reader(&mut v);
    assert_eq!(v["controls"]["can"], json!({"queue":true,"attach":true}));
    assert_eq!(v["controls"]["model"]["settable"], false);
    assert!(v.get("queue").is_none());
    assert!(v.get("prompt").is_none());
    assert!(!v.to_string().contains("secret"));
    let mut no = Panel::default();
    no.filter_reader(&mut v);
    assert_eq!(v["controls"]["can"], json!({}));
    assert!(v.get("queue").is_none());
}
#[test]
fn no_risky_mode_without_explicit_confirmation_or_multiple_changes_on_active_session() {
    let controls = json!({"mode":{"settable":true,"options":[{"id":"danger","risky":true}]},"effort":{"settable":true,"options":[{"id":"high"}]}});
    for new in [true, false] {
        for confirm in [json!(null), json!(1), json!("true"), json!(false)] {
            assert_eq!(
                actions::selections(&json!({"mode":"danger","confirm":confirm}), &controls, new)
                    .unwrap_err()["code"],
                "needs_confirm"
            );
        }
        assert_eq!(
            actions::selections(&json!({"mode":"old","confirm":true}), &controls, new).unwrap_err()
                ["code"],
            "option_gone"
        );
        let p = json!({"mode":"danger","confirm":true,"effort":"high"});
        assert_eq!(actions::selections(&p, &controls, new).is_ok(), new);
    }
}
#[test]
fn measured_updates_replace_readouts_but_keep_picker_authority() {
    let mut panel = Panel {
        target: json!({"session_id":"s"}),
        methods: methods(&["transcript.controls", "transcript.submit_v2"]),
        ..Default::default()
    };
    let mut start = json!({"controls":{"can":{},"usage":{"used":7,"total":99,"secret":true},"quota":[{"id":"primary","label":"周","percent":31,"secret":true}]}});
    panel.filter_reader(&mut start);
    assert!(!start.to_string().contains("secret"));
    let live = json!({"controls":{"model":{"current":"model","options":[]},"can":{"queue":true}}});
    let update = panel.apply(&live);
    assert_eq!(update["controls"]["usage"]["used"], 7);
    assert_eq!(update["controls"]["quota"][0]["percent"], 31.0);
    let mut next = json!({"controls":{"can":{},"usage":{"used":8}}});
    panel.filter_reader(&mut next);
    assert_eq!(next["controls"]["model"]["current"], "model");
    assert_eq!(next["controls"]["can"]["queue"], true);
    assert!(next["controls"].get("quota").is_none());
    assert_eq!(panel.apply(&live), json!({}));
    let mut clear = json!({"controls":{"can":{}}});
    panel.filter_reader(&mut clear);
    assert!(clear["controls"].get("usage").is_none());
    assert_eq!(clear["controls"]["can"]["queue"], true);
}
fn queued() -> (Panel, Value) {
    let methods = methods(&[
        "transcript.controls",
        "transcript.submit_v2",
        "transcript.queue_remove",
        "transcript.queue_edit",
        "transcript.queue_move",
        "transcript.queue_resume",
        "transcript.answer",
    ]);
    let mut panel = Panel {
        methods,
        target: json!({"session_id":"s"}),
        ..Default::default()
    };
    panel.filter_reader(
        &mut json!({"controls":{"can":{},"usage":{"used":21}},"prompt":{"id":"awaiting"}}),
    );
    let v = json!({"controls":{"can":{"queue":true,"answer":true}},"prompt_id":"awaiting","prompt":{"id":"awaiting","kind":"approve","title":"test","options":[{"id":"once","label":"allow","role":"allow"}]},"queue":[
        {"id":"a","client_id":"c1","text":"remote first","delivery":"queue","removable":true,"paused_reason":"handoff","private":"hidden"},
        {"id":"b","client_id":"c2","text":"remote second","delivery":"queue","removable":true,"paused_reason":"handoff"}
    ]});
    (panel, v)
}
#[test]
fn live_choice_overrides_stale_reader_until_verified_release() {
    let (mut panel, mut live) = queued();
    let session = json!({"id":"s","live":true,"state":"idle","title":"one"});
    panel.filter_reader(&mut json!({"session":session}));
    live["state"] = "blocked".into();
    assert_eq!(panel.apply(&live)["session"]["state"], "waiting");
    assert!(panel.apply(&live).get("session").is_none());
    let mut update = json!({"session":session});
    update["session"]["title"] = "two".into();
    panel.filter_reader(&mut update);
    assert_eq!(update["session"]["state"], "waiting");
    live["state"] = "working".into();
    live["controls"]["model"] = json!({"current":"selected","options":[]});
    let patch = panel.apply(&live);
    assert_eq!(patch["session"]["state"], "running");
    assert_eq!(patch["session"]["title"], "two");
    assert_eq!(patch["controls"]["model"]["current"], "selected");
    let (mut reopened, mut fresh) = queued();
    reopened.filter_reader(&mut update);
    fresh["state"] = "idle".into();
    assert_eq!(reopened.apply(&fresh)["session"]["state"], "idle");
}

#[test]
fn accepted_fifo_receipt_refreshes_only_the_original_panel_on_next_tick() {
    use std::{
        io::{BufRead, BufReader, Write},
        os::unix::net::UnixListener,
    };
    let tmp = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(tmp.path().join("test.sock")).unwrap();
    let mut c = Catalog::new(
        Roots::default(),
        Some(Launch::fixture(tmp.path().join("fixture"))),
    );
    let (mut panel, mut response) = queued();
    let target = json!({"workspace_id":"w","pane_id":"p","terminal_id":"t","session_id":"s"});
    panel.target = target.clone();
    let signal = panel.queue_refresh.clone();
    c.live.bindings.insert("s".into(), target.clone());
    c.view = Some(View {
        id: "s".into(),
        session: json!({"source":"pi"}),
        binding: "private".into(),
        public_binding: "ticket".into(),
        seq: 4,
        panel,
    });
    c.page = 1;
    c.refresh_at = Instant::now() + Duration::from_secs(30);
    let regular = c.refresh_at;
    let receipt = Ok(json!({"status":"queued","delivery":"queue"}));
    let old = controls::QueueRefresh::default();
    old.received(&receipt);
    for result in [
        Err(error("busy")),
        Ok(json!({"status":"queued","delivery":"steer"})),
        Ok(json!({"status":"uncertain","delivery":"queue"})),
        Ok(json!({"status":"written","delivery":"now"})),
    ] {
        signal.received(&result);
        assert!(!signal.take());
    }
    response["type"] = "transcript_controls".into();
    let task = std::thread::spawn(move || {
        let (mut peer, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(&peer).read_line(&mut line).unwrap();
        let req: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(req["method"], "transcript.controls");
        assert_eq!(req["params"], target);
        writeln!(peer, "{}", json!({"id":"desktop","result":response})).unwrap();
    });
    signal.received(&receipt);
    signal.received(&receipt);
    assert!(c.wait() <= Duration::from_millis(50));
    c.tick(true, false, true);
    assert_eq!(c.events.len(), 1);
    task.join().unwrap();
    let patch = &c.events[0]["data"];
    assert_eq!(patch["binding"], "ticket");
    assert_eq!(patch["seq"], 5);
    for flag in ["removable", "editable", "movable"] {
        assert_eq!(patch["queue"][0][flag], true);
    }
    assert_eq!(c.refresh_at, regular);
    assert!(!signal.take());
    assert!(old.take());
}
#[test]
fn queue_keeps_expired_command_reason_but_hides_unknown_details() {
    let (mut panel, mut v) = queued();
    v["queue"][0]["paused_reason"] = "option_gone".into();
    v["queue"][1]["paused_reason"] = "internal-only".into();
    let patch = panel.apply(&v);
    assert_eq!(patch["queue"][0]["pausedReason"], "option_gone");
    assert_eq!(patch["queue"][1]["pausedReason"], "unavailable");
}
#[test]
fn queue_comes_from_the_server_even_on_a_fresh_window_without_retaining_text() {
    let (mut panel, mut v) = queued();
    let update = panel.apply(&v);
    let q = &update["queue"];
    assert_eq!(q[0]["text"], "remote first");
    assert_eq!(q[0]["pausedReason"], "handoff");
    assert_eq!(q[0]["resumable"], true);
    assert_eq!(q[1]["resumable"], false);
    assert!(q[0].get("private").is_none());
    assert!(q[0].get("revision").is_none());
    assert!(!panel.state.to_string().contains("remote"));
    assert_eq!(panel.state["prompt"]["id"], "awaiting");
    assert_eq!(update["controls"]["usage"]["used"], 21);
    assert_eq!(panel.apply(&v), json!({}));
    let mut measurement =
        json!({"controls":{"can":{},"quota":[{"id":"weekly","label":"week","percent":15}]}});
    panel.filter_reader(&mut measurement);
    assert_eq!(measurement["controls"]["can"]["queue"], true);
    assert_eq!(panel.apply(&v), json!({}));
    v["queue"][0]["text"] = "edited elsewhere".into();
    assert_eq!(panel.apply(&v)["queue"][0]["text"], "edited elsewhere");
    v["queue"] = json!([]);
    assert_eq!(panel.apply(&v)["queue"], json!([]));
}
#[test]
fn queue_actions_require_current_snapshot_method_and_eligible_row() {
    let (mut panel, mut v) = queued();
    panel.apply(&v);
    let run = |action: &str, p: Value, current: &Value| {
        queue::arguments(action, &p, &panel.state["queue"], current, &panel.methods)
    };
    for (action, extra, expected) in [
        (
            "queue.remove",
            json!({"queueId":"a"}),
            json!({"queue_id":"a"}),
        ),
        (
            "queue.edit",
            json!({"queueId":"a","text":"updated"}),
            json!({"queue_id":"a","text":"updated"}),
        ),
        (
            "queue.move",
            json!({"queueId":"b","index":0}),
            json!({"queue_id":"b","index":0}),
        ),
        (
            "queue.resume",
            json!({"queueId":"a"}),
            json!({"queue_id":"a"}),
        ),
    ] {
        assert!(Actions::handles(action));
        assert_eq!(run(action, extra, &v).unwrap(), expected);
    }
    for (action, p) in [
        ("queue.resume", json!({"queueId":"b"})),
        ("queue.remove", json!({"queueId":"missing"})),
        ("queue.move", json!({"queueId":"a","index":2})),
        ("queue.move", json!({"queueId":"a","index":-1})),
        ("queue.edit", json!({"queueId":"a","text":" /model"})),
    ] {
        assert!(run(action, p, &v).is_err())
    }
    v["queue"][0]["text"] = "another window".into();
    assert!(run("queue.remove", json!({"queueId":"a"}), &v).is_err());
    v["queue"][0]["removable"] = false.into();
    let limited = methods(&[
        "transcript.controls",
        "transcript.submit_v2",
        "transcript.queue_move",
    ]);
    let (rows, state) = queue::project(&v, &limited).unwrap();
    assert_eq!(rows[1]["editable"], false);
    assert_eq!(rows[0]["movable"], false);
    assert!(queue::arguments(
        "queue.move",
        &json!({"queueId":"b","index":0}),
        &state,
        &v,
        &limited
    )
    .is_err());
    assert!(submission::Intent::parse(
        &json!({"delivery":"queue","text":"a"}),
        vec![json!({"mime":"image/png","size":10})]
    )
    .is_err());
}
#[test]
fn queue_target_checks_do_not_depend_on_other_entries() {
    let (mut panel, original) = queued();
    panel.apply(&original);
    let run = |action, now: &Value| {
        queue::arguments(
            action,
            &json!({"queueId":"b","text":"replacement","index":0}),
            &panel.state["queue"],
            now,
            &panel.methods,
        )
    };
    let mut added = original.clone();
    added["queue"].as_array_mut().unwrap().push(
        json!({"id":"c","client_id":"c3","text":"third","delivery":"queue","removable":true}),
    );
    let mut changed = original.clone();
    changed["queue"][0]["text"] = "edited elsewhere".into();
    changed["queue"][0]["removable"] = false.into();
    let mut removed = original.clone();
    removed["queue"].as_array_mut().unwrap().remove(0);
    // b is now first and resumable. Neither position nor adjacent actions
    // are part of the identity of a withdrawal or edit.
    for current in [added, changed, removed] {
        assert_eq!(
            run("queue.remove", &current).unwrap(),
            json!({"queue_id":"b"})
        );
        assert_eq!(
            run("queue.edit", &current).unwrap(),
            json!({"queue_id":"b","text":"replacement"})
        );
        assert_eq!(run("queue.move", &current).unwrap_err()["code"], "conflict");
        assert_eq!(
            queue::arguments(
                "queue.resume",
                &json!({"queueId":"a"}),
                &panel.state["queue"],
                &current,
                &panel.methods
            )
            .unwrap_err()["code"],
            "conflict"
        );
    }
}

#[test]
fn queue_target_must_still_match_the_waiting_message() {
    let (mut panel, original) = queued();
    panel.apply(&original);
    for action in ["queue.remove", "queue.edit"] {
        let p = json!({"queueId":"b","text":"replacement"});
        let check = |now: &Value, code: &str| {
            assert_eq!(
                queue::arguments(action, &p, &panel.state["queue"], now, &panel.methods)
                    .unwrap_err()["code"],
                code
            )
        };
        let mut gone = original.clone();
        gone["queue"].as_array_mut().unwrap().pop();
        check(&gone, "queue_gone");
        let mut busy = original.clone();
        busy["queue"][1]["removable"] = false.into();
        check(&busy, "queue_gone");
        for key in ["client_id", "text"] {
            let mut replaced = original.clone();
            replaced["queue"][1][key] = "changed".into();
            check(&replaced, "conflict");
        }
        // A newer patch may already be in the host panel when the former
        // editor submits, so comparing panel and server alone is insufficient.
        let mut stale = p.clone();
        stale["expectedText"] = "previous version".into();
        assert_eq!(
            queue::arguments(
                action,
                &stale,
                &panel.state["queue"],
                &original,
                &panel.methods
            )
            .unwrap_err()["code"],
            "conflict"
        );
        let mut unseen = original.clone();
        unseen["queue"].as_array_mut().unwrap().pop();
        let (_, shown) = queue::project(&unseen, &panel.methods).unwrap();
        assert!(queue::arguments(action, &p, &shown, &original, &panel.methods).is_err());
        let mut duplicate = original.clone();
        duplicate["queue"][0]["id"] = "b".into();
        assert!(queue::arguments(
            action,
            &p,
            &panel.state["queue"],
            &duplicate,
            &panel.methods
        )
        .is_err());
    }
}

#[test]
fn queue_actions_reject_a_rebound_session_before_contacting_the_server() {
    let (mut panel, raw) = queued();
    panel.apply(&raw);
    let target = json!({"workspace_id":"w","pane_id":"p","terminal_id":"t","session_id":"s"});
    panel.target = target.clone();
    let mut c = Catalog::new(Roots::default(), None);
    c.live.bindings.insert("s".into(), target);
    c.view = Some(View {
        id: "s".into(),
        session: json!({}),
        binding: "private".into(),
        public_binding: "ticket".into(),
        seq: 1,
        panel,
    });
    let actions = Actions::default();
    for method in ["queue.remove", "queue.edit"] {
        for (session, binding, terminal) in [
            ("s", "old", "t"),
            ("other", "ticket", "t"),
            ("s", "ticket", "swapped"),
        ] {
            c.live.bindings.get_mut("s").unwrap()["terminal_id"] = terminal.into();
            let job = Job {
                page: 1,
                id: 2,
                method: method.into(),
                params: json!({"sessionId":session,"binding":binding,"queueId":"b","text":"new"}),
            };
            let (out, _) = std::sync::mpsc::sync_channel(1);
            let err = actions
                .start(&c, job, Default::default(), out, Default::default())
                .unwrap_err();
            assert_eq!(err["code"], "binding_stale");
        }
    }
}

#[test]
fn cc101_model_is_a_read_only_fallback_and_never_overrides_a_live_choice() {
    let (mut p, mut live) = queued();
    live["controls"]["model"] = json!({"options":[{"id":"opus","label":"opus"},{"id":"sonnet","label":"Sonnet 4.6"}],"settable":false});
    let from_reader = |name: Value| json!({"cc101_model":name,"controls":{"can":{"tasks":true},"usage":{"used":255000}}});
    let mut data = from_reader("claude-opus-5-6".into());
    p.filter_reader(&mut data);
    assert!(data.get("cc101_model").is_none());
    let patch = p.apply(&live);
    let model = &patch["controls"]["model"];
    assert_eq!(model["current"], "claude-opus-5-6");
    assert_eq!(model["currentLabel"], "Opus 5.6");
    assert_eq!(model["options"][0]["label"], "opus");
    assert_eq!(model["settable"], false);
    assert_eq!(patch["controls"]["usage"]["used"], 255000);
    assert_eq!(patch["controls"]["can"]["tasks"], true);
    let mut invalid = from_reader("claude-unknown-5-6".into());
    p.filter_reader(&mut invalid);
    assert!(invalid["controls"]["model"]["current"].is_null());
    assert_eq!(invalid["controls"]["model"]["options"][0]["label"], "opus");
    let mut again = from_reader("claude-opus-5-6".into());
    p.filter_reader(&mut again);
    assert_eq!(again["controls"]["model"]["current"], "claude-opus-5-6");
    live["controls"]["model"]["current"] = "sonnet".into();
    assert_eq!(p.apply(&live)["controls"]["model"]["current"], "sonnet");
    let mut old = from_reader("claude-opus-5-6".into());
    p.filter_reader(&mut old);
    assert_eq!(old["controls"]["model"]["current"], "sonnet");
    assert_eq!(p.state["prompt"]["id"], "awaiting");
    assert!(p.apply(&live).get("queue").is_none());
}

#[test]
fn recorded_model_uses_exact_id_then_unique_version_without_relabeling() {
    let options = json!([
        {"id":"opus","label":"Opus 5.6"},
        {"id":"claude-opus-5-5","label":"Opus 5.5"},
        {"id":"claude-haiku-4-5-20251001","label":"Haiku 4.5"},
        {"id":"duplicate","label":"Opus 5.5"}
    ]);
    for (observed, expected) in [
        ("claude-opus-5-5", "claude-opus-5-5"),
        ("claude-opus-5-6", "opus"),
        ("claude-opus-5", "claude-opus-5"),
        ("claude-haiku-4-5", "claude-haiku-4-5-20251001"),
        ("claude-opus-5-5-20250101", "claude-opus-5-5-20250101"),
    ] {
        let mut controls = json!({"model":{"options":options}});
        assert!(readouts::recorded_model(&mut controls, &json!(observed)).is_some());
        assert_eq!(controls["model"]["current"], expected);
        assert_eq!(controls["model"]["options"], options);
    }
    let mut c = json!({"model":{"options":options,"currentLabel":"Live label"}});
    assert!(readouts::recorded_model(&mut c, &json!("claude-opus-5-5")).is_none());
}

#[test]
fn context_window_refines_usage_without_leaking_across_model_changes() {
    let mut panel = Panel {
        target: json!({"session_id":"s"}),
        methods: methods(&["transcript.controls"]),
        ..Default::default()
    };
    let mut data = json!({"controls":{"can":{},"usage":{"used":1234}}});
    panel.filter_reader(&mut data);
    for (window, expected) in [
        (json!({"total":429999}), json!({"used":1234,"total":429999})),
        (
            json!({"total":430000,"approximate":true}),
            json!({"used":1234,"total":430000,"approximate":true}),
        ),
        (Value::Null, json!({"used":1234})),
    ] {
        let patch = panel.apply(&json!({"controls":{"can":{},"contextWindow":window}}));
        assert_eq!(patch["controls"]["usage"], expected);
        assert!(patch["controls"].get("contextWindow").is_none());
        panel.filter_reader(&mut data);
        assert_eq!(data["controls"]["usage"], expected);
        data = json!({"controls":{"can":{},"usage":{"used":1234}}});
    }
    panel.filter_reader(&mut json!({"controls":{"can":{}}}));
    let patch = panel.apply(&json!({"controls":{"can":{},"contextWindow":{"total":430000}}}));
    assert!(patch["controls"].get("usage").is_none());
}
#[test]
fn stale_prompt_or_unlisted_option_does_not_become_an_answer() {
    let prompt = json!({"id":"p","title":"test","kind":"approve","options":[{"id":"yes","label":"yes","role":"allow"},{"id":"no","label":"no","role":"deny"}]});
    let current = json!({"prompt_id":"p","prompt":prompt});
    let p = json!({"promptId":"p","optionIds":["yes"]});
    assert_eq!(
        prompt::answer(&p, &prompt, &current).unwrap(),
        json!({"prompt_id":"p","option_ids":["yes"]})
    );
    assert_eq!(
        prompt::answer(&p, &prompt, &json!({"prompt_id":"q"})).unwrap_err()["code"],
        "prompt_changed"
    );
    for choices in [json!([]), json!(["yes", "no"]), json!(["x"])] {
        assert!(prompt::answer(
            &json!({"promptId":"p","optionIds":choices}),
            &prompt,
            &current
        )
        .is_err());
    }
    assert!(prompt::answer(&json!({"promptId":"p","text":"bad"}), &prompt, &current).is_err());
}
#[test]
fn reader_sequence_is_independent_of_host_patch_sequence() {
    let mut c = Catalog::new(Roots::default(), None);
    c.view = Some(View {
        id: "s".into(),
        session: json!({}),
        binding: "v".into(),
        public_binding: "public".into(),
        seq: 4,
        panel: Panel {
            extra: 2,
            ..Default::default()
        },
    });
    let patch = |seq: u64| json!({"event":"session.patch","data":{"seq":seq,"binding":"v","sessionId":"s","ops":[]}});
    c.process(patch(5));
    assert_eq!(c.events[0]["data"]["seq"], 7);
    c.process(patch(7));
    assert_eq!(c.events[1]["event"], "session.reset");
}
