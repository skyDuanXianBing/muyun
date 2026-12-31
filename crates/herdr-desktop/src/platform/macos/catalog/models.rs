//! Slow discovery must never own the catalog, reader pipe or control writer.
//! Version/account cache keys and in-flight coalescing belong to the server.
use super::super::service::Delivery;
use super::*;
use std::sync::mpsc::{self, Receiver, TryRecvError};
const LIMIT: usize = 12;
const WAIT: Duration = Duration::from_secs(15);
fn stale() -> Value {
    error("binding_stale")
}
fn unavailable() -> Value {
    error("unavailable")
}

#[derive(Default)]
pub struct Models(Vec<Pending>);
struct Pending {
    page: u64,
    reply: Option<u64>,
    binding: Option<String>,
    target: Value,
    until: Instant,
    receive: Receiver<(Response, bool)>,
    previous: Option<Value>,
}

fn discover(
    launch: &Launch,
    target: &Value,
    live: bool,
    force: bool,
    send: &mpsc::Sender<(Response, bool)>,
) -> Response {
    let methods = Methods::query(launch);
    if live {
        methods.require("transcript.refresh_controls")?;
        let raw = delivery::call(launch, "transcript.refresh_controls", target.clone())?;
        if raw["type"] != "transcript_controls" || !raw["controls"].is_object() {
            return Err(unavailable());
        }
        return Ok(raw["controls"].clone());
    }
    methods.require("transcript.launch_options")?;
    methods.require("transcript.source_controls")?;
    let fetch = |method: &str| -> Response {
        methods.require(method)?;
        let raw = delivery::call(launch, method, target.clone())?;
        if raw["type"] != "transcript_source_controls" || !raw["controls"].is_object() {
            return Err(unavailable());
        }
        Ok(raw)
    };
    if !force {
        let raw = fetch("transcript.source_controls")?;
        let cached = methods.project(&raw["controls"], true);
        if raw["refreshing"] != true || !methods.has("transcript.refresh_source_controls") {
            return Ok(cached);
        }
        if send.send((Ok(cached), true)).is_err() {
            return Err(stale());
        }
    }
    let raw = fetch("transcript.refresh_source_controls")?;
    Ok(methods.project(&raw["controls"], true))
}

impl Models {
    pub fn wait(&self, normal: Duration) -> Duration {
        if self.0.is_empty() {
            normal
        } else {
            normal.min(Duration::from_millis(10))
        }
    }
    pub fn warm(&mut self, c: &Catalog) {
        let Some(project) = c.tree["projects"].as_array().and_then(|a| {
            a.iter()
                .find(|p| p["missing"] != true && p["id"].is_string())
        }) else {
            return;
        };
        for source in c
            .sources
            .iter()
            .filter_map(|s| s["id"].as_str())
            .filter(|s| matches!(*s, "pi" | "codex"))
        {
            let target = json!({"workspace_id":project["id"],"source":source});
            let _ = self.spawn(c, None, None, target, false);
        }
    }
    pub fn start(&mut self, c: &Catalog, job: &Job) -> Result<(), Value> {
        if c.page != job.page {
            return Err(stale());
        }
        let p = &job.params;
        if job.method == "source.controls" {
            let target = actions::source(c, p)?;
            return self.spawn(c, Some(job.id), None, target, p["refresh"] == true);
        }
        let view = c
            .view
            .as_ref()
            .filter(|v| p["sessionId"] == v.id && p["binding"] == v.public_binding)
            .ok_or_else(stale)?;
        let target = controls::target(c.bound(&view.id).ok_or_else(stale)?)?;
        if view.panel.target != target {
            return Err(stale());
        }
        self.spawn(
            c,
            Some(job.id),
            Some(view.public_binding.clone()),
            target,
            true,
        )
    }
    fn spawn(
        &mut self,
        c: &Catalog,
        reply: Option<u64>,
        binding: Option<String>,
        target: Value,
        force: bool,
    ) -> Result<(), Value> {
        if self.0.len() >= LIMIT {
            return Err(error("busy"));
        }
        let launch = c.launch.clone().ok_or_else(unavailable)?;
        let (send, receive) = mpsc::channel();
        let live = binding.is_some();
        let params = target.clone();
        let until = Instant::now() + WAIT;
        std::thread::Builder::new()
            .name("desktop-model-list".into())
            .spawn(move || {
                let result = discover(&launch, &params, live, force, &send);
                let _ = send.send((result, false));
            })
            .map_err(|_| unavailable())?;
        self.0.push(Pending {
            page: c.page,
            reply,
            binding,
            target,
            until,
            receive,
            previous: None,
        });
        Ok(())
    }
    pub fn poll(&mut self, c: &mut Catalog) -> Vec<Delivery> {
        let mut replies = Vec::new();
        if let Some(v) = c.view.as_mut() {
            if std::mem::take(&mut v.panel.check_models)
                && v.panel.methods.has("transcript.refresh_controls")
                && !v.panel.target.is_null()
            {
                let binding = v.public_binding.clone();
                let target = v.panel.target.clone();
                if !self.0.iter().any(|p| p.binding.as_ref() == Some(&binding)) {
                    let _ = self.spawn(c, None, Some(binding), target, true);
                }
            }
        }
        self.0.retain_mut(|p|{
            if c.page!=p.page{return false}
            let (result,more)=match p.receive.try_recv(){
                Ok(pair)=>pair,
                Err(TryRecvError::Empty) if Instant::now()<p.until=>return true,
                Err(TryRecvError::Empty)=>(Err(error("timeout")),false),
                Err(TryRecvError::Disconnected)=>(Err(unavailable()),false),
            };
            let result=if let Some(binding)=&p.binding{
                result.and_then(|raw|session_result(c,binding,&p.target,&raw))
            }else if !c.tree["projects"].as_array().is_some_and(|rows|rows.iter().any(|row|row["id"]==p.target["workspace_id"])){
                Err(error("workspace_not_found"))
            }else{ result };
            if let Some(id)=p.reply.take(){
                if more {p.previous=result.as_ref().ok().cloned();}
                replies.push(Delivery::Reply(p.page,id,result));
            } else if let (Some(old),Ok(latest))=(&p.previous,result){
                if latest!=*old{
                    c.events.push(json!({"event":"source.controls","data":{"projectId":p.target["workspace_id"],"source":p.target["source"],"controls":latest}}));
                }
            }
            more
        });
        replies
    }
}

// Only replace pickers. Queue entries, prompts and measurements can have
// changed during a slow read and must not be rolled back by its reply.
fn session_result(c: &mut Catalog, binding: &str, target: &Value, raw: &Value) -> Response {
    let id = string(target, "session_id", 256)?;
    if controls::target(c.bound(id).ok_or_else(stale)?)? != *target {
        return Err(stale());
    }
    let view = c
        .view
        .as_mut()
        .filter(|v| v.id == id && v.public_binding == binding && v.panel.target == *target)
        .ok_or_else(stale)?;
    let panel = &mut view.panel;
    let projected = panel.methods.project(raw, false);
    let mut latest = panel.state["controls"].clone();
    for k in ["model", "mode", "effort"] {
        if projected[k].is_object() {
            latest[k] = projected[k].clone();
        }
    }
    panel.before_fallback = readouts::recorded_model(&mut latest, &panel.cc101_model);
    let patch = json!({"controls":latest});
    if latest != panel.state["controls"] {
        panel.state["controls"] = latest;
        c.panel_event(patch.clone());
    }
    Ok(patch)
}

#[cfg(test)]
mod tests;
