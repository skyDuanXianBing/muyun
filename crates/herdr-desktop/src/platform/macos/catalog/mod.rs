//! Map reader state to bridge v1 without giving WebContent a process handle,
//! terminal identifier, raw snapshot, arbitrary command or socket access.
mod actions;
mod ending;
mod prompt;
pub use actions::Actions;
pub use prompt::AnswerAccess;
mod controls;
#[cfg(test)]
mod controls_tests;
mod create;
use controls::Panel;
mod queue;
pub use create::{FirstGate, Starts};
mod delivery;
pub use delivery::Submissions;
mod admission;
mod groups;
mod launch;
mod listings;
mod local;
mod marks;
mod models;
pub use models::Models;
pub mod notify;
pub mod originals;
mod pipe;
pub use listings::Listings;
mod projects;
mod readouts;
mod recent;
mod slash;
mod submission;
mod suggestion;
use submission::Methods;
#[cfg(test)]
mod tests;
mod transfers;
mod tree;
use super::{
    files::Roots,
    service::{error, string, Job, Response},
};
use crate::pty::Launch;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};
pub use transfers::Transfers;

#[derive(Default)]
struct Live {
    agents: Vec<Value>,
    bindings: HashMap<String, Value>,
    terminal_only: HashMap<String, Value>,
}
impl Live {
    fn update(&mut self, list: &Value, events: &mut Vec<Value>) {
        let rows = list["agents"].as_array().cloned().unwrap_or_default();
        self.bindings.clear();
        let mut seen = HashSet::new();
        for b in list["bindings"].as_array().into_iter().flatten() {
            let Some(id) = b["session_id"].as_str() else {
                continue;
            };
            if !seen.insert(id) {
                self.bindings.remove(id);
                continue;
            }
            if rows.iter().any(|r| {
                r["id"] == id
                    && r["live"] == true
                    && r["provisional"] != true
                    && r["projectId"] == b["workspace_id"]
            }) && ["workspace_id", "pane_id", "terminal_id"]
                .iter()
                .all(|k| string(b, k, 256).is_ok())
            {
                self.bindings.insert(id.into(), b.clone());
            }
        }
        self.terminal_only.clear();
        let mut seen = HashSet::new();
        for b in list["terminal_bindings"].as_array().into_iter().flatten() {
            let Ok(id) = string(b, "session_id", 256) else {
                continue;
            };
            if !seen.insert(id) {
                self.terminal_only.remove(id);
                continue;
            }
            if !self.bindings.contains_key(id)
                && rows.iter().filter(|r| r["id"] == id).count() == 1
                && rows.iter().any(|r| {
                    r["id"] == id
                        && r["provisional"] == true
                        && r["live"] == true
                        && r["projectId"] == b["workspace_id"]
                })
                && ["workspace_id", "pane_id", "terminal_id"]
                    .iter()
                    .all(|k| string(b, k, 256).is_ok())
            {
                self.terminal_only.insert(id.into(), b.clone());
            }
        }
        if rows != self.agents {
            let mut changed = HashSet::new();
            for (items, old) in [(&rows, &self.agents), (&self.agents, &rows)] {
                for r in items {
                    if !old.iter().any(|v| {
                        v["id"] == r["id"]
                            && v["title"] == r["title"]
                            && v["updatedAt"] == r["updatedAt"]
                            && v["projectId"] == r["projectId"]
                    }) {
                        if let Some(id) = r["projectId"].as_str() {
                            changed.insert(id);
                        }
                    }
                }
            }
            events.push(json!({"event":"agents.changed","data":{"agents":rows}}));
            for id in changed {
                events.push(json!({"event":"history.changed","data":{"projectId":id}}))
            }
            self.agents = rows;
        }
    }
}
struct View {
    session: Value,
    id: String,
    binding: String,
    public_binding: String,
    seq: u64,
    panel: Panel,
}
fn cc(s: &str) -> bool {
    s.strip_prefix("cc").is_some_and(|n| {
        !n.is_empty()
            && n.len() <= 14
            && !n.starts_with('0')
            && n.bytes().all(|b| b.is_ascii_digit())
    })
}
pub struct Catalog {
    sources: Vec<Value>,
    watch_sources: bool,
    pub page: u64,
    launch: Option<Launch>,
    priming: Option<std::thread::JoinHandle<Self>>,
    roots: Roots,
    tree: Value,
    live: Live,
    reader: Option<pipe::Pipe>,
    view: Option<View>,
    removal: projects::Removal,
    ending: Option<ending::Permit>,
    recently_closed: HashMap<String, ending::Closed>,
    // Reader-issued lookup hints only, never an authorization to read or resume.
    cc101_projects: HashMap<String, String>,
    recover: Option<String>,
    pub events: Vec<Value>,
    refresh_at: Instant,
    tree_at: Instant,
}
impl Catalog {
    pub fn new(roots: Roots, launch: Option<Launch>) -> Self {
        let now = Instant::now();
        Self {
            page: 0,
            sources: Vec::new(),
            watch_sources: false,
            launch,
            priming: None,
            roots,
            tree: json!({"tags":[],"projects":[]}),
            live: Live::default(),
            reader: None,
            view: None,
            removal: projects::Removal::default(),
            ending: None,
            recently_closed: HashMap::new(),
            cc101_projects: HashMap::new(),
            recover: None,
            events: vec![],
            refresh_at: now,
            tree_at: now,
        }
    }
    pub fn reset(&mut self, page: u64) {
        self.page = page;
        self.removal = projects::Removal::default();
        self.ending = None;
        self.recently_closed.clear();
        self.cc101_projects.clear();
        self.priming = None;
        self.reader = None;
        self.view = None;
        self.recover = None;
        self.live = Live::default();
        self.events.clear();
        self.tree = json!({"tags":[],"projects":[]});
        self.tree_at = Instant::now();
        self.roots.lock().expect("project roots").clear();
    }
    // Invoked on the catalog worker, not the UI thread. A failed attempt
    // publishes neither a writable view nor an empty, apparently usable tree.
    pub fn prepare(&mut self) -> Result<(), Value> {
        let launch = Launch::bundled()
            .map_err(|_| error("backend_missing"))?
            .with_login_path();
        if !launch.program.is_file() {
            return Err(error("backend_missing"));
        }
        let answer =
            pipe::inspect(&launch, &["desktop-start"]).map_err(|_| error("backend_timeout"))?;
        match answer["status"].as_str() {
            Some("ready") => (),
            Some("incompatible") => return Err(error("backend_incompatible")),
            Some("blocked") => return Err(error("backend_blocked")),
            Some("busy") => return Err(error("backend_busy")),
            Some("timeout") => return Err(error("backend_timeout")),
            Some("absent") => return Err(error("backend_absent")),
            _ => return Err(error("backend_failed")),
        }
        let methods = Methods::query(&launch);
        if !methods.enabled
            || !methods.has("transcript.submit_v2")
            || !methods.has("transcript.controls")
        {
            return Err(error("backend_incompatible"));
        }
        let roots = self.roots.clone();
        let mut c = Self::new(roots.clone(), Some(launch.clone()));
        c.tree = Value::Null;
        c.load_tree();
        if !c.tree["projects"].is_array() || !c.tree["tags"].is_array() {
            return Err(error("backend_busy"));
        }
        // Start reading running agents as early as possible. Slow sources must
        // not delay the tree or steal focus from an already visible composer.
        let mut next = Self::new(roots, None);
        next.tree = c.tree.clone();
        next.tree_at = c.tree_at;
        c.priming = Some(std::thread::spawn(move || {
            next.launch = Some(launch);
            next.watch_sources = true;
            next.refresh_reader();
            next
        }));
        *self = c;
        Ok(())
    }
    pub fn init(&mut self, page: u64, data: &mut Value) {
        if self.page != 0 || self.tree_at <= Instant::now() {
            self.reset(page);
            self.load_tree();
        }
        self.page = page;
        self.watch_sources = true;
        if self.priming.as_ref().is_some_and(|task| task.is_finished()) {
            self.finish_priming()
        }
        self.events.clear();
        let methods = self.launch.as_ref().map(Methods::query).unwrap_or_default();
        let enabled = methods.enabled;
        let new =
            methods.has("transcript.source_controls") && methods.has("transcript.launch_options");
        data["capabilities"]["newControls"] = new.into();
        data["capabilities"]["controlsRefresh"] = methods.has("transcript.refresh_controls").into();
        data["capabilities"]["sessionRef"] = self.launch.is_some().into();
        data["capabilities"]["sessionEnd"] =
            (methods.has("transcript.end") && methods.has("transcript.controls")).into();
        data["capabilities"]["predictionSettings"] =
            methods.has("transcript.prediction_settings").into();
        let attachments = (methods.has("transcript.submit_v2")
            && methods.has("transcript.controls"))
            || (new && methods.first_images());
        data["capabilities"]["attachments"] = attachments.into();
        if attachments {
            data["capabilities"]["attachmentLimits"] = super::files::attachments::limits()
        }
        data["capabilities"]["submit"] = enabled.into();
        data["capabilities"]["create"] = enabled.into();
        data["capabilities"]["completeFiles"] = true.into();
        data["capabilities"]["messageImage"] = self.launch.is_some().into();
        data["capabilities"]["messageOutput"] = self.launch.is_some().into();
        data["palette"] = self.tree["palette"].clone();
        for name in ["tagManage", "tagRename", "projectBatch", "moveProject"] {
            data["capabilities"][name] = (enabled && self.tree["palette"].is_array()).into();
        }
        data["capabilities"]["openIn"] = json!(["vscode", "finder"]);
        for key in [
            "notifications",
            "badge",
            "autoUnread",
            "sessionMarks",
            "sessionBatch",
            "sessionRename",
            "sessionHide",
            "historyFilter",
            "cc101History",
            "archivedAll",
            "projectAdd",
            "projectCreate",
            "projectClone",
            "folderScan",
            "folderDrop",
            "projectRemove",
            "projectRename",
            "projectTab",
            "projectClose",
            "projectOrder",
            "worktrees",
        ] {
            data["capabilities"][key] = enabled.into()
        }
        data["sources"] = json!(self.sources);
        data["tags"] = self.tree["tags"].clone();
        data["projects"] = self.tree["projects"].clone();
        data["agents"] = json!(self.live.agents);
    }
    fn finish_priming(&mut self) {
        if let Some(task) = self.priming.take() {
            if let Ok(mut next) = task.join() {
                next.page = self.page;
                *self = next;
            }
        }
    }
    pub fn wait(&self) -> Duration {
        if self.view.is_some() || self.live.agents.iter().any(|s| s["provisional"] == true) {
            Duration::from_millis(50)
        } else {
            Duration::from_millis(350)
        }
    }
    pub fn tick(&mut self, visible: bool, force: bool, on_screen: bool) {
        if self.page == 0 {
            return;
        }
        self.finish_priming();
        if let Some(r) = &mut self.reader {
            r.collect();
            if r.dead {
                self.disconnect()
            } else {
                self.collect()
            }
        }
        // Prioritize the authoritative queue over the slower tree/agent poll.
        // The normal tick (<= 50 ms while open) still rechecks the binding;
        // leave a due periodic poll due, rather than losing it or doing both.
        if !force
            && self
                .view
                .as_ref()
                .is_some_and(|v| v.panel.queue_refresh.take())
        {
            self.refresh_panel();
            return;
        }
        // An inactive window can still be on screen. Keep the reader usable
        // through a daemon restart without polling all sources at foreground rate.
        if force || Instant::now() >= self.refresh_at {
            self.refresh(force);
            self.refresh_panel();
            if !visible {
                self.refresh_at += Duration::from_secs(2)
            }
        }
        self.poll_suggestion(on_screen);
        if self
            .recover
            .as_ref()
            .is_some_and(|id| self.live.bindings.contains_key(id))
        {
            if let Some(id) = self.recover.take() {
                self.events
                    .push(json!({"event":"session.reset","data":{"sessionId":id}}))
            }
        }
    }
    fn disconnect(&mut self) {
        self.reader = None;
        if let Some(v) = self.view.take() {
            self.recover = Some(v.id)
        }
        self.live.update(&Value::Null, &mut self.events);
    }
    fn reset_view(&mut self) {
        if let Some(v) = self.view.take() {
            if !self.live.bindings.contains_key(&v.id) {
                self.recover = Some(v.id.clone());
            }
            self.events
                .push(json!({"event":"session.reset","data":{"sessionId":v.id}}))
        }
    }
    fn load_tree(&mut self) {
        let Some(launch) = &self.launch else { return };
        {
            // An inaccessible daemon is not an authoritative empty workspace list.
            // Retain the in-memory project roots, but never keep input authority.
            let Ok(tree) = tree::load(launch) else {
                self.tree_at = Instant::now() + Duration::from_secs(2);
                self.live.update(&Value::Null, &mut self.events);
                return;
            };
            self.tree_at = Instant::now() + Duration::from_secs(6);
            if self.tree != tree {
                // Tag changes and reorderings are presentation only. They
                // must not detach a terminal or restart a transcript reader.
                if !tree::same_catalog(&self.tree, &tree) {
                    self.disconnect();
                    *self.roots.lock().expect("project roots") = tree["projects"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|p| p["missing"].is_null())
                        .filter_map(|p| {
                            Some((p["id"].as_str()?.into(), p["path"].as_str()?.into()))
                        })
                        .collect();
                }
                self.tree = tree;
                self.events
                    .push(json!({"event":"tree.changed","data":self.tree}));
            }
        }
    }
    fn refresh(&mut self, force: bool) {
        if force || Instant::now() >= self.tree_at {
            self.load_tree()
        }
        self.refresh_reader()
    }
    fn refresh_reader(&mut self) {
        if self.reader.is_none()
            && (self.watch_sources
                || self.tree["projects"]
                    .as_array()
                    .is_some_and(|a| !a.is_empty()))
        {
            let _ = self.connect();
        }
        if self.reader.is_some() {
            let _ = self.agents();
        }
        self.refresh_at = Instant::now() + Duration::from_secs(2);
    }
    fn connect(&mut self) -> Result<(), Value> {
        let mut reader =
            pipe::Pipe::spawn(self.launch.as_ref().ok_or_else(|| error("unavailable"))?)?;
        let projects: Vec<_> = self.tree["projects"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| p["missing"].is_null())
            .map(|p| json!({"id":p["id"],"name":p["name"],"path":p["path"]}))
            .collect();
        let mut params = json!({"projects":projects,"watchSources":self.watch_sources});
        if let Some(launch) = self
            .launch
            .as_ref()
            .filter(|_| self.page != 0 || self.tree["palette"].is_array())
        {
            let saved = local::get(launch)?;
            if saved["marks"].is_object() {
                params["attributes"] = saved["marks"].clone();
            }
        }
        let v = reader.call("projects.set", params)?;
        if v["version"] != 1 {
            return Err(error("unsupported"));
        }
        self.reader = Some(reader);
        Ok(())
    }
    fn agents(&mut self) -> Result<(), Value> {
        super::metrics::mark("list_start");
        let list = self.call("agents.list", json!({}));
        super::metrics::mark("list_ready");
        self.live
            .update(list.as_ref().unwrap_or(&Value::Null), &mut self.events);
        list.map(|_| ())
    }
    fn call(&mut self, method: &str, p: Value) -> Response {
        let reader = self.reader.as_mut().ok_or_else(|| error("unavailable"))?;
        let result = reader.call(method, p);
        if reader.dead {
            self.disconnect()
        } else {
            self.collect()
        }
        result
    }
    fn collect(&mut self) {
        let Some(r) = &mut self.reader else { return };
        for event in std::mem::take(&mut r.events) {
            self.process(event)
        }
    }
    fn process(&mut self, mut event: Value) {
        let data = &event["data"];
        match event["event"].as_str(){
            Some("session.renamed") if data["from"].is_string()&&data["session"].is_object()=>{
                self.events.push(json!({"event":"session.renamed","data":{"from":data["from"],"session":data["session"]}}))
            }
            Some("sources.changed")=>{
                if let Some(rows)=data["sources"].as_array().filter(|v| **v!=self.sources) {
                    self.sources=rows.clone();
                    self.events.push(event);
                }
            }
            Some("agents.changed")=>self.live.update(data,&mut self.events),
            Some("history.unhidden")=>self.unhide(data),
            Some("history.changed") if data["projectId"].is_string() && !self.events.contains(&event)=>self.events.push(event),
            Some("session.reset") if self.view.as_ref().is_some_and(|v|v.id==data["sessionId"])=>self.reset_view(),
            Some("session.patch")=>{
                let Some(view)=&mut self.view else{return};
                if data["sessionId"]!=view.id||data["binding"]!=view.binding{return}
                if data["seq"].as_u64()!=view.seq.checked_add(1){self.reset_view();return}
                view.seq+=1;
                view.panel.filter_reader(&mut event["data"]);
                event["data"]["seq"]=(view.seq+view.panel.extra).into();
                event["data"]["binding"]=view.public_binding.clone().into();
                self.events.push(event)
            }
            _=>()
        }
    }
    pub fn window_target(&mut self, p: &Value) -> Response {
        let id = string(p, "sessionId", 256)?;
        if self.provisional(p) {
            return Err(error("unsupported"));
        }
        let targets = self.call("history.targets", json!({"ids":[id]}))?;
        let row = targets["items"]
            .as_array()
            .and_then(|rows| rows.iter().find(|v| v["id"] == id))
            .ok_or_else(|| error("not_found"))?;
        Ok(
            json!({"id":id,"projectId":string(row,"projectId",256)?,"cc101":row["source"].as_str().is_some_and(cc)}),
        )
    }
    pub fn prepare_window(&mut self, target: &Value, data: &mut Value) {
        // A new reader has no history index. Seed only the verified project;
        // a missing session stays missing, never fall back to a different ID.
        self.finish_priming();
        if self.reader.is_none() {
            self.refresh_reader()
        }
        if !self.live.agents.iter().any(|v| v["id"] == target["id"]) {
            let mut query = json!({"projectId":target["projectId"],"limit":1});
            if target["cc101"] == true {
                query["cc101"] = "discover".into();
            }
            let _ = self.call("history.list", query);
        }
        data["agents"] = json!(self.live.agents);
    }
    pub fn provisional_issue(&mut self, p: &Value) -> Value {
        // A retry should actually ask the reader for a fresh observation.
        // The reader will publish session.renamed if ownership is proven.
        let codex = self
            .live
            .agents
            .iter()
            .any(|r| r["id"] == p["sessionId"] && r["source"] == "codex");
        if !codex {
            return error("first_message");
        }
        if self.agents().is_ok() && self.confirmed_empty(p) {
            error("first_message")
        } else {
            error("record_unmatched")
        }
    }
    fn confirmed_empty(&self, p: &Value) -> bool {
        self.live.agents.iter().any(|r| {
            r["id"] == p["sessionId"]
                && r["live"] == true
                && r["provisional"] == true
                && r["source"] == "codex"
                && r["firstPrompt"] == true
        })
    }
    pub fn provisional(&self, p: &Value) -> bool {
        self.live
            .agents
            .iter()
            .any(|r| r["provisional"] == true && r["id"] == p["sessionId"])
    }
    pub fn bound(&self, id: &str) -> Option<&Value> {
        self.live.bindings.get(id)
    }
    pub fn terminal_binding(&self, id: &str) -> Option<&Value> {
        self.bound(id).or_else(|| self.live.terminal_only.get(id))
    }
    // Only a reader-issued rename for the exact same PTY preserves control.
    pub fn retain_terminal(&self, id: &mut String, binding: &mut Value) -> bool {
        if self.terminal_binding(id) == Some(binding) {
            return true;
        }
        let Some(new) = self.events.iter().find_map(|event| {
            (event["event"] == "session.renamed" && event["data"]["from"] == *id)
                .then(|| event["data"]["session"]["id"].as_str())
                .flatten()
        }) else {
            return false;
        };
        let Some(next) = self.bound(new) else {
            return false;
        };
        if ["workspace_id", "pane_id", "terminal_id"]
            .iter()
            .any(|k| binding[k] != next[k])
        {
            return false;
        }
        *id = new.to_owned();
        *binding = next.clone();
        true
    }
    pub fn terminal(&mut self, id: &str) -> Result<(Launch, Value), Value> {
        if self.reader.is_none() {
            return Err(error("unsupported"));
        }
        self.agents()?;
        let launch = self.launch.clone().ok_or_else(|| error("unavailable"))?;
        let binding = self
            .terminal_binding(id)
            .cloned()
            .ok_or_else(|| error("unsupported"))?;
        if self.live.terminal_only.contains_key(id) {
            let snapshot = pipe::inspect(&launch, &["api", "snapshot"])?;
            if !snapshot["result"]["snapshot"]["panes"]
                .as_array()
                .is_some_and(|rows| {
                    rows.iter().any(|row| {
                        ["workspace_id", "pane_id", "terminal_id"]
                            .iter()
                            .all(|k| row[k] == binding[k])
                    })
                })
            {
                return Err(error("binding_stale"));
            }
        }
        Ok((launch, binding))
    }
    pub fn request(&mut self, job: &Job) -> Response {
        let p = &job.params;
        match job.method.as_str() {
            "session.ref" => self.reference(p),
            "session.endInfo" => self.end_info(job),
            "prediction.settings" => self.prediction_settings(p),
            "complete.slash" => self.options(job),
            "folder.home" | "folder.pick" | "folder.dropped" | "project.add" | "project.create" => {
                self.admission(job)
            }
            "project.remove" | "project.removed" | "project.restore" | "project.forget" => {
                self.recent(job)
            }
            "tag.create" | "tag.rename" | "tag.delete" | "tag.recolor" | "tag.move"
            | "project.moveMany" => self.manage_groups(job),
            "project.move" if p.get("tagId").is_some() => self.manage_groups(job),
            m if m.starts_with("project.") || m.starts_with("worktree.") => {
                self.project_action(job)
            }
            "session.mark" | "session.markMany" | "session.rename" => self.mark(job),
            "session.open" => {
                let id = string(p, "sessionId", 256)?;
                if self.recover.as_deref() != Some(id) {
                    self.recover = None
                }
                let count = limit(p, 500)?;
                self.close()?;
                let query = json!({"sessionId":id,"limit":count});
                let mut data = match self.call("transcript.read", query.clone()) {
                    Err(e)
                        if !self.recently_closed.contains_key(id)
                            && e["code"] == "not_found"
                            && self.cc101_projects.contains_key(id) =>
                    {
                        let project = self.cc101_projects[id].clone();
                        let page = self.call(
                            "history.list",
                            json!({"projectId":project,"limit":1,"cc101":"discover"}),
                        )?;
                        if page["cc101Error"].is_string() {
                            return Err(error(if page["cc101Error"] == "docker_unavailable" {
                                "docker_unavailable"
                            } else {
                                "container_unavailable"
                            }));
                        }
                        let found = self.call("transcript.read", query)?;
                        if found["session"]["projectId"] != project
                            || !found["session"]["source"].as_str().is_some_and(cc)
                        {
                            return Err(error("binding_stale"));
                        }
                        found
                    }
                    Err(issue) => return self.closed_view(job, id, issue),
                    Ok(data) => data,
                };
                let binding = string(&data, "binding", 256)?.to_owned();
                let seq = data["seq"].as_u64().ok_or_else(|| error("unavailable"))?;
                if data["session"]["id"] != id {
                    return Err(error("binding_stale"));
                }
                // Reader process restarts can reuse e.g. "view-1"; never let a stale
                // page request alias the new subscription even for the same ID.
                let public_binding = format!("{}:{}", job.page, job.id);
                self.recover = None;
                let panel = self.open_panel(id, &mut data);
                self.view = Some(View {
                    panel,
                    session: data["session"].clone(),
                    public_binding: public_binding.clone(),
                    id: id.into(),
                    binding: binding.clone(),
                    seq,
                });
                if let Err(e) = self.call(
                    "transcript.subscribe",
                    json!({"sessionId":id,"binding":binding,"seq":seq}),
                ) {
                    self.view = None;
                    return Err(e);
                }
                data["binding"] = public_binding.into();
                Ok(data)
            }
            "session.read" => {
                let id = string(p, "sessionId", 256)?;
                let binding = string(p, "binding", 256)?;
                let binding = self
                    .view
                    .as_ref()
                    .filter(|v| v.id == id && v.public_binding == binding)
                    .map(|v| v.binding.clone())
                    .ok_or_else(|| error("binding_stale"))?;
                self.call("transcript.read",json!({"sessionId":id,"binding":binding,"before":string(p,"before",1024)?,"limit":limit(p,500)?}))
            }
            "session.close" => {
                let id = string(p, "sessionId", 256)?;
                if self.recover.as_deref() == Some(id) {
                    self.recover = None
                }
                if self.view.as_ref().is_some_and(|v| v.id == id) {
                    self.close()?
                }
                Ok(json!({}))
            }
            _ => Err(error("unavailable")),
        }
    }
    fn close(&mut self) -> Result<(), Value> {
        if let Some(v) = self.view.take() {
            if v.binding.is_empty() {
                return Ok(());
            }
            if let Err(e) = self.call(
                "transcript.unsubscribe",
                json!({"sessionId":v.id,"binding":v.binding}),
            ) {
                if e["code"] != "binding_stale" {
                    return Err(e);
                }
            }
        }
        Ok(())
    }
}
fn limit(p: &Value, max: u64) -> Result<u64, Value> {
    p["limit"]
        .as_u64()
        .filter(|v| (1..=max).contains(v))
        .ok_or_else(|| error("denied"))
}
