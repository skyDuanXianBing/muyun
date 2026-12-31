//! Coalesce catalog requests on source workers. No session state, launch
//! privileges or unfiltered CLI output is cached. Never called from render.
use super::{
    catalog::{self, Catalog},
    Result,
};
use std::{
    collections::hash_map::RandomState,
    hash::BuildHasher,
    os::unix::fs::MetadataExt,
    path::Path,
    sync::{Arc, LazyLock, Mutex},
    time::Instant,
};

struct Entry {
    epoch: u64,
    at: Instant,
    list: Result<Arc<Catalog>>,
}
#[derive(Default)]
struct Slot {
    entry: Mutex<Option<Entry>>,
    loading: Mutex<()>,
}
static SLOTS: LazyLock<[Slot; 2]> = LazyLock::new(Default::default);
const MISSING: &str = "unavailable";

fn mark(path: &Path) -> Option<(u64, u64, i64, i64)> {
    let m = path.metadata().ok()?;
    Some((m.dev(), m.ino(), m.mtime(), m.mtime_nsec()))
}
fn epoch(source: &str) -> Result<u64> {
    if crate::history::is_cc(source) {
        return crate::history::cc101_model_scope(source).map_err(|_| MISSING);
    }
    // Observe the installed executable and local profile directory, not
    // credential files. A changed CLI, store, registry or option cache
    // invalidates the entry rather than falling back across stores.
    static KEY: LazyLock<RandomState> = LazyLock::new(RandomState::new);
    let bin = std::env::split_paths(&std::env::var_os("PATH").ok_or(MISSING)?)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(source))
        .find(|path| path.is_file())
        .ok_or(MISSING)?;
    let home = std::env::home_dir().ok_or(MISSING)?;
    let (root, one, two) = match source {
        "pi" => (
            std::env::var_os("PI_CODING_AGENT_DIR")
                .map(Into::into)
                .unwrap_or_else(|| home.join(".pi/agent")),
            "models.json",
            "settings.json",
        ),
        // Other clients can rewrite models_cache.json. Only the
        // installed CLI, launcher and profile configuration scope this list.
        "codex" => (
            home.join(".codex"),
            "config.toml",
            "../.agents/tools/codex-proxy/launch.sh",
        ),
        _ => return Err("unsupported"),
    };
    if !root.is_absolute()
        || source == "codex"
            && std::env::var_os("CODEX_HOME")
                .is_some_and(|p| !p.is_empty() && Path::new(&p) != root)
    {
        return Err(MISSING);
    }
    let dir = root.metadata().map_err(|_| MISSING)?;
    Ok(KEY.hash_one((
        source,
        mark(&bin),
        dir.dev(),
        dir.ino(),
        mark(&root.join(one)),
        mark(&root.join(two)),
    )))
}

impl Slot {
    fn lookup(
        &self,
        epoch: u64,
        force: bool,
        requested: Instant,
    ) -> Result<Option<(Arc<Catalog>, bool)>> {
        let guard = self.entry.lock().map_err(|_| MISSING)?;
        let Some(e) = guard.as_ref().filter(|e| e.epoch == epoch) else {
            return Ok(None);
        };
        // A concurrent refresh also satisfies this request. Only a
        // pre-existing snapshot asks the launch page to check again.
        if e.at >= requested || !force {
            return e.list.clone().map(|list| Some((list, e.at < requested)));
        }
        Ok(None)
    }
    fn get(&self, source: &str, force: bool) -> Result<(Arc<Catalog>, bool)> {
        let requested = Instant::now();
        let key = epoch(source)?;
        if let Some(hit) = self.lookup(key, force, requested)? {
            return Ok(hit);
        }
        // Only cold requests or explicit refreshes wait for the in-flight
        // query. A normal cache hit never waits behind the helper.
        let _loading = self.loading.lock().map_err(|_| MISSING)?;
        if let Some(hit) = self.lookup(key, force, requested)? {
            return Ok(hit);
        }
        let list = catalog::load(source).and_then(|list| {
            if list.0.is_empty() {
                Err(MISSING)
            } else {
                Ok(Arc::new(list))
            }
        });
        if epoch(source)? != key {
            return Err(MISSING);
        }
        *self.entry.lock().map_err(|_| MISSING)? = Some(Entry {
            epoch: key,
            at: Instant::now(),
            list: list.clone(),
        });
        list.map(|list| (list, false))
    }
}
pub(super) fn get(source: &str, force: bool) -> Result<(Arc<Catalog>, bool)> {
    let slot = match source {
        "pi" => 0,
        "codex" => 1,
        id if crate::history::is_cc(id) => {
            static CC: LazyLock<Mutex<std::collections::HashMap<String, Arc<Slot>>>> =
                LazyLock::new(Default::default);
            crate::history::cc_launcher(id).ok_or(MISSING)?;
            let slot = CC
                .lock()
                .map_err(|_| MISSING)?
                .entry(id.into())
                .or_default()
                .clone();
            return slot.get(id, force);
        }
        _ => return Err("unsupported"),
    };
    SLOTS[slot].get(source, force)
}

#[test]
fn a_refresh_only_joins_a_result_finished_after_it_began_in_the_same_profile() {
    let slot = Slot::default();
    let now = Instant::now();
    let earlier = now - std::time::Duration::from_millis(5);
    let list = Arc::new(Catalog(Vec::new()));
    *slot.entry.lock().unwrap() = Some(Entry {
        epoch: 42,
        at: earlier,
        list: Ok(list.clone()),
    });
    assert!(slot.lookup(43, false, now).unwrap().is_none());
    assert!(slot.lookup(42, true, now).unwrap().is_none());
    let (cached, checking) = slot.lookup(42, false, now).unwrap().unwrap();
    assert!(Arc::ptr_eq(&list, &cached) && checking);
    let (joined, checking) = slot.lookup(42, true, earlier).unwrap().unwrap();
    assert!(Arc::ptr_eq(&list, &joined) && !checking);
}
