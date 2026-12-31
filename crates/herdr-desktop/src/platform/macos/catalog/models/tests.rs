use super::*;
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixListener,
};

fn advertised() -> Value {
    json!({"type":"transcript_capabilities","version":1,"submit":true,"resume_background":true,"controls_version":1,"methods":["transcript.controls","transcript.control","transcript.source_controls","transcript.launch_options","transcript.refresh_source_controls","transcript.refresh_controls"]})
}
fn model(label: &str) -> Value {
    json!({"model":{"current":"id","currentLabel":label,"default":"id","settable":true,
        "options":[{"id":"id","label":label,"efforts":["low"],"defaultEffort":"low","private":"hidden"}]}})
}
#[test]
fn picker_state_keeps_known_labels_but_never_invents_defaults() {
    let methods = Methods::parse(&advertised());
    let mut input = model("Version 1");
    let source = methods.project(&input, true);
    assert_eq!(source["model"]["default"], "id");
    assert_eq!(source["model"]["options"][0]["defaultEffort"], "low");
    assert!(!source.to_string().contains("hidden"));
    input["model"]["default"] = "invalid".into();
    input["model"]["options"][0]["defaultEffort"] = "other".into();
    let changed = methods.project(&input, true);
    assert!(changed["model"].get("default").is_none());
    assert!(changed["model"]["options"][0]
        .get("defaultEffort")
        .is_none());
    for state in ["loading", "error"] {
        input["model"]["state"] = state.into();
        let p = methods.project(&input, false);
        assert_eq!(p["model"]["state"], state);
        assert_eq!(p["model"]["currentLabel"], "Version 1");
        assert_eq!(p["model"]["settable"], false);
        assert_eq!(p["model"]["options"], json!([]));
    }
}

#[test]
fn cached_source_returns_before_one_refresh_and_events_use_the_original_project() {
    let tmp = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(tmp.path().join("test.sock")).unwrap();
    let mut catalog = Catalog::new(
        Roots::default(),
        Some(Launch::fixture(tmp.path().join("fixture"))),
    );
    catalog.page = 1;
    catalog.sources = vec![json!({"id":"pi"})];
    catalog.tree = json!({"projects":[{"id":"project"}]});
    let (go, release) = mpsc::channel();
    let server = std::thread::spawn(move || {
        for method in [
            "transcript.capabilities",
            "transcript.source_controls",
            "transcript.refresh_source_controls",
        ] {
            let (mut peer, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&peer).read_line(&mut line).unwrap();
            let req: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(req["method"], method);
            let v = if method == "transcript.capabilities" {
                advertised()
            } else {
                assert_eq!(
                    req["params"],
                    json!({"workspace_id":"project","source":"pi"})
                );
                let cached = method == "transcript.source_controls";
                if !cached {
                    release.recv_timeout(Duration::from_secs(3)).unwrap();
                }
                json!({"type":"transcript_source_controls","controls":model(if cached{"Old"}else{"New"}),"refreshing":cached})
            };
            writeln!(peer, "{}", json!({"id":"desktop","result":v})).unwrap();
        }
    });
    let mut models = Models::default();
    let job = Job {
        page: 1,
        id: 17,
        method: "source.controls".into(),
        params: json!({"projectId":"project","source":"pi"}),
    };
    models.start(&catalog, &job).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if let Some(reply) = models.poll(&mut catalog).pop() {
            let Delivery::Reply(1, 17, Ok(cached)) = reply else {
                panic!("wrong result")
            };
            assert_eq!(cached["model"]["currentLabel"], "Old");
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(3));
    }
    assert!(catalog.events.is_empty());
    assert!(models.poll(&mut catalog).is_empty());
    go.send(()).unwrap();
    server.join().unwrap();
    while !models.0.is_empty() {
        assert!(models.poll(&mut catalog).is_empty());
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert_eq!(catalog.events.len(), 1);
    assert_eq!(catalog.events[0]["event"], "source.controls");
    assert_eq!(
        catalog.events[0]["data"]["controls"]["model"]["currentLabel"],
        "New"
    );
}

#[test]
fn late_views_do_not_receive_a_picker_or_roll_back_other_controls() {
    let mut c = Catalog::new(Roots::default(), None);
    let target = json!({"session_id":"s","workspace_id":"w","terminal_id":"t","pane_id":"p"});
    c.live.bindings.insert("s".into(), target.clone());
    let panel = Panel {
        methods: Methods::parse(&advertised()),
        target: target.clone(),
        state: json!({"controls":{"can":{"queue":true},"usage":{"used":20}}}),
        ..Default::default()
    };
    c.view = Some(View {
        panel,
        seq: 10,
        id: "s".into(),
        session: Value::Null,
        binding: "inner".into(),
        public_binding: "current".into(),
    });
    assert!(session_result(&mut c, "old", &target, &model("X")).is_err());
    let patch = session_result(&mut c, "current", &target, &model("Y")).unwrap();
    assert_eq!(patch["controls"]["usage"]["used"], 20);
    assert_eq!(patch["controls"]["can"]["queue"], true);
    assert_eq!(patch["controls"]["model"]["currentLabel"], "Y");
    assert!(patch["controls"]["model"].get("default").is_none());
    session_result(&mut c, "current", &target, &model("Y")).unwrap();
    assert_eq!(c.events.len(), 1);
    c.live.bindings.clear();
    assert!(session_result(&mut c, "current", &target, &model("Z")).is_err());
}
