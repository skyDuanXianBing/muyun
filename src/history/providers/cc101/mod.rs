//! cc101 accounts are identified by the approved Docker volume, not by agent display name.
mod accounts;
pub(crate) use accounts::{is_cc,launcher};
pub(in crate::history) use accounts::{source,installed,local_cli};
mod docker;
#[cfg(unix)]
pub(in crate::history) use docker::ExitContainer;
mod stream;
pub(in crate::history) use stream::{Endpoint as StreamEndpoint,Reader as Stream};
#[cfg(test)]
mod tests;
use crate::history::{title, Batch, Identity, Ownership, Provider, Record};
use docker::{Cli, Exec, Local};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{hash_map::DefaultHasher, HashMap},
    ffi::OsString,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    time::Duration,
};
type Error = &'static str;
const INVALID: Error = "cc101_invalid_metadata";
#[cfg(test)]
const ACCOUNT: &str = "cc101-home";

#[cfg(unix)]
pub(in crate::history) fn clipboard(pid:u32)->Result<(String,std::path::PathBuf),Error>{
    Local::connect(&Cli)?.clipboard(pid)
}
#[cfg(unix)]
pub(in crate::history) fn visible(id:&str,files:&[(String,u64)])->Result<(),Error>{
    Local::connect(&Cli)?.visible(id,files)
}
#[cfg(unix)]
pub(in crate::history) fn fresh(pid:u32)->Option<Identity>{
    let local=Local::connect(&Cli).ok()?;
    let mut windows=local.windows().ok()?.into_iter().filter(|w|w.pid==pid);
    let w=windows.next()?;
    if windows.next().is_some(){return None}
    let key:String=serde_json::from_slice(&local.window(&w,json!({"mode":"fresh","cwd":w.cwd})).ok()?).ok()?;
    identity_in(&key,&w.source).ok()
}

#[cfg(unix)]
pub(crate) fn slash(pid:u32)->Result<Vec<u8>,Error>{
    let local=Local::connect(&Cli)?;
    let mut candidates=local.windows()?.into_iter().filter(|w|w.pid==pid);
    let w=candidates.next().ok_or(INVALID)?;
    if candidates.next().is_some(){return Err(INVALID)}
    local.window(&w,json!({"mode":"slash","cwd":w.cwd}))
}

#[cfg(unix)]
pub(crate) fn model_scope(source: &str) -> Result<u64, Error> {
    Local::account(source)?.model_scope()
}
#[cfg(unix)]
pub(crate) fn models(source: &str) -> Result<Vec<u8>, Error> {
    Local::account(source)?.models()
}

fn safe_cwd(s: &str) -> bool {
    s.len() <= 4096
        && s.starts_with('/')
        && !s.chars().any(char::is_control)
        && !s.split('/').any(|p| p == "..")
}
fn uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_digit() || (b'a'..=b'f').contains(&c)
            }
        })
}
#[cfg(test)]
fn identity(key: &str) -> Result<Identity, Error> {
    identity_in(key, "cc101")
}
fn identity_in(key: &str, source: &str) -> Result<Identity, Error> {
    if !is_cc(source) {
        return Err(INVALID);
    }
    let (dir, file) = key.split_once('/').ok_or(INVALID)?;
    let id = file.strip_suffix(".jsonl").ok_or(INVALID)?;
    if dir.is_empty()
        || dir.len() > 255
        || matches!(dir, "." | "..")
        || dir.chars().any(char::is_control)
        || !uuid(id)
    {
        return Err(INVALID);
    }
    Ok(Identity {
        account: format!("{source}-home"),
        id: id.into(),
        locator: PathBuf::from(key),
    })
}
pub(in crate::history) fn resume_argv(
    identity_ref: &Identity,
) -> Result<Vec<OsString>, &'static str> {
    let account = source(&identity_ref.account)?;
    if identity_in(identity_ref.locator.to_str().ok_or(INVALID)?, account)? != *identity_ref {
        return Err(INVALID);
    }
    let home = std::env::home_dir()
        .filter(|p| p.is_absolute())
        .ok_or("cc101_launcher_unavailable")?;
    Ok(vec![
        home.join(".local/bin").join(account).into_os_string(),
        "--resume".into(),
        identity_ref.id.clone().into(),
    ])
}
// Internal integration contract; caller rechecks the pane PID/runtime generation before acting.
pub(in crate::history) enum Running {
    Known(Identity),
    Ambiguous(Vec<Identity>),
    Excluded(Identity),
    TrustOnly(Identity),
}
pub(in crate::history) fn resolve_running(
    pids: &[u32],
    target: Option<&Identity>,
) -> Result<HashMap<u32, Running>, &'static str> {
    if pids.is_empty() {
        return Ok(HashMap::new());
    }
    if pids.len() > 256 {
        return Err("results_limited");
    }
    resolve(&Local::connect(&Cli)?, pids, target)
}
fn resolve<E: Exec>(
    local: &Local<E>,
    pids: &[u32],
    target: Option<&Identity>,
) -> Result<HashMap<u32, Running>, Error> {
    let mut found = HashMap::new();
    for w in local.windows()?.iter().filter(|w| pids.contains(&w.pid)) {
        if found.contains_key(&w.pid) {
            return Err("cc101_pid_conflict");
        }
        let target=target.filter(|key|source(&key.account)==Ok(w.source.as_str()));
        // A failed or empty window does not invalidate its healthy siblings.
        let evidence = || -> Result<Running, Error> {
            let out = local.window(
                w,
                json!({"mode":"running","cwd":w.cwd,"target":target.map(|t|&t.locator)}),
            )?;
            if let Some(target) = target {
                let evidence = serde_json::from_slice::<serde_json::Value>(&out).map_err(|_| INVALID)?;
                if evidence == json!({"excluded":target.locator}) {
                    return Ok(Running::Excluded(target.clone()));
                }
                if evidence == json!({"trust_only":target.locator}) {
                    return Ok(Running::TrustOnly(target.clone()));
                }
            }
            let keys: Vec<String> = serde_json::from_slice(&out).map_err(|_| INVALID)?;
            if keys.len() > 2048 {
                return Err(INVALID);
            }
            let mut ids = keys
                .iter()
                .map(|k| identity_in(k,&w.source))
                .collect::<Result<Vec<_>, _>>()?;
            if ids.is_empty() {
                return Err("cc101_window_unverified");
            }
            let value = if ids.len() == 1 {
                Running::Known(ids.remove(0))
            } else {
                Running::Ambiguous(ids)
            };
            Ok(value)
        };
        found.insert(
            w.pid,
            evidence().unwrap_or_else(|_| Running::Ambiguous(vec![])),
        );
    }
    Ok(found)
}

/// Verify the current account, window and last root answer in one read.
pub(in crate::history) fn answer(pid: u32) -> Option<(Identity, String)> {
    let local = Local::connect(&Cli).ok()?;
    let mut windows = local.windows().ok()?.into_iter().filter(|w| w.pid == pid);
    let w = windows.next()?;
    if windows.next().is_some() {
        return None;
    }
    let data = local.window(&w, json!({"mode":"answer","cwd":w.cwd})).ok()?;
    let rows: HashMap<String, String> = serde_json::from_slice(&data).ok()?;
    if rows.len() != 1 {
        return None;
    }
    let (key, answer) = rows.into_iter().next()?;
    uuid(&answer).then_some((identity_in(&key,&w.source).ok()?, answer))
}

/// One pinned daemon and one inventory for the entire group of changed panes.
pub(in crate::history) fn live_records(pids: &[u32]) -> HashMap<u32, Record> {
    LiveCache::default().records(pids)
}

#[derive(Default)]
pub(in crate::history) struct LiveCache(HashMap<String, (String, State)>,pub(in crate::history) HashMap<u32,String>);

impl LiveCache {
    pub(in crate::history) fn records(&mut self, pids: &[u32]) -> HashMap<u32, Record> {
        self.1.clear();
        if !accounts::available().is_ok_and(|v|!v.is_empty()){self.0.clear();return HashMap::new()}
        let Ok(local) = Local::connect(&Cli) else {
            return HashMap::new();
        };
        live_windows(&local, pids, self, false)
    }
}

pub(in crate::history) type PanelSetting = (String, Option<(String, String)>);

#[cfg(unix)]
pub(in crate::history) fn panel_record(pid:u32, setting:&mut Option<PanelSetting>)->Option<Record>{
    let local=Local::connect(&Cli).ok()?;
    let mut cache=LiveCache::default();
    let record=live_windows(&local,&[pid],&mut cache,true).remove(&pid)?;
    *setting=cache.0.into_values().next()?.1.setting;
    Some(record)
}

fn binding_failure(reason: &'static str) {
    // At most one redacted diagnostic per reason per 10 s, independent of pane count.
    static LAST: std::sync::LazyLock<std::sync::Mutex<HashMap<&'static str, std::time::Instant>>> =
        std::sync::LazyLock::new(Default::default);
    if let Ok(mut last) = LAST.lock() {
        if last.get(reason).is_some_and(|t| t.elapsed() < Duration::from_secs(10)) { return; }
        last.insert(reason, std::time::Instant::now());
        tracing::warn!(target:"cc_binding", event="history.cc.binding", reason);
    }
}

fn live_windows<E: Exec>(local: &Local<E>, pids: &[u32], cache: &mut LiveCache, panel:bool) -> HashMap<u32, Record> {
    let Ok(windows) = local.windows() else {
        binding_failure("window_unverified");
        return HashMap::new();
    };
    cache.0.retain(|id, _| windows.iter().any(|w| w.id == *id));
    let mut records = HashMap::new();
    for w in windows.iter().filter(|w| pids.contains(&w.pid)) {
        if windows.iter().filter(|other| other.pid == w.pid).count() != 1 {
            continue;
        }
        cache.1.insert(w.pid,w.source.clone());
        let Ok(reply) = local.window(w, json!({"mode":"live","cwd":w.cwd,"previous":cache.0.get(&w.id),"panel":panel})) else {
            binding_failure("marker_or_record_unverified");
            continue;
        };
        let Ok(mut rows) = serde_json::from_slice::<HashMap<String, State>>(&reply) else {
            continue;
        };
        if rows.len() != 1 {
            binding_failure(if rows.is_empty() {"marker_missing"}else{"marker_ambiguous"});
            continue;
        }
        let Some((key, state)) = rows.drain().next() else {
            continue;
        };
        if state.validate().is_err() || state.cwd != w.cwd {
            continue;
        }
        let Ok(identity) = identity_in(&key,&w.source) else {
            continue;
        };
        stream::remember(&local.host, &w.id, &w.source);
        records.insert(
            w.pid,
            Record {
                identity,
                cwd: PathBuf::from(&w.cwd),
                fingerprint: 0,
                title: title::name(&state.name).unwrap_or_else(|| {
                    if state.back > state.floor || title::child(&state.first) {
                        return String::new();
                    }
                    title::live_fallback(title::first_sentence(&state.first))
                }),
                title_pending: !state.got_name && state.back > state.floor,
                updated_ms: state.time(),
            },
        );
        cache.0.insert(w.id.clone(), (key, state));
    }
    records
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct State {
    #[serde(default,skip_serializing)]
    setting: Option<PanelSetting>,
    stamp: [u64; 4],
    head: u64,
    head_done: bool,
    #[serde(default)]
    skip: bool,
    back: u64,
    floor: u64,
    cwd: String,
    first: String,
    name: String,
    ms: i64,
    got_name: bool,
    got_time: bool,
    limited: bool,
}
impl State {
    fn head_pending(&self) -> bool {
        (self.cwd.is_empty() || self.first.is_empty())
            && !self.head_done
            && self.head < self.stamp[1]
    }
    fn time(&self) -> i64 {
        if self.ms > 0 {
            self.ms
        } else {
            (self.stamp[2] / 1_000_000) as i64
        }
    }
    fn validate(&self) -> Result<(), Error> {
        if self.head > self.stamp[1]
            || self.back > self.stamp[1]
            || self.floor > self.back
            || !self.cwd.is_empty() && !safe_cwd(&self.cwd)
            || !(0..253402300800000).contains(&self.ms)
            || [&self.name, &self.first]
                .iter()
                .any(|v| v.len() > 256 || v.chars().any(char::is_control))
        {
            return Err(INVALID);
        }
        Ok(())
    }
}
#[derive(Default)]
pub(in crate::history) struct Cc101 {
    window_only: bool,
    source:String,
    peers:HashMap<String,Cc101>,
    // A completed metadata-only pass covers all project roots, including misses.
    offline: Option<(u64, std::time::Instant)>,
    live: LiveCache,
    states: HashMap<String, State>,
    // Each Docker inventory already covers the whole volume. During a burst
    // of sidebar/search requests, re-filter it per owner instead of launching
    // another inventory per project. Never used to authorize an open or send.
    inventory: Option<(std::time::Instant, Result<(), Error>)>,
}
impl Cc101 {
    pub(in crate::history) fn desktop() -> Self {
        Self {
            window_only: true,
            ..Self::default()
        }
    }
    pub(in crate::history) fn account(source: &str) -> Result<Self, Error> {
        if !accounts::available()?.iter().any(|s| s == source) {
            return Err(INVALID);
        }
        Ok(Self {
            source: source.to_owned(),
            ..Self::desktop()
        })
    }
    fn all(
        &mut self,
        owner: &Ownership,
        depth: usize,
        intent: Option<&str>,
        epoch: u64,
    ) -> Result<Batch, Error> {
        if intent == Some("retry") {
            accounts::retry();
        }
        let ids = accounts::available()?;
        self.peers.retain(|k, _| ids.contains(k));
        let mut out = Batch::default();
        for id in ids {
            let cc = self.peers.entry(id.clone()).or_insert_with(|| Self {
                source: id,
                window_only: self.window_only,
                ..Self::default()
            });
            match cc.scan_catalog(owner, depth, intent, epoch) {
                Ok(next) => {
                    out.records.extend(next.records);
                    out.refining |= next.refining;
                    out.limited |= next.limited;
                }
                Err(e) => {
                    if out.partial.is_none() || e == "cc101_window_unavailable" {
                        out.partial = Some(e)
                    }
                }
            }
        }
        if out.records.is_empty() {
            if let Some(e) = out.partial {
                return Err(e);
            }
        }
        Ok(out)
    }
    fn discover<E: Exec>(&mut self, local: &Local<E>, epoch: u64) -> Result<(), Error> {
        let windows = local.windows()?;
        if !windows.is_empty() {
            self.inventory = None;
            return self.read(local, &[]);
        }
        let data = local.inventory(json!({"metadata":true}))?;
        let mut fresh = Self {
            source: local.source.clone(),
            ..Self::desktop()
        };
        fresh.apply(&data)?;
        self.states = fresh.states;
        self.offline = Some((epoch, std::time::Instant::now()));
        self.inventory = None;
        Ok(())
    }
    fn apply(&mut self, data: &[u8]) -> Result<(), Error> {
        let changes: HashMap<String, Option<State>> =
            serde_json::from_slice(data).map_err(|_| INVALID)?;
        if changes.len() > 2048 {
            return Err(INVALID);
        }
        let mut next = HashMap::new();
        for (k, v) in changes {
            identity_in(&k,&self.source)?;
            let s = v.or_else(|| self.states.get(&k).cloned()).ok_or(INVALID)?;
            s.validate()?;
            next.insert(k, s);
        }
        self.states = next;
        Ok(())
    }
    fn page(&self, owner: &Ownership, depth: usize) -> Vec<(&String, &State)> {
        let mut items = self
            .states
            .iter()
            .filter(|(_, s)| !s.cwd.is_empty() && owner.contains(Path::new(&s.cwd)))
            .collect::<Vec<_>>();
        items.sort_by(|(a, x), (b, y)| y.time().cmp(&x.time()).then(a.cmp(b)));
        items.truncate(depth);
        items
    }
    fn refresh<'a, E: Exec + 'a>(
        &mut self,
        connect: impl FnOnce() -> Result<Local<'a, E>, Error>,
        priority: &[String],
    ) -> Result<(), Error> {
        if self.window_only {
            if let Some((at, result)) = self.inventory {
                // A newly verified live binding supersedes an earlier
                // missing-window hint shared by the expanded projects.
                if at.elapsed() < Duration::from_secs(2)
                    && !(result == Err("cc101_window_unavailable") && stream::verified_since(at,&self.source)) {
                    return result;
                }
            }
        }
        let result = connect().and_then(|local| self.read(&local, priority));
        // The bounded probe can leave unvisited files. Do not freeze a
        // partial inventory: the next project must continue the pass.
        let unvisited = self.states.values().any(|s| {
            s.cwd.is_empty() && s.head == 0 && s.head_pending()
        });
        if self.window_only && (result.is_err() || !unvisited) {
            self.inventory = Some((std::time::Instant::now(), result));
        }
        result
    }
    fn read<E: Exec>(&mut self, local: &Local<E>, priority: &[String]) -> Result<(), Error> {
        if self.source.is_empty(){self.source=local.source.clone()}
        if self.source!=local.source{return Err(INVALID)}
        let windows = local.windows()?;
        let q = json!({"mode":"window","previous":self.states,"priority":priority,"desktop":self.window_only});
        let data = if windows.is_empty() {
            if self.window_only {
                return Err("cc101_window_unavailable");
            }
            local.helper(q)?
        } else {
            let mut r = Err("cc101_window_unavailable");
            for w in windows.iter().take(2) {
                r = local.window(w, q.clone());
                if r.is_ok() {
                    if self.window_only {
                        stream::remember(&local.host, &w.id,&w.source);
                    }
                    break;
                }
            }
            r?
        };
        self.apply(&data)
    }
}
impl Provider for Cc101 {
    fn scan_catalog(
        &mut self,
        owner: &Ownership,
        depth: usize,
        intent: Option<&str>,
        epoch: u64,
    ) -> Result<Batch, Error> {
        if self.source.is_empty() {
            return self.all(owner, depth, intent, epoch);
        }
        if let Some((seen, at)) = self.offline {
            if seen == epoch && !stream::verified_since(at, &self.source) && intent != Some("retry")
            {
                return self.batch(owner, depth);
            }
            self.offline = None;
            self.inventory = None;
            self.states.clear();
        }
        if intent.is_some() {
            // Explicit requests bypass the passive 2 s missing-window memo.
            let result =
                Local::account(&self.source).and_then(|local| self.discover(&local, epoch));
            if let Err(e) = result {
                self.inventory = Some((std::time::Instant::now(), Err(e)));
                return Err(e);
            }
            return self.batch(owner, depth);
        }
        self.scan(owner, depth)
    }
    fn supports_probe(&self) -> bool {
        true
    }
    fn probe_batch(&mut self, probes: Vec<super::Probe>) -> Vec<(super::Probe, super::Probed)> {
        super::probe_processes(self.name(), probes, &mut self.live)
    }
    fn name(&self) -> &'static str {
        "cc101"
    }
    fn ttl(&self) -> Duration {
        Duration::from_secs(45)
    }
    fn scan(&mut self, owner: &Ownership, depth: usize) -> Result<Batch, Error> {
        if self.source.is_empty() {
            return self.all(owner, depth, None, 0);
        }
        let priority = self
            .page(owner, depth)
            .into_iter()
            .map(|(k, _)| k.clone())
            .collect::<Vec<_>>();
        let source = self.source.clone();
        self.refresh(|| Local::account(&source), &priority)?;
        self.batch(owner, depth)
    }
}
impl Cc101 {
    fn batch(&self, owner: &Ownership, depth: usize) -> Result<Batch, Error> {
        let mut batch = Batch {
            refining: self
                .states
                .values()
                .any(|s| s.cwd.is_empty() && s.head_pending()),
            ..Default::default()
        };
        for (i, (key, s)) in self.page(owner, usize::MAX).into_iter().enumerate() {
            let mut h = DefaultHasher::new();
            s.stamp.hash(&mut h);
            batch.refining |= i < depth && (s.head_pending() || s.back > s.floor);
            batch.limited |= s.limited;
            batch.records.push(Record {
                identity: identity_in(key, &self.source)?,
                cwd: PathBuf::from(&s.cwd),
                fingerprint: h.finish(),
                title_pending: false,
                title: title::name(&s.name).unwrap_or_else(|| title::first_sentence(&s.first)),
                updated_ms: s.time(),
            });
        }
        Ok(batch)
    }
}
