pub(in crate::history) mod context;
pub(in crate::history) mod live;
mod readonly;
pub(in crate::history) use live::resolve as live_record;
#[cfg(unix)]
pub(in crate::history) use live::prediction_record;
#[cfg(test)]
mod tests;

use super::super::{matching::Ownership, title, Batch, Identity, Provider, Record};
use rusqlite::{types::ValueRef, Connection};
use std::{
    collections::{hash_map::DefaultHasher, HashSet},
    ffi::OsString,
    fs::{self, File},
    hash::{Hash, Hasher},
    path::{Component, Path, PathBuf},
};

const UNAVAILABLE: &str = "source_unavailable";
const SCHEMA: &str = "unsupported_schema";
const MAX_ROWS: usize = 4096;
const ACCOUNT: &str = "codex";

#[derive(Default)]
pub(in crate::history) struct Codex;

pub(in crate::history) fn home() -> Result<PathBuf, &'static str> {
    let home = std::env::home_dir().ok_or(UNAVAILABLE)?.join(".codex");
    // This provider indexes the default account. Do not prepare the default
    // account's IDs for a CLI explicitly configured to use a different store.
    if std::env::var_os("CODEX_HOME")
        .filter(|p| !p.is_empty())
        .is_some_and(|p| Path::new(&p) != home)
    {
        return Err(UNAVAILABLE);
    }
    Ok(home)
}
impl Provider for Codex {
    fn supports_probe(&self) -> bool {
        true
    }
    fn probe_batch(&mut self, probes: Vec<super::Probe>) -> Vec<(super::Probe, super::Probed)> {
        super::probe_processes(self.name(), probes, &mut Default::default())
    }
    fn name(&self) -> &'static str {
        "codex"
    }
    fn scan(&mut self, owner: &Ownership, _: usize) -> Result<Batch, &'static str> {
        scan(&home()?, |cwd| owner.contains(cwd))
    }
}

/// The left UUID identifies a logical thread. A paginated suffix identifies
/// the physical segment referenced by the following segment's history_base.
pub(in crate::history) fn rollout_ids(path: &Path) -> Option<(&str, &str)> {
    let raw = path.file_name()?.to_str()?.strip_prefix("rollout-")?;
    let name = raw
        .strip_suffix(".zst")
        .unwrap_or(raw)
        .strip_suffix(".jsonl")?;
    let (base, part) = name
        .split_once('_')
        .map_or((name, None), |(a, b)| (a, Some(b)));
    let logical = base.get(base.len().checked_sub(36)?..)?;
    if base.len() > 36 && base.as_bytes()[base.len() - 37] != b'-' {
        return None;
    }
    let physical = part.unwrap_or(logical);
    (valid_id(logical) && valid_id(physical)).then_some((logical, physical))
}
pub(in crate::history) fn root_of(path: &Path) -> Option<&Path> {
    path.ancestors()
        .find(|p| p.file_name().is_some_and(|name| name == "sessions"))
}
pub(in crate::history) fn current(home: &Path, id: &str) -> Option<PathBuf> {
    let path: String = readonly::query(home, |db| {
        db.query_row(
            "SELECT substr(rollout_path,1,4097) FROM main.threads WHERE id=?1 AND archived=0",
            [id],
            |r| r.get(0),
        )
        .map_err(|_| UNAVAILABLE)
    })
    .ok()?;
    if path.len() > 4096 {
        return None;
    }
    let root = home.join("sessions");
    let (locator, _, _) = rollout(&root, &root.canonicalize().ok()?, Path::new(&path))?;
    (rollout_ids(&locator)?.0 == id).then_some(locator)
}
fn valid_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}
pub(in crate::history) fn resume_argv(identity: &Identity) -> Result<Vec<OsString>, &'static str> {
    if identity.account != ACCOUNT || !valid_id(&identity.id) {
        return Err("invalid_session");
    }
    let session =
        crate::agent_resume::AgentSessionRef::id(&identity.id).ok_or("invalid_session")?;
    let plan =
        crate::agent_resume::plan("herdr:codex", "codex", &session).ok_or("invalid_session")?;
    Ok(plan.argv.into_iter().map(OsString::from).collect())
}

struct Entry {
    id: String,
    cwd: PathBuf,
    path: PathBuf,
    title: String,
    ms: i64,
    updated: i64,
}

fn ms(v: ValueRef<'_>) -> Option<i64> {
    match v {
        ValueRef::Integer(n) if (100_000_000_000..=99_999_999_999_999).contains(&n) => Some(n),
        _ => None,
    }
}

fn user_source(raw: &str) -> bool {
    let raw = raw.trim();
    if raw.starts_with(['{', '[', '"']) {
        return match serde_json::from_str::<serde_json::Value>(raw) {
            Ok(serde_json::Value::Object(o)) => {
                !o.contains_key("subagent") && !o.contains_key("guardian_review")
            }
            Ok(serde_json::Value::String(s)) => {
                !matches!(s.as_str(), "subagent" | "guardian_review")
            }
            _ => false,
        };
    }
    !matches!(raw, "subagent" | "guardian_review")
}

// Only bounded metadata survives this short transaction. No filesystem traversal
// while holding a read snapshot, no rollout content or title remainder is read.
fn entries(db: &mut Connection) -> Result<(Vec<Entry>, bool), &'static str> {
    let tx = db.transaction().map_err(|_| UNAVAILABLE)?;
    let table: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_list WHERE schema='main' AND name='threads' AND type='table')
         AND NOT EXISTS(SELECT 1 FROM pragma_table_info('threads','main') WHERE pk>1)",
        [], |r| r.get(0),
    ).map_err(|_| UNAVAILABLE)?;
    if !table {
        return Err(SCHEMA);
    }
    let cols: i32 = tx.query_row(
        "SELECT count(*) FROM pragma_table_info('threads','main')
         WHERE (name='id' AND pk=1) OR name IN ('cwd','name','title','updated_at',
             'updated_at_ms','recency_at_ms','rollout_path','source','thread_source','archived','agent_role')",
        [], |r| r.get(0),
    ).map_err(|_| UNAVAILABLE)?;
    if cols != 12 {
        return Err(SCHEMA);
    }
    let mut q = tx.prepare(
        "SELECT substr(id,1,37),substr(cwd,1,4097),substr(name,1,1024),substr(rollout_path,1,4097),
                substr(source,1,4097),recency_at_ms,updated_at_ms,updated_at
         FROM main.threads
         WHERE archived=0 AND thread_source='user' AND NULLIF(trim(agent_role),'') IS NULL
         ORDER BY coalesce(recency_at_ms,updated_at_ms,updated_at*1000) DESC,id LIMIT ?1",
    ).map_err(|_| SCHEMA)?;
    let mut fallback = tx
        .prepare("SELECT substr(title,1,1024) FROM main.threads WHERE id=?1 LIMIT 1")
        .map_err(|_| SCHEMA)?;
    let mut rows = q.query([(MAX_ROWS + 1) as i64]).map_err(|_| UNAVAILABLE)?;
    let mut out = Vec::new();
    let mut limited = false;
    let mut count = 0;
    while let Some(r) = rows.next().map_err(|_| UNAVAILABLE)? {
        count += 1;
        if count > MAX_ROWS {
            limited = true;
            break;
        }
        let value = |i| r.get_ref(i).map_err(|_| UNAVAILABLE);
        let bounded =
            |i, max| Ok::<_, &'static str>(value(i)?.as_str().ok().filter(|s| s.len() <= max));
        let Some(id) = bounded(0, 36)?.filter(|v| valid_id(v)) else {
            continue;
        };
        let (Some(cwd), Some(path)) = (bounded(1, 4096)?, bounded(3, 4096)?) else {
            limited = true;
            continue;
        };
        if !bounded(4, 4096)?.is_some_and(user_source) {
            continue;
        }
        let named = bounded(2, 4096)?.and_then(title::name);
        let title = match named {
            Some(t) => t,
            None => fallback
                .query_row([id], |row| {
                    Ok(context::fallback_title(
                        row.get_ref(0)?.as_str().unwrap_or(""),
                    ))
                })
                .map_err(|_| UNAVAILABLE)?,
        };
        let seconds_ms = match value(7)? {
            ValueRef::Integer(n) => n.checked_mul(1000).and_then(|n| ms(ValueRef::Integer(n))),
            _ => None,
        };
        let updated = ms(value(6)?).or(seconds_ms).unwrap_or(0);
        out.push(Entry {
            id: id.into(),
            cwd: cwd.into(),
            path: path.into(),
            title,
            ms: ms(value(5)?).unwrap_or(updated),
            updated,
        });
    }
    Ok((out, limited))
}

fn regular(p: &Path) -> bool {
    p.symlink_metadata().is_ok_and(|m| m.is_file())
}
fn suffix(p: &Path, ext: &str) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(ext);
    s.into()
}

// The locator is the logical .jsonl, stable across compression. Probe only
// direct, regular, readable files below real (not symlinked) session parents.
fn rollout(
    root: &Path,
    canonical_root: &Path,
    path: &Path,
) -> Option<(PathBuf, bool, fs::Metadata)> {
    let relative = path
        .strip_prefix(root)
        .or_else(|_| path.strip_prefix(canonical_root))
        .ok()?;
    if relative
        .components()
        .any(|c| !matches!(c, Component::Normal(_)))
        || path.to_str()?.chars().any(char::is_control)
    {
        return None;
    }
    let candidate = canonical_root.join(relative);
    let plain = if candidate.extension()? == "zst" {
        candidate.with_extension("")
    } else {
        candidate
    };
    if plain.extension()? != "jsonl" || plain.parent()?.canonicalize().ok()? != plain.parent()? {
        return None;
    }
    let compressed = suffix(&plain, ".zst");
    // A compressor may switch representations between probes. Retry only a
    // double miss; return a single identity even if both files are present.
    let probe = |p: &Path| {
        if !regular(p) || p.canonicalize().ok()? != p {
            return None;
        }
        File::open(p).ok()?.metadata().ok().filter(|m| m.is_file())
    };
    for _ in 0..2 {
        if let Some(m) = probe(&plain) {
            return Some((plain, false, m));
        }
        if let Some(m) = probe(&compressed) {
            return Some((plain, true, m));
        }
    }
    None
}
fn scan(home: &Path, contains: impl Fn(&Path) -> bool) -> Result<Batch, &'static str> {
    let (entries, limited) = readonly::query(home, entries)?;
    let root = home.join("sessions");
    let mut batch = Batch {
        limited,
        ..Default::default()
    };
    let canonical_root = match root.symlink_metadata() {
        Ok(m) if m.is_dir() => root.canonicalize().map_err(|_| UNAVAILABLE)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(batch),
        _ => return Err(UNAVAILABLE),
    };
    let mut seen = HashSet::new();
    for entry in entries {
        if seen.contains(&entry.id) || !contains(&entry.cwd) {
            continue;
        }
        let Some((locator, zst, meta)) = rollout(&root, &canonical_root, &entry.path) else {
            continue;
        };
        let mut fingerprint = DefaultHasher::new();
        (
            &entry.title,
            &entry.cwd,
            entry.updated,
            entry.ms,
            zst,
            meta.len(),
            meta.modified().ok(),
            meta.created().ok(),
        )
            .hash(&mut fingerprint);
        seen.insert(entry.id.clone());
        batch.records.push(Record {
            identity: Identity {
                account: ACCOUNT.into(),
                id: entry.id,
                locator,
            },
            cwd: entry.cwd,
            fingerprint: fingerprint.finish(),
            title: entry.title,
            title_pending: false,
            updated_ms: entry.ms,
        });
    }
    Ok(batch)
}
