mod attributes;
mod scan;
use super::live::{window_title, Live};
use super::{digest, limit, session_id, Record, Result, DOWN, STALE};
use crate::history::{providers, Ownership, Provider, Scope};
pub(super) use scan::{listing, Scan};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

#[derive(Clone, Deserialize, PartialEq)]
struct Project {
    id: String,
    name: String,
    path: PathBuf,
}
pub(super) struct Entry {
    pub project: String,
    pub source: &'static str,
    pub record: Record,
    pub id: String,
}
impl Entry {
    fn public_source(&self) -> &str {
        if self.source == "cc101" {
            return providers::cc101::source(&self.record.identity.account).unwrap_or("unknown");
        }
        self.source
    }
}
#[derive(Default)]
struct Index {
    stale_codex: bool,
    cc101_needs_window: bool,
    cc101_error: Option<&'static str>,
    entries: Vec<Entry>,
    failed: Vec<&'static str>,
}
pub(super) struct Catalog {
    pub(super) live: Live,
    pub(super) attributes: Value,
    projects: Arc<Vec<Project>>,
    sources: Vec<Box<dyn Provider>>,
    cc101_epoch: u64,
    index: HashMap<String, Index>,
    running: HashMap<String, Value>,
    previous: Option<Value>,
    by_terminal: HashMap<String, String>,
}
impl Default for Catalog {
    fn default() -> Self {
        Self::new(vec![
            Box::new(providers::pi::Pi::default()),
            Box::new(providers::codex::Codex),
            Box::new(providers::cc101::Cc101::desktop()),
        ])
    }
}
impl Catalog {
    pub(super) fn new(sources: Vec<Box<dyn Provider>>) -> Self {
        Self {
            live: Live::default(),
            attributes: Value::Null,
            projects: Arc::default(),
            sources,
            cc101_epoch: 0,
            index: HashMap::new(),
            running: HashMap::new(),
            previous: None,
            by_terminal: HashMap::new(),
        }
    }
    pub(super) fn projects(&mut self, p: &Value) -> Result<bool> {
        let projects: Vec<Project> =
            serde_json::from_value(p["projects"].clone()).map_err(|_| DOWN)?;
        let mut ids = HashSet::new();
        if projects
            .iter()
            .any(|pr| pr.id.is_empty() || !ids.insert(&pr.id) || !pr.path.is_absolute())
        {
            return Err(DOWN);
        }
        let changed = projects != *self.projects;
        if changed {
            self.live = Live::default();
            self.index.clear();
            self.running.clear();
            self.by_terminal.clear();
            self.previous = None;
            self.projects = Arc::new(projects);
        }
        Ok(changed)
    }
    pub(super) fn refresh_segment(&mut self, id: &str) {
        use crate::history::providers::codex;
        if self.live.entries().any(|e| e.id == id) {
            return;
        }
        for e in self
            .index
            .values_mut()
            .flat_map(|index| &mut index.entries)
            .filter(|e| e.source == "codex" && e.id == id)
        {
            let key = &mut e.record.identity;
            if let Some(new) = codex::root_of(&key.locator)
                .and_then(|p| p.parent())
                .and_then(|home| codex::current(home, &key.id))
            {
                key.locator = new;
            }
        }
    }
    pub(super) fn retitle(&mut self, id: &str, title: &str) {
        self.live.retitle(id, title);
        for index in self.index.values_mut() {
            if let Some(e) = index.entries.iter_mut().find(|e| e.id == id) {
                e.record.title = title.to_owned();
            }
        }
    }
    pub(super) fn get(&self, id: &str) -> Result<&Entry> {
        if self.by_terminal.values().any(|v| v == id) && !self.running.contains_key(id) {
            return Err(DOWN);
        }
        if let Some(e) = self.live.entries().find(|e| e.id == id) {
            return Ok(e);
        }
        let mut items = self
            .index
            .values()
            .flat_map(|i| &i.entries)
            .filter(|e| e.id == id);
        let first = items.next().ok_or("not_found")?;
        if items.next().is_some() {
            return Err(STALE);
        }
        Ok(first)
    }
    // Private reader only. Expose neither the backing file nor account
    // identity. Provisional entries have a verified panel but no native ID.
    pub(super) fn reference(&self, id: &str) -> Result<Value> {
        if id.starts_with("tmp-") {
            let term = self
                .by_terminal
                .iter()
                .find(|(_, v)| v.as_str() == id)
                .map(|(k, _)| k)
                .ok_or(STALE)?;
            let agent = self
                .live
                .rows
                .iter()
                .find(|a| a["terminal_id"] == *term)
                .ok_or(STALE)?;
            return Ok(
                match agent["cwd"]
                    .as_str()
                    .filter(|s| std::path::Path::new(s).is_absolute())
                {
                    Some(path) => json!({"path":path}),
                    None => json!({}),
                },
            );
        }
        let e = self.get(id)?;
        let mut result = json!({"nativeId":e.record.identity.id});
        if e.record.cwd.is_absolute() {
            if let Some(path) = e.record.cwd.to_str() {
                result["path"] = path.into();
            }
        }
        Ok(result)
    }
    pub(super) fn session(&self, e: &Entry) -> Value {
        let mut row = json!({"id":e.id,"projectId":e.project,"source":e.public_source(),"title":e.record.title,"updatedAt":e.record.updated_ms,"live":false});
        if e.record.title.is_empty() {
            if let Some(agent) = self.live.rows.iter().find(|a| {
                a["terminal_id"]
                    .as_str()
                    .and_then(|t| self.live.lookup(t))
                    .is_some_and(|v| v.id == e.id)
            }) {
                row["title"] = json!(window_title(agent, e.record.title_pending));
            } else {
                row["title"] = json!("未命名会话");
            }
        }
        if let Some(state) = self.running.get(&e.id) {
            row["live"] = json!(true);
            row["state"] = state.clone();
        }
        self.decorate(e, &mut row);
        row
    }
    fn search(&self, p: &Value) -> Result<Value> {
        let query = p["query"].as_str().ok_or("unsupported")?.to_lowercase();
        let mut projects = vec![];
        let mut sessions = vec![];
        for pr in self.projects.iter() {
            if pr.name.to_lowercase().contains(&query) {
                projects.push(pr.id.clone())
            }
            let Some(index) = self.index.get(&pr.id) else {
                continue;
            };
            sessions.extend(
                index
                    .entries
                    .iter()
                    .filter(|e| self.searchable(e, &query))
                    .take(500 - sessions.len())
                    .map(|e| self.session(e)),
            );
        }
        Ok(json!({"projectIds":projects,"sessions":sessions}))
    }
    pub(super) fn agents(&mut self, events: &mut Vec<Value>) -> Result<Value> {
        if let Err(code) = self.live.refresh() {
            self.live = Live::default();
            self.running.clear();
            self.previous = None;
            self.by_terminal.clear();
            return Err(code);
        }
        self.project_agents(&self.live.rows.clone(), events)
    }
    pub(super) fn collect(&mut self, events: &mut Vec<Value>) {
        if self.live.collect() == Ok(true) {
            let _ = self.project_agents(&self.live.rows.clone(), events);
        }
    }
    pub(super) fn project_agents(
        &mut self,
        agents: &[Value],
        events: &mut Vec<Value>,
    ) -> Result<Value> {
        let mut pending = Vec::new();
        let mut counts = HashMap::new();
        for a in agents {
            let (Some(pid), Some(pane), Some(term), Some(source)) = (
                a["workspace_id"].as_str(),
                a["pane_id"].as_str(),
                a["terminal_id"].as_str(),
                a["agent"].as_str(),
            ) else {
                continue;
            };
            let source = if source == "claude" { "cc101" } else { source };
            if !self.sources.iter().any(|s| s.name() == source)
                || !self.projects.iter().any(|p| p.id == pid)
            {
                continue;
            }
            let matched = self
                .live
                .lookup(term)
                .filter(|e| e.project == pid && e.source == source);
            if let Some(e) = matched {
                *counts.entry(&e.id).or_insert(0) += 1
            }
            let display = if source == "cc101" {
                let Some(id) = matched
                    .map(Entry::public_source)
                    .or_else(|| self.live.cc_source(term))
                else {
                    continue;
                };
                id
            } else {
                source
            };
            pending.push((a, pid, pane, term, display, matched));
        }
        self.running.clear();
        let mut rows = vec![];
        let mut bindings = vec![];
        let mut terminal_bindings = vec![];
        let mut current = HashMap::new();
        for (a, pid, pane, term, source, matched) in pending {
            let state = match a["agent_status"].as_str() {
                Some("blocked") => "waiting",
                Some("working") => "running",
                Some("done") => "done",
                _ => "idle",
            };
            let temp = if providers::cc101::is_cc(source) && source != "cc101" {
                format!("tmp-{}", digest(&[source.as_bytes(), term.as_bytes()]))
            } else {
                format!("tmp-{}", digest(&[term.as_bytes()]))
            };
            let row = if let Some(e) = matched.filter(|e| counts[&e.id] == 1) {
                self.running.insert(e.id.clone(), json!(state));
                bindings.push(
                    json!({"session_id":e.id,"workspace_id":pid,"pane_id":pane,"terminal_id":term}),
                );
                let mut session = self.session(e);
                if self.attributes[&e.id]["hidden"] == true {
                    self.attributes[&e.id]["hidden"] = false.into();
                    events.push(
                        json!({"event":"history.unhidden","data":{"id":e.id,"projectId":pid}}),
                    );
                }
                if e.record.title.is_empty() && session["renamed"] != true {
                    session["title"] = json!(window_title(a, e.record.title_pending));
                }

                if self.by_terminal.get(term) == Some(&temp) {
                    events.push(
                        json!({"event":"session.renamed","data":{"from":temp,"session":session}}),
                    );
                }
                current.insert(term.to_owned(), e.id.clone());
                session
            } else {
                // The server snapshot paired this pane and terminal, not a
                // transcript. This list is never a fallback for sending.
                if !term.is_empty() && !pane.is_empty() && !pid.is_empty() {
                    terminal_bindings.push(json!({"session_id":temp,"workspace_id":pid,"pane_id":pane,"terminal_id":term}));
                }
                current.insert(term.to_owned(), temp.clone());
                let mut row = json!({"id":temp,"projectId":pid,"source":source,"title":window_title(a, true),"updatedAt":0,"live":true,"state":state,"provisional":true});
                if source == "codex" && self.live.first_prompt(term) {
                    row["firstPrompt"] = true.into();
                }
                row
            };
            rows.push(row);
        }
        self.by_terminal = current;
        let list = json!({"agents":rows,"bindings":bindings,"terminal_bindings":terminal_bindings});
        if self.previous.as_ref().is_some_and(|v| *v != list) {
            events.push(json!({"event":"agents.changed","data":list}));
        }
        if let Some(prev) = &self.previous {
            let mut changed = HashSet::new();
            // A verified cc101 window can restore access for other expanded
            // projects too. Notify only rows with a previous missing-window
            // hint, not every project on each ordinary agent update.
            let has_window = |snapshot: &Value| {
                snapshot["agents"].as_array().is_some_and(|rows| {
                    rows.iter().any(|row| {
                        row["source"].as_str().is_some_and(providers::cc101::is_cc)
                            && row["provisional"] != true
                    })
                })
            };
            // A newly ended session can turn a cached negative into a hit.
            // Count provisional terminals too: very short sessions can exit
            // before a formal binding ever reaches the reader.
            let cc_changed = |from: &Value, to: &Value| {
                from["agents"].as_array().into_iter().flatten().any(|a| {
                    a["source"].as_str().is_some_and(providers::cc101::is_cc)
                        && !to["agents"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .any(|b| b["id"] == a["id"] && b["source"] == a["source"])
                })
            };
            if cc_changed(prev, &list) || cc_changed(&list, prev) {
                self.cc101_epoch = self.cc101_epoch.wrapping_add(1);
            }
            if !has_window(prev) && has_window(&list) {
                for (id, index) in &self.index {
                    if index.cc101_needs_window {
                        changed.insert(id.as_str());
                    }
                }
            }
            for (from, to) in [(prev, &list), (&list, prev)] {
                for agent in from["agents"].as_array().into_iter().flatten() {
                    if !to["agents"].as_array().into_iter().flatten().any(|next| {
                        next["id"] == agent["id"]
                            && next["title"] == agent["title"]
                            && next["projectId"] == agent["projectId"]
                    }) {
                        if let Some(pid) = agent["projectId"].as_str() {
                            changed.insert(pid);
                        }
                    }
                }
            }
            for pid in changed {
                events.push(json!({"event":"history.changed","data":{"projectId":pid}}));
            }
        }
        self.previous = Some(list.clone());
        Ok(list)
    }
}
