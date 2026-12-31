//! Prompt display and permission are separate. Only the window's latest
//! successfully opened chat may answer, and only while that binding is live.
use super::*;
use std::sync::{Arc, Mutex};

struct Open {
    session: String,
    serial: u64,
    writable: Option<String>,
}
#[derive(Clone, Default)]
pub struct AnswerAccess(Arc<Mutex<Option<Open>>>);
impl AnswerAccess {
    pub fn begin(&self, session: &str, serial: u64) {
        *self.0.lock().expect("answer access") = Some(Open {
            session: session.into(),
            serial,
            writable: None,
        });
    }
    pub fn opened(&self, serial: u64, data: &Value, observer: bool) {
        let mut slot = self.0.lock().expect("answer access");
        let Some(open) = slot.as_mut().filter(|o| o.serial == serial) else {
            return;
        };
        open.writable =
            if !observer && data["canSubmit"] == true && data["session"]["id"] == open.session {
                string(data, "binding", 256).ok().map(str::to_owned)
            } else {
                None
            };
    }
    pub fn revoke(&self, session: Option<&str>) {
        let mut slot = self.0.lock().expect("answer access");
        if session.is_none_or(|id| slot.as_ref().is_some_and(|o| o.session == id)) {
            slot.take();
        }
    }
    pub fn check(&self, p: &Value) -> Result<(), Value> {
        let slot = self.0.lock().expect("answer access");
        let Some(open) = slot.as_ref() else {
            return Err(error("read_only"));
        };
        let binding = open.writable.as_deref().ok_or_else(|| error("read_only"))?;
        if p["sessionId"] != open.session || p["binding"] != binding {
            return Err(error("binding_stale"));
        }
        Ok(())
    }
}

fn changed() -> Value {
    error("prompt_changed")
}
fn denied() -> Value {
    error("denied")
}

/// A malformed or only partly recognized menu is not an actionable prompt.
/// Preserve only public fields, never the underlying terminal snapshot.
pub(super) fn display(raw: &Value) -> Option<Value> {
    let p = &raw["prompt"];
    let id = string(p, "id", 256).ok()?;
    if raw["prompt_id"] != id || !matches!(p["kind"].as_str(), Some("approve" | "choice" | "text"))
    {
        return None;
    }
    string(p, "title", 65536).ok()?;
    let mut out = controls::fields(p, &["id", "kind", "title"]);
    for k in ["why", "cwd"] {
        if let Some(s) = p[k].as_str() {
            out[k] = s.into()
        }
    }
    for k in ["multi", "cancellable"] {
        if let Some(v) = p.get(k) {
            out[k] = v.as_bool()?.into()
        }
    }
    if let Some(body) = p.get("body").filter(|v| !v.is_null()) {
        if !matches!(
            body["type"].as_str(),
            Some("command" | "diff" | "text" | "markdown")
        ) || body["text"].as_str()?.len() > 65536
        {
            return None;
        }
        out["body"] = controls::fields(body, &["type", "text"]);
        if let Some(v) = body.get("truncated") {
            out["body"]["truncated"] = v.as_bool()?.into()
        }
    }
    let mut ids = HashSet::new();
    let mut options = Vec::new();
    for item in p["options"].as_array()?.iter() {
        if options.len() >= 128 || !ids.insert(string(item, "id", 256).ok()?) {
            return None;
        }
        string(item, "label", 65536).ok()?;
        let mut o = controls::fields(item, &["id", "label"]);
        if let Some(note) = item["note"].as_str() {
            o["note"] = note.into()
        }
        if let Some(role) = item.get("role").filter(|v| !v.is_null()) {
            if !matches!(role.as_str(), Some("allow" | "deny")) {
                return None;
            }
            o["role"] = role.clone();
        }
        if let Some(risky) = item.get("risky") {
            o["risky"] = risky.as_bool()?.into()
        }
        options.push(o);
    }
    if (options.is_empty() && !p["input"].is_object())
        || (p["kind"] == "text" && !p["input"].is_object())
        || (p["kind"] == "approve" && options.iter().any(|o| o["role"].is_null()))
    {
        return None;
    }
    out["options"] = Value::Array(options);
    if let Some(input) = p.get("input").filter(|v| !v.is_null()) {
        if !input.is_object() {
            return None;
        }
        let mut i = json!({});
        for k in ["label", "placeholder"] {
            if let Some(s) = input[k].as_str() {
                i[k] = s.into()
            }
        }
        if let Some(owner) = input.get("optionId").filter(|v| !v.is_null()) {
            if !ids.contains(owner.as_str()?) {
                return None;
            }
            i["optionId"] = owner.clone();
        }
        out["input"] = i;
    }
    if let Some(step) = p.get("step").filter(|v| !v.is_null()) {
        let index = step["index"].as_u64()?;
        let total = step["total"].as_u64()?;
        if !(1..=total).contains(&index) {
            return None;
        }
        out["step"] = json!({"index":index,"total":total});
    }
    Some(out)
}

pub(super) fn answer(p: &Value, shown: &Value, current: &Value) -> Response {
    let id = string(p, "promptId", 256)?;
    if shown["id"] != id || display(current).as_ref() != Some(shown) {
        return Err(changed());
    }
    let mut args = json!({"prompt_id":id});
    if p.get("cancel").is_some() {
        if p["cancel"] != true
            || shown["cancellable"] != true
            || ["text", "optionIds", "confirm"]
                .iter()
                .any(|k| p.get(k).is_some())
        {
            return Err(denied());
        }
        args["cancel"] = true.into();
        return Ok(args);
    }
    let mut picked = HashSet::new();
    let mut risky = false;
    if let Some(value) = p.get("optionIds") {
        let ids = value
            .as_array()
            .filter(|a| !a.is_empty() && a.len() <= 128 && (a.len() == 1 || shown["multi"] == true))
            .ok_or_else(denied)?;
        let options = shown["options"].as_array().ok_or_else(changed)?;
        for item in ids {
            let choice = item.as_str().ok_or_else(denied)?;
            if !picked.insert(choice) {
                return Err(denied());
            }
            let option = options
                .iter()
                .find(|o| o["id"] == choice)
                .ok_or_else(changed)?;
            if shown["body"]["truncated"] == true
                && (option["role"] == "allow" || option["risky"] == true)
            {
                return Err(error("needs_full_body"));
            }
            risky |= option["risky"] == true;
        }
        args["option_ids"] = json!(ids);
    }
    if p.get("text").is_some() {
        let text = string(p, "text", 65536)?;
        let input = &shown["input"];
        if !input.is_object()
            || text.trim().is_empty()
            || text.chars().any(|c| c.is_control() && c != '\n')
            || input["optionId"]
                .as_str()
                .is_some_and(|owner| !picked.contains(owner))
        {
            return Err(denied());
        }
        args["text"] = text.into();
    }
    if picked.is_empty() && args["text"].is_null() {
        return Err(denied());
    }
    if risky {
        if p["confirm"] != true {
            return Err(error("needs_confirm"));
        }
        args["confirm"] = true.into();
    }
    Ok(args)
}

#[cfg(test)]
mod tests;
