//! Only an opaque ID crosses back to WebContent. Paths for picker uploads come
//! exclusively from NSOpenPanel; neither the name nor the supplied MIME is trusted.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::{
    io::Write,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    sync::OnceLock,
};
use tempfile::{NamedTempFile, TempDir};

pub const MAX_BYTES: usize = 20 * 1024 * 1024;
pub const MAX_WIRE: usize = MAX_BYTES.div_ceil(3) * 4 + 4096;
const IMAGE_TYPES: [&str; 3] = ["image/png", "image/jpeg", "image/webp"];
const MAX_PER_MESSAGE: usize = 8;
const TOTAL_BYTES: usize = 4 * MAX_BYTES;
pub fn limits() -> Value {
    json!({"types":IMAGE_TYPES,"maxFiles":MAX_PER_MESSAGE,"maxBytes":MAX_BYTES,"maxTotalBytes":TOTAL_BYTES})
}
pub fn verify_batch(files: &[Value]) -> Result<(), Value> {
    if files.len() > MAX_PER_MESSAGE {
        return Err(large(files.len() as u64));
    }
    let mut total = 0;
    for file in files {
        if !file["mime"]
            .as_str()
            .is_some_and(|s| IMAGE_TYPES.contains(&s))
        {
            return Err(error("unsupported_type"));
        }
        let size = file["size"]
            .as_u64()
            .ok_or_else(|| error("attachment_expired"))?;
        if size > MAX_BYTES as u64 {
            return Err(large(size));
        }
        total += size;
        if total > TOTAL_BYTES as u64 {
            return Err(large(total));
        }
    }
    Ok(())
}
const MAX_ITEMS: usize = 256;
const LIMIT: usize = 512 * 1024 * 1024;

struct Item {
    file: NamedTempFile,
    rev: String,
    name: String,
    size: usize,
    mime: &'static str,
}
struct Store {
    items: HashMap<String, Item>,
    _lease: File,
    root: TempDir,
}
fn private_dir(path: &Path) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)?;
    let m = path.symlink_metadata()?;
    if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}
impl Store {
    fn new(base: &Path) -> io::Result<Self> {
        private_dir(base)?;
        let base = base.canonicalize()?;
        // A snapshot of the PID is not a lease. Hold the lock until all files
        // are gone. Serialise creation and scavenging across app instances.
        let gate = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(base.join(".gate"))?;
        gate.lock()?;
        for entry in fs::read_dir(&base)?.flatten() {
            if !entry.file_name().as_encoded_bytes().starts_with(b"draft-")
                || !entry.file_type().is_ok_and(|t| t.is_dir())
            {
                continue;
            }
            let path = entry.path();
            if let Ok(lease) = File::options()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(path.join(".active"))
            {
                if lease.metadata().is_ok_and(|m| m.is_file()) && lease.try_lock().is_ok() {
                    let _ = fs::remove_dir_all(path);
                }
            }
        }
        let root = tempfile::Builder::new()
            .prefix("draft-")
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(&base)?;
        let lease = File::options()
            .create_new(true)
            .read(true)
            .write(true)
            .mode(0o600)
            .open(root.path().join(".active"))?;
        lease.try_lock()?;
        Ok(Self {
            root,
            _lease: lease,
            items: HashMap::new(),
        })
    }
    fn stage(&self, name: &str, data: &[u8]) -> Result<Item, Value> {
        if name.is_empty()
            || name.len() > 255
            || name == "."
            || name == ".."
            || name.contains(['/', '\\'])
            || name.chars().any(char::is_control)
        {
            return Err(error("name_invalid"));
        }
        if data.len() > MAX_BYTES {
            return Err(large(data.len() as u64));
        }
        let (mime, suffix) = classify(name, data)?;
        let mut file = tempfile::Builder::new()
            .prefix("file-")
            .suffix(suffix)
            .permissions(fs::Permissions::from_mode(0o600))
            .tempfile_in(self.root.path())
            .map_err(io_error)?;
        file.write_all(data).map_err(io_error)?;
        let rev = revision(&file.as_file().metadata().map_err(io_error)?);
        Ok(Item {
            file,
            name: name.into(),
            size: data.len(),
            rev,
            mime,
        })
    }
    fn import(&mut self, input: Input, page: u64, tickets: &Tickets) -> Response {
        let mut items = vec![];
        let mut bytes: usize = self.items.values().map(|i| i.size).sum();
        let mut add = |name: &str, data: &[u8]| {
            bytes += data.len();
            if bytes > LIMIT || items.len() + self.items.len() >= MAX_ITEMS {
                return Err(large(bytes as u64));
            }
            items.push(self.stage(name, data)?);
            Ok(())
        };
        match input {
            Input::Data(p) => {
                let data = p["data"].as_str().ok_or_else(|| error("denied"))?;
                if data.len() > MAX_BYTES.div_ceil(3) * 4 {
                    return Err(large((data.len() / 4 * 3) as u64));
                }
                let bytes = STANDARD.decode(data).map_err(|_| error("denied"))?;
                add(string(&p, "name", 255)?, &bytes)?;
            }
            Input::Picked(paths) => {
                if paths.len() > MAX_ITEMS {
                    return Err(error("denied"));
                }
                for path in paths {
                    let name = path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .ok_or_else(|| error("name_invalid"))?;
                    let (file, meta) = regular(&path)?;
                    if meta.len() > MAX_BYTES as u64 {
                        return Err(large(meta.len()));
                    }
                    let mut bytes = Vec::new();
                    (&file)
                        .take(MAX_BYTES as u64 + 1)
                        .read_to_end(&mut bytes)
                        .map_err(io_error)?;
                    if revision(&meta) != revision(&file.metadata().map_err(io_error)?)
                        || meta.len() != bytes.len() as u64
                    {
                        return Err(error("conflict"));
                    }
                    add(name, &bytes)?;
                }
            }
        }
        // Publish only after the entire selection succeeded.
        let mut files = vec![];
        for item in items {
            let id = media::key();
            let mut result = json!({"id":id,"name":item.name,"size":item.size,"type":item.mime});
            if item.mime.starts_with("image/") {
                if let Ok(meta) = item.file.as_file().metadata() {
                    result["url"] = tickets.issue(page, item.file.path(), &meta, true).into()
                }
            }
            self.items.insert(id, item);
            files.push(result)
        }
        Ok(json!({"files":files}))
    }
    fn get(&self, id: &str) -> Response {
        let expired = || error("attachment_expired");
        let item = self.items.get(id).ok_or_else(expired)?;
        let path = item.file.path();
        let (_, meta) = regular(path).map_err(|_| expired())?;
        if revision(&meta) != item.rev || path.canonicalize().ok().as_deref() != Some(path) {
            return Err(expired());
        }
        Ok(json!({"name":item.name,"path":path,"mime":item.mime,"size":item.size}))
    }
}
fn large(size: u64) -> Value {
    json!({"code":"too_large","size":size,"message":"too_large"})
}
fn classify(name: &str, data: &[u8]) -> Result<(&'static str, &'static str), Value> {
    let mime = media::sniff(data);
    let suffix = match mime {
        Some("image/png") => ".png",
        Some("image/jpeg") => ".jpg",
        Some("image/webp") => ".webp",
        Some("image/gif") => ".gif",
        Some("image/bmp") => ".bmp",
        Some("image/tiff") => ".tiff",
        Some("image/heic") => ".heic",
        Some("image/avif") => ".avif",
        Some("application/pdf") => ".pdf",
        _ if !media::candidate(Path::new(name))
            && !data.contains(&0)
            && std::str::from_utf8(data).is_ok() =>
        {
            ".txt"
        }
        _ => return Err(error("unsupported_type")),
    };
    Ok((mime.unwrap_or("text/plain"), suffix))
}

enum Input {
    Data(Value),
    Picked(Vec<PathBuf>),
}
type Shared = Arc<OnceLock<Mutex<Option<Store>>>>;
pub struct Uploads {
    queue: SyncSender<(Job, Option<Vec<PathBuf>>)>,
    store: Shared,
}
impl Uploads {
    pub fn start(page: Arc<AtomicU64>, out: SyncSender<Delivery>, tickets: Tickets) -> Self {
        let (queue, rx) = mpsc::sync_channel::<(Job, Option<Vec<PathBuf>>)>(2);
        let store = Shared::default();
        let local = store.clone();
        thread::spawn(move || {
            let base = env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|h| h.is_absolute())
                .map(|h| {
                    h.join("Library/Caches")
                        .join(env!("CFBundleIdentifier"))
                        .join("attachments")
                });
            if let Some(dir) = base.as_deref() {
                local.get_or_init(|| Mutex::new(Store::new(dir).ok()));
            }
            for (job, paths) in rx {
                if page.load(Ordering::Acquire) != job.page {
                    continue;
                }
                let result = (|| {
                    let mut slot = local
                        .get()
                        .and_then(|m| m.lock().ok())
                        .ok_or_else(|| error("unavailable"))?;
                    let store = slot.as_mut().ok_or_else(|| error("unavailable"))?;
                    match job.method.as_str() {
                        "attachments.pick" => store.import(
                            Input::Picked(paths.ok_or_else(|| error("denied"))?),
                            job.page,
                            &tickets,
                        ),
                        "attachments.add" => store
                            .import(Input::Data(job.params), job.page, &tickets)
                            .map(|mut v| v["files"][0].take()),
                        "attachments.discard" => {
                            let ids = ids(&job.params["ids"])?;
                            for id in ids {
                                store.items.remove(id);
                            }
                            Ok(json!({}))
                        }
                        _ => Err(error("unsupported")),
                    }
                })();
                if out.send(Delivery::Reply(job.page, job.id, result)).is_err() {
                    break;
                }
                wake()
            }
        });
        Self { queue, store }
    }
    pub fn submit(&self, job: Job, picked: Option<Vec<PathBuf>>) -> bool {
        self.queue.try_send((job, picked)).is_ok()
    }
    pub fn close(&self) {
        if let Some(mut slot) = self.store.get().and_then(|m| m.lock().ok()) {
            slot.take();
        }
    }
    pub fn resolver(&self) -> Resolver {
        Resolver(self.store.clone())
    }
}
fn ids(v: &Value) -> Result<Vec<&str>, Value> {
    v.as_array()
        .filter(|a| a.len() <= MAX_ITEMS)
        .ok_or_else(|| error("denied"))?
        .iter()
        .map(|i| {
            i.as_str()
                .filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or_else(|| error("attachment_expired"))
        })
        .collect()
}
#[derive(Default, Clone)]
pub struct Resolver(Shared);
#[cfg(test)]
#[path = "attachment_tests.rs"]
mod tests;
impl Resolver {
    #[cfg(test)]
    pub(crate) fn image_fixture(root: &Path) -> (Self, Value) {
        let mut store = Store::new(&root.join("attachments")).unwrap();
        let image = store
            .import(
                Input::Data(
                    json!({"name":"example.png","data":STANDARD.encode(b"\x89PNG\r\n\x1a\n")}),
                ),
                1,
                &Tickets::default(),
            )
            .unwrap();
        let slot = Self::default();
        slot.0.get_or_init(|| Mutex::new(Some(store)));
        (slot, json!([image["files"][0]["id"]]))
    }
    pub fn resolve(&self, v: &Value) -> Result<Vec<Value>, Value> {
        let ids = ids(v)?;
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let slot = self
            .0
            .get()
            .and_then(|m| m.lock().ok())
            .ok_or_else(|| error("attachment_expired"))?;
        let store = slot.as_ref().ok_or_else(|| error("attachment_expired"))?;
        ids.into_iter().map(|id| store.get(id)).collect()
    }
}
