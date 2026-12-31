use super::*;
use std::{fs, os::unix::fs::PermissionsExt};

fn request(c: &mut Catalog, method: &str, p: Value) -> Response {
    c.request(&Job {
        id: 1,
        page: c.page,
        method: method.to_owned(),
        params: p,
    })
}
#[test]
fn pipe_routes_events_before_replies_without_leaking_bindings() {
    let tmp = tempfile::tempdir().unwrap();
    let exe = tmp.path().join("fixture");
    fs::write(&exe,r#"#!/bin/sh
set -eu
test "$1" = --session
test "$2" = desktop-probe-synthetic
test "$3" = desktop-reader
check() { read -r line; case "$line" in *"$1"*) ;; *) exit 1;; esac; }
check projects.set
echo '{"id":"1","ok":true,"result":{"version":1}}'
check agents.list
echo '{"id":"2","ok":true,"result":{"agents":[{"id":"tmp","projectId":"p","live":true,"provisional":true}],"bindings":[]}}'
check agents.list
echo '{"event":"session.renamed","data":{"from":"tmp","session":{"id":"s","projectId":"p","live":true}}}'
echo '{"event":"agents.changed","data":{"agents":[{"id":"s","projectId":"p","live":true}],"bindings":[{"session_id":"s","workspace_id":"p","terminal_id":"term_hidden","pane_id":"pane_hidden"}]}}'
echo '{"id":"3","ok":true,"result":{"agents":[{"id":"s","projectId":"p","live":true}],"bindings":[{"session_id":"s","workspace_id":"p","terminal_id":"term_hidden","pane_id":"pane_hidden"}]}}'
echo '{"event":"history.changed","data":{"projectId":"p"}}'
check history.list
check history.search
# Never answer either background request until the open has arrived.
check transcript.read
echo '{"id":"5","ok":true,"result":{"projectIds":["p"],"sessions":[{"id":"s"}]}}'
echo '{"id":"4","ok":true,"result":{"items":[{"id":"s"}],"next":"cursor","failed":["codex"]}}'
echo '{"id":"6","ok":true,"result":{"session":{"id":"s"},"binding":"v","seq":0,"suggestion":{"id":"a","text":"test"},"messages":[]}}'
check transcript.subscribe
echo '{"id":"7","ok":true,"result":{}}'
echo '{"event":"session.patch","data":{"sessionId":"s","binding":"v","seq":1,"ops":[],"suggestion":null}}'
check transcript.read
echo '{"id":"8","ok":true,"result":{"messages":[{"id":"m"}]}}'
check transcript.unsubscribe
echo '{"id":"9","ok":true,"result":{}}'
"#).unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
    let mut c = Catalog::new(Roots::default(), Some(Launch::fixture(exe)));
    c.tree = json!({"projects":[{"id":"p","path":tmp.path(),"name":"Test"}]});
    c.connect().unwrap();
    c.agents().unwrap();
    assert!(c.live.bindings.is_empty());
    c.events.clear();
    c.agents().unwrap();
    assert_eq!(c.live.bindings["s"]["terminal_id"], "term_hidden");
    assert_eq!(c.events[0]["event"], "session.renamed");
    assert_eq!(c.events[1]["event"], "agents.changed");
    assert_eq!(c.events[2]["event"], "history.changed");
    assert_eq!(c.events.len(), 3);
    assert!(!json!(c.events).to_string().contains("hidden"));
    let mut listings = Listings::default();
    for (id, method, params) in [
        (10, "history.list", json!({"projectId":"p","limit":5})),
        (11, "history.search", json!({"query":"test"})),
    ] {
        let job = Job {
            page: c.page,
            id,
            method: method.into(),
            params,
        };
        assert!(listings.begin(&mut c, job).is_none());
    }
    let opened = request(&mut c, "session.open", json!({"sessionId":"s","limit":10})).unwrap();
    assert_eq!(opened["suggestion"]["id"], "a");
    let results = listings.poll(&mut c);
    assert_eq!(results.len(), 2);
    let mut pages = HashMap::new();
    for result in results {
        let super::super::service::Delivery::Reply(_, id, Ok(data)) = result else {
            panic!("missing list reply")
        };
        pages.insert(id, data);
    }
    assert_eq!(pages[&10]["next"], "cursor");
    assert_eq!(pages[&11]["sessions"][0]["id"], "s");
    c.events.clear();
    assert_eq!(
        request(
            &mut c,
            "session.read",
            json!({"sessionId":"s","binding":"wrong","before":"b","limit":20})
        )
        .unwrap_err()["code"],
        "binding_stale"
    );
    let page = request(
        &mut c,
        "session.read",
        json!({"sessionId":"s","binding":opened["binding"],"before":"b","limit":20}),
    )
    .unwrap();
    assert_eq!(page["messages"][0]["id"], "m");
    assert_eq!(c.events[0]["event"], "session.patch");
    assert_eq!(c.events[0]["data"]["binding"], opened["binding"]);
    assert_ne!(opened["binding"], "v");
    request(&mut c, "session.close", json!({"sessionId":"old"})).unwrap();
    assert!(c.view.is_some());
    request(&mut c, "session.close", json!({"sessionId":"s"})).unwrap();
    assert!(c.view.is_none());
    assert!(request(&mut c, "session.send", json!({})).is_err());
}
#[test]
fn sequence_gap_reopens_but_stale_views_cannot_push() {
    let mut c = Catalog::new(Roots::default(), None);
    c.view = Some(View {
        session: Value::Null,
        id: "s".into(),
        binding: "current".into(),
        public_binding: "2:5".into(),
        seq: 4,
        panel: Panel::default(),
    });
    let patch = |binding: &str| json!({"event":"session.patch","data":{"sessionId":"s","binding":binding,"seq":6}});
    c.process(patch("previous"));
    assert!(c.events.is_empty());
    c.process(patch("current"));
    assert_eq!(c.events[0]["event"], "session.reset");
    assert!(c.view.is_none());
    c.reset(2);
    assert!(c.events.is_empty());
    assert!(c.live.bindings.is_empty())
}
#[test]
fn terminal_only_binding_is_not_an_authority_to_submit_and_renames_in_place() {
    let mut c = Catalog::new(Roots::default(), None);
    let temp = json!({"id":"temp","live":true,"projectId":"p","provisional":true});
    let original = json!({"session_id":"temp","workspace_id":"p","pane_id":"p1","terminal_id":"t"});
    let mut binding = original.clone();
    let mut session = "temp".to_owned();
    c.live.update(&json!({"agents":[temp]}), &mut c.events);
    assert!(c.terminal_binding("temp").is_none());
    c.live.update(
        &json!({"agents":[temp],"terminal_bindings":[original,original]}),
        &mut c.events,
    );
    assert!(c.terminal_binding("temp").is_none());
    c.live.update(
        &json!({"agents":[temp],"terminal_bindings":[original]}),
        &mut c.events,
    );
    assert!(c.bound("temp").is_none());
    assert_eq!(c.terminal_binding("temp"), Some(&original));
    assert!(!json!(c.events).to_string().contains("terminal_id"));
    let real = json!({"id":"real","projectId":"p","live":true});
    c.process(json!({"event":"session.renamed","data":{"from":"temp","session":real}}));
    let mut next = original.clone();
    next["session_id"] = "real".into();
    next["terminal_id"] = "other".into();
    c.live
        .update(&json!({"agents":[real],"bindings":[next]}), &mut c.events);
    assert!(!c.retain_terminal(&mut session, &mut binding));
    next["terminal_id"] = "t".into();
    c.live
        .update(&json!({"agents":[real],"bindings":[next]}), &mut c.events);
    assert!(c.retain_terminal(&mut session, &mut binding));
    assert_eq!(session, "real");
    assert_eq!(binding, next);
    assert!(c.terminal_binding("temp").is_none());
}
#[test]
fn only_a_confirmed_empty_codex_thread_has_first_prompt_copy() {
    let mut c = Catalog::new(Roots::default(), None);
    let p = json!({"sessionId":"tmp-a"});
    let row = json!({"id":"tmp-a","source":"codex","provisional":true,"live":true});
    c.live.agents.push(row.clone());
    assert!(!c.confirmed_empty(&p));
    assert_eq!(c.provisional_issue(&p)["code"], "record_unmatched");
    c.live.agents = vec![row];
    c.live.agents[0]["firstPrompt"] = true.into();
    assert!(c.confirmed_empty(&p));
    assert!(!c.confirmed_empty(&json!({"sessionId":"tmp-b"})));
    c.live.agents[0]["provisional"] = false.into();
    assert!(!c.confirmed_empty(&p));
}

#[test]
fn duplicates_and_provisional_sessions_do_not_authorize_terminal() {
    let mut live = Live::default();
    let mut events = vec![];
    let b = json!({"workspace_id":"p","session_id":"s","pane_id":"pane","terminal_id":"term"});
    for list in [
        json!({"agents":[{"id":"s","projectId":"p","live":true,"provisional":true}],"bindings":[b]}),
        json!({"agents":[{"id":"s","projectId":"p","live":true}],"bindings":[b,b]}),
        json!({"agents":[{"id":"s","projectId":"q","live":true}],"bindings":[b]}),
    ] {
        live.update(&list, &mut events);
        assert!(live.bindings.is_empty())
    }
}
