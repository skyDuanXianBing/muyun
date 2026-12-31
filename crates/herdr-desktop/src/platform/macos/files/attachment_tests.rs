use super::*;
#[test]
fn message_limits_are_enforced_before_any_write() {
    let valid = json!({"mime":"image/webp","size":MAX_BYTES});
    assert!(verify_batch(&vec![valid.clone(); 4]).is_ok());
    assert_eq!(
        verify_batch(&vec![valid; 5]).unwrap_err()["code"],
        "too_large"
    );
    assert_eq!(
        verify_batch(&vec![json!({"mime":"image/png","size":1}); 9]).unwrap_err()["code"],
        "too_large"
    );
    assert_eq!(
        verify_batch(&[json!({"mime":"application/pdf","size":10})]).unwrap_err()["code"],
        "unsupported_type"
    );
    assert_eq!(limits()["maxTotalBytes"], 83886080);
}
fn upload(name: &str, data: &[u8]) -> Input {
    Input::Data(
        json!({"name":name,"mime":"image/jpeg","data":STANDARD.encode(data),"path":"/ignored"}),
    )
}

#[test]
fn opaque_private_preview_then_discard_expires_the_id() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = Store::new(&tmp.path().join("attachments")).unwrap();
    let tickets = Tickets::default();
    let bytes = b"\x89PNG\r\n\x1a\n";
    let a = store
        .import(upload("浮动截图.png", bytes), 42, &tickets)
        .unwrap()["files"][0]
        .clone();
    let id = a["id"].as_str().unwrap();
    assert!(a.get("path").is_none());
    let f = store.get(id).unwrap();
    assert_eq!(f["mime"], "image/png");
    let path = PathBuf::from(f["path"].as_str().unwrap());
    assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o600);
    assert_eq!(
        path.parent().unwrap().metadata().unwrap().mode() & 0o777,
        0o700
    );
    assert_eq!(path.extension().unwrap(), "png");
    let key = crate::platform::macos::assets::token(a["url"].as_str().unwrap()).unwrap();
    assert!(tickets.take(41, key).is_none());
    assert_eq!(tickets.take(42, key).unwrap().data, bytes);
    assert!(tickets.take(42, key).is_none());
    store.items.remove(id);
    assert!(!path.exists());
    assert_eq!(store.get(id).unwrap_err()["code"], "attachment_expired");
    drop(store);
    assert!(!path.parent().unwrap().exists());
}
#[test]
fn picker_rolls_back_if_any_path_is_invalid_and_rechecks_identity() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = Store::new(&tmp.path().join("attachments")).unwrap();
    let tickets = Tickets::default();
    let p = tmp.path().join("hello.md");
    fs::write(&p, b"hello").unwrap();
    let link = tmp.path().join("link");
    std::os::unix::fs::symlink(&p, &link).unwrap();
    assert!(store
        .import(Input::Picked(vec![p.clone(), link]), 1, &tickets)
        .is_err());
    assert!(store.items.is_empty());
    assert_eq!(fs::read_dir(store.root.path()).unwrap().count(), 1);
    let a = store.import(Input::Picked(vec![p]), 1, &tickets).unwrap()["files"][0].clone();
    assert!(a.get("url").is_none());
    let id = a["id"].as_str().unwrap();
    let path = store.items[id].file.path();
    fs::remove_file(path).unwrap();
    fs::write(path, b"world").unwrap();
    assert_eq!(store.get(id).unwrap_err()["code"], "attachment_expired");
}
#[test]
fn active_stores_survive_other_instances_but_abandoned_files_do_not() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().join("attachments");
    let one = Store::new(&base).unwrap();
    let abandoned = base.join("draft-crash");
    fs::create_dir(&abandoned).unwrap();
    fs::write(abandoned.join(".active"), []).unwrap();
    let other = base.join("unrelated");
    fs::write(&other, []).unwrap();
    let _two = Store::new(&base).unwrap();
    assert!(one.root.path().exists() && other.exists() && !abandoned.exists());
}
#[test]
fn size_mime_names_and_forged_inputs_are_checked() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = Store::new(&tmp.path().join("attachments")).unwrap();
    let tickets = Tickets::default();
    for bad in [
        upload("a.png", b"not image"),
        upload("a.txt", &[0, 1]),
        upload("../file", b"x"),
        Input::Data(json!({"name":"x","data":"!"})),
    ] {
        assert!(store.import(bad, 1, &tickets).is_err());
    }
    let p = tmp.path().join("big.txt");
    File::create(&p)
        .unwrap()
        .set_len((MAX_BYTES + 1) as u64)
        .unwrap();
    assert_eq!(
        store
            .import(Input::Picked(vec![p]), 1, &tickets)
            .unwrap_err()["code"],
        "too_large"
    );
    assert!(ids(&json!([{"path":"bad"}])).is_err());
    let bytes = vec![b'a'; MAX_BYTES];
    let input = upload("limit.txt", &bytes);
    let a = store.import(input, 1, &tickets).unwrap()["files"][0].clone();
    assert_eq!(a["size"], MAX_BYTES);
    assert!(a.get("url").is_none());
}
