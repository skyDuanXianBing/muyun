//! Runtime identities and directory pages are deliberately disjoint: a pane may
//! be a delegated task, live below a nested checkout, or predate the current page.
use super::{catalog::Entry, session_id, Record, Result, DOWN};
use crate::{
    api::{
        client::ApiClient,
        schema::{EmptyParams, Method, PaneProcessInfoParams, Request},
    },
    history::{providers, title, Session},
};
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::mpsc::{self, Receiver},
    time::Duration,
};

/// The opaque reference is never logged or forwarded. PID reuse invalidates the
/// observation, including an already queued reply from a slow Docker invocation.
#[derive(Clone, PartialEq)]
struct Target {
    project: String,
    pane: String,
    terminal: String,
    pid: u32,
    start: u64,
    reference: Value,
    window: Option<String>,
    source: &'static str,
}
fn api(method: Method) -> Result<Value> {
    let response = ApiClient::local()
        .request_value_with_timeout(
            &Request {
                id: "reader".into(),
                method,
            },
            Duration::from_secs(2),
        )
        .map_err(|_| DOWN)?;
    if response["id"] != "reader" || !response["result"].is_object() {
        return Err(DOWN);
    }
    Ok(response["result"].clone())
}
fn foreground(pane: &str) -> Option<(u32, u64)> {
    let v = api(Method::PaneProcessInfo(PaneProcessInfoParams {
        pane_id: Some(pane.into()),
    }))
    .ok()?;
    let p = &v["process_info"];
    if p["pane_id"] != pane {
        return None;
    }
    let pid = u32::try_from(p["foreground_process_group_id"].as_u64()?)
        .ok()
        .filter(|p| *p > 0)?;
    Some((pid, crate::platform::process_start_token(pid)?))
}
fn snapshot() -> Result<Vec<Value>> {
    let v = api(Method::SessionSnapshot(EmptyParams {}))?;
    snapshot_rows(&v["snapshot"])
}
pub(super) fn snapshot_rows(s: &Value) -> Result<Vec<Value>> {
    let panes = s["panes"].as_array().ok_or(DOWN)?;
    let agents = s["agents"].as_array().ok_or(DOWN)?;
    Ok(agents
        .iter()
        .filter(|a| {
            panes.iter().any(|p| {
                [
                    "workspace_id",
                    "pane_id",
                    "terminal_id",
                    "agent",
                    "agent_session",
                ]
                .iter()
                .all(|k| a[*k] == p[*k])
                    && p["restore_error"].is_null()
            })
        })
        .cloned()
        .collect())
}
fn target(a: &Value) -> Option<Target> {
    let source = match a["agent"].as_str()? {
        "claude" | "cc101" => "cc101",
        "codex" => "codex",
        "pi" => "pi",
        _ => return None,
    };
    let pane = a["pane_id"].as_str()?;
    if a["launch_pending"] == true {
        return None;
    }
    let (pid, start) = foreground(pane)?;
    Some(Target {
        project: a["workspace_id"].as_str()?.into(),
        pane: pane.into(),
        terminal: a["terminal_id"].as_str()?.into(),
        pid,
        start,
        reference: a["agent_session"].clone(),
        window: (source == "codex")
            .then(|| a["terminal_title_stripped"].as_str().map(str::to_owned))
            .flatten(),
        source,
    })
}
impl Target {
    fn accepts_codex(&self, id: &str) -> bool {
        let r = &self.reference;
        r.is_null()
            || (r["source"] == "herdr:codex"
                && r["agent"] == "codex"
                && r["kind"] == "id"
                && r["value"] == id)
    }

    // A late matching hook refines the same binding; it does not replace
    // the terminal. A different process or conflicting reference does.
    fn retains(&self, old: &Self, id: &str) -> bool {
        self == old
            || (self.source == "codex"
                && old.source == "codex"
                && self.project == old.project
                && self.pane == old.pane
                && self.terminal == old.terminal
                && self.pid == old.pid
                && self.start == old.start
                && self.window == old.window
                && self.accepts_codex(id))
    }
}
fn pi_reference(r: &Value) -> Option<Session> {
    if r["source"] != "herdr:pi" || r["agent"] != "pi" {
        return None;
    }
    let v = r["value"].as_str()?;
    match r["kind"].as_str()? {
        "id" => Some(Session::Id(v.into())),
        "path" => Some(Session::Path(v.into())),
        _ => None,
    }
}
#[derive(Default)]
struct Lookup {
    pi: providers::pi::Pi,
    cc: providers::cc101::LiveCache,
}
fn lookup(source: &str, targets: Vec<Target>, cache: &mut Lookup) -> Observations {
    if source == "codex" {
        return targets
            .into_iter()
            .map(|t| {
                let hook = t.reference["value"]
                    .as_str()
                    .filter(|id| t.accepts_codex(id))
                    .map(|v| Session::Id(v.to_owned()));
                let (record, blank) = providers::codex::live::observe(
                    t.pid,
                    t.start,
                    t.window.as_deref(),
                    hook.as_ref(),
                    None,
                );
                let record = record.filter(|rec| t.accepts_codex(&rec.identity.id));
                let empty = blank && t.reference.is_null();
                (t, record, empty)
            })
            .collect();
    }
    let mut windows = providers::process_records(
        source,
        &targets.iter().map(|t| (t.pid, t.start)).collect::<Vec<_>>(),
        &mut cache.cc,
    );
    targets
        .into_iter()
        .map(|t| {
            let r = &t.reference;
            let record = match source {
                "pi" => pi_reference(r).and_then(|r| cache.pi.live_record(&r)),
                "cc101" => windows.remove(&t.pid).filter(|rec| {
                    r.is_null()
                        || (r["source"] == "herdr:claude"
                            && r["agent"] == "claude"
                            && r["kind"] == "id"
                            && r["value"] == rec.identity.id)
                }),
                _ => None,
            };
            (t, record, false)
        })
        .collect()
}
pub(super) fn window_title(a: &Value, pending: bool) -> String {
    title::window(
        a["agent"].as_str().unwrap_or_default(),
        a["terminal_title_stripped"].as_str(),
    )
    .unwrap_or_else(|| {
        if pending {
            "正在读取"
        } else {
            "未命名会话"
        }
        .into()
    })
}
type Observations = Vec<(Target, Option<Record>, bool)>;
#[derive(Default)]
pub(super) struct Live {
    current: HashMap<String, Target>,
    accounts: HashMap<String, String>,
    empty: std::collections::HashSet<String>,
    records: HashMap<String, Entry>,
    pending: HashMap<&'static str, Receiver<(Observations, Lookup)>>,
    caches: HashMap<&'static str, Lookup>,
    pub rows: Vec<Value>,
}
impl Live {
    #[cfg(test)]
    pub fn test_account(&mut self, term: &str, source: &str) {
        self.accounts.insert(term.into(), source.into());
    }
    pub fn cc_source(&self, term: &str) -> Option<&str> {
        self.accounts.get(term).map(String::as_str)
    }
    pub fn pending(&self) -> bool {
        !self.pending.is_empty()
    }
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.records.values()
    }
    pub fn retitle(&mut self, id: &str, title: &str) {
        for e in self.records.values_mut().filter(|e| e.id == id) {
            e.record.title = title.to_owned();
        }
    }
    pub fn first_prompt(&self, term: &str) -> bool {
        self.empty.contains(term)
    }
    pub fn lookup(&self, term: &str) -> Option<&Entry> {
        self.records.get(term)
    }
    pub fn refresh(&mut self) -> Result<()> {
        let rows = snapshot()?;
        self.update(rows);
        self.collect()?;
        for source in ["pi", "cc101", "codex"] {
            if self.pending.contains_key(source) {
                continue;
            }
            let targets = self
                .current
                .values()
                .filter(|t| t.source == source)
                .cloned()
                .collect::<Vec<_>>();
            self.schedule(source, targets)?;
        }
        Ok(())
    }
    fn schedule(&mut self, source: &'static str, targets: Vec<Target>) -> Result<()> {
        if targets.is_empty() {
            return Ok(());
        }
        let (tx, rx) = mpsc::channel();
        let mut cache = self.caches.remove(source).unwrap_or_default();
        std::thread::Builder::new()
            .name(format!("live-{source}"))
            .spawn(move || {
                let observations = lookup(source, targets, &mut cache);
                let _ = tx.send((observations, cache));
            })
            .map_err(|_| DOWN)?;
        self.pending.insert(source, rx);
        Ok(())
    }
    fn update(&mut self, rows: Vec<Value>) {
        let next = rows
            .iter()
            .filter_map(target)
            .map(|t| (t.terminal.clone(), t))
            .collect::<HashMap<_, _>>();
        self.records.retain(|term, entry| {
            next.get(term)
                .zip(self.current.get(term))
                .is_some_and(|(new, old)| new.retains(old, &entry.record.identity.id))
        });
        self.empty
            .retain(|term| next.contains_key(term) && self.current.get(term) == next.get(term));
        self.accounts
            .retain(|term, _| next.contains_key(term) && self.current.get(term) == next.get(term));
        self.current = next;
        self.rows = rows;
    }
    pub fn collect(&mut self) -> Result<bool> {
        let mut ready = vec![];
        self.pending.retain(|source, rx| match rx.try_recv() {
            Ok((results, cache)) => {
                self.caches.insert(*source, cache);
                ready.extend(results);
                false
            }
            Err(mpsc::TryRecvError::Empty) => true,
            _ => false,
        });
        if ready.is_empty() {
            return Ok(false);
        }
        self.update(snapshot()?);
        let mut refining = Vec::new();
        for (t, rec, empty) in ready {
            if self.current.get(&t.terminal) != Some(&t) {
                continue;
            }
            if t.source == "cc101" {
                self.accounts.remove(&t.terminal);
                if let Some(id) = self.caches.get(t.source).and_then(|c| c.cc.1.get(&t.pid)) {
                    self.accounts.insert(t.terminal.clone(), id.clone());
                }
            }
            self.empty.remove(&t.terminal);
            if empty {
                self.empty.insert(t.terminal.clone());
            }
            let previous = self.records.remove(&t.terminal);
            if let Some(mut record) = rec {
                let id = session_id(t.source, &record.identity);
                if t.source == "pi" && record.title_pending {
                    refining.push(t.clone());
                }
                if record.title_pending && record.title.is_empty() {
                    if let Some(old) = previous.filter(|v| v.id == id) {
                        record.title = old.record.title;
                    }
                }
                self.records.insert(
                    t.terminal,
                    Entry {
                        project: t.project,
                        source: t.source,
                        record,
                        id,
                    },
                );
            }
        }
        // An idle client need not issue another agents.list just to finish
        // the next slice. Every result still passes the full snapshot fence.
        self.schedule("pi", refining)?;
        Ok(true)
    }
    #[cfg(test)]
    pub fn install_pi(&mut self, root: std::path::PathBuf, rows: &[Value]) {
        let mut pi = providers::pi::Pi::at(root);
        self.records.clear();
        for a in rows {
            if let Some(record) = pi_reference(&a["agent_session"]).and_then(|r| pi.live_record(&r))
            {
                let id = session_id("pi", &record.identity);
                self.records.insert(
                    a["terminal_id"].as_str().unwrap().into(),
                    Entry {
                        project: "w".into(),
                        source: "pi",
                        record,
                        id,
                    },
                );
            }
        }
    }
}

#[test]
fn codex_hook_refines_but_never_overrides_the_process_binding() {
    let old = Target {
        project: "p".into(),
        pane: "p1".into(),
        terminal: "t".into(),
        pid: 3,
        start: 7,
        reference: Value::Null,
        window: None,
        source: "codex",
    };
    let mut next = old.clone();
    next.reference =
        serde_json::json!({"source":"herdr:codex","agent":"codex","kind":"id","value":"confirmed"});
    assert!(next.retains(&old, "confirmed"));
    assert!(!next.retains(&old, "unrelated"));
    next.start += 1;
    assert!(!next.retains(&old, "confirmed"));
}
