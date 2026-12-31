//! The page sees presentation data, never a terminal identity, editor
//! fingerprint, draft token or the raw controls response.
use super::*;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

/// One edge per view, not per session ID. Dropping a view detaches its
/// pending receipts, even when that same chat is immediately reopened.
#[derive(Default, Clone)]
pub(super) struct QueueRefresh(Arc<AtomicBool>);
impl QueueRefresh {
    pub fn received(&self, reply: &Response) {
        if matches!(reply, Ok(v) if v["status"] == "queued" && v["delivery"] == "queue") {
            self.0.store(true, Ordering::Release);
        }
    }

    pub fn take(&self) -> bool {
        self.0.swap(false, Ordering::AcqRel)
    }
}

pub(super) fn target(binding: &Value) -> Response {
    let mut out = json!({});
    for k in ["workspace_id", "session_id", "terminal_id", "pane_id"] {
        out[k] = string(binding, k, 256)?.into();
    }
    Ok(out)
}

impl Methods {
    pub fn require(&self, name: &str) -> Result<(), Value> {
        if self.has(name) {
            Ok(())
        } else {
            Err(error("unsupported"))
        }
    }
    pub fn first_images(&self) -> bool {
        self.has("transcript.start") && self.has("transcript.submit_first")
    }
    pub fn project(&self, raw: &Value, new: bool) -> Value {
        let mut result = json!({"can":{}});
        let can = &raw["can"];
        let interactive = self.has("transcript.controls");
        let launch =
            self.has("transcript.launch_options") && self.has("transcript.source_controls");
        if (new && !launch) || (!new && !interactive) {
            return result;
        }
        let change = if new {
            launch
        } else {
            self.has("transcript.control")
        };
        let submit = if new {
            launch
        } else {
            self.has("transcript.submit_v2")
        };
        // Launch controls have no live editor. First images use a separate
        // pair of methods and never confer submit rights on a provisional ID.
        if new && self.first_images() && can["attach"] != false {
            result["can"]["attach"] = true.into();
        }
        for (key, allowed) in [
            ("stop", !new && change),
            ("compact", !new && change),
            ("rename", !new && change),
            ("answer", !new && self.has("transcript.answer")),
            ("attach", !new && submit),
            ("queue", !new && submit),
            ("steer", !new && submit),
            ("slash", submit && self.has("transcript.slash")),
        ] {
            if allowed && can[key] == true {
                result["can"][key] = true.into()
            }
        }
        for k in ["model", "effort", "mode"] {
            if !raw[k].is_object() {
                continue;
            }
            let state = raw[k]["state"]
                .as_str()
                .filter(|s| matches!(*s, "loading" | "error"));
            let options: Vec<_> = raw[k]["options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|o| string(o, "id", 512).is_ok() && string(o, "label", 1024).is_ok())
                .filter(|_| state.is_none())
                .map(|o| {
                    let mut item = fields(o, &["id", "label", "note", "group", "efforts", "risky"]);
                    if k == "model" {
                        if let Ok(id) = string(o, "defaultEffort", 512) {
                            if o["efforts"]
                                .as_array()
                                .is_none_or(|a| a.iter().any(|e| e == id))
                            {
                                item["defaultEffort"] = id.into();
                            }
                        }
                    }
                    item
                })
                .collect();
            let mut picker = fields(&raw[k], &["current"]);
            if let Some(state) = state {
                picker["state"] = state.into();
            }
            if let Ok(name) = string(&raw[k], "currentLabel", 1024) {
                picker["currentLabel"] = name.into();
            }
            if new
                && raw[k]["default"].is_string()
                && options.iter().any(|o| o["id"] == raw[k]["default"])
            {
                picker["default"] = raw[k]["default"].clone();
            }
            picker["settable"] =
                (change && raw[k]["settable"] == true && !options.is_empty()).into();
            picker["options"] = Value::Array(options);
            result[k] = picker;
        }
        result
    }
}

pub(super) fn fields(v: &Value, names: &[&str]) -> Value {
    let mut result = json!({});
    for name in names {
        if let Some(value) = v.get(*name) {
            result[*name] = value.clone()
        }
    }
    result
}

#[derive(Default)]
pub(super) struct Panel {
    // In-flight answers keep only a weak handle, invalidated on view reset.
    pub lifetime: std::sync::Arc<()>,
    pub queue_refresh: QueueRefresh,
    pub check_models: bool,
    pub checking_models: bool,
    pub methods: Methods,
    pub target: Value,
    pub state: Value,
    pub extra: u64,
    pub hint: suggestion::Hint,
    pub measurements: Value,
    pub context_window: Value,
    pub cc101_model: Value,
    pub before_fallback: Option<Value>,
    pub blocked: bool,
}
impl Panel {
    pub fn filter_reader(&mut self, data: &mut Value) {
        let Some(m) = data.as_object_mut() else {
            return;
        };
        if let Some(session) = m.get_mut("session").filter(|s| s.is_object()) {
            // A reader title patch must not clear a live native choice.
            if self.blocked && session["id"] == self.target["session_id"] && session["live"] == true
            {
                session["state"] = "waiting".into();
            }
            self.state["session"] = session.clone();
        }
        let model = m.remove("cc101_model");
        let changed = model.is_some();
        if let Some(model) = model {
            self.cc101_model = model;
        }
        let measured = m.get("controls").cloned();
        // Shell/task IDs never leave the reader. Accept only its paired,
        // full-state snapshot, not a standalone capability from the socket.
        if let Some(tasks) = m.remove("tasks") {
            let tasks = readouts::tasks(
                &tasks,
                measured.as_ref().is_some_and(|v| v["can"]["tasks"] == true),
            );
            m.insert("tasks".into(), tasks);
        }
        // Only transcript.controls can establish the live queue, not a history patch.
        m.remove("queue");
        m.remove("prompt");
        // Reader-only metadata. Never accept an anchor from WebContent.
        if let Some(anchor) = m.remove("answer_anchor") {
            if self.hint.set_answer(&anchor) {
                m.insert("suggestion".into(), Value::Null);
            }
        }
        for key in [
            "draft_token",
            "draftToken",
            "composer",
            "clearable",
            "prompt_id",
        ] {
            m.remove(key);
        }
        if self.target.is_null() || !self.methods.has("transcript.controls") {
            if let Some(raw) = m.get_mut("controls") {
                let mut read_only = self.methods.project(raw, false);
                read_only["can"] = json!({});
                for k in ["model", "mode", "effort"] {
                    if read_only[k].is_object() {
                        read_only[k]["settable"] = false.into()
                    }
                }
                *raw = read_only;
            }
        } else if let Some(raw) = m.get_mut("controls") {
            *raw = self.methods.project(raw, false);
            if let Some(can) = raw["can"].as_object_mut() {
                can.remove("answer");
            }
        }
        if let (Some(raw), Some(next)) = (measured, m.get_mut("controls")) {
            self.measurements = readouts::project(&raw, &Value::Null);
            let only_readouts = raw.as_object().is_some_and(|m| {
                m.keys()
                    .all(|k| matches!(k.as_str(), "can" | "usage" | "quota"))
            }) && raw["can"]
                .as_object()
                .is_some_and(|can| can.keys().all(|k| k == "tasks"));
            if only_readouts && !self.target.is_null() && self.methods.has("transcript.controls") {
                *next = readouts::project(&raw, &self.state["controls"]);
            } else {
                readouts::merge(next, &raw);
            }
            readouts::add_window(next, &self.context_window);
            if changed && only_readouts && !self.target.is_null() {
                if let Some(original) = self.before_fallback.take() {
                    next["model"] = original;
                }
                self.before_fallback = readouts::recorded_model(next, &self.cc101_model);
            }
        }
        if let Some(v) = m.get("controls") {
            self.state["controls"] = v.clone();
        }
    }
    pub fn read(&self, launch: &Launch) -> Response {
        self.methods.require("transcript.controls")?;
        if self.target.is_null() {
            return Err(error("binding_stale"));
        }
        let v = delivery::call(launch, "transcript.controls", self.target.clone())?;
        if v["type"] != "transcript_controls" || !v["controls"].is_object() {
            return Err(error("unavailable"));
        }
        Ok(v)
    }
    pub(super) fn apply(&mut self, raw: &Value) -> Value {
        let refreshing = raw["refreshing"] == true
            || ["model", "effort", "mode"]
                .iter()
                .any(|k| raw["controls"][*k]["state"] == "loading");
        self.check_models = refreshing && !self.checking_models;
        self.checking_models = refreshing;
        let mut patch = json!({});
        if let Some(state) = match raw["state"].as_str() {
            Some("blocked") => Some("waiting"),
            Some("idle") => Some("idle"),
            Some("working") => Some("running"),
            _ => None,
        } {
            let session = &mut self.state["session"];
            if session["live"] == true && session["id"] == self.target["session_id"] {
                // An unrelated idle poll must not erase the reader's "done".
                let override_state =
                    self.blocked || state == "waiting" || session["state"] == "waiting";
                self.blocked = state == "waiting";
                if override_state && session["state"] != state {
                    session["state"] = state.into();
                    patch["session"] = session.clone();
                }
            }
        }
        let mut controls = self.methods.project(&raw["controls"], false);
        let current = if self.methods.has("transcript.answer") {
            prompt::display(raw).unwrap_or_default()
        } else {
            Value::Null
        };
        if let Some(can) = controls["can"]
            .as_object_mut()
            .filter(|_| current.is_null())
        {
            can.remove("answer");
        }
        if current != self.state["prompt"] {
            self.state["prompt"] = current.clone();
            patch["prompt"] = current;
        }
        self.context_window = fields(&raw["controls"]["contextWindow"], &["total", "approximate"]);
        readouts::merge(&mut controls, &self.measurements);
        readouts::add_window(&mut controls, &self.context_window);
        self.before_fallback = readouts::recorded_model(&mut controls, &self.cc101_model);
        if controls != self.state["controls"] {
            patch["controls"] = controls.clone();
            self.state["controls"] = controls;
        }
        if let Some((rows, stamp)) = queue::project(raw, &self.methods) {
            if self.state["queue"] != stamp {
                patch["queue"] = rows;
                self.state["queue"] = stamp;
            }
        }
        patch
    }
}
impl Catalog {
    pub(super) fn open_panel(&self, session: &str, data: &mut Value) -> Panel {
        let methods = self.launch.as_ref().map(Methods::query).unwrap_or_default();
        let t = self
            .bound(session)
            .and_then(|b| target(b).ok())
            .unwrap_or_default();
        data["canSubmit"] = (methods.enabled && data["canSubmit"] != false).into();
        let mut panel = Panel {
            methods,
            target: t,
            ..Default::default()
        };
        panel.filter_reader(data);
        if let Some(launch) = &self.launch {
            if let Ok(v) = panel.read(launch) {
                let patch = panel.apply(&v);
                for key in ["controls", "queue", "prompt", "session"] {
                    if let Some(v) = patch.get(key) {
                        data[key] = v.clone()
                    }
                }
            }
        }
        if !data["controls"].is_object() {
            data["controls"] = json!({"can":{}})
        }
        panel
    }
    pub(super) fn refresh_panel(&mut self) {
        let (Some(view), Some(launch)) = (&mut self.view, &self.launch) else {
            return;
        };
        if !view.panel.methods.has("transcript.controls") {
            return;
        }
        let binding = self
            .live
            .bindings
            .get(&view.id)
            .and_then(|b| target(b).ok())
            .unwrap_or_default();
        if binding != view.panel.target {
            self.reset_view();
            return;
        }
        let Ok(v) = view.panel.read(launch) else {
            return;
        };
        let patch = view.panel.apply(&v);
        self.panel_event(patch);
    }
    pub(super) fn panel_event(&mut self, mut patch: Value) {
        let Some(view) = &mut self.view else { return };
        if patch == json!({}) {
            return;
        }
        view.panel.extra += 1;
        patch["seq"] = (view.seq + view.panel.extra).into();
        patch["binding"] = view.public_binding.as_str().into();
        patch["sessionId"] = view.id.as_str().into();
        patch["ops"] = json!([]);
        self.events
            .push(json!({"event":"session.patch","data":patch}))
    }
}
