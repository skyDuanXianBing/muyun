use super::*;
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::{fs::PermissionsExt, net::UnixListener},
    thread,
};

#[test]
fn cancellation_is_local_to_the_window_and_click_and_cannot_be_rearmed_by_a_late_reply() {
    let gate = FirstGate::default();
    assert!(gate.arm(1, "a"));
    assert!(!gate.arm(2, "b"));
    gate.cancel("b");
    assert!(gate.active(1));
    gate.cancel("a");
    assert!(!gate.take(1));
    assert!(gate.arm(2, "b"));
    assert!(!gate.take(1));
    assert!(gate.take(2));
    assert!(!gate.take(2));
    assert!(gate.arm(3, "c"));
    gate.reset();
    assert!(!gate.active(3));
}

#[derive(Clone, Copy, PartialEq)]
enum Case {
    Written,
    Uncertain,
    Residue,
    ResidueRebound,
    Cancel,
    Expired,
    Switched,
    Rebound,
    Timeout,
}

fn exercise(source: &'static str, case: Case) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().canonicalize().unwrap();
    let (resolver, ids) = Resolver::image_fixture(&dir);
    let socket = UnixListener::bind(dir.join("test.sock")).unwrap();
    let exe = dir.join("fixture");
    // This synthetic private reader returns just a terminal binding. The
    // binding can prove readiness, but is never a submit target.
    let list = json!({
        "agents":[{"id":"tmp-test","live":true,"provisional":true,"projectId":"w","source":source,"state":"idle"}],
        "terminal_bindings":[{"session_id":"tmp-test","workspace_id":"w","pane_id":"p","terminal_id":"t"}]
    });
    fs::write(
        &exe,
        format!(
            r#"#!/bin/sh
read -r line || exit 1
echo '{{"id":"1","ok":true,"result":{{"version":1}}}}'
read -r line || exit 1
echo '{{"id":"2","ok":true,"result":{list}}}'
if read -r line; then
echo '{{"id":"3","ok":true,"result":{refreshed}}}'
fi
"#,
            refreshed=if matches!(case, Case::Rebound | Case::ResidueRebound) {
                json!({"agents":[{"id":"tmp-foreign","projectId":"w","live":true,"source":source,"provisional":true}],"terminal_bindings":[{"session_id":"tmp-foreign","workspace_id":"w","pane_id":"p","terminal_id":"other"}]})
            }else{list.clone()}
        ),
    )
    .unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
    let mut catalog = Catalog::new(Roots::default(), Some(Launch::fixture(exe)));
    catalog.sources = vec![json!({"id":source})];
    catalog.tree = json!({"projects":[{"id":"w","name":"fixture","path":dir}]});
    let gate = FirstGate::default();
    let mut starts = Starts::new(resolver.clone(), gate.clone());
    let job = Job {
        page: 1,
        id: 2,
        method: "session.create".into(),
        params: json!({"source":source,"projectId":"w","clientId":"click","text":"private first","attachments":ids}),
    };
    assert!(gate.arm(2, "click"));
    let server = thread::spawn(move || {
        let mut expected = vec![
            "transcript.capabilities",
            "transcript.source_controls",
            "transcript.start",
        ];
        if !matches!(case, Case::Cancel | Case::Timeout) {
            expected.push("pane.get");
            if case != Case::Switched {
                expected.push("pane.get")
            }
        }
        if matches!(
            case,
            Case::Written | Case::Uncertain | Case::Rebound | Case::Residue | Case::ResidueRebound
        ) {
            expected.push("transcript.submit_first")
        }
        if !matches!(case, Case::Written | Case::Cancel) {
            expected.push("pane.get")
        }
        let mut idle = false;
        for method in expected {
            let (mut client, _) = socket.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&client).read_line(&mut line).unwrap();
            let req: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(req["method"], method);
            let p = &req["params"];
            let r = match method {
                "transcript.capabilities" => {
                    json!({"type":"transcript_capabilities","version":1,"submit":true,"resume_background":true,"controls_version":1,"methods":["transcript.start","transcript.submit_first","transcript.source_controls","transcript.launch_options"]})
                }
                "transcript.source_controls" => {
                    json!({"type":"transcript_source_controls","controls":{"can":{}}})
                }
                "transcript.start" => {
                    assert_eq!(p.as_object().unwrap().len(), 6);
                    assert_eq!(p["client_id"], "click");
                    assert_eq!(p["source"], source);
                    assert_eq!(p["args"], json!([]));
                    assert_eq!(p["cwd"], json!(dir));
                    assert!(!line.contains("private first") && !line.contains("attachments"));
                    json!({"type":"transcript_started","pane_id":"p","terminal_id":"t","workspace_id":"w","tab_id":"tab","start_token":"only-in-host"})
                }
                "pane.get" => {
                    let status = if idle { "idle" } else { "working" };
                    idle = true;
                    json!({"pane":{"pane_id":"p","terminal_id":if case==Case::Switched {"other"} else {"t"},"workspace_id":"w","tab_id":"tab","agent":if source.starts_with("cc") {"claude"} else {source},"agent_status":status}})
                }
                _ => {
                    assert_eq!(p["client_id"], "click");
                    assert_eq!(p["start_token"], "only-in-host");
                    assert_eq!(p["source"], source);
                    assert_eq!(p["pane_id"], "p");
                    assert_eq!(p["terminal_id"], "t");
                    assert_eq!(p["workspace_id"], "w");
                    assert_eq!(p["text"], "private first");
                    assert_eq!(p["attachments"][0]["mime"], "image/png");
                    assert!(p.get("session_id").is_none() && !line.contains("tmp-test"));
                    let now = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap()
                        .as_millis() as u64;
                    let budget = if source == "codex" { 14000 } else { 10000 };
                    assert!((now + budget - 2000..=now + budget)
                        .contains(&p["expires_at_ms"].as_u64().unwrap()));
                    if matches!(case, Case::Residue | Case::ResidueRebound) {
                        writeln!(client,"{}",json!({"id":"desktop","error":{"code":"attachment_failed","residue":true,"reason":"first_draft_verified"}})).unwrap();
                        continue;
                    }
                    if matches!(case, Case::Uncertain | Case::Rebound) {
                        continue;
                    }
                    json!({"type":"transcript_submitted","status":"written","delivery":"now"})
                }
            };
            writeln!(client, "{}", json!({"id":"desktop","result":r})).unwrap();
        }
        socket
    });
    starts.begin(&catalog, &job).unwrap();
    let pending = starts.pending.as_mut().unwrap();
    assert_eq!(
        pending.until.duration_since(pending.next),
        Duration::from_secs(120)
    );
    match case {
        Case::Cancel => gate.cancel("click"),
        Case::Expired => {
            let file = resolver.resolve(&ids).unwrap();
            fs::remove_file(file[0]["path"].as_str().unwrap()).unwrap()
        }
        Case::Timeout => pending.until = Instant::now(),
        _ => (),
    }
    let limit = Instant::now() + Duration::from_secs(5);
    let result = loop {
        assert!(Instant::now() < limit, "missing reply");
        if let Some(Delivery::Reply(1, 2, r)) = starts.poll(&mut catalog, 1) {
            break r;
        }
        thread::sleep(Duration::from_millis(10));
    };
    if let Err(e) = &result {
        if matches!(case, Case::Uncertain | Case::Rebound) {
            assert_eq!(e["reason"], "unavailable")
        }
        if matches!(
            case,
            Case::Expired | Case::Uncertain | Case::Timeout | Case::Residue
        ) {
            assert_eq!(e["terminalSessionId"], "tmp-test");
        } else {
            assert!(e.get("terminalSessionId").is_none());
        }
        assert!(e.as_object().unwrap().keys().all(|k| matches!(
            k.as_str(),
            "code" | "message" | "terminalSessionId" | "reason" | "residue"
        )));
    }
    match case {
        Case::Written => {
            let r = result.unwrap();
            assert_eq!(r["session"]["id"], "tmp-test");
            assert!(!r.to_string().contains("only-in-host"))
        }
        Case::Residue | Case::ResidueRebound => {
            let issue = result.unwrap_err();
            assert_eq!(issue["code"], "attachment_failed");
            assert_eq!(issue["residue"], true);
            assert_eq!(
                issue["reason"] == "first_draft_verified",
                case == Case::Residue
            );
        }
        Case::Expired => assert_eq!(result.unwrap_err()["code"], "attachment_expired"),
        Case::Cancel => assert_eq!(result.unwrap_err()["code"], "start_cancelled"),
        _ => assert_eq!(result.unwrap_err()["code"], "start_unknown"),
    }
    assert!(starts.poll(&mut catalog, 1).is_none());
    assert!(starts.begin(&catalog, &job).is_err());
    let socket = server.join().unwrap();
    socket.set_nonblocking(true).unwrap();
    assert_eq!(
        socket.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}
#[test]
fn only_the_same_live_terminal_can_receive_a_verified_first_draft() {
    exercise("codex", Case::Residue);
    exercise("codex", Case::ResidueRebound);
}
#[test]
fn only_one_empty_launch_then_one_image_write_per_source() {
    for source in ["codex", "pi", "cc101", "cc60", "cc70"] {
        exercise(source, Case::Written)
    }
}
#[test]
fn never_repeat_first_send_after_navigation_expiry_switch_or_receipt_loss() {
    for case in [
        Case::Cancel,
        Case::Expired,
        Case::Switched,
        Case::Rebound,
        Case::Timeout,
        Case::Uncertain,
    ] {
        exercise("pi", case)
    }
}
