use super::*;
use crate::history::providers::Pi;
use std::{
    fs,
    path::PathBuf,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

struct Fixture {
    root: PathBuf,
    path: PathBuf,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "reader-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let dir = root.join("sessions/project");
        fs::create_dir_all(&dir).unwrap();
        let f = Self {
            path: dir.join("fixture.jsonl"),
            root,
        };
        f.append(json!({"type":"session","version":3,"cwd":f.root,"id":"fixture-native"}));
        f.append(json!({"type":"message","id":"a","parentId":null,"message":{"role":"user","content":"synthetic"}}));
        f
    }
    fn append(&self, v: Value) {
        writeln!(
            fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.path)
                .unwrap(),
            "{v}"
        )
        .unwrap();
    }
    fn reader(&self) -> (Reader, Value) {
        let mut r = Reader {
            catalog: Catalog::new(vec![Box::new(Pi::at(self.root.join("sessions")))]),
            ..Default::default()
        };
        r.request(
            "projects.set",
            &json!({"projects":[{"id":"w","path":self.root,"name":"one"}]}),
        )
        .unwrap();
        let list = r
            .request("history.list", &json!({"projectId":"w","limit":5}))
            .unwrap();
        let id = list["items"][0]["id"].clone();
        assert!(id.is_string());
        (r, id)
    }
}
mod originals;

#[test]
fn pending_listing_never_owns_the_open_or_reinstalls_removed_projects() {
    use listing::Input::{Finished, Line};
    let f = Fixture::new();
    let (mut reader, id) = f.reader();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let line = |id: &str, method: &str, params: Value| {
        Line(serde_json::to_vec(&json!({"id":id,"method":method,"params":params})).unwrap())
    };
    let query = || line("slow", "history.list", json!({"projectId":"w","limit":5}));
    assert!(reader.dispatch(query(), &tx).is_none());
    assert_eq!(
        reader.dispatch(query(), &tx).unwrap()["error"]["code"],
        "busy"
    );
    // Withhold all worker progress until the known row has really opened.
    let opened = reader
        .dispatch(
            line(
                "open",
                "transcript.read",
                json!({"sessionId":id,"limit":20}),
            ),
            &tx,
        )
        .unwrap();
    assert_eq!(
        opened["result"]["messages"][0]["blocks"][0]["text"],
        "synthetic"
    );
    let complete = || {
        let (req, plan) = rx.try_recv().unwrap();
        let mut worker = Catalog::new(vec![Box::new(Pi::at(f.root.join("sessions")))]);
        Finished(
            req,
            plan.run(
                &mut worker,
                "history.list",
                &json!({"projectId":"w","limit":5}),
            ),
        )
    };
    let result = complete();
    reader.catalog.attributes = json!({(id.as_str().unwrap()):{"title":"renamed"}});
    let page = reader.dispatch(result, &tx).unwrap();
    assert_eq!(page["result"]["items"][0]["title"], "renamed");
    assert_eq!(
        reader
            .request("history.targets", &json!({"ids":[id]}))
            .unwrap()["items"][0]["id"],
        id
    );
    assert!(reader.dispatch(query(), &tx).is_none());
    let old = complete();
    for projects in [json!([]), json!([{"id":"w","path":f.root,"name":"one"}])] {
        reader
            .request("projects.set", &json!({"projects":projects}))
            .unwrap();
    }
    assert_eq!(reader.dispatch(old, &tx).unwrap()["error"]["code"], STALE);
    assert!(reader
        .request("session.ref", &json!({"sessionId":id}))
        .is_err());
}

#[test]
fn copy_reference_is_scoped_to_indexed_session_not_backing_file() {
    let f = Fixture::new();
    let (mut r, id) = f.reader();
    assert_eq!(
        r.request("session.ref", &json!({"sessionId":id})).unwrap(),
        json!({"path":f.root,"nativeId":"fixture-native"})
    );
    for unknown in ["fixture-native", "tmp-wrong", "other"] {
        assert!(r
            .request("session.ref", &json!({"sessionId":unknown}))
            .is_err());
    }
}
#[cfg(unix)]
#[test]
fn compact_receipt_checks_new_file_offsets_time_and_turn() {
    let f = Fixture::new();
    let key = Identity {
        account: "fixture".into(),
        id: "thread".into(),
        locator: f.path.clone(),
    };
    let head = json!({"type":"session_meta","payload":{"id":key.id}});
    let ts = 1798680286497i64;
    let start = json!({"timestamp":ts,"type":"event_msg","payload":{"type":"task_started","turn_id":"turn"}});
    let compact = json!({"timestamp":ts+2300,"type":"compacted","payload":{"latest_token_usage_record":{"turn_id":"turn","thread_id":"thread"},"replacement_history":[{"text":"private"}],"compaction_response_id":"ok"}});
    let finish = json!({"timestamp":ts+2350,"type":"event_msg","payload":{"type":"item_completed","thread_id":"thread","turn_id":"turn","item":{"id":"id","type":"ContextCompaction"}}});
    fs::write(&f.path, format!("{head}\n")).unwrap();
    let cursor = echo_cursor(&key).unwrap();
    f.append(start.clone());
    f.append(compact.clone());
    let check = || compact_receipt(&key, cursor, ts, ts + 3000);
    assert_eq!(check(), Some(false));
    f.append(finish.clone());
    assert_eq!(check(), Some(true));
    assert_eq!(compact_receipt(&key, cursor, ts + 1, ts + 3000), None);
    assert_eq!(compact_receipt(&key, cursor, ts, ts + 2000), None);
    assert_eq!(
        compact_receipt(&key, echo_cursor(&key).unwrap(), ts, ts + 3000),
        Some(false)
    );
    assert!(!codex_echo(&key, cursor, "/compact"));
    let mut timeline = Timeline::default();
    codex::apply(
        &mut timeline,
        [
            Ok((0, start.clone())),
            Ok((100, compact.clone())),
            Ok((200, finish.clone())),
        ]
        .into_iter(),
        0,
    )
    .unwrap();
    let rendered = json!(timeline.rows).to_string();
    assert_eq!(rendered.matches("上下文已压缩").count(), 1);
    assert!(!rendered.contains("private"));
    {
        let mut bad = finish.clone();
        bad["payload"]["turn_id"] = "other".into();
        fs::write(
            &f.path,
            format!("{head}\n{start}\n{compact}\n{bad}\n{finish}\n"),
        )
        .unwrap();
        assert_eq!(check(), None);
        bad["payload"]["turn_id"] = "turn".into();
        bad["payload"]["thread_id"] = "other".into();
        fs::write(&f.path, format!("{head}\n{start}\n{compact}\n{bad}\n")).unwrap();
        assert_eq!(check(), None);
    }
    for kind in [
        "user_message",
        "task_started",
        "error",
        "turn_aborted",
        "task_complete",
    ] {
        let other = json!({"timestamp":ts,"type":"event_msg","payload":{"type":kind}});
        fs::write(
            &f.path,
            format!("{head}\n{start}\n{other}\n{compact}\n{finish}\n"),
        )
        .unwrap();
        assert_eq!(check(), None);
    }
    fs::rename(&f.path, f.root.join("old")).unwrap();
    fs::write(&f.path, format!("{head}\n{start}\n{compact}\n{finish}\n")).unwrap();
    assert_eq!(check(), None);
}
#[test]
#[ignore = "local replay of a short isolated Codex 0.180 rollout; no model request"]
fn replay_codex_compact_receipt() {
    let path = PathBuf::from(std::env::var_os("HERDR_COMPACT_SAMPLE").unwrap());
    let data = fs::read(&path).unwrap();
    let mut offset = 0;
    let mut id = String::new();
    for line in data.split_inclusive(|b| *b == b'\n') {
        let v: Value = serde_json::from_slice(line).unwrap();
        if v["type"] == "session_meta" {
            id = v["payload"]["id"].as_str().unwrap().into();
        }
        if v["type"] == "event_msg" && v["payload"]["type"] == "task_started" {
            let key = Identity {
                account: "local".into(),
                id: id.clone(),
                locator: path.clone(),
            };
            let (dev, ino, _) = echo_cursor(&key).unwrap();
            let ts = crate::history::providers::pi::ms(&v["timestamp"]).unwrap();
            if compact_receipt(&key, (dev, ino, offset), ts - 1, ts + 10000) == Some(true) {
                return;
            }
        }
        offset += line.len() as u64;
    }
    panic!("no completed manual compression");
}
#[test]
fn codex_written_requires_a_new_matching_user_record() {
    let f = Fixture::new();
    let key = Identity {
        account: "fixture".into(),
        id: "thread".into(),
        locator: f.path.clone(),
    };
    let head = json!({"type":"session_meta","payload":{"id":key.id}});
    fs::write(&f.path, format!("{head}\n")).unwrap();
    let user = json!({"type":"event_msg","payload":{"type":"user_message","message":"demo"}});
    f.append(user.clone());
    let start = echo_cursor(&key).unwrap();
    let context="<environment_context><workspace_roots></workspace_roots><permission_profile>test</permission_profile></environment_context>";
    f.append(json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":context}]}}));
    assert!(!codex_echo(&key, start, context));
    f.append(user.clone());
    assert!(codex_echo(&key, start, "demo"));
    let start = echo_cursor(&key).unwrap();
    f.append(json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":"demo"}}));
    assert!(!codex_echo(&key, start, "demo"));
    f.append(json!({"type":"event_msg","payload":{"type":"user_message","message":"different"}}));
    let checkpoint = echo_cursor(&key).unwrap();
    f.append(user);
    assert!(!codex_echo(&key, start, "demo"));
    assert!(codex_echo(&key, checkpoint, "demo"));
    assert!(verified_echo(&key, checkpoint, "demo", true));
    let prior = echo_cursor(&key).unwrap();
    f.append(json!({"type":"event_msg","payload":{"type":"task_complete"}}));
    f.append(json!({"type":"event_msg","payload":{"type":"user_message","message":"demo"}}));
    assert!(!verified_echo(&key, prior, "demo", true));
    assert!(codex_echo(&key, prior, "demo"));
    let unfolded = "中文😀\n\tcode line\n".repeat(180);
    let at = echo_cursor(&key).unwrap();
    f.append(json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":unfolded}]}}));
    assert!(codex_echo(&key, at, &unfolded));
    assert!(!codex_echo(
        &key,
        at,
        &format!("[Pasted Content {} chars]", unfolded.chars().count())
    ));
    assert!(!codex_echo(&key, at, "code line"));
    fs::rename(&f.path, f.root.join("prior")).unwrap();
    fs::copy(f.root.join("prior"), &f.path).unwrap();
    assert!(!codex_echo(&key, checkpoint, "demo"));
}

#[test]
fn desktop_marks_filter_before_paging_and_do_not_rewrite_history() {
    let f = Fixture::new();
    let original = fs::read(&f.path).unwrap();
    let (mut r, id) = f.reader();
    let pid = json!({"projectId":"w","limit":5});
    let mark = |r: &mut Reader, data: Value| {
        let mut attrs = json!({});
        attrs[id.as_str().unwrap()] = data;
        r.request("history.attributes", &json!({"attributes":attrs}))
            .unwrap();
    };
    mark(
        &mut r,
        json!({"title":"本地标题","archived":true,"pinned":true,"unread":true}),
    );
    let list = r.request("history.list", &pid).unwrap();
    assert_eq!(list["total"], 0);
    assert_eq!(list["archivedTotal"], 1);
    let archived = r.request("history.archived", &json!({"limit":1})).unwrap();
    assert_eq!(archived["items"][0]["title"], "本地标题");
    assert_eq!(archived["items"][0]["pinned"], true);
    assert_eq!(
        r.request("history.search", &json!({"query":"标题"}))
            .unwrap()["sessions"][0]["id"],
        id
    );
    mark(&mut r, json!({"hidden":true,"archived":true}));
    assert_eq!(
        r.request("history.search", &json!({"query":"synthetic"}))
            .unwrap()["sessions"],
        json!([])
    );
    assert_eq!(
        r.request("history.archived", &json!({"limit":1})).unwrap()["total"],
        0
    );
    assert_eq!(
        r.request("history.hidden", &json!({"limit":1})).unwrap()["items"][0]["id"],
        id
    );
    mark(&mut r, json!({}));
    for (source, state, total) in [("pi", "ended", 1), ("cc101", "ended", 0), ("pi", "idle", 0)] {
        let filter =
            json!({"projectId":"w","limit":5,"filter":{"sources":[source],"states":[state]}});
        assert_eq!(r.request("history.list", &filter).unwrap()["total"], total);
    }
    assert_eq!(fs::read(&f.path).unwrap(), original);
}

#[test]
fn pi_branch_tools_suggestion_and_pages() {
    let f = Fixture::new();
    f.append(json!({"type":"message","id":"other","parentId":"a","message":{"role":"user","content":"sibling"}}));
    f.append(json!({"type":"message","id":"b","parentId":"a","message":{"role":"assistant","content":[{"type":"toolCall","id":"c","name":"edit","arguments":{"path":"src"}}]}}));
    f.append(json!({"type":"message","id":"c","parentId":"b","message":{"role":"toolResult","toolCallId":"c","content":"ok","details":{"diff":"-old\n+new"}}}));
    f.append(json!({"type":"custom","id":"d","parentId":"c","customType":"prompt-suggest/v1","data":{"id":"next","text":"try","afterEntryId":"c"}}));
    let (mut r, id) = f.reader();
    let read = json!({"sessionId":id,"limit":1});
    let page = r.request("transcript.read", &read).unwrap();
    assert_eq!(page["suggestion"]["id"], "next");
    assert_eq!(
        page["messages"][0]["blocks"][0]["calls"][0]["state"],
        "done"
    );
    assert_eq!(page["messages"][0]["blocks"][1]["files"][0]["added"], 1);
    let older = r
        .request(
            "transcript.read",
            &json!({"sessionId":id,"limit":5,"before":page["before"],"binding":page["binding"]}),
        )
        .unwrap();
    assert_eq!(older["messages"].as_array().unwrap().len(), 1);
    assert_eq!(older["messages"][0]["blocks"][0]["text"], "synthetic");
    f.append(json!({"type":"message","id":"e","parentId":"d","message":{"role":"user","content":"later"}}));
    let (mut fresh, next) = f.reader();
    assert_eq!(next, id);
    let updated = fresh.request("transcript.read", &read).unwrap();
    assert!(updated.get("suggestion").is_none());
    assert!(fresh
        .request(
            "transcript.unsubscribe",
            &json!({"sessionId":id,"binding":"other"})
        )
        .is_err());
    assert_eq!(
        r.dispatch(
            listing::Input::Line(b"broken".to_vec()),
            &std::sync::mpsc::sync_channel(1).0
        )
        .unwrap()["ok"],
        false
    );
}
#[test]
fn window_hint_requires_a_confirmed_empty_cc101_inventory() {
    use crate::history::{Batch, Ownership, Provider};
    struct Missing(&'static str);
    impl Provider for Missing {
        fn name(&self) -> &'static str {
            "cc101"
        }

        fn scan(&mut self, _: &Ownership, _: usize) -> Result<Batch> {
            Err(self.0)
        }
    }
    let f = Fixture::new();
    for (reason, needs_window) in [
        ("cc101_window_unavailable", true),
        ("docker_unavailable", false),
        ("cc101_mount_unverified", false),
    ] {
        let mut c = Catalog::new(vec![Box::new(Missing(reason))]);
        c.projects(&json!({"projects":[{"id":"w","path":f.root,"name":"one"}]}))
            .unwrap();
        let page = c
            .scan_now("history.list", &json!({"projectId":"w","limit":5}))
            .unwrap();
        assert_eq!(page["failed"], json!(["cc101"]));
        assert_eq!(page["cc101NeedsWindow"] == true, needs_window);
        assert_eq!(
            page["cc101Error"].as_str(),
            match reason {
                "docker_unavailable" => Some("docker_unavailable"),
                "cc101_mount_unverified" => Some("unverified"),
                _ => None,
            }
        );
        assert!(page["items"].as_array().unwrap().is_empty());
    }
}

#[test]
fn cc101_discovery_is_explicit_and_the_snapshot_expires_on_exit() {
    use crate::history::{Batch, Ownership, Provider};
    use std::sync::{Arc, Mutex};
    type ScanLog = Vec<(Option<String>, u64)>;
    #[derive(Default)]
    struct Observed(Arc<Mutex<ScanLog>>);
    impl Provider for Observed {
        fn name(&self) -> &'static str {
            "cc101"
        }
        fn scan(&mut self, _: &Ownership, _: usize) -> Result<Batch> {
            unreachable!()
        }
        fn scan_catalog(
            &mut self,
            _: &Ownership,
            _: usize,
            intent: Option<&str>,
            epoch: u64,
        ) -> Result<Batch> {
            self.0
                .lock()
                .unwrap()
                .push((intent.map(str::to_owned), epoch));
            Ok(Batch::default())
        }
    }
    let f = Fixture::new();
    let source = Observed::default();
    let hits = source.0.clone();
    let mut c = Catalog::new(vec![Box::new(source)]);
    c.projects(&json!({"projects":[{"id":"w","path":f.root,"name":"one"}]}))
        .unwrap();
    let p = json!({"projectId":"w","limit":1});
    c.scan_now("history.list", &p).unwrap();
    c.scan_now("history.search", &json!({"query":"test"}))
        .unwrap();
    for method in ["history.hidden", "history.archived"] {
        c.scan_now(method, &p).unwrap();
        assert!(c
            .scan_now(method, &json!({"limit":1,"cc101":"discover"}))
            .is_err());
    }
    assert!(c
        .scan_now(
            "history.list",
            &json!({"projectId":"w","limit":1,"cc101":true})
        )
        .is_err());
    assert!(c
        .scan_now(
            "history.list",
            &json!({"projectId":"w","limit":1,"cc101":"discover","cursor":"x"})
        )
        .is_err());
    c.scan_now(
        "history.list",
        &json!({"projectId":"w","limit":1,"cc101":"discover"}),
    )
    .unwrap();
    c.live.test_account("t", "cc60");
    c.project_agents(
        &[json!({"workspace_id":"w","terminal_id":"t","pane_id":"p","agent":"claude"})],
        &mut vec![],
    )
    .unwrap();
    c.project_agents(&[], &mut vec![]).unwrap();
    c.scan_now(
        "history.list",
        &json!({"projectId":"w","limit":1,"cc101":"retry"}),
    )
    .unwrap();
    let seen = hits.lock().unwrap();
    assert_eq!(seen[..4], [(None, 0), (None, 0), (None, 0), (None, 0)]);
    assert_eq!(
        seen[4..],
        [(Some("discover".into()), 0), (Some("retry".into()), 1)]
    );
}

#[test]
fn stale_codex_page_survives_temporary_unavailability() {
    use crate::history::{Batch, Ownership, Provider};
    struct Flaky(u8);
    impl Provider for Flaky {
        fn name(&self) -> &'static str {
            "codex"
        }
        fn scan(&mut self, _: &Ownership, _: usize) -> Result<Batch> {
            self.0 += 1;
            if self.0 == 2 {
                return Err("source_unavailable");
            }
            Ok(Batch {
                records: vec![Record {
                    identity: Identity {
                        account: "mock".into(),
                        id: "test".into(),
                        locator: "sample".into(),
                    },
                    title: String::new(),
                    title_pending: false,
                    cwd: "/synthetic".into(),
                    fingerprint: 0,
                    updated_ms: self.0.into(),
                }],
                ..Default::default()
            })
        }
    }
    let f = Fixture::new();
    let mut c = Catalog::new(vec![Box::new(Flaky(0))]);
    c.projects(&json!({"projects":[{"id":"w","path":f.root,"name":"one"}]}))
        .unwrap();
    let p = json!({"projectId":"w","limit":5});
    let good = c.scan_now("history.list", &p).unwrap();
    let stale = c.scan_now("history.list", &p).unwrap();
    assert_eq!(stale["items"], good["items"]);
    assert_eq!(stale["failed"], json!(["codex"]));
    assert_eq!(
        c.scan_now("history.list", &p).unwrap()["items"][0]["updatedAt"],
        3
    );
}
#[test]
fn dispatched_pi_does_not_need_a_history_hit() {
    let f = Fixture::new();
    let source = fs::read_to_string(&f.path)
        .unwrap()
        .replace("synthetic", "【角色：worker】 test");
    fs::write(&f.path, source).unwrap();
    let mut r = Reader {
        catalog: Catalog::new(vec![Box::new(Pi::at(f.root.join("sessions")))]),
        ..Default::default()
    };
    r.request(
        "projects.set",
        &json!({"projects":[{"id":"w","path":f.root,"name":"one"}]}),
    )
    .unwrap();
    let page = r
        .request("history.list", &json!({"projectId":"w","limit":5}))
        .unwrap();
    assert_eq!(page["items"], json!([]));
    let a = json!({"workspace_id":"w","pane_id":"p","terminal_id":"t","agent":"pi","terminal_title_stripped":"[demo] 📝","agent_session":{"agent":"pi","source":"herdr:pi","kind":"path","value":f.path}});
    let mut events = vec![];
    r.catalog
        .live
        .install_pi(f.root.join("sessions"), std::slice::from_ref(&a));
    let live = r.catalog.project_agents(&[a], &mut events).unwrap();
    assert_eq!(live["bindings"].as_array().unwrap().len(), 1);
    let session = &live["agents"][0];
    assert_eq!(session["title"], "[demo] 📝");
    assert!(r
        .request(
            "transcript.read",
            &json!({"sessionId":session["id"],"limit":5})
        )
        .is_ok());
}
#[test]
fn active_titles_read_pi_name_outside_tail() {
    let f = Fixture::new();
    f.append(json!({"type":"session_info","name":"标题一"}));
    f.append(json!({"body":"x".repeat(900_000)}));
    let mut live = live::Live::default();
    let a = json!({"terminal_id":"t","agent_session":{"agent":"pi","source":"herdr:pi","kind":"path","value":f.path}});
    live.install_pi(f.root.join("sessions"), &[a]);
    assert_eq!(live.lookup("t").unwrap().record.title, "标题一");
}

#[test]
fn stable_id_provisional_and_ambiguous() {
    let f = Fixture::new();
    let (mut r, id) = f.reader();
    let mut a = json!({"workspace_id":"w","pane_id":"pane","terminal_id":"term","agent":"pi","agent_status":"working"});
    let mut events = vec![];
    let first = r.catalog.project_agents(&[a.clone()], &mut events).unwrap();
    assert_eq!(first["agents"][0]["provisional"], true);
    assert_eq!(first["bindings"], json!([]));
    assert_eq!(
        first["terminal_bindings"],
        json!([{"session_id":first["agents"][0]["id"],"workspace_id":"w","pane_id":"pane","terminal_id":"term"}])
    );
    a["agent_session"] =
        json!({"agent":"pi","source":"herdr:pi","kind":"id","value":"fixture-native"});
    r.catalog
        .live
        .install_pi(f.root.join("sessions"), std::slice::from_ref(&a));
    let live = r.catalog.project_agents(&[a.clone()], &mut events).unwrap();
    assert_eq!(live["agents"][0]["id"], id);
    assert_eq!(events[0]["event"], "session.renamed");
    assert_eq!(events[1]["event"], "agents.changed");
    assert_eq!(
        events[0]["data"]["from"],
        first["terminal_bindings"][0]["session_id"]
    );
    assert_eq!(events[1]["data"]["terminal_bindings"], json!([]));
    assert_eq!(live["bindings"][0]["terminal_id"], "term");
    assert!(!live.to_string().contains("fixture-native"));
    let mut other = a.clone();
    other["terminal_id"] = json!("other");
    r.catalog
        .live
        .install_pi(f.root.join("sessions"), &[a.clone(), other.clone()]);
    assert_eq!(
        r.catalog.project_agents(&[a, other], &mut events).unwrap()["bindings"],
        json!([])
    );
}
#[test]
fn provisional_terminal_binding_expires_with_the_server_snapshot() {
    let f = Fixture::new();
    let (mut r, _) = f.reader();
    let mut events = vec![];
    let mut project = |pane: &Value, agent: &Value| {
        let rows = live::snapshot_rows(&json!({"panes":[pane],"agents":[agent]})).unwrap();
        r.catalog.project_agents(&rows, &mut events).unwrap()
    };
    let initial = json!({"workspace_id":"w","pane_id":"pane","terminal_id":"one","agent":"pi"});
    let mut replacement = initial.clone();
    replacement["terminal_id"] = json!("two");
    let first = project(&initial, &initial);
    assert_eq!(
        project(&replacement, &initial)["terminal_bindings"],
        json!([])
    );
    let next = project(&replacement, &replacement);
    assert_eq!(next["terminal_bindings"][0]["terminal_id"], "two");
    assert_ne!(first["agents"][0]["id"], next["agents"][0]["id"]);
    let closed = r.catalog.project_agents(&[], &mut events).unwrap();
    assert_eq!(closed["terminal_bindings"], json!([]));
    assert!(!events.iter().any(|e| e["event"] == "session.renamed"));
}

#[test]
fn rejects_replacement_and_incomplete_record() {
    let f = Fixture::new();
    let (mut r, id) = f.reader();
    write!(
        fs::OpenOptions::new().append(true).open(&f.path).unwrap(),
        "{{"
    )
    .unwrap();
    let p = json!({"sessionId":id,"limit":5});
    assert_eq!(
        r.request("transcript.read", &p).unwrap()["messages"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    fs::write(&f.path, b"{}\n").unwrap();
    assert_eq!(r.request("transcript.read", &p), Err(STALE));
}
#[test]
fn only_generated_pi_attachment_lines_become_images() {
    let f = Fixture::new();
    let path =
        "/Users/demo/Library/Caches/local.muyun.desktop/attachments/draft-aB6yxZ/file-a87wT0.png";
    f.append(json!({"type":"message","id":"b","parentId":"a","message":{"role":"user","content":[{"type":"text","text":format!("{path}\nordinary text")}]}}));
    let (mut r, id) = f.reader();
    let page = r
        .request("transcript.read", &json!({"sessionId":id,"limit":10}))
        .unwrap();
    let blocks = &page["messages"][1]["blocks"];
    assert_eq!(blocks[0]["type"], "image");
    assert_eq!(blocks[1]["text"], "ordinary text");
    assert!(!page.to_string().contains(path));
    assert_eq!(crate::history::title::photo_text("example.png\nbody").0, 0);
}
#[test]
fn error_block_is_stable_on_live_append_and_reopen() {
    let f = Fixture::new();
    let (mut r, id) = f.reader();
    let q = json!({"sessionId":id,"limit":5});
    let open = r.request("transcript.read", &q).unwrap();
    r.request(
        "transcript.subscribe",
        &json!({"sessionId":id,"binding":open["binding"],"seq":0}),
    )
    .unwrap();
    f.append(json!({"type":"message","id":"b","parentId":"a","message":{"role":"assistant","stopReason":"error","content":[],"errorMessage":"402 Insufficient Balance request_id=hidden https://hidden.invalid"}}));
    r.tick();
    let patch = r.events.pop().unwrap();
    let last = &patch["data"]["ops"][0]["message"];
    assert_eq!(last["blocks"][0]["kind"], "credits");
    assert!(!last.to_string().contains("hidden"));
    assert_eq!(
        *last,
        r.request("transcript.read", &q).unwrap()["messages"][1]
    );
}

#[test]
fn tasks_follow_pi_branch_and_remove_tombstones_even_without_chat_ops() {
    let f = Fixture::new();
    let entry = |id: &str, parent: &str, title: &str, status: &str| json!({"type":"custom","id":id,"parentId":parent,"customType":"rpiv-todo-state","data":{"tasks":[{"id":1,"subject":title,"status":status,"description":"secret"}]}});
    f.append(entry("b", "a", "other branch", "completed"));
    f.append(entry("c", "a", "check title", "in_progress"));
    let (mut r, id) = f.reader();
    let open = r
        .request("transcript.read", &json!({"sessionId":id,"limit":5}))
        .unwrap();
    assert_eq!(open["controls"]["can"]["tasks"], true);
    assert_eq!(open["tasks"][0]["title"], "check title");
    assert_eq!(open["tasks"][0]["state"], "running");
    assert!(!open["tasks"].to_string().contains("secret"));
    r.request(
        "transcript.subscribe",
        &json!({"sessionId":id,"binding":open["binding"],"seq":0}),
    )
    .unwrap();
    f.append(entry("d", "c", "check title", "deleted"));
    r.tick();
    let patch = r.events.pop().unwrap();
    assert_eq!(patch["data"]["tasks"], json!([]));
    assert_ne!(patch["data"]["controls"]["can"]["tasks"], true);
}

#[test]
fn usage_tracks_active_branch_and_clears_on_later_input() {
    let f = Fixture::new();
    f.append(json!({"type":"message","id":"b","parentId":"a","message":{"role":"assistant","content":"old","usage":{"totalTokens":9001}}}));
    f.append(json!({"type":"message","id":"c","parentId":"a","message":{"role":"assistant","content":"new","usage":{"totalTokens":131}}}));
    let (mut r, id) = f.reader();
    let open = r
        .request("transcript.read", &json!({"sessionId":id,"limit":5}))
        .unwrap();
    assert_eq!(open["controls"]["usage"], json!({"used":131}));
    r.request(
        "transcript.subscribe",
        &json!({"sessionId":id,"binding":open["binding"],"seq":0}),
    )
    .unwrap();
    f.append(json!({"type":"message","id":"d","parentId":"c","message":{"role":"user","content":"more"}}));
    r.tick();
    assert_eq!(
        r.events.pop().unwrap()["data"]["controls"],
        json!({"can":{}})
    );
}

#[test]
fn subscribe_orders_catches_up_resets_and_cancels() {
    let f = Fixture::new();
    let (mut r, id) = f.reader();
    let read = json!({"sessionId":id,"limit":5});
    let open = r.request("transcript.read", &read).unwrap();
    let binding = json!({"sessionId":id,"binding":open["binding"],"seq":0});
    f.append(json!({"type":"message","id":"b","parentId":"a","message":{"role":"assistant","content":"after"}}));
    r.tick();
    assert!(r.events.is_empty());
    r.request("transcript.subscribe", &binding).unwrap();
    r.tick();
    let patch = r.events.pop().unwrap();
    assert_eq!(patch["data"]["seq"], 1);
    assert_eq!(
        patch["data"]["ops"][0]["message"]["blocks"][0]["md"],
        "after"
    );
    let mut file = fs::OpenOptions::new().append(true).open(&f.path).unwrap();
    file.write_all(br#"{"type":"session_info","id":"c","parentId":"b","name":"#)
        .unwrap();
    r.tick();
    assert!(r.events.is_empty());
    writeln!(file, "\"[demo] 📝\"}}").unwrap();
    r.tick();
    assert_eq!(r.events[0]["event"], "history.changed");
    assert_eq!(r.events[1]["data"]["session"]["title"], "[demo] 📝");
    r.events.clear();
    f.append(json!({"type":"custom","id":"d","parentId":"c","customType":"prompt-suggest/v1","data":{"id":"prediction","text":"next","afterEntryId":"b"}}));
    r.tick();
    assert_eq!(
        r.events.pop().unwrap()["data"]["suggestion"]["id"],
        "prediction"
    );
    f.append(json!({"type":"message","id":"e","parentId":"d","message":{"role":"user","content":"later"}}));
    r.tick();
    assert_eq!(
        r.events.pop().unwrap()["data"].get("suggestion"),
        Some(&Value::Null)
    );
    f.append(json!({"type":"message","id":"z","parentId":"a","message":{"role":"user","content":"fork"}}));
    r.tick();
    assert_eq!(r.events.pop().unwrap()["event"], "session.reset");
    assert!(r.open.is_none());
    let new = r.request("transcript.read", &read).unwrap();
    assert_eq!(new["messages"].as_array().unwrap().len(), 2);
    let second = json!({"sessionId":id,"binding":new["binding"],"seq":0});
    r.request("transcript.subscribe", &second).unwrap();
    assert!(r.request("transcript.unsubscribe", &binding).is_err());
    fs::write(&f.path, b"{}\n").unwrap();
    r.tick();
    assert_eq!(r.events.pop().unwrap()["event"], "session.reset");
}
#[test]
fn one_tool_run_and_aggregated_files_across_live_append() {
    let f = Fixture::new();
    let call = |i: usize| {
        f.append(json!({"type":"message","id":format!("call-{i}"),"message":{"role":"assistant","content":[{"type":"toolCall","id":format!("n{i}"),"name":"edit","arguments":{"path":"demo"}}]}}));
        f.append(json!({"type":"message","id":format!("done-{i}"),"message":{"role":"toolResult","toolCallId":format!("n{i}"),"details":{"diff":"+added\n-removed"}}}));
    };
    for i in 0..40 {
        call(i)
    }
    let (mut r, id) = f.reader();
    let read = json!({"sessionId":id,"limit":2});
    let page = r.request("transcript.read", &read).unwrap();
    assert_eq!(page["messages"][0]["role"], "user");
    let row = &page["messages"][1];
    assert_eq!(row["blocks"][0]["calls"].as_array().unwrap().len(), 40);
    assert_eq!(row["blocks"][1]["files"][0]["added"], 40);
    r.request(
        "transcript.subscribe",
        &json!({"sessionId":id,"binding":page["binding"],"seq":0}),
    )
    .unwrap();
    call(40);
    f.append(
        json!({"type":"message","id":"prose","message":{"role":"assistant","content":"break"}}),
    );
    call(41);
    r.tick();
    let patch = r.events.pop().unwrap();
    let message = &patch["data"]["ops"][0]["message"];
    assert_eq!(message["id"], row["id"]);
    assert_eq!(message["blocks"][0]["id"], row["blocks"][0]["id"]);
    assert_eq!(message["blocks"][0]["calls"].as_array().unwrap().len(), 41);
    assert_eq!(message["blocks"][1]["files"][0]["removed"], 42);
    assert_eq!(message["blocks"][2]["type"], "text");
    assert_eq!(message["blocks"][3]["type"], "tools");
    for i in 42..300 {
        call(i)
    }
    r.tick();
    let patch = r.events.pop().unwrap();
    assert!(patch["data"]["ops"][0]["message"]["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|b| b["type"] == "notice"));
}
#[test]
#[ignore = "synthetic first-page timing; run alone under time -l"]
fn synthetic_5000() {
    let f = Fixture::new();
    let mut file = io::BufWriter::new(fs::OpenOptions::new().append(true).open(&f.path).unwrap());
    for i in 1..5000 {
        writeln!(file,"{}",json!({"type":"message","id":i.to_string(),"message":{"role":if i%2==1{"assistant"}else{"user"},"content":"x".repeat(256)}})).unwrap();
    }
    drop(file);
    let start = Instant::now();
    let (mut r, id) = f.reader();
    let read = Instant::now();
    let page = r
        .request("transcript.read", &json!({"sessionId":id,"limit":50}))
        .unwrap();
    assert_eq!(page["messages"].as_array().unwrap().len(), 50);
    eprintln!(
        "synthetic rows=5000 page=50 read_us={} with_list_us={}",
        read.elapsed().as_micros(),
        start.elapsed().as_micros()
    );
}
