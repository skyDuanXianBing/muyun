use super::*;
use std::os::unix::fs::symlink;
use std::process::Command;

fn fixture() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    git(root, &["init", "-b", "main"]);
    fs::write(root.join("a"), "one\n").unwrap();
    fs::write(root.join(".gitignore"), "ignored\n").unwrap();
    git(root, &["add", "."]);
    git(
        root,
        &[
            "-c",
            "user.name=fixture",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-m",
            "base",
        ],
    );
    tmp
}
fn git(root: &Path, args: &[&str]) {
    assert!(Command::new("/usr/bin/git")
        .current_dir(root)
        .env_clear()
        .env("HOME", root)
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(args)
        .output()
        .unwrap()
        .status
        .success())
}
fn query(root: &Path, method: &str, mut row: Value) -> Response {
    let roots = Roots::default();
    roots
        .lock()
        .unwrap()
        .insert("p".into(), root.canonicalize().unwrap());
    row["projectId"] = "p".into();
    run(&roots, method, &row, &|| false)
}
fn snapshot(root: &Path) -> Value {
    query(root, "changes.list", json!({})).unwrap()
}
#[test]
fn both_sides_and_untracked_diff_are_versioned_and_index_is_not_touched() {
    let tmp = fixture();
    let root = tmp.path();
    fs::write(root.join("a"), "two\n").unwrap();
    git(root, &["add", "a"]);
    fs::write(root.join("a"), "three\n").unwrap();
    fs::write(root.join("line\nbreak"), "text\n").unwrap();
    fs::write(root.join("ignored"), "no").unwrap();
    let index = root.join(".git/index");
    let before = revision(&index.metadata().unwrap());
    let state = snapshot(root);
    assert_eq!(state["total"], 3);
    assert_eq!(state["files"].as_array().unwrap().len(), 3);
    assert_eq!(state["branch"], "main");
    let rows = &state["files"];
    for (i, expected) in ["+two", "+three", "+text"].into_iter().enumerate() {
        let result = query(root, "changes.diff", rows[i].clone()).unwrap();
        let diff = result["diff"].as_str().unwrap();
        assert!(diff.starts_with("@@ ") && diff.contains(expected));
    }
    assert_eq!(before, revision(&index.metadata().unwrap()));
    fs::write(root.join("a"), "four\n").unwrap();
    assert_eq!(
        query(root, "changes.diff", rows[1].clone()).unwrap_err()["code"],
        "changes_stale"
    );
}
#[test]
fn scope_rename_binary_and_links() {
    let tmp = fixture();
    let root = tmp.path();
    git(root, &["mv", "a", "b c"]);
    fs::create_dir(root.join("inner")).unwrap();
    fs::write(root.join("inner/blob"), [0, 1, 2, 0]).unwrap();
    symlink(root.join(".git/config"), root.join("inner/alias")).unwrap();
    let all = snapshot(root);
    assert_eq!(all["files"][0]["from"], "a");
    let inner = root.join("inner");
    let state = snapshot(&inner);
    assert_eq!(state["total"], 2);
    assert_eq!(state["outsideTotal"], 1);
    assert!(query(
        &inner,
        "changes.unstage",
        json!({"items":[all["files"][0]]})
    )
    .is_err());
    assert!(query(
        &inner,
        "changes.revert",
        json!({"confirm":true,"items":[all["files"][0]]})
    )
    .is_err());
    assert_eq!(snapshot(root)["files"][0]["status"], "renamed");
    assert_eq!(state["files"][0]["path"], "alias");
    assert!(state["files"][0].get("file").is_none());
    assert!(query(&inner, "changes.diff", state["files"][0].clone()).is_err());
    assert_eq!(
        query(&inner, "changes.diff", state["files"][1].clone()).unwrap()["binary"],
        true
    );
    assert!(!list::local(&inner, "../a"));
}
#[test]
fn restore_needs_confirmation_checks_every_version_and_preserves_index() {
    let tmp = fixture();
    let root = tmp.path();
    fs::write(root.join("a"), "staged").unwrap();
    git(root, &["add", "a"]);
    fs::write(root.join("a"), "unstaged").unwrap();
    fs::write(root.join("untracked"), "text").unwrap();
    let state = snapshot(root);
    let rows = &state["files"];
    let revert = |items: Value, confirm: Value| {
        query(
            root,
            "changes.revert",
            json!({"items":items,"confirm":confirm}),
        )
    };
    assert_eq!(
        revert(json!([rows[1]]), json!("true")).unwrap_err()["code"],
        "needs_confirm"
    );
    assert_eq!(
        revert(json!([rows[0]]), json!(true)).unwrap_err()["code"],
        "unsupported"
    );
    fs::write(root.join("untracked"), "changed").unwrap();
    assert_eq!(
        revert(json!([rows[1], rows[2]]), json!(true)).unwrap_err()["code"],
        "changes_stale"
    );
    assert_eq!(fs::read(root.join("a")).unwrap(), b"unstaged");
    assert_eq!(
        revert(json!([rows[1]]), json!(true)).unwrap()["failed"],
        json!([])
    );
    assert_eq!(fs::read(root.join("a")).unwrap(), b"staged");
    assert_eq!(snapshot(root)["files"][0]["area"], "staged");
}
#[test]
fn failed_trash_has_no_permanent_delete_fallback() {
    let tmp = fixture();
    let root = tmp.path().canonicalize().unwrap();
    let path = root.join("only");
    fs::write(&path, "content").unwrap();
    let row = &snapshot(&root)["files"][0];
    let result = write::restore(&Git::new(&root, &|| false), &[row], |p| {
        assert_eq!(p, path);
        Err(error("denied"))
    })
    .unwrap();
    assert_eq!(result["failed"], json!([{"path":"only","code":"denied"}]));
    assert_eq!(fs::read(path).unwrap(), b"content");
}
#[test]
fn stage_and_unstage_only_verified_paths_and_never_require_confirm() {
    let tmp = fixture();
    let root = tmp.path();
    fs::write(root.join("a"), "changed").unwrap();
    fs::write(root.join(":(glob)*"), "literal").unwrap();
    let rows = snapshot(root)["files"].clone();
    let lock = root.join(".git/index.lock");
    fs::write(&lock, []).unwrap();
    assert_eq!(
        query(root, "changes.stage", json!({"items":rows})).unwrap_err()["code"],
        "git_locked"
    );
    fs::remove_file(lock).unwrap();
    fs::write(root.join(":(glob)*"), "different").unwrap();
    assert_eq!(
        query(root, "changes.stage", json!({"items":rows})).unwrap_err()["code"],
        "changes_stale"
    );
    let rows = snapshot(root)["files"].clone();
    assert_eq!(rows[0]["area"], "unstaged");
    assert_eq!(rows[1]["area"], "untracked");
    query(root, "changes.stage", json!({"items":[rows[1]]})).unwrap();
    let rows = snapshot(root)["files"].clone();
    let staged: Vec<_> = rows
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["area"] == "staged")
        .collect();
    assert_eq!(staged.len(), 1);
    assert_eq!(staged[0]["path"], ":(glob)*");
    query(root, "changes.unstage", json!({"items":staged})).unwrap();
    assert_eq!(snapshot(root)["files"][1]["area"], "untracked");
    assert_eq!(fs::read_to_string(root.join("a")).unwrap(), "changed");
}
#[test]
fn unborn_repository_and_renames_round_trip() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    git(root, &["init", "-b", "main"]);
    fs::write(root.join("first"), "first").unwrap();
    for method in ["changes.stage", "changes.unstage"] {
        let rows = snapshot(root)["files"].clone();
        query(root, method, json!({"items":rows})).unwrap();
    }
    assert_eq!(snapshot(root)["files"][0]["area"], "untracked");
    let other = fixture();
    let root = other.path();
    git(root, &["mv", "a", "b"]);
    let rows = snapshot(root)["files"].clone();
    query(root, "changes.unstage", json!({"items":rows})).unwrap();
    assert_eq!(snapshot(root)["total"], 2);
    assert!(!root.join("a").exists() && root.join("b").exists());
}
#[test]
fn watch_replaces_target_and_closing_revokes_queued_events() {
    let tmp = fixture();
    let root = tmp.path().canonicalize().unwrap();
    let roots = Roots::default();
    roots.lock().unwrap().insert("p".into(), root.clone());
    let (out, rx) = mpsc::sync_channel(8);
    let changes = Changes::start(roots, Arc::new(AtomicU64::new(1)), out);
    let request = |id, method: &str, value: Value| {
        assert!(changes.submit(Job {
            page: 1,
            id,
            method: method.into(),
            params: json!({"projectId":value})
        }));
        assert!(
            matches!(rx.recv_timeout(Duration::from_secs(4)),Ok(Delivery::Reply(1,i,Ok(_))) if i==id)
        );
    };
    request(1, "changes.watch", "p".into());
    request(2, "changes.list", "p".into());
    fs::write(root.join("a"), "two").unwrap();
    let Delivery::Changes(1, id, data) = rx.recv_timeout(Duration::from_secs(5)).unwrap() else {
        panic!("missing event")
    };
    assert_eq!(id, changes.active());
    assert_eq!(data, json!({"projectId":"p"}));
    request(3, "changes.watch", Value::Null);
    assert_ne!(id, changes.active());
}
#[test]
fn ignores_repository_helpers_and_honours_cancellation() {
    let tmp = fixture();
    let root = tmp.path();
    git(root, &["config", "core.fsmonitor", "touch marker"]);
    git(root, &["config", "diff.external", "touch marker"]);
    fs::write(root.join("a"), "two").unwrap();
    let row = snapshot(root)["files"][0].clone();
    assert!(query(root, "changes.diff", row).is_ok());
    git(root, &["config", "filter.x.clean", "touch marker"]);
    assert!(query(root, "changes.list", json!({})).is_err());
    assert!(!root.join("marker").exists());
    assert!(Git::new(root, &|| true).probe().is_err());
}
