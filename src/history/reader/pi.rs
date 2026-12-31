use super::{
    timeline::{records, text, Timeline},
    Record, Result, LARGE, STALE,
};
use crate::history::providers::pi::ms;
use serde_json::{json, Value};
use std::collections::HashMap;

/// Only follow the saved leaf. A sibling's prompts, tool results and suggestions
/// are not part of this conversation even when they occur later in the file.
pub(super) fn decode(data: &[u8], record: &Record) -> Result<Timeline> {
    let mut lines = records(data);
    let (pos, header) = lines.next().ok_or(STALE)??;
    if pos != 0
        || header["type"] != "session"
        || header["version"] != 3
        || header["id"] != record.identity.id
        || header["cwd"].as_str().map(std::path::Path::new) != Some(record.cwd.as_path())
    {
        return Err(STALE);
    }
    let mut nodes = HashMap::new();
    let mut leaf = None;
    for item in lines {
        let (offset, row) = item?;
        if row["type"] == "session" {
            return Err(STALE);
        }
        let Some(id) = row["id"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() < 512)
        else {
            continue;
        };
        if nodes.len() >= 200_000 {
            return Err(LARGE);
        }
        if nodes.contains_key(id) {
            continue;
        }
        let parent = if row.get("parentId").is_none() {
            leaf.clone()
        } else {
            row["parentId"].as_str().map(str::to_owned)
        };
        nodes.insert(id.to_owned(), (offset, parent));
        leaf = Some(id.to_owned());
    }
    let mut chain = vec![];
    while let Some(id) = leaf {
        let (offset, parent) = nodes.remove(&id).ok_or(STALE)?;
        chain.push((offset, id));
        leaf = parent;
    }
    let mut out = Timeline::default();

    for (offset, id) in chain.into_iter().rev() {
        let (_, row) = records(&data[offset..]).next().ok_or(STALE)??;
        apply(&mut out, id, &row, offset);
    }
    Ok(out)
}
#[derive(Default)]
pub(super) struct State {
    prior: HashMap<String, usize>,
    last_user: Option<usize>,
    leaf: Option<String>,
}
pub(super) fn append(out: &mut Timeline, data: &[u8], base: usize) -> Result<()> {
    for entry in records(data) {
        let (offset, row) = entry?;
        if row["type"] == "session" {
            return Err(STALE);
        }
        let Some(id) = row["id"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() < 512)
        else {
            continue;
        };
        if out.pi.prior.contains_key(id) {
            continue;
        }
        if out.pi.prior.len() >= 200_000 {
            return Err(LARGE);
        }
        // A branch change invalidates the old page anchors. Rebuild from the saved leaf.
        if row.get("parentId").is_some() && row["parentId"].as_str() != out.pi.leaf.as_deref() {
            return Err(STALE);
        }
        apply(out, id.to_owned(), &row, base + offset);
    }
    Ok(())
}
pub(super) fn apply(out: &mut Timeline, id: String, row: &Value, offset: usize) {
    out.usage.pi(row);
    out.tasks.pi(row);
    let ts = ms(&row["timestamp"]);
    match row["type"].as_str() {
        Some("session_info") => {
            if let Some(name) = row["name"].as_str() {
                out.title = crate::history::title::name(name).or_else(|| {
                    out.rows.iter().find(|r| r["role"] == "user").map(|r| {
                        crate::history::title::first_sentence(
                            r["blocks"][0]["text"].as_str().unwrap_or_default(),
                        )
                    })
                });
            }
        }
        Some("custom") if row["customType"] == "prompt-suggest/v1" => {
            let d = &row["data"];
            if let (Some(key), Some(s), Some(after)) = (
                d["id"].as_str(),
                d["text"].as_str(),
                d["afterEntryId"].as_str(),
            ) {
                if key.len() <= 256
                    && !s.trim().is_empty()
                    && s.len() <= 64 * 1024
                    && out.pi.prior.contains_key(after)
                    && out.pi.last_user.is_none_or(|i| i <= out.pi.prior[after])
                {
                    out.suggestion = Some(json!({"id":key,"text":s}));
                }
            }
        }
        Some("message") => {
            let body = &row["message"];
            if body["role"] == "user" {
                out.pi.last_user = Some(offset);
            }
            out.book.at(row, offset);
            message(out, &id, body, ts);
        }
        Some("branch_summary" | "compaction") => {
            out.split();
            out.begin(&id, false, ts);
            out.split();
            out.block(json!({"type":"notice","text":if row["type"]=="compaction"{"上下文已压缩"}else{"会话已切换分支"}}));
        }
        _ => (),
    }
    out.pi.leaf = Some(id.clone());
    out.pi.prior.insert(id, offset);
}

fn prose(out: &mut Timeline, text: &str, user: bool) {
    if !user {
        return out.prose(text, false);
    }
    let (count, body) = crate::history::title::photo_text(text);
    for path in text.lines().take(count) {
        out.staged_image(path)
    }
    out.prose(body, true)
}
fn message(out: &mut Timeline, id: &str, m: &Value, ts: Option<i64>) {
    let user = m["role"] == "user";
    let content = &m["content"];
    if m["role"] == "toolResult" {
        out.tool_metadata(m["toolCallId"].as_str().unwrap_or_default(), m);
        out.result(
            m["toolCallId"].as_str().unwrap_or_default(),
            &text(content),
            m["isError"] == true,
            m["details"]["diff"].as_str(),
        );
        return;
    }
    if !user && m["role"] != "assistant" {
        return;
    }
    if !user {
        if m["stopReason"] == "error" {
            if m["willRetry"] != true && m["retrying"] != true {
                out.failure(id, ts, m["errorMessage"].as_str().unwrap_or_default());
            }
            return;
        }
        out.retry_succeeded();
    }
    out.begin(id, user, ts);
    if let Some(s) = content.as_str() {
        prose(out, s, user);
    }
    for (index, item) in content.as_array().into_iter().flatten().enumerate() {
        match item["type"].as_str() {
            Some("text") => prose(out, item["text"].as_str().unwrap_or_default(), user),
            Some("image") => out.image_part(item, index),
            Some("toolCall") if !user => out.call(
                item["id"].as_str().unwrap_or_default(),
                item["name"].as_str().unwrap_or_default(),
                &item["arguments"],
            ),
            Some("thinking" | "redacted_thinking") => (),
            _ => out.block(json!({"type":"unknown"})),
        }
    }
    out.finish();
}
