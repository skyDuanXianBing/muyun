//! Evidence for the Codex 0.180 manual /compact operation. Never search
//! replacement_history: it contains verbatim earlier user and agent messages.
use super::{regular, Identity, Value};
use crate::history::providers::pi::ms;
use std::{
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    os::unix::fs::MetadataExt,
};

const LIMIT: u64 = 16 * 1024 * 1024;

pub(in crate::history) fn compact_receipt(
    key: &Identity,
    (dev, ino, offset): (u64, u64, u64),
    sent: i64,
    now: i64,
) -> Option<bool> {
    let mut file = regular(&key.locator).ok()?;
    let meta = file.metadata().ok()?;
    if offset == 0
        || meta.dev() != dev
        || meta.ino() != ino
        || meta.len() < offset
        || meta.len() - offset > LIMIT
    {
        return None;
    }
    if meta.len() == offset {
        return Some(false);
    }
    let mut head = Vec::new();
    BufReader::new((&mut file).take(2 * 1024 * 1024))
        .read_until(b'\n', &mut head)
        .ok()?;
    let header: Value = serde_json::from_slice(&head).ok()?;
    if header["type"] != "session_meta"
        || header["payload"]["id"] != key.id
        || offset < head.len() as u64
    {
        return None;
    }
    file.seek(SeekFrom::Start(offset - 1)).ok()?;
    let mut data = Vec::new();
    file.take(meta.len() - offset + 1)
        .read_to_end(&mut data)
        .ok()?;
    let tail = data.strip_prefix(b"\n")?;
    let mut turn = None;
    let mut replaced = false;
    let mut previous = sent;
    for line in tail.split_inclusive(|b| *b == b'\n') {
        if !line.ends_with(b"\n") {
            return Some(false);
        }
        let row: Value = serde_json::from_slice(line).ok()?;
        let ts = ms(&row["timestamp"])?;
        if ts < previous || ts > now {
            return None;
        }
        previous = ts;
        let p = &row["payload"];
        let ty = row["type"].as_str()?;
        if turn.is_none() {
            if ty != "event_msg" || p["type"] != "task_started" {
                return None;
            }
            turn = Some(p["turn_id"].as_str().filter(|s| !s.is_empty())?.to_owned());
            continue;
        }
        let id = turn.as_deref()?;
        if p.get("turn_id").is_some_and(|v| v != id)
            || p.get("thread_id").is_some_and(|v| v != &key.id)
        {
            return None;
        }
        match (ty, p["type"].as_str()) {
            ("compacted", _) if !replaced => {
                let usage = &p["latest_token_usage_record"];
                if usage["turn_id"] != id
                    || usage["thread_id"] != key.id
                    || !p["replacement_history"].is_array()
                    || p["compaction_response_id"]
                        .as_str()
                        .is_none_or(str::is_empty)
                {
                    return None;
                }
                replaced = true;
            }
            ("event_msg", Some("item_completed"))
                if replaced
                    && p["turn_id"] == id
                    && p["thread_id"] == key.id
                    && p["item"]["type"] == "ContextCompaction"
                    && p["error"].is_null() =>
            {
                return Some(true)
            }
            ("world_state" | "turn_context" | "token_usage_record", _)
            | ("event_msg", Some("thread_settings_applied" | "token_count")) => (),
            // A second turn, normal message, failure or any unrelated item
            // ends this attempt. Never continue searching for a later success.
            _ => return None,
        }
    }
    Some(false)
}
