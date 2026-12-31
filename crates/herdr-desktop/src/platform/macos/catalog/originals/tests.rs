use super::*;
fn asset() -> Asset {
    Asset {
        mime: "image/png",
        data: vec![1, 2, 3],
    }
}
#[test]
fn ticket_is_single_use_bound_to_window_and_epoch() {
    let a = Vault::default();
    let b = Vault::default();
    let key = || {
        a.issue(0, asset()).unwrap()["url"]
            .as_str()
            .unwrap()
            .rsplit('/')
            .next()
            .unwrap()
            .to_owned()
    };
    let token = key();
    assert!(b.take(&token).is_none());
    assert!(a.take(&token).is_some());
    assert!(a.take(&token).is_none());
    let expired = key();
    a.0.lock().unwrap().tickets[0].deadline = Instant::now();
    assert!(a.take(&expired).is_none());
    let old = key();
    a.revoke();
    assert!(a.take(&old).is_none());
    assert!(a.issue(0, asset()).is_err());
}
#[test]
fn only_bound_references_no_paths_or_ranges() {
    let v = View {
        id: "s".into(),
        session: Value::Null,
        binding: "private".into(),
        public_binding: "public".into(),
        seq: 0,
        panel: Panel::default(),
    };
    let mut j = Job {
        page: 1,
        id: 1,
        method: "message.image".into(),
        params: json!({"sessionId":"s","binding":"public","messageId":"m","blockId":"b","imageRef":"r"}),
    };
    assert_eq!(parameters(&v, &j).unwrap()["binding"], "private");
    for k in [
        "path",
        "url",
        "index",
        "cursor",
        "length",
        "offset",
        "outputRef",
    ] {
        j.params[k] = "bad".into();
        assert_eq!(parameters(&v, &j).unwrap_err()["code"], "denied");
        j.params.as_object_mut().unwrap().remove(k);
    }
    j.params["binding"] = "private".into();
    assert_eq!(parameters(&v, &j).unwrap_err()["code"], "binding_stale");
}
#[test]
fn non_images_and_animated_images_are_denied() {
    for bytes in [
        b"%PDF-1.7".as_slice(),
        b"<svg></svg>",
        b"GIF89a",
        b"\x89PNG\r\n\x1a\n\0\0\0\x08acTL",
        b"RIFF1234WEBPVP8X\x01\0\0\0\x02\0",
    ] {
        assert!(images::checked(bytes.to_vec()).is_err())
    }
}
