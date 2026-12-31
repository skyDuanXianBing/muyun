//! One explicit control operation per click. Use a separate worker so waiting
//! for a provider acknowledgement cannot stall navigation or transcript reads.
use super::super::{service::Delivery, wake};
use super::{controls::target, *};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::SyncSender,
        Arc,
    },
    time::{SystemTime, UNIX_EPOCH},
};
fn stale() -> Value {
    error("binding_stale")
}
fn unsupported() -> Value {
    error("unsupported")
}

pub(super) fn selections(p: &Value, controls: &Value, new: bool) -> Response {
    let mut choices = json!({});
    let mut count = 0;
    for k in ["model", "effort", "mode"] {
        if p.get(k).is_none() {
            continue;
        }
        let id = string(p, k, 512)?;
        let picker = &controls[k];
        let option = picker["options"]
            .as_array()
            .filter(|_| picker["settable"] == true)
            .and_then(|a| a.iter().find(|o| o["id"] == id))
            .ok_or_else(|| error("option_gone"))?;
        if k == "mode" && option["risky"] == true {
            if p["confirm"] != true {
                return Err(error("needs_confirm"));
            }
            choices["confirm"] = true.into();
        }
        if !new && k == "model" && p["confirm"] == true {
            choices["confirm"] = true.into();
        }
        choices[k] = id.into();
        count += 1;
    }
    if !new && count != 1 {
        return Err(error("denied"));
    }
    Ok(choices)
}
pub(super) fn source(c: &Catalog, p: &Value) -> Response {
    let project = string(p, "projectId", 256)?;
    let source = string(p, "source", 16)?;
    if !c.tree["projects"]
        .as_array()
        .is_some_and(|rows| rows.iter().any(|row| row["id"] == project))
    {
        return Err(error("workspace_not_found"));
    }
    if !(matches!(source, "pi" | "codex") || cc(source))
        || !c.sources.iter().any(|s| s["id"] == source)
    {
        return Err(unsupported());
    }
    Ok(json!({"workspace_id":project,"source":source}))
}
pub(super) fn source_controls(launch: &Launch, methods: &Methods, target: &Value) -> Response {
    methods.require("transcript.source_controls")?;
    methods.require("transcript.launch_options")?;
    let v = delivery::call(launch, "transcript.source_controls", target.clone())?;
    if v["type"] != "transcript_source_controls" || !v["controls"].is_object() {
        return Err(error("unavailable"));
    }
    Ok(methods.project(&v["controls"], true))
}
impl Catalog {
    pub(super) fn options(&self, job: &Job) -> Response {
        let launch = self.launch.as_ref().ok_or_else(unsupported)?;
        let methods = Methods::query(launch);
        let p = &job.params;
        methods.require("transcript.slash")?;
        let t = if p.get("sessionId").is_some() {
            let id = string(p, "sessionId", 256)?;
            let view = self
                .view
                .as_ref()
                .filter(|v| v.id == id)
                .ok_or_else(stale)?;
            let binding = target(self.bound(id).ok_or_else(stale)?)?;
            if view.panel.target != binding || view.panel.state["controls"]["can"]["slash"] != true
            {
                return Err(unsupported());
            }
            binding
        } else {
            let t = source(self, p)?;
            if source_controls(launch, &methods, &t)?["can"]["slash"] != true {
                return Err(unsupported());
            }
            t
        };
        let list = delivery::call(launch, "transcript.slash", t)?;
        if list["type"] != "transcript_slash" {
            return Err(error("unavailable"));
        }
        let items: Vec<_> = list["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(slash::project)
            .collect();
        Ok(json!({"items":items}))
    }
}

struct Control {
    view: std::sync::Weak<()>,
    access: AnswerAccess,
    measurements: Value,
    launch: Launch,
    target: Value,
    state: Value,
    job: Job,
}
impl Control {
    fn run(&self, page: &AtomicU64) -> Response {
        let p = &self.job.params;
        let methods = Methods::query(&self.launch);
        if self.job.method == "prompt.answer" && !methods.enabled {
            return Err(error("read_only"));
        }
        let method = match self.job.method.as_str() {
            "prompt.answer" => "transcript.answer",
            "controls.set" | "session.stop" | "session.compact" => "transcript.control",
            name => queue::method(name).ok_or_else(unsupported)?,
        };
        methods.require(method)?;
        methods.require("transcript.controls")?;
        let current = delivery::call(&self.launch, "transcript.controls", self.target.clone())?;
        if current["type"] != "transcript_controls" {
            return Err(error("unavailable"));
        }
        let controls = methods.project(&current["controls"], false);
        let can = &controls["can"];
        let (mut args, expected) = match self.job.method.as_str() {
            "controls.set" => {
                let mut a = selections(p, &controls, false)?;
                a["action"] = "set".into();
                (a, "applied")
            }
            "session.stop" if can["stop"] == true => (json!({"action":"stop"}), "stopped"),
            "session.compact" if can["compact"] == true => (json!({"action":"compact"}), "started"),
            "prompt.answer" => {
                if current["prompt_id"] != p["promptId"] {
                    return Err(error("prompt_changed"));
                }
                if can["answer"] != true || self.state["controls"]["can"]["answer"] != true {
                    return Err(error("read_only"));
                }
                (
                    prompt::answer(p, &self.state["prompt"], &current)?,
                    "answered",
                )
            }
            action if queue::method(action).is_some() => (
                queue::arguments(action, p, &self.state["queue"], &current, &methods)?,
                "ok",
            ),
            _ => return Err(unsupported()),
        };
        if page.load(Ordering::Acquire) != self.job.page {
            return Err(stale());
        }
        for k in ["session_id", "workspace_id", "pane_id", "terminal_id"] {
            args[k] = self.target[k].clone()
        }
        args["client_id"] = super::super::files::operation_id().into();
        args["expires_at_ms"] = (SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| error("unavailable"))?
            .as_millis() as u64
            + 10000)
            .into();
        if (self.job.method == "prompt.answer" || queue::method(&self.job.method).is_some())
            && self.view.upgrade().is_none()
        {
            return Err(stale());
        }
        if self.job.method == "prompt.answer" {
            self.access.check(p)?;
        }
        let v = delivery::call(&self.launch, method, args)?;
        if expected == "ok" {
            return if v["type"] == "ok" {
                Ok(json!({}))
            } else {
                Err(error("timeout"))
            };
        }
        if expected == "applied" {
            return set_result(&methods, p, &v, controls, &self.measurements);
        }
        let kind = if expected == "answered" {
            "transcript_answered"
        } else {
            "transcript_control"
        };
        let ok = v["type"] == kind && v["status"] == expected;
        let mut result = json!({"status":if ok{expected}else{"uncertain"}});
        if ok && expected == "stopped" && v["reason"] == "text_returned" {
            result["reason"] = "text_returned".into();
        }
        Ok(result)
    }
}

fn set_result(
    methods: &Methods,
    p: &Value,
    v: &Value,
    previous: Value,
    measurements: &Value,
) -> Response {
    let key = ["model", "mode", "effort"]
        .into_iter()
        .find(|&k| p.get(k).is_some())
        .ok_or_else(unsupported)?;
    let known = v["type"] == "transcript_control";
    let mut result = json!({"status":"uncertain"});
    if known && v["status"] == "unchanged" {
        // Only a verified empty composer permits a manual retry. A missing
        // snapshot must not turn a definite non-write into an unknown write.
        result["status"] = "unchanged".into();
        if let Some(reason @ ("retry" | "terminal_not_clean")) = v["reason"].as_str() {
            result["reason"] = reason.into();
        } else if key == "model" && v["reason"] == "needs_choice" {
            // Leave the native choice to the user. Never forward its text,
            // options or a token that could authorize a subsequent action.
            result["reason"] = "needs_choice".into();
        }
        if !v["controls"][key]["current"].is_string() {
            return Ok(result);
        }
    } else if known && v["status"] == "uncertain" {
        if let Some(reason) = delivery::dialog_reason(v) {
            result["reason"] = reason.into();
        }
    }
    let applied = known && v["status"] == "applied" && v["controls"][key]["current"] == p[key];
    let mut latest = if applied || result["status"] == "unchanged" {
        methods.project(&v["controls"], false)
    } else {
        previous
    };
    if applied && latest[key]["current"] == p[key] {
        result["status"] = "applied".into();
        if key == "model" && v["reason"] == "rereads_history" {
            result["reason"] = "rereads_history".into();
        }
    }
    readouts::merge(&mut latest, measurements);
    readouts::add_window(&mut latest, &v["controls"]["contextWindow"]);
    result["controls"] = latest;
    Ok(result)
}

#[cfg(test)]
#[test]
fn set_acknowledgements_need_evidence_for_success_and_allow_only_explicit_retry() {
    let methods = Methods::parse(
        &json!({"type":"transcript_capabilities","version":1,"submit":true,"resume_background":true,"controls_version":1,"methods":["transcript.controls","transcript.control"]}),
    );
    for key in ["model", "mode", "effort"] {
        let apply = |v: Value| {
            set_result(
                &methods,
                &json!({(key):"new"}),
                &v,
                json!({"can":{},(key):{"current":"old"}}),
                &Value::Null,
            )
            .unwrap()
        };
        for why in ["retry", "terminal_not_clean", "private"] {
            let v = apply(json!({"type":"transcript_control","status":"unchanged","reason":why}));
            assert_eq!(v["status"], "unchanged");
            assert!(v.get("controls").is_none());
            assert_eq!(v["reason"] == why, why != "private");
        }
        let v = apply(
            json!({"type":"transcript_control","status":"unchanged","reason":"retry","controls":{(key):{"current":"old"}}}),
        );
        assert_eq!(v["controls"][key]["current"], "old");
        assert_eq!(v["status"], "unchanged");
        for now in ["old", "new"] {
            let v = apply(
                json!({"type":"transcript_control","status":"applied","controls":{(key):{"current":now}}}),
            );
            assert_eq!(v["status"] == "applied", now == "new");
        }
        for (status, why, current, valid) in [
            ("applied", "rereads_history", "new", true),
            ("applied", "rereads_history", "old", false),
            ("unchanged", "needs_choice", "old", true),
            ("unchanged", "rereads_history", "old", false),
            ("applied", "needs_choice", "new", false),
            ("uncertain", "needs_choice", "old", false),
            ("uncertain", "rereads_history", "new", false),
        ] {
            let v = apply(json!({
                "type":"transcript_control","status":status,"reason":why,
                "body":"private","choices":["private"],"controls":{(key):{"current":current}}
            }));
            assert_eq!(v["reason"] == why, key == "model" && valid);
            assert!(!v.to_string().contains("private"));
        }
        let choice = apply(
            json!({"type":"transcript_control","status":"unchanged","reason":"needs_choice"}),
        );
        assert_eq!(choice["reason"] == "needs_choice", key == "model");
        assert!(choice.get("controls").is_none());
        let v = apply(json!({"type":"transcript_control","status":"applied"}));
        assert_eq!(v["status"], "uncertain");
        assert_eq!(v["controls"][key]["current"], "old");
    }
}
struct QueueConflict {
    page: u64,
    id: u64,
    view: std::sync::Weak<()>,
}

#[derive(Default)]
pub struct Actions {
    active: Arc<AtomicBool>,
    // Only one control can be active. Defer its conflict reply until the
    // service thread has refreshed the original view and queued its patch.
    conflict: Arc<std::sync::Mutex<Option<QueueConflict>>>,
    access: AnswerAccess,
}
impl Actions {
    pub fn new(access: AnswerAccess) -> Self {
        Self {
            access,
            ..Default::default()
        }
    }
    pub fn poll_conflict(&self, catalog: &mut Catalog) -> Option<Delivery> {
        if !self.active.load(Ordering::Acquire) {
            return None;
        }
        let QueueConflict { page, id, view } =
            self.conflict.lock().expect("queue conflict").take()?;
        if view.upgrade().is_some() {
            catalog.refresh_panel();
        }
        let issue = if view.upgrade().is_some() {
            error("conflict")
        } else {
            stale()
        };
        self.active.store(false, Ordering::Release);
        Some(Delivery::Reply(page, id, Err(issue)))
    }

    pub fn handles(method: &str) -> bool {
        queue::method(method).is_some()
            || matches!(
                method,
                "controls.set" | "prompt.answer" | "session.stop" | "session.compact"
            )
    }
    pub fn start(
        &self,
        c: &Catalog,
        job: Job,
        page: Arc<AtomicU64>,
        out: SyncSender<Delivery>,
        refresh: Arc<AtomicBool>,
    ) -> Result<(), Value> {
        let p = &job.params;
        if job.method == "prompt.answer" {
            self.access.check(p)?;
        }
        let view = c
            .view
            .as_ref()
            .filter(|v| v.id == p["sessionId"] && v.public_binding == p["binding"])
            .ok_or_else(stale)?;
        let t = target(c.bound(&view.id).ok_or_else(stale)?)?;
        if view.panel.target != t {
            return Err(stale());
        }
        let launch = c.launch.clone().ok_or_else(unsupported)?;
        let action = Control {
            view: Arc::downgrade(&view.panel.lifetime),
            access: self.access.clone(),
            launch,
            target: t,
            state: view.panel.state.clone(),
            measurements: view.panel.measurements.clone(),
            job,
        };
        if self.active.swap(true, Ordering::AcqRel) {
            return Err(error("conflict"));
        }
        let active = self.active.clone();
        let conflict = self.conflict.clone();
        std::thread::Builder::new()
            .name("desktop-control".into())
            .spawn(move || {
                let result = action.run(&page);
                if queue::method(&action.job.method).is_some()
                    && matches!(&result, Err(e) if e["code"] == "conflict")
                {
                    *conflict.lock().expect("queue conflict") = Some(QueueConflict {
                        page: action.job.page,
                        id: action.job.id,
                        view: action.view,
                    });
                    return;
                }
                active.store(false, Ordering::Release);
                refresh.store(true, Ordering::Release);
                let _ = out.send(Delivery::Reply(action.job.page, action.job.id, result));
                wake();
            })
            .map_err(|_| {
                self.active.store(false, Ordering::Release);
                error("unavailable")
            })?;
        Ok(())
    }
}
