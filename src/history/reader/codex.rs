pub(super) mod parts;
use super::{
    bounded, regular,
    timeline::{records, text, Timeline},
    Record, Result, DOWN, MAX_BYTES, STALE,
};
use crate::history::providers::pi::ms;
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    io::Read,
    path::{Path, PathBuf},
};

pub(super) fn path(record: &Record) -> PathBuf {
    let plain = &record.identity.locator;
    if plain
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        plain.with_extension("jsonl.zst")
    } else {
        plain.clone()
    }
}

pub(super) fn read(record: &Record) -> Result<Vec<u8>> {
    let path = path(record);
    let input = regular(&path)?;
    if path.extension().is_some_and(|e| e == "zst") {
        let mut decoder =
            zstd::stream::read::Decoder::new(input.take(MAX_BYTES)).map_err(|_| DOWN)?;
        decoder.window_log_max(26).map_err(|_| DOWN)?;
        bounded(decoder)
    } else {
        bounded(input)
    }
}

pub(super) fn decode(data: &[u8], record: &Record) -> Result<Timeline> {
    let mut stream = records(data);
    let (pos, h) = stream.next().ok_or(STALE)??;
    if pos != 0
        || h["type"] != "session_meta"
        || h["payload"]["id"] != record.identity.id
        || h["payload"]["cwd"]
            .as_str()
            .is_some_and(|cwd| Path::new(cwd) != record.cwd)
    {
        return Err(STALE);
    }
    let mut out = parts::preceding(record, &h, data.len() as u64);
    apply(&mut out, stream, 0)?;
    Ok(out)
}
// A response item wraps every native pasted image in a generated pair
// of text nodes. Its event mirror has just the image nodes and prompt.
// Never strip a textual example without the actual paired image payload.
pub(super) fn image_prompt(body: &Value) -> Option<(usize, &str)> {
    let (last, mut parts) = body.as_array()?.split_last()?;
    let text = |p: &Value| matches!(p["type"].as_str(), Some("input_text" | "Text" | "text"));
    let image = |p: &Value| {
        matches!(
            p["type"].as_str(),
            Some("input_image" | "Image" | "image" | "LocalImage" | "local_image")
        )
    };
    if !text(last) {
        return None;
    }
    let mut count = 0;
    while let Some(first) = parts.first() {
        count += 1;
        if image(first) {
            parts = &parts[1..];
            continue;
        }
        let header = first["text"].as_str()?;
        if parts.len() < 3
            || !text(first)
            || !header.starts_with(&format!("<image name=[Image #{count}] path=\""))
            || !header.ends_with("\">")
            || !image(&parts[1])
            || !text(&parts[2])
            || parts[2]["text"] != "</image>"
        {
            return None;
        }
        parts = &parts[3..];
    }
    (count > 0).then_some((count, last["text"].as_str()?))
}
fn strip_chips(mut text: &str, count: usize) -> Option<&str> {
    for n in 1..=count {
        text = text.strip_prefix(&format!("[Image #{n}]"))?;
        if !text.is_empty() {
            text = text.strip_prefix(' ')?
        }
    }
    Some(text)
}

#[derive(Default)]
pub(super) struct State {
    seen: HashSet<(bool, String)>,
    calls: HashSet<String>,
    results: HashSet<String>,
    previous: Option<(bool, bool, String)>,
}
pub(super) fn apply(
    out: &mut Timeline,
    stream: impl Iterator<Item = Result<(usize, Value)>>,
    base: usize,
) -> Result<()> {
    let State {
        mut seen,
        mut calls,
        mut results,
        mut previous,
    } = std::mem::take(&mut out.codex);
    for line in stream {
        let (offset, row) = line?;
        let offset = base + offset;
        out.book.at(&row, offset);
        if row["type"] == "session_meta" {
            return Err(STALE);
        }
        out.usage.codex(&row);
        let payload = &row["payload"];
        let event = row["type"] == "event_msg";
        if !event && row["type"] != "response_item" {
            continue;
        }
        let item = if event && payload["type"] == "item_completed" {
            &payload["item"]
        } else {
            payload
        };
        let kind = item["type"].as_str().unwrap_or_default();
        let key = item["id"].as_str().map(str::to_owned).unwrap_or_else(|| {
            row["ordinal"]
                .as_u64()
                .map(|n| format!("ordinal:{n}"))
                .unwrap_or_else(|| format!("offset:{offset}"))
        });
        let ts = ms(&row["timestamp"]);
        out.tasks.codex(item, ts);
        if event && super::failure::codex(out, &key, ts, item) {
            continue;
        }
        let user = match kind {
            "UserMessage" | "user_message" => Some(true),
            "AgentMessage" | "agent_message" => Some(false),
            "message" if item["role"] == "user" => Some(true),
            "message" if item["role"] == "assistant" => Some(false),
            _ => None,
        };
        if let Some(user) = user {
            if user && crate::history::providers::codex::context::injected(&row, item) {
                continue;
            }
            if user {
                out.tasks.next_turn();
            }
            if !user {
                out.retry_succeeded();
            }
            let body = if item["content"].is_null() {
                &item["message"]
            } else {
                &item["content"]
            };
            let images = if user { image_prompt(body) } else { None };
            let prose = images.map_or_else(|| text(body), |(n, s)| format!("images:{n}:{s}"));
            // An event and a response item may mirror the same turn without sharing an id.
            // Never merge repeated words from distinct turns or consecutive same-lane rows.
            if !seen.insert((user, key.clone())) {
                continue;
            }
            if previous
                .as_ref()
                .is_some_and(|(u, ev, s)| *u == user && *ev != event && *s == prose)
            {
                previous = None;
                continue;
            }
            out.answer = None;
            out.completed_ms = None;
            previous = Some((user, event, prose));
            out.begin(&key, user, ts);
            if let Some((n, prompt)) = images {
                for (index, part) in body
                    .as_array()
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .filter(|(_, v)| {
                        matches!(
                            v["type"].as_str(),
                            Some("input_image" | "Image" | "image" | "LocalImage" | "local_image")
                        )
                    })
                    .take(n)
                {
                    out.image_part(part, index)
                }
                out.prose(strip_chips(prompt, n).unwrap_or(prompt), true);
                out.finish();
                continue;
            }
            if let Some(s) = body.as_str() {
                out.prose(s, user)
            }
            for (index, b) in body.as_array().into_iter().flatten().enumerate() {
                match b["type"].as_str() {
                    Some("input_text" | "output_text" | "text" | "Text") => {
                        out.prose(b["text"].as_str().unwrap_or_default(), user)
                    }
                    Some("input_image" | "image" | "Image" | "local_image" | "LocalImage") => {
                        out.image_part(b, index)
                    }
                    _ => out.block(json!({"type":"unknown"})),
                }
            }
            out.finish();
            continue;
        }
        let call = item["call_id"].as_str().unwrap_or(&key);
        match kind {
            "task_started" | "turn_started" | "turn_aborted" | "turn_failed" | "error"
            | "task_complete" | "turn_complete" => {
                out.answer = None;
                out.completed_ms = None;
                if event
                    && matches!(kind, "task_complete" | "turn_complete")
                    && item["error"].is_null()
                    && (item["status"].is_null() || item["status"] == "completed")
                    && !item["last_agent_message"]
                        .as_str()
                        .is_some_and(|s| s.trim().is_empty())
                    && out.rows.last().is_some_and(|r| r["role"] == "assistant")
                {
                    if let Some(turn) = item["turn_id"].as_str().filter(|v| !v.is_empty()) {
                        out.answer = Some(super::digest(&[turn.as_bytes()]));
                        out.completed_ms = ts;
                    }
                }
                previous = None;
                out.split();
            }
            "function_call" | "custom_tool_call" | "local_shell_call" => {
                if !calls.insert(call.to_owned()) {
                    continue;
                }
                let args = &item["arguments"];
                let args = if args.is_null() {
                    item["input"].clone()
                } else {
                    args.as_str()
                        .and_then(|s| serde_json::from_str(s).ok())
                        .unwrap_or_else(|| args.clone())
                };
                out.begin(&format!("call:{call}"), false, ts);
                out.call(call, item["name"].as_str().unwrap_or("shell"), &args);
            }
            "function_call_output" | "custom_tool_call_output" => {
                if results.insert(call.to_owned()) {
                    let output = text(&item["output"]);
                    out.tool_metadata(call, item);
                    out.result(
                        call,
                        &output,
                        item["is_error"] == true || item["status"] == "failed",
                        None,
                    );
                }
            }
            "CommandExecution" | "exec_command_end" => {
                if calls.insert(call.to_owned()) {
                    out.begin(&format!("call:{call}"), false, ts);
                    out.call(call, "exec_command", item);
                }
                if results.insert(call.to_owned()) {
                    out.tool_metadata(call, item);
                    out.result(
                        call,
                        &text(&item["aggregated_output"]),
                        item["status"] == "failed"
                            || item["exit_code"].as_i64().is_some_and(|n| n != 0),
                        None,
                    );
                }
            }
            "FileChange" | "patch_apply_end"
                if item["status"] != "failed" && item["success"] != false =>
            {
                if !seen.insert((false, format!("files:{call}"))) {
                    continue;
                }
                out.begin(&format!("files:{call}"), false, ts);
                for change in item["changes"].as_array().into_iter().flatten() {
                    add_file(out, change["path"].as_str(), change);
                }
                for (path, change) in item["changes"].as_object().into_iter().flatten() {
                    add_file(out, Some(path), change);
                }
                out.finish();
            }
            "context_compacted" | "ContextCompaction" => {
                out.begin(&key, false, ts);
                out.block(json!({"type":"notice","text":"上下文已压缩"}));
            }
            // No model context, encrypted content or hidden reasoning crosses the pipe.
            _ => (),
        }
    }
    out.codex = State {
        seen,
        calls,
        results,
        previous,
    };
    Ok(())
}
fn add_file(out: &mut Timeline, path: Option<&str>, change: &Value) {
    let Some(path) = path else { return };
    let diff = change["diff"]
        .as_str()
        .or_else(|| change["unified_diff"].as_str())
        .unwrap_or_default();
    if let Some(row) = out.rows.last_mut() {
        Timeline::change(row, json!(path), diff);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_images_strip_only_structural_wrapper_and_verified_chip_count() {
        let raw = json!([{"type":"input_text","text":"<image name=[Image #1] path=\"/tmp/example.png\">"},{"type":"input_image"},{"type":"input_text","text":"</image>"},{"type":"input_text","text":"[Image #1] [Image #2] user text"}]);
        let (n, text) = image_prompt(&raw).unwrap();
        assert_eq!(strip_chips(text, n), Some("[Image #2] user text"));
        assert_eq!(
            image_prompt(&json!([{"type":"input_text","text":"[Image #1] user text"}])),
            None
        );
        let mut fake = raw.clone();
        fake[1]["type"] = json!("text");
        assert_eq!(image_prompt(&fake), None);
    }
    use crate::history::Identity;
    use std::{fs, time::SystemTime};
    #[test]
    fn completion_anchor_is_not_a_prose_or_abort_signal() {
        let mut timeline = Timeline::default();
        let feed = |out: &mut Timeline, payload: Value, i: usize| {
            apply(
                out,
                std::iter::once(Ok((
                    i,
                    json!({"type":"event_msg","timestamp":1798646000000_i64,"payload":payload}),
                ))),
                0,
            )
            .expect("valid fixture");
        };
        feed(
            &mut timeline,
            json!({"type":"user_message","message":"如何入门？"}),
            1,
        );
        feed(
            &mut timeline,
            json!({"type":"agent_message","message":"先从基础开始。"}),
            2,
        );
        assert!(timeline.answer.is_none());
        feed(
            &mut timeline,
            json!({"type":"task_complete","turn_id":"a","status":"failed"}),
            3,
        );
        assert!(timeline.answer.is_none());
        feed(
            &mut timeline,
            json!({"type":"task_complete","turn_id":"a"}),
            4,
        );
        assert_eq!(timeline.answer, Some(super::super::digest(&[b"a"])));
        assert_eq!(timeline.completed_ms, Some(1798646000000_i64));
        feed(&mut timeline, json!({"type":"turn_aborted"}), 5);
        assert!(timeline.answer.is_none() && timeline.completed_ms.is_none());
        feed(
            &mut timeline,
            json!({"type":"task_complete","turn_id":"b"}),
            6,
        );
        feed(
            &mut timeline,
            json!({"type":"user_message","message":"下一步？"}),
            7,
        );
        assert!(timeline.answer.is_none());
    }

    #[test]
    fn paginated_rollouts_use_exact_decompressed_prefix_and_detect_cycles() {
        use crate::history::{reader::session_id, Identity};
        let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "desktop-prefix-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let sessions = root.join("sessions");
        fs::create_dir_all(&sessions).unwrap();
        let id = "00000000-0000-0000-0000-000000000001";
        let middle = "00000000-0000-0000-0000-000000000002";
        let end = "00000000-0000-0000-0000-000000000003";
        let a = sessions.join(format!("rollout-{id}.jsonl"));
        let b = sessions.join(format!("rollout-{id}_{middle}.jsonl"));
        let c = sessions.join(format!("rollout-{id}_{end}.jsonl"));
        let segment = |n: usize, base: Value| {
            let h = json!({"ordinal":n,"type":"session_meta","payload":{"id":id,"history_mode":"paginated","history_base":base}});
            let msg = json!({"ordinal":n+1,"type":"response_item","payload":{"type":"message","role":"user","content":format!("step-{n}")}});
            format!("{h}\n{msg}\n")
        };
        let link = |prev: &str, n: usize, size: usize| json!({"thread_id":prev,"end_ordinal_exclusive":n,"end_byte_offset":size});
        let prefix = segment(0, Value::Null);
        let second = segment(2, link(id, 2, prefix.len()));
        let third = segment(4, link(middle, 4, second.len()));
        fs::write(&a,format!("{prefix}{}\n",json!({"ordinal":2,"type":"event_msg","payload":{"type":"user_message","message":"after-boundary"}}))).unwrap();
        fs::write(
            b.with_extension("jsonl.zst"),
            zstd::encode_all(second.as_bytes(), 1).unwrap(),
        )
        .unwrap();
        fs::write(&c, &third).unwrap();
        let r = Record {
            identity: Identity {
                account: "codex".into(),
                id: id.into(),
                locator: c.clone(),
            },
            cwd: root.clone(),
            title: String::new(),
            title_pending: false,
            updated_ms: 0,
            fingerprint: 0,
        };
        assert_eq!(
            session_id("codex", &r.identity),
            session_id(
                "codex",
                &Identity {
                    locator: a.clone(),
                    ..r.identity.clone()
                }
            )
        );
        let timeline = decode(third.as_bytes(), &r).unwrap();
        assert_eq!(timeline.rows.len(), 3);
        assert_eq!(timeline.rows[0]["blocks"][0]["text"], "step-0");
        assert_eq!(timeline.rows[1]["blocks"][0]["text"], "step-2");
        assert_eq!(timeline.rows[2]["blocks"][0]["text"], "step-4");
        assert_ne!(timeline.rows[0]["id"], timeline.rows[1]["id"]);
        fs::remove_file(a).unwrap();
        for invalid in [
            third,
            segment(4, link(end, 4, 10)),
            segment(4, link(middle, 4, second.len() - 1)),
            segment(4, link(middle, 4, usize::MAX)),
        ] {
            let timeline = decode(invalid.as_bytes(), &r).unwrap();
            assert_eq!(timeline.rows.len(), 2);
            assert_eq!(timeline.rows[0]["blocks"][0]["type"], "notice");
            assert_eq!(timeline.rows[1]["blocks"][0]["text"], "step-4");
        }
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn only_context_items_are_hidden_even_across_subscription_batches() {
        let env = "<environment_context>\n<workspace_roots></workspace_roots>\n<permission_profile>fixture</permission_profile>\n</environment_context>";
        let instructions =
            "# AGENTS.md instructions for /test\n<INSTRUCTIONS>\ndemo\n</INSTRUCTIONS>";
        let message = |s: &str| json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":s}]}});
        let mut both = message(instructions);
        both["payload"]["content"]
            .as_array_mut()
            .unwrap()
            .push(json!({"type":"input_text","text":env}));
        let mut timeline = Timeline::default();
        for (offset,row) in [message(env),both,message("<turn_aborted>interrupted</turn_aborted>"),
            message("<skill><name>a</name><path>b</path></skill>"),
            message("<external_automation_run><automation_id>x</automation_id><instructions>y</instructions></external_automation_run>")].into_iter().enumerate(){
            apply(&mut timeline,[Ok((offset,row))].into_iter(),0).unwrap();
        }
        assert!(timeline.rows.is_empty());
        let actual = json!({"type":"event_msg","payload":{"type":"user_message","message":env}});
        apply(
            &mut timeline,
            [Ok((0, actual)), Ok((1, message(env)))].into_iter(),
            100,
        )
        .unwrap();
        assert_eq!(timeline.rows.len(), 1);
        assert_eq!(timeline.rows[0]["blocks"][0]["text"], env);
        let mut explicit = message(env);
        explicit["payload"]["source"] = json!("human");
        let mut assistant = message(env);
        assistant["payload"]["role"] = json!("assistant");
        for (offset, row) in [
            message("ordinary"),
            explicit,
            assistant,
            message(&format!("example: {env}")),
            message(&format!("{env}\n{env}")),
        ]
        .into_iter()
        .enumerate()
        {
            apply(&mut timeline, [Ok((offset, row))].into_iter(), 200).unwrap();
        }
        assert_eq!(timeline.rows.len(), 6);
        assert_eq!(timeline.rows[2]["blocks"][0]["text"], env);
        assert_eq!(timeline.rows[3]["role"], "assistant");
    }

    #[test]
    fn compressed_twin_and_mirrors() {
        let raw = concat!(
            r#"{"type":"session_meta","payload":{"id":"fixture"}}"#,
            "\n",
            r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"UserMessage","id":"m","content":[{"type":"text","text":"abc"}]}}}"#,
            "\n",
            r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"abc"}]}}"#,
            "\n",
            r#"{"type":"response_item","payload":{"type":"function_call","call_id":"tool","name":"read","arguments":"{}"}}"#,
            "\n",
            r#"{"type":"response_item","payload":{"type":"function_call_output","call_id":"tool","output":"ok"}}"#,
            "\n",
            r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"FileChange","id":"x","changes":[{"path":"src","diff":"-old\n+new"}]}}}"#,
            "\n",
            r#"{"type":"event_msg","payload":{"type":"task_started"}}"#,
            "\n",
            r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"abc"}]}}"#,
            "\n",
            r#"{"type":"response_item","payload":{"type":"reasoning","encrypted_content":"secret"}}"#,
            "\n",
            r#"{"type":"response_item""#
        );
        let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "desktop-zstd-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let plain = root.join("data.jsonl");
        let zst = plain.with_extension("jsonl.zst");
        let mut rec = Record {
            identity: Identity {
                id: "fixture".into(),
                account: "test".into(),
                locator: plain.clone(),
            },
            cwd: root.clone(),
            fingerprint: 0,
            title: String::new(),
            title_pending: false,
            updated_ms: 0,
        };
        fs::write(&zst, zstd::encode_all(raw.as_bytes(), 1).unwrap()).unwrap();
        let rows = decode(&read(&rec).unwrap(), &rec).unwrap().rows;
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1]["blocks"][0]["calls"][0]["output"], "ok");
        assert_eq!(rows[1]["blocks"][1]["files"][0]["removed"], 1);
        assert!(!json!(rows).to_string().contains("secret"));
        fs::write(&plain, raw).unwrap();
        fs::write(&zst, b"broken").unwrap();
        assert_eq!(rows, decode(&read(&rec).unwrap(), &rec).unwrap().rows);
        rec.identity.id = "other".into();
        assert!(decode(&read(&rec).unwrap(), &rec).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
