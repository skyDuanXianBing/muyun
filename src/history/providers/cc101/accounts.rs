//! ccenv names a launcher ccN and its local account volume ccN-home.
//! Discovery never executes a launcher or opens any file in an account.
use super::{
    docker::{Cli, Local},
    Error, INVALID,
};
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

pub(crate) fn is_cc(s: &str) -> bool {
    s.strip_prefix("cc").is_some_and(|n| {
        !n.is_empty()
            && n.len() <= 14
            && !n.starts_with('0')
            && n.bytes().all(|b| b.is_ascii_digit())
    })
}
pub(in crate::history) fn source(volume: &str) -> Result<&str, Error> {
    volume
        .strip_suffix("-home")
        .filter(|s| is_cc(s))
        .ok_or(INVALID)
}
pub(in crate::history) fn local_cli(name: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|d| d.is_absolute() && executable(&d.join(name)))
    })
}
fn executable(p: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        p.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        p.is_file()
    }
}
pub(crate) fn launcher(s: &str) -> Option<PathBuf> {
    if !is_cc(s) {
        return None;
    }
    let path = std::env::home_dir()?.join(".local/bin").join(s);
    // Preserve argv[0] (ccenv dispatches on the symlink basename).
    let real = path.canonicalize().ok()?;
    (path.is_absolute() && real.file_name()? == "ccenv" && executable(&real)).then_some(path)
}
fn candidates() -> Vec<String> {
    let mut ids = Vec::new();
    if let Some(dir) = std::env::home_dir().and_then(|p| p.join(".local/bin").read_dir().ok()) {
        for name in dir
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
        {
            if launcher(&name).is_some() {
                ids.push(name)
            }
        }
    }
    ids.sort_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));
    ids
}

struct Inventory {
    when: Instant,
    result: Result<Vec<String>, Error>,
}
static CACHE: Mutex<Option<Inventory>> = Mutex::new(None);
pub(super) fn retry() {
    if let Ok(mut guard) = CACHE.lock() {
        *guard = None
    }
}
pub(super) fn available() -> Result<Vec<String>, Error> {
    let mut cache = CACHE.lock().map_err(|_| INVALID)?;
    if let Some(c) = cache
        .as_ref()
        .filter(|c| c.when.elapsed() < Duration::from_secs(if c.result.is_ok() { 10 } else { 2 }))
    {
        return c.result.clone();
    }
    let mut ids = candidates();
    let result = if ids.is_empty() {
        Ok(ids)
    } else {
        Local::connect(&Cli)
            .and_then(|l| l.volumes())
            .map(|volumes| {
                ids.retain(|s| volumes.lines().any(|v| source(v).ok() == Some(s)));
                ids
            })
    };
    *cache = Some(Inventory {
        when: Instant::now(),
        result: result.clone(),
    });
    result
}

pub(in crate::history) fn installed(include_accounts: bool) -> serde_json::Value {
    let mut rows = Vec::new();
    for (id, name) in [("codex", "Codex"), ("pi", "Pi")] {
        if local_cli(id) {
            rows.push(serde_json::json!({"id":id,"name":name}));
        }
    }
    if !include_accounts {
        return serde_json::Value::Array(rows);
    }
    for id in available().unwrap_or_default() {
        rows.push(serde_json::json!({"id":id,"name":id}));
    }
    serde_json::Value::Array(rows)
}
