use super::*;
use crate::history::{reader::digest, Identity};
use std::{
    fs,
    io::{BufWriter, Write},
};

struct Sample {
    entry: Entry,
    path: PathBuf,
}
impl Drop for Sample {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}
impl Sample {
    fn new(source: &'static str, n: usize, bytes: usize) -> Self {
        let dir = std::env::temp_dir().canonicalize().unwrap();
        let path = dir.join(format!(
            "herdr-paging-{}-{}-{}.jsonl",
            source,
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let entry = Entry {
            source,
            project: "fixture".into(),
            id: "session".into(),
            record: Record {
                identity: Identity {
                    account: "test".into(),
                    id: "fixture".into(),
                    locator: path.clone(),
                },
                cwd: dir.clone(),
                fingerprint: 0,
                title: String::new(),
                title_pending: false,
                updated_ms: 0,
            },
        };
        let mut file = BufWriter::new(fs::File::create_new(&path).unwrap());
        let header = if source == "pi" {
            json!({"type":"session","version":3,"id":"fixture","cwd":dir})
        } else {
            json!({"type":"session_meta","payload":{"id":"fixture","cwd":dir}})
        };
        writeln!(file, "{header}").unwrap();
        let filler = "X".repeat(bytes);
        for i in 0..n {
            let role = if i % 2 == 0 { "user" } else { "assistant" };
            let row = if source == "pi" {
                json!({"type":"message","id":i.to_string(),"parentId":i.checked_sub(1).map(|p|p.to_string()),"message":{"role":role,"content":[{"type":"image","data":filler},{"type":"text","text":i.to_string()}]}})
            } else {
                json!({"type":"response_item","payload":{"type":"message","id":i.to_string(),"role":role,"content":[{"type":"text","text":i.to_string()},{"type":"image","data":filler}]}})
            };
            writeln!(file, "{row}").unwrap();
        }
        drop(file);
        Self { entry, path }
    }
    fn open(&self) -> Result<Open> {
        let (watch, timeline) = Watch::start(&self.entry, json!({}), 20)?;
        Ok(Open {
            id: "session".into(),
            binding: "v".into(),
            watch,
            timeline,
            visible_from: usize::MAX,
        })
    }
    fn check(&self, n: usize) {
        let start = std::time::Instant::now();
        let mut view = self.open().unwrap();
        let mut req = json!({"limit":20,"sessionId":"session","binding":"v"});
        let mut page = view.page(&req, true).unwrap();
        let elapsed = start.elapsed();
        assert_eq!(page["messages"].as_array().unwrap().len(), 20);
        eprintln!(
            "{} bytes={} open_us={}",
            self.entry.source,
            self.path.metadata().unwrap().len(),
            elapsed.as_micros()
        );
        let mut next = n;
        loop {
            for row in page["messages"].as_array().unwrap().iter().rev() {
                next -= 1;
                assert_eq!(row["id"], digest(&[next.to_string().as_bytes()]));
            }
            if !page["before"].is_string() {
                break;
            }
            req["before"] = page["before"].clone();
            page = view.page(&req, false).unwrap();
        }
        assert_eq!(next, 0);
        let mut f = fs::OpenOptions::new()
            .append(true)
            .open(&self.path)
            .unwrap();
        let row = if self.entry.source == "pi" {
            json!({"type":"message","id":"new","parentId":(n-1).to_string(),"message":{"role":"user","content":"appended"}})
        } else {
            json!({"type":"event_msg","payload":{"type":"user_message","message":"appended"}})
        };
        writeln!(f, "{row}").unwrap();
        assert!(view.watch.drain(&mut view.timeline).unwrap());
        assert_eq!(
            view.timeline.rows.last().unwrap()["blocks"][0]["text"],
            "appended"
        );
    }
}
#[test]
fn compressed_pages_wrap_and_replay_across_the_suffix_without_gaps() {
    let mut sample = Sample::new("codex", 150, 128 * 1024);
    let packed = sample.path.with_extension("jsonl.zst");
    zstd::stream::copy_encode(
        fs::File::open(&sample.path).unwrap(),
        fs::File::create_new(&packed).unwrap(),
        1,
    )
    .unwrap();
    fs::remove_file(&sample.path).unwrap();
    sample.path = packed;
    let mut view = sample.open().unwrap();
    let mut req = json!({"limit":20,"sessionId":"session","binding":"v"});
    let mut remaining = 150;
    loop {
        let page = view.page(&req, remaining == 150).unwrap();
        let messages = page["messages"].as_array().unwrap();
        assert!(!messages.is_empty());
        for row in messages.iter().rev() {
            remaining -= 1;
            assert_eq!(row["id"], digest(&[remaining.to_string().as_bytes()]));
        }
        if page["before"].is_null() {
            assert_eq!(remaining, 0);
            break;
        }
        req["before"] = page["before"].clone();
    }
}

#[test]
fn long_codex_turn_defers_older_steps_without_orphaning_tool_results() {
    let sample = Sample::new("codex", 2, 0);
    let mut file = BufWriter::new(
        fs::OpenOptions::new()
            .append(true)
            .open(&sample.path)
            .unwrap(),
    );
    let count = json!({"type":"event_msg","payload":{"type":"token_count"}});
    let call = json!({"type":"response_item","payload":{"type":"function_call","name":"shell","call_id":"pair","arguments":"{}"}});
    let result = json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"pair","output":"complete"}});
    writeln!(file, "{count}\n{call}\n{count}\n{result}").unwrap();
    let filler =
        json!({"type":"response_item","payload":{"type":"reasoning","unused":"x".repeat(2048)}});
    for _ in 0..520 {
        writeln!(file, "{filler}").unwrap();
    }
    drop(file);
    let mut view = sample.open().unwrap();
    let first = view.page(&json!({"limit":60}), true).unwrap();
    assert_eq!(first["messages"].as_array().unwrap().len(), 1);
    assert_eq!(
        first["messages"][0]["blocks"][0]["calls"][0]["output"],
        "complete"
    );
    assert!(first["before"].is_string());
    let earlier = view
        .page(
            &json!({"limit":60,"sessionId":"session","binding":"v","before":first["before"]}),
            false,
        )
        .unwrap();
    assert_eq!(earlier["messages"].as_array().unwrap().len(), 2);
    assert!(earlier["before"].is_null());
}

#[test]
fn old_tool_and_diff_limits_survive_projection() {
    let text = "长".repeat(6826) + "ok";
    for source in ["pi", "codex"] {
        let mut row = if source == "pi" {
            json!({"type":"message","message":{"role":"toolResult","content":text}})
        } else {
            json!({"type":"response_item","payload":{"type":"function_call_output","output":text}})
        };
        let before = row.clone();
        local::project(&mut row);
        assert_eq!(row, before);
    }
    let mut out = Timeline::default();
    out.begin("id", false, None);
    out.call("a", "Edit", &json!({"file_path":"demo"}));
    out.original_size("a", Some(text.len() as u64));
    out.result("a", &text, false, Some(&text));
    let blocks = &out.rows[0]["blocks"];
    assert_eq!(blocks[0]["calls"][0]["output"], text);
    assert_eq!(blocks[0]["calls"][0]["truncated"], false);
    assert_eq!(blocks[1]["files"][0]["diff"], text);
    assert_eq!(blocks[1]["files"][0]["truncated"], false);
}
#[test]
fn page_boundaries_are_lossless_and_append_cursor_is_independent() {
    for source in ["pi", "codex"] {
        let mut sample = Sample::new(source, 150, 8192);
        sample.check(150);
        sample.entry.record.cwd = "/wrong".into();
        assert!(matches!(sample.open(), Err(STALE)));
        fs::remove_file(&sample.path).unwrap();
        assert!(matches!(sample.open(), Err("not_found")));
    }
}
#[test]
#[ignore = "300 MiB each; run alone with time -l"]
fn synthetic_long_sessions() {
    for source in ["pi", "codex"] {
        Sample::new(source, 2400, 128 * 1024).check(2400);
    }
}
