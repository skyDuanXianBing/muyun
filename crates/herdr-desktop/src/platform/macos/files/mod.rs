//! File operations run on a small pool independent of WebKit, directory watchers
//! and the helper process. Never treat path-like prose as permission to execute.
pub mod attachments;
pub mod changes;
mod directory;
mod media;
#[cfg(test)]
mod tests;
mod watch;

use super::{
    assets::Asset,
    service::{error, open, string, Delivery, Job, Response},
    wake,
};
pub use media::{key as operation_id, sniff, Tickets};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    env,
    fs::{self, File, Metadata},
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{self, SyncSender},
        Arc, Mutex,
    },
    thread,
};

pub type Roots = Arc<Mutex<HashMap<String, PathBuf>>>;
pub struct Files {
    pool: SyncSender<Job>,
    watch: watch::Watcher,
    search: Arc<AtomicU64>,
    completion: Arc<AtomicU64>,
}
impl Files {
    pub fn start(
        page: Arc<AtomicU64>,
        out: SyncSender<Delivery>,
        tickets: Tickets,
        roots: Roots,
    ) -> Self {
        let (pool, rx) = mpsc::sync_channel::<Job>(64);
        let rx = Arc::new(Mutex::new(rx));
        let search = Arc::new(AtomicU64::new(0));
        let completion = Arc::new(AtomicU64::new(0));
        for _ in 0..4 {
            let completion = completion.clone();
            let (rx, roots, page, out, tickets, search) = (
                rx.clone(),
                roots.clone(),
                page.clone(),
                out.clone(),
                tickets.clone(),
                search.clone(),
            );
            thread::spawn(move || loop {
                let Ok(job) = rx.lock().expect("file queue").recv() else {
                    break;
                };
                let stale = || {
                    page.load(Ordering::Acquire) != job.page
                        || (job.method == "complete.files"
                            && completion.load(Ordering::Acquire) != job.id)
                        || (job.method == "files.search"
                            && search.load(Ordering::Acquire) != job.id)
                };
                let result = if stale() {
                    Err(error("unavailable"))
                } else {
                    dispatch(&job, &tickets, &roots, &stale)
                };
                if out.send(Delivery::Reply(job.page, job.id, result)).is_err() {
                    break;
                }
                wake()
            });
        }
        Self {
            pool,
            watch: watch::Watcher::start(page, out),
            search,
            completion,
        }
    }
    pub fn submit(&self, job: Job) -> bool {
        if job.method == "files.watch" {
            return self.watch.set(job);
        }
        if job.method == "files.search" {
            self.search.store(job.id, Ordering::Release)
        }
        if job.method == "complete.files" {
            self.completion.store(job.id, Ordering::Release)
        }
        self.pool.try_send(job).is_ok()
    }
    pub fn focus(&self, visible: bool) {
        self.watch.focus(visible)
    }
    pub fn current_watch(&self) -> u64 {
        self.watch.current()
    }
}
fn io_error(e: io::Error) -> Value {
    error(match e.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => "not_found",
        io::ErrorKind::PermissionDenied => "denied",
        io::ErrorKind::IsADirectory => "is_dir",
        _ => "internal",
    })
}
fn absolute(path: &str, home: &Path) -> Option<PathBuf> {
    let p = if path == "~" {
        home.to_owned()
    } else if let Some(rest) = path.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(path)
    };
    p.is_absolute().then_some(p)
}
fn paths(p: &Value, max: usize) -> Result<Vec<&str>, Value> {
    let values = p["paths"]
        .as_array()
        .filter(|v| v.len() <= max)
        .ok_or_else(|| error("denied"))?;
    values
        .iter()
        .map(|v| {
            v.as_str()
                .filter(|s| s.len() <= 4096 && !s.contains('\0'))
                .ok_or_else(|| error("denied"))
        })
        .collect()
}
pub(super) fn browse_root(selected: &Path) -> &Path {
    selected
        .ancestors()
        .find(|p| p.join(".git").exists())
        .unwrap_or(selected)
}
fn allow_listing(roots: &Roots, p: &Value, path: &Path) -> Result<(), Value> {
    let candidates = {
        let map = roots.lock().map_err(|_| error("unavailable"))?;
        if p.get("projectId").is_some() {
            vec![map
                .get(string(p, "projectId", 256)?)
                .ok_or_else(|| error("not_found"))?
                .clone()]
        } else {
            map.values().cloned().collect()
        }
    };
    if candidates.into_iter().any(|r| {
        r.canonicalize()
            .ok()
            .is_some_and(|d| d.is_dir() && path.starts_with(browse_root(&d)))
    }) {
        Ok(())
    } else {
        Err(error("denied"))
    }
}
fn dispatch(job: &Job, tickets: &Tickets, roots: &Roots, stale: &dyn Fn() -> bool) -> Response {
    let p = &job.params;
    let home = PathBuf::from(env::var_os("HOME").ok_or_else(|| error("unavailable"))?);
    if job.method == "complete.files" {
        let id = string(p, "projectId", 256)?;
        let root = roots
            .lock()
            .ok()
            .and_then(|r| r.get(id).cloned())
            .ok_or_else(|| error("workspace_not_found"))?;
        let result = directory::complete(&root, p, stale)?;
        if stale() || !roots.lock().is_ok_and(|r| r.get(id) == Some(&root)) {
            return Err(error("unavailable"));
        }
        return Ok(result);
    }
    if job.method == "files.resolve" {
        let root = p["projectId"]
            .as_str()
            .and_then(|id| roots.lock().ok()?.get(id).cloned());
        return resolve(p, root.as_deref(), &home, tickets, job.page);
    }
    let path = absolute(string(p, "path", 4096)?, &home)
        .ok_or_else(|| error("denied"))?
        .canonicalize()
        .map_err(io_error)?;
    if matches!(job.method.as_str(), "files.list" | "files.search") {
        allow_listing(roots, p, &path)?
    }
    match job.method.as_str() {
        "files.read" => read(&path, tickets, job.page),
        "files.list" => directory::list(&path, None, 2000, stale),
        "files.search" => {
            let limit = p["limit"]
                .as_u64()
                .filter(|v| (1..=2000).contains(v))
                .ok_or_else(|| error("denied"))?;
            directory::list(&path, Some(string(p, "query", 512)?), limit as usize, stale)
        }
        "files.reveal" | "files.openExternal" => {
            let reveal = job.method == "files.reveal" || reveal_only(&path)?;
            if stale() {
                return Err(error("unavailable"));
            }
            open(path.to_str().ok_or_else(|| error("unsupported"))?, reveal)
        }
        _ => Err(error("unsupported")),
    }
}
fn resolve(
    p: &Value,
    project: Option<&Path>,
    home: &Path,
    tickets: &Tickets,
    page: u64,
) -> Response {
    let base = if p["base"].is_null() || p["base"] == "" {
        None
    } else {
        absolute(string(p, "base", 4096)?, home)
            .and_then(|v| v.canonicalize().ok())
            .filter(|v| v.is_dir())
    };
    let project = project.and_then(|v| v.canonicalize().ok());
    let roots = || base.iter().chain(&project);
    let entries = paths(p, 100)?
        .into_iter()
        .map(|s| {
            if s.is_empty() {
                return Value::Null;
            }
            let path = if let Some(path) = absolute(s, home) {
                path.canonicalize().ok()
            } else {
                roots().find_map(|r| r.join(s).canonicalize().ok())
            };
            let Some(path) = path else { return Value::Null };
            let Some((mut item, meta)) = entry(&path) else {
                return Value::Null;
            };
            if meta.is_file() && roots().any(|r| path.starts_with(r)) && media::candidate(&path) {
                item["url"] = tickets.issue(page, &path, &meta, true).into()
            }
            item
        })
        .collect::<Vec<_>>();
    Ok(json!({"entries":entries}))
}
fn entry(path: &Path) -> Option<(Value, Metadata)> {
    let meta = path.metadata().ok()?;
    let kind = if meta.is_file() {
        "file"
    } else if meta.is_dir() {
        "dir"
    } else {
        return None;
    };
    let mut item = json!({"path":path.to_str()?,"name":path.file_name().unwrap_or(path.as_os_str()).to_str()?,"kind":kind});
    if meta.is_file() {
        item["size"] = meta.len().into()
    }
    Some((item, meta))
}
fn revision(m: &Metadata) -> String {
    format!(
        "{}:{}:{}:{}:{}:{}:{}",
        m.dev(),
        m.ino(),
        m.len(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime(),
        m.ctime_nsec()
    )
}
fn regular(path: &Path) -> Result<(File, Metadata), Value> {
    let meta = path.symlink_metadata().map_err(io_error)?;
    if meta.is_dir() {
        return Err(error("is_dir"));
    }
    if !meta.is_file() {
        return Err(error("unsupported"));
    }
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(io_error)?;
    let actual = file.metadata().map_err(io_error)?;
    if !actual.is_file() || meta.dev() != actual.dev() || meta.ino() != actual.ino() {
        return Err(error("denied"));
    }
    Ok((file, actual))
}
const TEXT: u64 = 2 * 1024 * 1024;
fn read(path: &Path, tickets: &Tickets, page: u64) -> Response {
    let (mut file, meta) = regular(path)?;
    let mut data = Vec::new();
    (&mut file)
        .take(512)
        .read_to_end(&mut data)
        .map_err(io_error)?;
    let mut out = json!({"path":path,"name":path.file_name().and_then(|v|v.to_str()),"size":meta.len(),"mtime":meta.mtime()*1000+meta.mtime_nsec()/1_000_000,"rev":revision(&meta),"format":"other"});
    let large = || json!({"code":"too_large","message":"too_large","size":meta.len()});
    if let Some(mime) = media::sniff(&data) {
        if meta.len() > media::MAX {
            return Err(large());
        }
        out["format"] = if mime == "application/pdf" {
            "pdf"
        } else {
            "image"
        }
        .into();
        out["url"] = tickets.issue(page, path, &meta, false).into()
    } else if !data.contains(&0) {
        if meta.len() > TEXT {
            return Err(large());
        }
        file.take(TEXT + 1)
            .read_to_end(&mut data)
            .map_err(io_error)?;
        if data.len() as u64 > TEXT {
            return Err(large());
        }
        if !data.contains(&0) {
            if let Ok(text) = String::from_utf8(data) {
                out["format"] = "text".into();
                out["text"] = text.into()
            }
        }
    }
    Ok(out)
}
// Opt in only ordinary documents. Apps/packages, scripts, executables, aliases,
// command files, installers and unfamiliar types always go to Finder instead.
fn reveal_only(path: &Path) -> Result<bool, Value> {
    let meta = path.metadata().map_err(io_error)?;
    if !meta.is_file() || meta.mode() & 0o111 != 0 {
        return Ok(true);
    }
    let ext = path
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !matches!(
        ext.as_str(),
        "txt"
            | "md"
            | "csv"
            | "tsv"
            | "json"
            | "log"
            | "toml"
            | "yaml"
            | "yml"
            | "pdf"
            | "jpg"
            | "jpeg"
            | "png"
            | "gif"
            | "webp"
            | "heic"
            | "tiff"
            | "bmp"
            | "mp3"
            | "mp4"
            | "m4a"
            | "mov"
            | "wav"
            | "docx"
            | "xlsx"
            | "pptx"
            | "rtf"
            | "html"
            | "css"
    ) {
        return Ok(true);
    }
    let (mut file, _) = regular(path)?;
    let mut b = [0; 4];
    let n = file.read(&mut b).map_err(io_error)?;
    Ok(b[..n].starts_with(b"#!")
        || b[..n].starts_with(b"MZ")
        || matches!(
            &b,
            b"\x7fELF"
                | b"\xcf\xfa\xed\xfe"
                | b"\xfe\xed\xfa\xcf"
                | b"\xca\xfe\xba\xbe"
                | b"\xce\xfa\xed\xfe"
                | b"\xfe\xed\xfa\xce"
        ))
}
