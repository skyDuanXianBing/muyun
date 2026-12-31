use super::{matching::Ownership, providers, Provider, Scope};
use crate::api::schema::{HistoryItem, HistoryPage, HistorySource};
use std::{
    collections::hash_map::RandomState,
    hash::BuildHasher,
    sync::mpsc::{self, Receiver, SyncSender},
    time::{Duration, Instant},
};

const MAX_SCOPES: usize = 32;
const MAX_ROWS: usize = 2048;
use super::{
    opening::{Candidate, Checked, Launches},
    Session,
};
use std::{collections::HashMap, path::PathBuf};

use super::active::Probe;
pub(super) type Probed = Result<Option<super::Record>, &'static str>;
pub(super) struct ProbeTitle {
    pub title: Option<String>,
    pub status: &'static str,
}
enum Job {
    Scan(Work),
    Probe(Vec<Probe>),
}
enum Output {
    Scan(Reply),
    Probe(Vec<(Probe, Probed)>),
}
struct Work {
    scope: Scope,
    depth: usize,
}
#[derive(PartialEq, Eq)]
struct IndexedItem {
    public: HistoryItem,
    identity: super::Identity,
    cwd: std::path::PathBuf,
    fingerprint: u64,
}
fn indexed(
    boot: &RandomState,
    scope: &Scope,
    provider: &str,
    record: super::Record,
) -> IndexedItem {
    IndexedItem {
        public: HistoryItem {
            key: format!(
                "h{:016x}",
                boot.hash_one((
                    &scope.workspace_id,
                    &scope.root,
                    &scope.checkout_key,
                    provider,
                    &record.identity,
                    record.fingerprint
                ))
            ),
            provider: provider.into(),
            title: record.title,
            updated_ms: record.updated_ms,
        },
        identity: record.identity,
        cwd: record.cwd,
        fingerprint: record.fingerprint,
    }
}
struct Projection {
    items: Vec<IndexedItem>,
    limited: bool,
    refining: bool,
}
struct Reply {
    scope: Scope,
    depth: usize,
    result: Result<Projection, &'static str>,
}
struct Lane {
    supports_probe: bool,
    name: &'static str,
    ttl: Duration,
    worker: Option<(SyncSender<Job>, Receiver<Output>)>,
    running: bool,
}
struct View {
    items: Vec<IndexedItem>,
    success: bool,
    status: &'static str,
    reason: Option<&'static str>,
    due: Instant,
    depth: usize,
}
struct Entry {
    scope: Scope,
    generation: u64,
    views: Vec<View>,
}

/// App-thread state: no mutex shared with a scanner, no joins or blocking sends.
#[derive(Default)]
pub(crate) struct HistoryService {
    lanes: Vec<Lane>,
    entries: Vec<Entry>,
    pub(super) boot: RandomState,
    pub(super) probes: HashMap<(&'static str, Probe), (Instant, ProbeTitle)>,
    pub(super) launches: Launches,
    pub(crate) checked: Option<Checked>,
    #[cfg(unix)]
    pub(crate) deliveries: super::delivery::Receipts,
    #[cfg(unix)]
    pub(crate) exits: super::delivery::Exits,
    #[cfg(unix)]
    pub(crate) starts: super::first::Starts,
    #[cfg(test)]
    pub(crate) test_root: Option<PathBuf>,
    generation: u64,
}
impl HistoryService {
    pub(super) fn with_providers(sources: Vec<Box<dyn Provider>>) -> Self {
        let mut service = Self::default();
        for mut source in sources {
            let name = source.name();
            let ttl = source.ttl();
            let supports_probe = source.supports_probe();
            let boot = service.boot.clone();
            let (send, rx) = mpsc::sync_channel::<Job>(1);
            let (tx, receive) = mpsc::sync_channel(1);
            let started = std::thread::Builder::new()
                .name(format!("history-{name}"))
                .spawn(move || {
                    while let Ok(job) = rx.recv() {
                        let work = match job {
                            Job::Scan(w) => w,
                            Job::Probe(paths) => {
                                let records = source.probe_batch(paths);
                                if tx.send(Output::Probe(records)).is_err() {
                                    break;
                                }
                                continue;
                            }
                        };
                        let result = Ownership::new(&work.scope)
                            .ok_or("directory_unavailable")
                            .and_then(|owner| source.scan(&owner, work.depth))
                            .map(|batch| {
                                let mut items: Vec<_> = batch
                                    .records
                                    .into_iter()
                                    .map(|record| indexed(&boot, &work.scope, name, record))
                                    .collect();
                                items.sort_by(|a, b| order(&a.public, &b.public));
                                let limited = batch.limited || items.len() > MAX_ROWS;
                                items.truncate(MAX_ROWS);
                                Projection {
                                    items,
                                    limited,
                                    refining: batch.refining,
                                }
                            });
                        if tx
                            .send(Output::Scan(Reply {
                                scope: work.scope,
                                depth: work.depth,
                                result,
                            }))
                            .is_err()
                        {
                            break;
                        }
                    }
                })
                .is_ok();
            service.lanes.push(Lane {
                supports_probe,
                name,
                ttl,
                worker: started.then_some((send, receive)),
                running: false,
            });
        }
        service
    }
    pub(crate) fn initialize(&mut self) {
        if self.lanes.is_empty() {
            *self = Self::with_providers(providers::registered());
        }
    }
    pub(super) fn probe_provider(&self, provider: &str) -> Option<&'static str> {
        self.lanes
            .iter()
            .find(|l| l.name == provider && l.supports_probe)
            .map(|l| l.name)
    }
    pub(super) fn request_probes(&mut self, provider: &str, paths: Vec<Probe>) {
        if paths.is_empty() {
            return;
        }
        if let Some(l) = self
            .lanes
            .iter_mut()
            .find(|l| l.name == provider && !l.running)
        {
            if let Some((tx, _)) = &l.worker {
                l.running = tx.try_send(Job::Probe(paths)).is_ok();
            }
        }
    }
    pub(super) fn index_matches(
        &self,
        provider: &str,
        session: Option<&Session>,
    ) -> Vec<(PathBuf, String)> {
        if session.is_none() {
            return vec![];
        }
        let mut found = HashMap::new();
        for item in self
            .entries
            .iter()
            .flat_map(|e| &e.views)
            .flat_map(|v| &v.items)
        {
            if item.public.provider != provider {
                continue;
            }
            if match session {
                Some(Session::Path(p)) => p == &item.identity.locator,
                Some(Session::Id(id)) => id == &item.identity.id,
                None => false,
            } {
                found.insert(item.identity.locator.clone(), item.public.title.clone());
            }
        }
        found.into_iter().collect()
    }
    pub(crate) fn candidate(
        &mut self,
        scope: &Scope,
        key: &str,
    ) -> Result<Candidate, &'static str> {
        let now = Instant::now();
        self.collect(now);
        let e = self
            .entries
            .iter()
            .find(|e| &e.scope == scope)
            .ok_or("history_stale")?;
        for v in &e.views {
            if let Some(i) = v.items.iter().find(|i| i.public.key == key) {
                if !v.success || matches!(v.status, "stale" | "unavailable") {
                    return Err("history_unavailable");
                }
                if i.public.provider != "pi" && v.due <= now {
                    let _ = self.list(scope.clone(), 5, None);
                    return Err("history_stale");
                }
                return Ok(Candidate {
                    scope: scope.clone(),
                    key: key.into(),
                    provider: i.public.provider.clone(),
                    identity: i.identity.clone(),
                    cwd: i.cwd.clone(),
                    fingerprint: i.fingerprint,
                });
            }
        }
        Err("history_stale")
    }
    pub(crate) fn refresh_stale(&mut self, scope: &Scope, key: &str) {
        let Some(e) = self.entries.iter_mut().find(|e| &e.scope == scope) else {
            return;
        };
        for (lane, v) in self.lanes.iter_mut().zip(&mut e.views) {
            if !v.items.iter().any(|i| i.public.key == key) {
                continue;
            }
            v.due = Instant::now();
            // Mark due and enqueue only this source. Other sources (notably Docker) need not be warmed.
            if !lane.running {
                if let Some((tx, _)) = &lane.worker {
                    lane.running = tx
                        .try_send(Job::Scan(Work {
                            scope: scope.clone(),
                            depth: v.depth.max(5),
                        }))
                        .is_ok();
                }
            }
            break;
        }
    }
    pub(super) fn collect(&mut self, now: Instant) {
        for (index, lane) in self.lanes.iter_mut().enumerate() {
            let Some((_, rx)) = &lane.worker else {
                continue;
            };
            let reply = match rx.try_recv() {
                Ok(reply) => reply,
                Err(mpsc::TryRecvError::Empty) => continue,
                Err(mpsc::TryRecvError::Disconnected) => {
                    lane.worker = None;
                    lane.running = false;
                    continue;
                }
            };
            lane.running = false;
            let reply = match reply {
                Output::Scan(reply) => reply,
                Output::Probe(rows) => {
                    for (path, record) in rows {
                        if self.probes.len() >= 256 {
                            self.probes.retain(|_, (due, _)| *due > now);
                            if self.probes.len() >= 256 {
                                self.probes.clear();
                            }
                        }
                        let observation = match &record {
                            Ok(Some(r)) => ProbeTitle {
                                title: (!r.title.is_empty()).then(|| r.title.clone()),
                                status: if r.title_pending { "checking" } else { "ready" },
                            },
                            Err("history_ambiguous") => ProbeTitle {
                                title: None,
                                status: "ambiguous",
                            },
                            Err(_) if matches!(path, Probe::Process { .. }) => ProbeTitle {
                                title: None,
                                status: "unavailable",
                            },
                            Err(_) => ProbeTitle {
                                title: self
                                    .probes
                                    .get(&(lane.name, path.clone()))
                                    .and_then(|(_, r)| r.title.clone()),
                                status: "unavailable",
                            },
                            Ok(None) => ProbeTitle {
                                title: None,
                                status: "unavailable",
                            },
                        };
                        let ttl = match observation.status {
                            "checking" => Duration::ZERO,
                            "unavailable" => Duration::from_secs(1),
                            _ => Duration::from_secs(2),
                        };
                        self.probes
                            .insert((lane.name, path.clone()), (now + ttl, observation));
                        // Process records carry no list fingerprint. They can never
                        // update a history.open key or create an entry in a page.
                        if matches!(path, Probe::Process { .. }) {
                            continue;
                        }
                        let record = record.ok().flatten();
                        if record
                            .as_ref()
                            .is_some_and(|r| r.title_pending || r.title.is_empty())
                        {
                            continue;
                        }
                        let path = match (&path, &record) {
                            (_, Some(r)) => &r.identity.locator,
                            (Probe::Path(p), _) => p,
                            _ => continue,
                        };
                        for e in &mut self.entries {
                            let v = &mut e.views[index];
                            if let Some(i) =
                                v.items.iter_mut().find(|i| &i.identity.locator == path)
                            {
                                if let Some(r) = record
                                    .as_ref()
                                    .filter(|r| r.identity == i.identity && r.cwd == i.cwd)
                                {
                                    if i.public.title != r.title || i.fingerprint != r.fingerprint {
                                        *i = indexed(&self.boot, &e.scope, lane.name, r.clone());
                                        v.items.sort_by(|a, b| order(&a.public, &b.public));
                                        v.due = now;
                                        self.generation += 1;
                                        e.generation = self.generation;
                                    }
                                } else {
                                    v.due = now;
                                }
                            }
                        }
                    }
                    continue;
                }
            };
            let Some(entry) = self.entries.iter_mut().find(|e| e.scope == reply.scope) else {
                continue;
            };
            let v = &mut entry.views[index];
            let before = (v.status, v.reason);
            let mut changed = false;
            match reply.result {
                Ok(p) => {
                    changed = v.items != p.items;
                    v.items = p.items;
                    v.success = true;
                    v.depth = reply.depth;
                    v.status = if p.refining { "loading" } else { "ready" };
                    v.reason = p.limited.then_some("results_limited");
                    v.due = now
                        + if p.refining {
                            Duration::from_millis(200)
                        } else {
                            lane.ttl
                        };
                }
                Err(reason) => {
                    v.status = if v.success { "stale" } else { "unavailable" };
                    v.reason = Some(reason);
                    v.depth = reply.depth;
                    v.due = now + Duration::from_secs(30);
                }
            }
            if changed || before != (v.status, v.reason) {
                self.generation += 1;
                entry.generation = self.generation;
            }
        }
    }
    pub(crate) fn list(
        &mut self,
        scope: Scope,
        limit: u8,
        cursor: Option<&str>,
    ) -> Result<HistoryPage, &'static str> {
        if !(1..=25).contains(&limit) {
            return Err("invalid_params");
        }
        self.initialize();
        let now = Instant::now();
        self.collect(now);
        let pos = self.entries.iter().position(|e| e.scope == scope);
        if pos.is_none() && cursor.is_some() {
            return Err("history_stale");
        }
        let mut entry = if let Some(i) = pos {
            self.entries.remove(i)
        } else {
            self.entries
                .retain(|e| e.scope.workspace_id != scope.workspace_id);
            if self.entries.len() >= MAX_SCOPES {
                self.entries.remove(0);
            }
            self.generation += 1;
            Entry {
                scope: scope.clone(),
                generation: self.generation,
                views: self
                    .lanes
                    .iter()
                    .map(|_| View {
                        items: vec![],
                        success: false,
                        status: "loading",
                        reason: None,
                        due: now,
                        depth: 0,
                    })
                    .collect(),
            }
        };
        let revision = format!("g{:016x}", self.boot.hash_one(entry.generation));
        let offset = match cursor {
            None => 0,
            Some(c) => match c
                .split_once(':')
                .filter(|(g, _)| *g == revision)
                .and_then(|(_, p)| p.strip_prefix('p')?.parse::<usize>().ok())
                .filter(|n| *n > 0 && *n < MAX_ROWS)
            {
                Some(n) => n,
                None => {
                    self.entries.push(entry);
                    return Err("history_stale");
                }
            },
        };
        let depth = offset + usize::from(limit);
        for (lane, v) in self.lanes.iter_mut().zip(&mut entry.views) {
            if lane.worker.is_none() {
                v.status = if v.success { "stale" } else { "unavailable" };
                v.reason = Some("worker_unavailable");
                continue;
            }
            if !lane.running
                && (now >= v.due
                    || (v.status == "ready" && depth > v.depth && depth <= v.items.len() + 25))
            {
                if let Some((tx, _)) = &lane.worker {
                    lane.running = tx
                        .try_send(Job::Scan(Work {
                            scope: scope.clone(),
                            depth: depth.max(v.depth),
                        }))
                        .is_ok()
                }
            }
        }
        // Each worker already sorted its immutable rows; merge only up to the page end.
        let mut heads = vec![0; self.lanes.len()];
        let mut items = vec![];
        let mut more = false;
        for n in 0..=depth {
            let Some((i, item)) = entry
                .views
                .iter()
                .enumerate()
                .filter_map(|(i, v)| Some((i, v.items.get(heads[i])?)))
                .min_by(|a, b| order(&a.1.public, &b.1.public))
            else {
                break;
            };
            if n == depth {
                more = n < MAX_ROWS;
                break;
            }
            heads[i] += 1;
            if n >= offset {
                items.push(item.public.clone())
            }
        }
        let sources = self
            .lanes
            .iter()
            .zip(&entry.views)
            .map(|(l, v)| HistorySource {
                provider: l.name.into(),
                status: v.status.into(),
                reason: v.reason.map(str::to_owned),
            })
            .collect();
        self.entries.push(entry);
        Ok(HistoryPage {
            workspace_id: scope.workspace_id,
            next: more.then(|| format!("{revision}:p{depth}")),
            revision,
            items,
            sources,
        })
    }
}
fn order(a: &HistoryItem, b: &HistoryItem) -> std::cmp::Ordering {
    b.updated_ms
        .cmp(&a.updated_ms)
        .then_with(|| a.provider.cmp(&b.provider))
        .then_with(|| a.key.cmp(&b.key))
}
