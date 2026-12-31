use super::*;
use std::os::unix::fs::{symlink, PermissionsExt};
fn run(method: &str, p: Value) -> Response {
    dispatch(
        &Job {
            page: 1,
            id: 1,
            method: method.into(),
            params: p,
        },
        &Tickets::default(),
        &Roots::default(),
        &|| false,
    )
}
#[test]
fn project_completion_is_relative_ignores_rules_and_never_inserts_an_alias() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("project");
    for dir in ["src", "target", ".git", "xx yy"] {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    for name in [
        "src/main.rs",
        "src/aa#bb",
        "target/main.rs",
        ".git/main.rs",
        "xx yy/main.rs",
        "src/local.rs",
    ] {
        fs::write(root.join(name), []).unwrap();
    }
    fs::write(root.join(".gitignore"), "target/\n").unwrap();
    fs::write(root.join("src/.ignore"), "local.rs\n").unwrap();
    symlink(tmp.path(), root.join("escape")).unwrap();
    let get = |q: &str| {
        directory::complete(&root, &json!({"query":q,"limit":20}), &|| false).unwrap()["items"]
            .clone()
    };
    assert_eq!(
        get("src/m"),
        json!([{"name":"main.rs","path":"src/main.rs","kind":"file","insert":"@src/main.rs"}])
    );
    assert_eq!(get("rs").as_array().unwrap().len(), 1);
    assert_eq!(get("")[0]["insert"], "@src");
    assert!(get("")
        .as_array()
        .unwrap()
        .iter()
        .all(|v| !v["path"].as_str().unwrap().contains('/')));
    assert_eq!(get("escape"), json!([]));
    assert_eq!(get("aa"), json!([]));
    assert_eq!(
        run(
            "complete.files",
            json!({"projectId":"fake","path":root,"query":"","limit":1})
        )
        .unwrap_err()["code"],
        "workspace_not_found"
    );
    assert!(directory::complete(&root, &json!({"query":"a","limit":2}), &|| true).is_err());
}
#[test]
fn resolve_prefers_document_and_preserves_positions_and_literal_names() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let project = home.join("p");
    let base = project.join("d");
    fs::create_dir_all(&base).unwrap();
    for name in [
        "p/d/a:b",
        "p/a:b",
        "p/中文 空格",
        "out.png",
        "p/d/p.png",
        "p/d/test.png",
    ] {
        fs::write(home.join(name), "not an image").unwrap()
    }
    symlink(home.join("out.png"), project.join("link.png")).unwrap();
    let tickets = Tickets::default();
    let params = json!({"base":base,"paths":["a:b","中文 空格","~/out.png","missing","link.png",base.join("p.png"),"test.png"]});
    let result = resolve(&params, Some(&project), &home, &tickets, 4).unwrap();
    let a = &result["entries"];
    assert_eq!(a[0]["path"], json!(base.join("a:b")));
    assert_eq!(a[1]["path"], json!(project.join("中文 空格")));
    assert_eq!(a[2]["path"], a[4]["path"]);
    assert!(a[2]["url"].is_null() && a[4]["url"].is_null());
    assert!(a[3].is_null());
    for i in [5, 6] {
        let key = super::super::assets::token(a[i]["url"].as_str().unwrap()).unwrap();
        assert!(tickets.take(4, key).is_none())
    }
    assert!(resolve(&json!({"paths":vec!["";101]}), None, &home, &tickets, 4).is_err())
}
#[test]
fn read_and_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("doc");
    let get = || run("files.read", json!({"path":p}));
    assert_eq!(get().unwrap_err()["code"], "not_found");
    assert_eq!(
        run("files.read", json!({"path":tmp.path()})).unwrap_err()["code"],
        "is_dir"
    );
    fs::write(&p, "你好").unwrap();
    assert_eq!(get().unwrap()["text"], "你好");
    fs::set_permissions(&p, fs::Permissions::from_mode(0o000)).unwrap();
    if unsafe { libc::geteuid() } != 0 {
        assert_eq!(get().unwrap_err()["code"], "denied")
    }
    fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
    for b in [b"\xffa", b"a\0"] {
        fs::write(&p, b).unwrap();
        assert_eq!(get().unwrap()["format"], "other")
    }
    fs::write(&p, vec![b'A'; TEXT as usize + 1]).unwrap();
    let e = get().unwrap_err();
    assert_eq!(e["code"], "too_large");
    assert_eq!(e["size"], TEXT + 1);
    assert!(run("files.read", json!({"path":"relative"})).is_err())
}
#[test]
fn media_are_one_use_bound_to_page_and_revision() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().canonicalize().unwrap().join("picture.txt");
    for (bytes, mime) in [
        (&b"%PDF-1.7"[..], "application/pdf"),
        (b"\x89PNG\r\n\x1a\n", "image/png"),
    ] {
        fs::write(&p, bytes).unwrap();
        let tickets = Tickets::default();
        let issue = || {
            read(&p, &tickets, 9).unwrap()["url"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let url = issue();
        let key = super::super::assets::token(&url).unwrap();
        assert!(!url.contains("picture"));
        assert!(tickets.take(10, key).is_none());
        assert_eq!(tickets.take(9, key).unwrap().mime, mime);
        assert!(tickets.take(9, key).is_none());
        let changed = issue();
        fs::write(&p, "<html>").unwrap();
        assert!(tickets
            .take(9, super::super::assets::token(&changed).unwrap())
            .is_none())
    }
}
#[test]
fn search_skips_ignored_trees_and_symlink_loops() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for d in ["src", "node_modules", ".git", "build"] {
        fs::create_dir(root.join(d)).unwrap();
        fs::write(root.join(d).join("match"), "").unwrap()
    }
    fs::write(root.join(".gitignore"), "node_modules/\n/build/\n").unwrap();
    symlink(root, root.join("src/again")).unwrap();
    let roots = Roots::default();
    roots.lock().unwrap().insert("p".into(), root.join("src"));
    let run = |method: &str, params: Value| {
        dispatch(
            &Job {
                page: 1,
                id: 1,
                method: method.into(),
                params,
            },
            &Tickets::default(),
            &roots,
            &|| false,
        )
    };
    let found = run(
        "files.search",
        json!({"path":root,"projectId":"p","query":"MATCH","limit":20}),
    )
    .unwrap();
    let outside = tempfile::tempdir().unwrap();
    symlink(outside.path(), root.join("escape")).unwrap();
    for method in ["files.list", "files.search"] {
        assert_eq!(
            run(method, json!({"path":root.join("escape"),"projectId":"p"})).unwrap_err()["code"],
            "denied"
        );
        assert_eq!(
            run(method, json!({"path":outside.path()})).unwrap_err()["code"],
            "denied"
        );
        assert_eq!(
            run(method, json!({"path":root,"projectId":"missing"})).unwrap_err()["code"],
            "not_found"
        );
        roots
            .lock()
            .unwrap()
            .insert("other".into(), outside.path().to_owned());
        assert_eq!(
            run(method, json!({"path":outside.path(),"projectId":"p"})).unwrap_err()["code"],
            "denied"
        );
        roots.lock().unwrap().remove("other");
    }
    assert_eq!(found["entries"].as_array().unwrap().len(), 1);
    let all = run("files.list", json!({"path":root})).unwrap();
    assert_eq!(all["entries"][0]["kind"], "dir");
    assert!(
        directory::list(root, None, 2, &|| false).unwrap()["truncated"]
            .as_bool()
            .unwrap()
    );
    assert!(directory::list(root, None, 2, &|| true).is_err())
}
#[test]
fn external_execution_is_not_a_preview() {
    let tmp = tempfile::tempdir().unwrap();
    for name in [
        "test.command",
        "a.app",
        "a.pkg",
        "a.dmg",
        "a.sh",
        "a.py",
        "a.scpt",
        "a.workflow",
        "a.webloc",
        "a.terminal",
        "a.jar",
        "a.js",
    ] {
        let p = tmp.path().join(name);
        fs::write(&p, "text").unwrap();
        assert!(reveal_only(&p).unwrap())
    }
    let p = tmp.path().join("text.md");
    fs::write(&p, "text").unwrap();
    assert!(!reveal_only(&p).unwrap());
    fs::write(&p, "#!/bin/sh").unwrap();
    assert!(reveal_only(&p).unwrap());
    fs::write(&p, "text").unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(reveal_only(&p).unwrap());
    assert_eq!(
        run("files.reveal", json!({"path":p.with_extension("missing")})).unwrap_err()["code"],
        "not_found"
    )
}
