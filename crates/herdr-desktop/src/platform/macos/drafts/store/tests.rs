use super::*;
fn at(dir: &tempfile::TempDir) -> Store {
    Store {
        path: dir.path().join("drafts.json"),
        scope: None,
    }
}

#[test]
fn durable_text_only_distinct_addresses_and_bounded_lifetime() {
    let tmp = tempfile::tempdir().unwrap();
    let store = at(&tmp);
    let p = json!({"sessionId":"x","text":"你好","files":2,"name":"private","path":"secret"});
    let (_, evt) = store.at("draft.set", &p, 10).unwrap();
    assert_eq!(evt, Some(json!({"sessionId":"x","text":"你好"})));
    assert_eq!(store.path.metadata().unwrap().mode() & 0o777, 0o600);
    let raw = fs::read_to_string(&store.path).unwrap();
    assert!(!raw.contains("secret") && !raw.contains("private"));
    let reopened = at(&tmp);
    let read = |key: &Value| reopened.at("draft.get", key, 12).unwrap().0;
    assert_eq!(read(&p)["draft"], json!({"text":"你好","files":2}));
    let project = json!({"projectId":"x","text":"new"});
    store.at("draft.set", &project, 11).unwrap();
    let too_big = json!({"sessionId":"x","text":"a".repeat(LIMIT+1)});
    assert_eq!(
        store.at("draft.set", &too_big, 12).unwrap_err()["code"],
        "too_large"
    );
    assert_eq!(read(&p)["draft"]["text"], "你好");
    assert_eq!(read(&project)["draft"]["text"], "new");
    assert!(store
        .at(
            "draft.set",
            &json!({"projectId":"x","sessionId":"x","text":""}),
            12
        )
        .is_err());
    let mut other = at(&tmp);
    other.scope = Some("different".into());
    assert_eq!(other.at("draft.get", &p, 12).unwrap().0, json!({}));
    assert_eq!(store.at("draft.get", &p, AGE + 10).unwrap().0, json!({}));
    assert_eq!(store.read().unwrap().len(), 1);
    store
        .at("draft.set", &json!({"projectId":"x","text":""}), AGE + 10)
        .unwrap();
    assert!(store.read().unwrap().is_empty());
}

#[test]
fn recent_hundred_rename_and_existing_destination_take_precedence() {
    let tmp = tempfile::tempdir().unwrap();
    let store = at(&tmp);
    for n in 0..=COUNT {
        store
            .at(
                "draft.set",
                &json!({"sessionId":n.to_string(),"text":format!("text-{n}")}),
                1,
            )
            .unwrap();
    }
    let read = |id: &str| {
        store
            .at("draft.get", &json!({"sessionId":id}), 5)
            .unwrap()
            .0
    };
    assert_eq!(store.read().unwrap().len(), COUNT);
    assert_eq!(read("0"), json!({}));
    for from in ["1", "2"] {
        store
            .at("rename", &json!({"from":from,"session":{"id":"real"}}), 4)
            .unwrap();
        assert_eq!(read(from), json!({}));
        assert_eq!(read("real")["draft"]["text"], "text-1");
    }
}

#[test]
fn unsure_is_nested_scoped_redacted_and_cleared_by_next_edit() {
    let tmp = tempfile::tempdir().unwrap();
    let store = at(&tmp);
    let key = json!({"sessionId":"s"});
    let mark = json!({"at":1_798_640_000_015u64,"images":2,"after":"anchor"});
    let mut params = json!({"sessionId":"s","text":"first","unsure":mark});
    params["unsure"]["private"] = "hidden".into();
    let (_, event) = store.request("draft.set", &params).unwrap();
    assert_eq!(event.unwrap()["unsure"], mark);
    assert_eq!(
        at(&tmp).request("draft.get", &key).unwrap().0["draft"]["unsure"],
        mark
    );
    assert!(!fs::read_to_string(&store.path).unwrap().contains("hidden"));
    for invalid in [
        json!({"at":1,"images":9}),
        json!({"at":-1,"images":0}),
        json!({"at":1,"images":0,"after":""}),
    ] {
        params["unsure"] = invalid;
        assert_eq!(
            store.request("draft.set", &params).unwrap_err()["code"],
            "denied"
        );
    }
    assert_eq!(
        store.request("draft.get", &key).unwrap().0["draft"]["unsure"],
        mark
    );
    store
        .request("draft.set", &json!({"sessionId":"s","text":"second"}))
        .unwrap();
    assert_eq!(
        store.request("draft.get", &key).unwrap().0["draft"],
        json!({"text":"second"})
    );
}

#[test]
fn closing_appends_durably_and_rolls_back_only_its_own_text() {
    let tmp = tempfile::tempdir().unwrap();
    let store = at(&tmp);
    let put = |text: &str| {
        store
            .request("draft.set", &json!({"sessionId":"s","text":text,"files":1}))
            .unwrap()
    };
    let append = |text: &str| store.request("append", &json!({"sessionId":"s","text":text}));
    let get = || {
        at(&tmp)
            .request("draft.get", &json!({"sessionId":"s"}))
            .unwrap()
            .0
    };
    put("原文");
    let (undo, event) = append("a\n\nb").unwrap();
    assert_eq!(event.unwrap()["text"], "原文\n\na\n\nb");
    assert_eq!(get()["draft"], json!({"text":"原文\n\na\n\nb","files":1}));
    put("原文\n\na\n\nb新写");
    let (_, rollback) = store.request("rollback", &undo).unwrap();
    assert_eq!(rollback.unwrap()["text"], "原文新写");
    assert_eq!(get()["draft"]["files"], 1);
    assert_eq!(append(&"a".repeat(LIMIT)).unwrap_err()["code"], "too_large");
    assert_eq!(get()["draft"]["text"], "原文新写");
    let (undo, _) = append("keep").unwrap();
    put("全新草稿");
    store.request("rollback", &undo).unwrap();
    assert_eq!(get()["draft"]["text"], "全新草稿");
}
#[test]
fn refuse_link_or_malformed_store_without_exposing_bytes() {
    let tmp = tempfile::tempdir().unwrap();
    let store = at(&tmp);
    let other = tmp.path().join("other");
    fs::write(&other, b"private").unwrap();
    std::os::unix::fs::symlink(&other, &store.path).unwrap();
    let p = json!({"sessionId":"x","text":"test"});
    for _ in 0..2 {
        assert_eq!(
            store.request("draft.set", &p).unwrap_err(),
            error("unavailable")
        );
        fs::remove_file(&store.path).unwrap();
        fs::write(&store.path, b"private").unwrap();
        fs::set_permissions(&store.path, Permissions::from_mode(0o600)).unwrap();
    }
    assert_eq!(fs::read(&other).unwrap(), b"private");
}
