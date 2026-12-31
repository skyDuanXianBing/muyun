//! The server alone owns queued text. Keep only IDs, operation flags and a
//! change fingerprint between polls; never recover text from another window.
use super::*;
use std::hash::{DefaultHasher, Hash, Hasher};

pub(super) fn method(action: &str) -> Option<&'static str> {
    match action {
        "queue.remove" => Some("transcript.queue_remove"),
        "queue.edit" => Some("transcript.queue_edit"),
        "queue.move" => Some("transcript.queue_move"),
        "queue.resume" => Some("transcript.queue_resume"),
        _ => None,
    }
}
fn reason(s: &str) -> &str {
    match s {
        "manual_input"
        | "terminal_draft"
        | "blocked"
        | "source_error"
        | "quota"
        | "stopped"
        | "binding_stale"
        | "option_gone"
        | "composer_unrecognized"
        | "uncertain"
        | "status_unknown"
        | "handoff"
        | "unavailable" => s,
        _ => "unavailable",
    }
}

pub(super) fn project(raw: &Value, methods: &Methods) -> Option<(Value, Value)> {
    if !methods.has("transcript.submit_v2") || !methods.has("transcript.controls") {
        return None;
    }
    let rows = raw["queue"].as_array()?;
    if rows.len() > 8 {
        return None;
    }
    let mut seen = HashSet::new();
    let mut snapshot = Vec::with_capacity(rows.len());
    let mut data = Vec::with_capacity(rows.len());
    for (i, q) in rows.iter().enumerate() {
        let id = string(q, "id", 256).ok()?;
        if !seen.insert(id) || q["delivery"] != "queue" {
            return None;
        }
        let client = string(q, "client_id", 128).ok()?;
        let text = string(q, "text", 65536).ok()?;
        let mutable = q["removable"] == true;
        let paused = q["paused_reason"].as_str().map(reason);
        let mut row = json!({"id":id,"clientId":client,"delivery":"queue",
            "removable":mutable && methods.has("transcript.queue_remove"),
            "editable":mutable && methods.has("transcript.queue_edit"),
            "movable":mutable && methods.has("transcript.queue_move"),
            "resumable":mutable && i==0 && paused.is_some() && methods.has("transcript.queue_resume")});
        if let Some(reason) = paused {
            row["pausedReason"] = reason.into()
        }
        let mut stamp = row.clone();
        let mut hash = DefaultHasher::new();
        text.hash(&mut hash);
        stamp["revision"] = hash.finish().into();
        snapshot.push(stamp);
        row["text"] = text.into();
        data.push(row);
    }
    Some((Value::Array(data), Value::Array(snapshot)))
}

pub(super) fn arguments(
    action: &str,
    p: &Value,
    shown: &Value,
    current: &Value,
    methods: &Methods,
) -> Response {
    let gone = || error("queue_gone");
    let id = string(p, "queueId", 256)?;
    let changed = || error("conflict");
    let (data, snapshot) = project(current, methods).ok_or_else(|| error("unavailable"))?;
    let rows = snapshot.as_array().ok_or_else(changed)?;
    let targeted = matches!(action, "queue.remove" | "queue.edit");
    // Indices and the paused head depend on the complete ordered list.
    if !targeted && shown != &snapshot {
        return Err(changed());
    }
    let index = rows.iter().position(|q| q["id"] == id).ok_or_else(gone)?;
    let item = &rows[index];
    if targeted {
        // A different row may have arrived, left, or started sending. In
        // particular a new head can become resumable without changing text.
        let flag = if action == "queue.edit" {
            "editable"
        } else {
            "removable"
        };
        let previous = shown
            .as_array()
            .and_then(|rows| rows.iter().find(|q| q["id"] == id))
            .filter(|q| q[flag] == true)
            .ok_or_else(changed)?;
        if item[flag] != true {
            return Err(gone());
        }
        // The panel may already have received a newer snapshot while the
        // page was editing. The optional echo is a precondition, not authority.
        if previous["clientId"] != item["clientId"]
            || previous["revision"] != item["revision"]
            || p.get("expectedText")
                .is_some_and(|text| text != &data[index]["text"])
        {
            return Err(changed());
        }
    }
    let mut args = json!({"queue_id":id});
    match action {
        "queue.remove" => (),
        "queue.resume" if item["resumable"] == true => (),
        "queue.edit" => {
            let text = string(p, "text", 65536)?;
            if text.trim().is_empty()
                || text.trim_start().starts_with(['/', '!', '>'])
                || text
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
            {
                return Err(error("denied"));
            }
            args["text"] = text.into();
        }
        "queue.move" if item["movable"] == true => {
            let index = p["index"]
                .as_u64()
                .filter(|&n| n < rows.len() as u64)
                .ok_or_else(gone)?;
            if rows[index as usize]["movable"] != true {
                return Err(gone());
            }
            args["index"] = index.into();
        }
        _ => return Err(gone()),
    }
    Ok(args)
}
