//! Only the bound reader owns measured context and quota. Live controls
//! still own actions and pickers; neither refresh may erase the other.
use super::*;

// The transcript identifies the last answering model, not a permission
// to change it. Never invent a picker, replace a live current selection,
// or infer a family from an arbitrary substring of a provider model ID.
pub(super) fn recorded_model(controls: &mut Value, model: &Value) -> Option<Value> {
    let raw = model.as_str()?;
    let picker = controls.get_mut("model")?;
    if !picker["current"].is_null() || !picker["currentLabel"].is_null() {
        return None;
    }
    let options = picker["options"].as_array()?;
    let mut exact = options.iter().filter(|o| o["id"] == raw);
    if let Some(option) = exact.next() {
        if exact.next().is_some() {
            return None;
        }
        let old = picker.clone();
        picker["current"] = option["id"].clone();
        return Some(old);
    }
    let native = raw.strip_prefix("claude-")?;
    let (family, version) = native.split_once('-')?;
    let label = match family {
        "opus" => "Opus",
        "sonnet" => "Sonnet",
        "fable" => "Fable",
        "haiku" => "Haiku",
        _ => return None,
    };
    let mut parts = version.split('-');
    let number = |v: &str| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit());
    let major = parts.next().filter(|v| number(v) && v.len() <= 2)?;
    let mut name = format!("{label} {major}");
    if let Some(minor) = parts.next() {
        if !number(minor) {
            return None;
        }
        if minor.len() <= 2 {
            name.push('.');
            name.push_str(minor);
            if parts
                .next()
                .is_some_and(|date| date.len() != 8 || !number(date))
            {
                return None;
            }
        } else if minor.len() != 8 {
            return None;
        }
    }
    if parts.next().is_some() {
        return None;
    }
    let mut matches = options.iter().filter(|o| {
        o["label"]
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case(&name))
    });
    let original = picker.clone();
    let selected = matches
        .next()
        .filter(|_| matches.next().is_none())
        .and_then(|o| o["id"].as_str())
        .map(str::to_owned);
    if let Some(id) = selected {
        picker["current"] = id.into();
    } else {
        // A retired model is still useful evidence, never an alias for
        // today's default or a reason to overwrite a live option label.
        picker["current"] = raw.into();
        picker["currentLabel"] = name.into();
    }
    Some(original)
}

fn count(v: &Value) -> Option<u64> {
    v.as_u64()
        .filter(|n| (1..=9_007_199_254_740_991).contains(n))
}
pub(super) fn merge(controls: &mut Value, reader: &Value) {
    if reader["can"]["tasks"] == true {
        controls["can"]["tasks"] = true.into();
    } else if let Some(can) = controls["can"].as_object_mut() {
        can.remove("tasks");
    }
    if let Some(used) = count(&reader["usage"]["used"]) {
        controls["usage"] = json!({"used":used});
        if let Some(total) = count(&reader["usage"]["total"]).filter(|n| *n >= used) {
            controls["usage"]["total"] = total.into();
        }
    }
    let quota: Vec<_> = reader["quota"]
        .as_array()
        .into_iter()
        .flatten()
        .take(8)
        .filter_map(|q| {
            let id = string(q, "id", 64).ok()?;
            let label = string(q, "label", 128).ok()?;
            let mut out = json!({"id":id,"label":label});
            if let Some(n) = q["percent"].as_f64().filter(|n| (0.0..=100.0).contains(n)) {
                out["percent"] = n.into();
            }
            if let Ok(v) = string(q, "value", 128) {
                out["value"] = v.into();
            }
            if out["value"].is_null() && out["percent"].is_null() {
                return None;
            }
            if let Some(ms) = count(&q["resetsAt"]).filter(|n| *n <= 253402300799999) {
                out["resetsAt"] = ms.into();
            }
            Some(out)
        })
        .collect();
    if !quota.is_empty() {
        controls["quota"] = Value::Array(quota);
    }
}

// Retain the reader's original measurement separately: a changed or
// missing live model must never inherit the previous model's context limit.
pub(super) fn add_window(controls: &mut Value, window: &Value) {
    let Some(used) = count(&controls["usage"]["used"]) else {
        return;
    };
    let Some(total) = count(&window["total"]).filter(|n| *n >= used) else {
        return;
    };
    controls["usage"]["total"] = total.into();
    if window["approximate"] == true {
        controls["usage"]["approximate"] = true.into();
    }
}
pub(super) fn tasks(raw: &Value, enabled: bool) -> Value {
    if !enabled {
        return json!([]);
    }
    let rows: Vec<_> = raw
        .as_array()
        .into_iter()
        .flatten()
        .take(128)
        .filter_map(|row| {
            let id = string(row, "id", 64).ok()?;
            if id.len() != 64
                || !id.bytes().all(|c| c.is_ascii_hexdigit())
                || string(row, "title", 1024).is_err()
                || !matches!(row["kind"].as_str(), Some("command" | "agent" | "other"))
                || !matches!(
                    row["state"].as_str(),
                    Some("running" | "unknown" | "failed" | "done" | "stopped")
                )
            {
                return None;
            }
            let mut item = controls::fields(row, &["id", "kind", "title", "state"]);
            if let Ok(note) = string(row, "note", 256) {
                item["note"] = note.into();
            }
            for k in ["since", "endedAt"] {
                if let Some(n) = count(&row[k]) {
                    item[k] = n.into();
                }
            }
            Some(item)
        })
        .collect();
    Value::Array(rows)
}
pub(super) fn project(raw: &Value, current: &Value) -> Value {
    let mut next = json!({"can":{}});
    if current.is_object() {
        for key in ["can", "model", "effort", "mode"] {
            if let Some(v) = current.get(key) {
                next[key] = v.clone();
            }
        }
    }
    merge(&mut next, raw);
    next
}
