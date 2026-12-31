use super::*;
fn fetch(r: &mut Reader, p: &Value) -> Result<Value> {
    let task = r.request("transcript.original", p)?;
    for _ in 0..500 {
        let v = r.request(
            "transcript.take",
            &json!({"sessionId":p["sessionId"],"binding":p["binding"],"task":task["task"]}),
        )?;
        if v["pending"] != true {
            return Ok(v);
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    Err("timeout")
}
#[test]
fn image_in_cold_page_survives_append_not_replacement() {
    let f = Fixture::new();
    let data = "YQ==";
    f.append(json!({"type":"message","id":"b","parentId":"a","message":{"role":"user","content":[{"type":"image","data":data,"originalBytes":999},{"type":"image","path":"/not-readable","originalBytes":999}]}}));
    for i in 0..65 {
        f.append(json!({"type":"message","id":i.to_string(),"message":{"role":"user","content":"filler"},"unused":"z".repeat(9000)}));
    }
    let (mut r, id) = f.reader();
    let mut v = r
        .request("transcript.read", &json!({"sessionId":id,"limit":15}))
        .unwrap();
    let bind = v["binding"].clone();
    while v["before"].is_string() {
        v = r
            .request(
                "transcript.read",
                &json!({"sessionId":id,"binding":bind,"before":v["before"],"limit":15}),
            )
            .unwrap()
    }
    let row = &v["messages"][1];
    let b = &row["blocks"][0];
    assert_eq!(b["originalBytes"], 1);
    assert!(b["imageRef"].is_string());
    assert!(row["blocks"][1]["imageRef"].is_null());
    let params = json!({"sessionId":id,"binding":bind,"messageId":row["id"],"blockId":b["id"],"ref":b["imageRef"],"image":true});
    for k in ["messageId", "blockId", "ref", "image"] {
        let mut p = params.clone();
        p[k] = "bad".into();
        assert_eq!(fetch(&mut r, &p), Err("denied"))
    }
    f.append(json!({"type":"message","id":"live","message":{"role":"user","content":"tail"}}));
    assert_eq!(fetch(&mut r, &params).unwrap()["data"], data);
    let copy = f.root.join("new");
    fs::copy(&f.path, &copy).unwrap();
    fs::rename(copy, &f.path).unwrap();
    assert_eq!(fetch(&mut r, &params), Err("history_stale"));
}
#[test]
fn tool_images_keep_exact_slots_and_cap_per_call() {
    let f = Fixture::new();
    f.append(json!({"type":"message","id":"b","parentId":"a","message":{"role":"assistant","content":[{"type":"toolCall","id":"1","name":"read"}]}}));
    let mut content = vec![json!({"type":"text","text":"ok"})];
    for i in 0..10 {
        content.push(json!({"type":"image","data":if i==3{"Yg=="}else{"YQ=="}}));
    }
    f.append(json!({"type":"message","id":"r","message":{"role":"toolResult","toolCallId":"1","content":content}}));
    let (mut r, id) = f.reader();
    let v = r
        .request("transcript.read", &json!({"sessionId":id,"limit":10}))
        .unwrap();
    let row = &v["messages"][1];
    let block = &row["blocks"][0];
    let c = &block["calls"][0];
    assert_eq!(c["images"].as_array().unwrap().len(), 8);
    assert_eq!(c["moreImages"], 2);
    assert_eq!(c["output"], "ok");
    assert!(c["outputRef"].is_null());
    let p = json!({"sessionId":id,"binding":v["binding"],"messageId":row["id"],"blockId":block["id"],"ref":c["images"][3]["imageRef"],"image":true});
    assert_eq!(fetch(&mut r, &p).unwrap()["data"], "Yg==");
}
#[test]
fn output_is_utf8_cursor_scoped_and_retryable() {
    let f = Fixture::new();
    let full = "长".repeat(27000);
    f.append(json!({"type":"message","id":"b","parentId":"a","message":{"role":"assistant","content":[{"type":"toolCall","id":"1","name":"read"},{"type":"toolCall","id":"2","name":"read"}]}}));
    for i in 1..=2 {
        f.append(json!({"type":"message","id":format!("r{i}"),"message":{"role":"toolResult","toolCallId":i.to_string(),"content":[{"type":"text","text":full}]}}));
    }
    let (mut r, id) = f.reader();
    let v = r
        .request("transcript.read", &json!({"sessionId":id,"limit":10}))
        .unwrap();
    let row = &v["messages"][1];
    let b = &row["blocks"][0];
    let mut p = json!({"sessionId":id,"binding":v["binding"],"messageId":row["id"],"blockId":b["id"],"ref":b["calls"][0]["outputRef"],"image":false});
    let first = fetch(&mut r, &p).unwrap();
    assert_eq!(first["totalBytes"], full.len());
    assert!(first["text"].as_str().unwrap().len() <= 65536);
    p["cursor"] = first["next"].clone();
    let last = fetch(&mut r, &p).unwrap();
    assert_eq!(fetch(&mut r, &p).unwrap(), last);
    assert_eq!(
        first["text"].as_str().unwrap().to_string() + last["text"].as_str().unwrap(),
        full
    );
    p["ref"] = b["calls"][1]["outputRef"].clone();
    assert_eq!(fetch(&mut r, &p), Err("denied"));
    r.request("transcript.unsubscribe", &p).unwrap();
    assert_eq!(fetch(&mut r, &p), Err(STALE));
}
