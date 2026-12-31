mod active;
#[cfg(unix)]
pub(crate) mod attachments;
mod cache;
#[cfg(unix)]
pub(crate) mod delivery;
mod opening;
#[cfg(unix)]
pub(crate) mod prediction;
pub(crate) mod reader;
pub(crate) use active::{Evidence, Session};
pub(crate) use opening::{Candidate, Checked, Decision};
#[cfg(unix)]
pub(crate) mod first;
mod matching;
mod providers;
#[cfg(unix)]
pub(crate) use providers::cc101::{
    is_cc, launcher as cc_launcher, model_scope as cc101_model_scope, models as cc101_models,
    slash as cc101_slash,
};
mod title;

pub(crate) use cache::HistoryService;
pub(crate) use matching::Scope;

use matching::Ownership;
use std::{path::PathBuf, time::Duration};

/// Private identity and fingerprint never cross the JSON boundary. Duplicate native IDs
/// at distinct locators are distinct entries (not ambiguous aliases for a future open).
#[derive(Clone, PartialEq, Eq, Hash)]
struct Identity {
    account: String,
    id: String,
    locator: PathBuf,
}
#[derive(Clone)]
struct Record {
    identity: Identity,
    cwd: PathBuf,
    fingerprint: u64,
    title: String,
    // An active identity can be verified before its display name is known.
    title_pending: bool,
    updated_ms: i64,
}
#[derive(Default)]
struct Batch {
    partial: Option<&'static str>,
    records: Vec<Record>,
    limited: bool,
    refining: bool,
}

/// One mutable instance per source, owned exclusively by its worker. `depth` is
/// the number of leading records whose titles the caller currently needs.
trait Provider: Send + 'static {
    fn name(&self) -> &'static str;
    fn ttl(&self) -> Duration {
        Duration::from_secs(10)
    }
    /// Opt in only to bounded, targeted lookups; active must never call a full scan.
    fn supports_probe(&self) -> bool {
        false
    }
    fn probe(&mut self, _probe: &active::Probe) -> Result<Option<Record>, &'static str> {
        Err("source_unavailable")
    }
    fn probe_batch(&mut self, probes: Vec<active::Probe>) -> Vec<(active::Probe, cache::Probed)> {
        probes
            .into_iter()
            .map(|p| {
                let found = self.probe(&p);
                (p, found)
            })
            .collect()
    }
    /// Only explicit catalog actions may provision a short-lived metadata reader.
    fn scan_catalog(
        &mut self,
        owner: &Ownership,
        depth: usize,
        _intent: Option<&str>,
        _epoch: u64,
    ) -> Result<Batch, &'static str> {
        self.scan(owner, depth)
    }
    fn scan(&mut self, owner: &Ownership, depth: usize) -> Result<Batch, &'static str>;
}

#[cfg(test)]
pub(crate) fn test_service(root: PathBuf) -> HistoryService {
    let mut service =
        HistoryService::with_providers(vec![Box::new(providers::Pi::at(root.clone()))]);
    service.test_root = Some(root);
    service
}

#[cfg(all(unix, test))]
pub(crate) fn synthetic_session_id(path: PathBuf) -> String {
    reader::session_id(
        "pi",
        &Identity {
            account: "pi".into(),
            id: "own".into(),
            locator: path,
        },
    )
}

#[cfg(test)]
mod tests;
