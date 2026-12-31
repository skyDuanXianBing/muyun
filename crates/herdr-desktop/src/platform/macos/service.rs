//! Background owner of host data. Only IDs, JSON and asset bytes cross threads;
//! WebKit tasks, blocks, views and event objects never leave the main thread.
use super::{
    assets::{self, Asset},
    catalog::Catalog,
    files::{attachments::Uploads, Files, Roots, Tickets},
    wake,
};
use serde_json::{json, Value};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender},
        Arc,
    },
    thread,
};

pub type Response = Result<Value, Value>;
pub fn error(code: &str) -> Value {
    json!({"code":code,"message":code})
}
pub fn string<'a>(params: &'a Value, key: &str, max: usize) -> Result<&'a str, Value> {
    params[key]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= max && !s.contains('\0'))
        .ok_or_else(|| error("denied"))
}
pub fn envelope(result: Response) -> Value {
    match result {
        Ok(result) => json!({"ok":true,"result":result}),
        Err(error) => json!({"ok":false,"error":error}),
    }
}
pub struct Job {
    pub page: u64,
    pub id: u64,
    pub method: String,
    pub params: Value,
}
pub enum Delivery {
    Window(u64, u64, Response),
    Preferences(u64, Value),
    Reply(u64, u64, Response),
    Attached(u64, u64, Result<super::overlay::Attached, Value>),
    Revoked(u64, u64),
    Asset(u64, Option<Asset>),
    OriginalAsset(u64, u64, Asset),
    Original(u64, u64, u64, Response),
    Changes(u64, u64, Value),
    Events(u64, Option<u64>, Vec<Value>),
}
pub struct Service {
    pub files: Files,
    pub drafts: super::drafts::Port,
    pub changes: super::files::changes::Changes,
    pub uploads: Uploads,
    pub first: super::catalog::FirstGate,
    pub answers: super::catalog::AnswerAccess,
    pub terminal: Arc<AtomicU64>,
    pub visible: Arc<AtomicBool>,
    pub on_screen: Arc<AtomicBool>,
    pub refresh: Arc<AtomicBool>,
    pub jobs: SyncSender<Job>,
    pub assets: SyncSender<(u64, String)>,
    pub originals: super::catalog::originals::Vault,
    pub output: Receiver<Delivery>,
    pub page: Arc<AtomicU64>,
}
impl Service {
    pub fn start(session: Option<Value>) -> Self {
        let page = Arc::new(AtomicU64::new(0));
        let (send, output) = mpsc::sync_channel(64);
        let (assets, requests) = mpsc::sync_channel::<(u64, String)>(256);
        let tickets = Tickets::default();
        let roots = Roots::default();
        let changes =
            super::files::changes::Changes::start(roots.clone(), page.clone(), send.clone());
        let files = Files::start(page.clone(), send.clone(), tickets.clone(), roots.clone());
        let uploads = Uploads::start(page.clone(), send.clone(), tickets.clone());
        let resolver = uploads.resolver();
        let mut originals = super::catalog::originals::Originals::default();
        let vault = originals.vault.clone();
        let images = vault.clone();
        let media_page = page.clone();
        let out = send.clone();
        thread::spawn(move || {
            let root = env::current_exe().ok().and_then(|exe| {
                exe.parent()?
                    .parent()?
                    .join("Resources/ui")
                    .canonicalize()
                    .ok()
            });
            for (id, url) in requests {
                let asset = if let Some(key) = assets::token(&url) {
                    if let Some((epoch, asset)) = images.take(key) {
                        if out.send(Delivery::OriginalAsset(id, epoch, asset)).is_err() {
                            break;
                        }
                        wake();
                        continue;
                    }
                    tickets.take(media_page.load(Ordering::Acquire), key)
                } else {
                    root.as_ref().and_then(|root| assets::bundled(root, &url))
                };
                if out.send(Delivery::Asset(id, asset)).is_err() {
                    break;
                }
                wake()
            }
        });
        let (jobs, requests) = mpsc::sync_channel::<Job>(64);
        let visible = Arc::new(AtomicBool::new(false));
        let on_screen = Arc::new(AtomicBool::new(false));
        let shown = on_screen.clone();
        let refresh = Arc::new(AtomicBool::new(false));
        let (active, force) = (visible.clone(), refresh.clone());
        let terminal = Arc::new(AtomicU64::new(0));
        let wanted = terminal.clone();
        let generation = page.clone();
        let first = super::catalog::FirstGate::default();
        let gate = first.clone();
        let answers = super::catalog::AnswerAccess::default();
        let access = answers.clone();
        thread::spawn(move || {
            let prefs = env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|h| h.is_absolute())
                .map(|h| {
                    h.join("Library/Application Support")
                        .join(env!("CFBundleIdentifier"))
                        .join("prefs.json")
                });
            let mut attached: Option<(u64, String, Value)> = None;
            let mut catalog = Catalog::new(roots, None);
            let submissions = super::catalog::Submissions::new(resolver.clone());
            let mut starts = super::catalog::Starts::new(resolver, gate);
            let mut transfers = super::catalog::Transfers::default();
            let mut notifications = super::catalog::notify::Notifications::default();
            let actions = super::catalog::Actions::new(access);
            let mut listings = super::catalog::Listings::default();
            let mut models = super::catalog::Models::default();
            loop {
                let job = requests
                    .recv_timeout(models.wait(listings.wait(originals.wait(catalog.wait()))));
                let page = generation.load(Ordering::Acquire);
                if catalog.page != 0 && catalog.page != page {
                    catalog.reset(0)
                }
                match job {
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => (),
                    Ok(job) => {
                        if page != job.page {
                            continue;
                        }
                        if matches!(
                            job.method.as_str(),
                            "notify.get" | "notify.set" | "notify.openSettings"
                        ) {
                            notifications.request(&catalog, job, send.clone());
                            continue;
                        }
                        if matches!(
                            job.method.as_str(),
                            "folder.scan" | "folder.scanStop" | "clone.start" | "clone.cancel"
                        ) {
                            if let Some(result) = transfers.start(&catalog, &job).transpose() {
                                if send.send(Delivery::Reply(page, job.id, result)).is_err() {
                                    break;
                                }
                                wake();
                            }
                            continue;
                        }
                        if super::catalog::Listings::handles(&job.method) {
                            if let Some(reply) = listings.begin(&mut catalog, job) {
                                if send.send(reply).is_err() {
                                    break;
                                }
                                wake();
                            }
                            continue;
                        }
                        if matches!(job.method.as_str(), "session.end" | "session.reopen") {
                            let result = if job.method == "session.end" {
                                catalog.end(&job, &generation)
                            } else {
                                catalog.reopen(&job, &generation)
                            };
                            if result.is_ok() {
                                force.store(true, Ordering::Release);
                            }
                            if send.send(Delivery::Reply(page, job.id, result)).is_err() {
                                break;
                            }
                            wake();
                            continue;
                        }
                        if job.method == "session.create" {
                            if let Err(e) = starts.begin(&catalog, &job) {
                                if send.send(Delivery::Reply(page, job.id, Err(e))).is_err() {
                                    break;
                                }
                                wake()
                            }
                            continue;
                        }
                        if matches!(job.method.as_str(), "source.controls" | "controls.refresh") {
                            if let Err(e) = models.start(&catalog, &job) {
                                if send.send(Delivery::Reply(page, job.id, Err(e))).is_err() {
                                    break;
                                }
                                wake();
                            }
                            continue;
                        }
                        if super::catalog::Actions::handles(&job.method) {
                            let id = job.id;
                            if let Err(e) = actions.start(
                                &catalog,
                                job,
                                generation.clone(),
                                send.clone(),
                                force.clone(),
                            ) {
                                if send.send(Delivery::Reply(page, id, Err(e))).is_err() {
                                    break;
                                }
                                wake();
                            }
                            continue;
                        }
                        if matches!(job.method.as_str(), "message.image" | "message.output") {
                            if let Err(e) = originals.start(&mut catalog, &job) {
                                if send.send(Delivery::Reply(page, job.id, Err(e))).is_err() {
                                    break;
                                }
                                wake()
                            }
                            continue;
                        }
                        if job.method == "session.window" {
                            let result = catalog.window_target(&job.params);
                            if send.send(Delivery::Window(page, job.id, result)).is_err() {
                                break;
                            }
                            wake();
                            continue;
                        }
                        if job.method == "session.send" {
                            if let Err(e) =
                                submissions.start(&catalog, &job, generation.clone(), send.clone())
                            {
                                if send.send(Delivery::Reply(page, job.id, Err(e))).is_err() {
                                    break;
                                }
                                wake()
                            }
                            continue;
                        }
                        if job.method == "session.open" && catalog.provisional(&job.params) {
                            if send
                                .send(Delivery::Reply(
                                    page,
                                    job.id,
                                    Err(catalog.provisional_issue(&job.params)),
                                ))
                                .is_err()
                            {
                                break;
                            }
                            wake();
                            continue;
                        }
                        if job.method == "terminal.attach" {
                            let result = super::overlay::attach(&mut catalog, &job, &wanted);
                            attached = result
                                .as_ref()
                                .ok()
                                .map(|a| (job.id, a.session.clone(), a.binding.clone()));
                            if send.send(Delivery::Attached(page, job.id, result)).is_err() {
                                break;
                            }
                            wake();
                            continue;
                        }
                        let mut result = if job.method.starts_with("history.")
                            || job.method.starts_with("session.")
                            || job.method.starts_with("worktree.")
                            || job.method.starts_with("folder.")
                            || job.method.starts_with("tag.")
                            || job.method.starts_with("project.")
                            || matches!(
                                job.method.as_str(),
                                "complete.slash" | "prediction.settings"
                            ) {
                            catalog.request(&job)
                        } else {
                            handle(&job, prefs.as_deref())
                        };
                        if job.method == "app.init" {
                            if let Err(issue) = catalog.prepare() {
                                result = Err(issue);
                            }
                            if let Ok(data) = &mut result {
                                catalog.init(page, data);
                                if let Some(target) = session.as_ref() {
                                    catalog.prepare_window(target, data);
                                }
                                transfers.init(data);
                                if session.is_none() && data["capabilities"]["newControls"] == true
                                {
                                    models.warm(&catalog);
                                }
                                data["capabilities"]["drafts"] = super::drafts::enabled().into();
                            }
                            force.store(false, Ordering::Release);
                        }
                        if job.method == "prefs.set"
                            && result.is_ok()
                            && send
                                .send(Delivery::Preferences(page, job.params["patch"].clone()))
                                .is_err()
                        {
                            break;
                        }
                        if !catalog.events.is_empty()
                            && (job.method.starts_with("tag.")
                                || job.method.starts_with("project.")
                                || matches!(
                                    job.method.as_str(),
                                    "session.mark" | "session.markMany" | "session.rename"
                                ))
                        {
                            super::drafts::migrate(&catalog.events);
                            if send
                                .send(Delivery::Events(
                                    page,
                                    None,
                                    std::mem::take(&mut catalog.events),
                                ))
                                .is_err()
                            {
                                break;
                            }
                        }
                        if send.send(Delivery::Reply(page, job.id, result)).is_err() {
                            break;
                        }
                        wake()
                    }
                }
                catalog.tick(
                    active.load(Ordering::Acquire) || attached.is_some(),
                    force.swap(false, Ordering::AcqRel),
                    shown.load(Ordering::Acquire),
                );
                for reply in models
                    .poll(&mut catalog)
                    .into_iter()
                    .chain(listings.poll(&mut catalog))
                    .chain(originals.poll(&mut catalog))
                {
                    if send.send(reply).is_err() {
                        return;
                    }
                    wake();
                }
                if let Some(reply) = transfers.poll(&mut catalog, page) {
                    if send.send(reply).is_err() {
                        break;
                    }
                    wake();
                }
                if let Some(reply) = starts.poll(&mut catalog, page) {
                    if send.send(reply).is_err() {
                        break;
                    }
                    wake()
                }
                if let Some((id, session, binding)) = &mut attached {
                    if *id != wanted.load(Ordering::Acquire) {
                        attached = None
                    } else if !catalog.retain_terminal(session, binding) {
                        if send.send(Delivery::Revoked(page, *id)).is_err() {
                            break;
                        }
                        wake();
                        attached = None;
                    }
                }
                notifications.tick(
                    &mut catalog,
                    &active,
                    attached.as_ref().map(|(_, session, _)| session.as_str()),
                );
                let conflict = actions.poll_conflict(&mut catalog);
                if !catalog.events.is_empty() {
                    super::drafts::migrate(&catalog.events);
                    if send
                        .send(Delivery::Events(
                            page,
                            None,
                            std::mem::take(&mut catalog.events),
                        ))
                        .is_err()
                    {
                        break;
                    }
                    wake()
                }
                if let Some(reply) = conflict {
                    if send.send(reply).is_err() {
                        break;
                    }
                    wake();
                }
            }
        });
        Self {
            drafts: super::drafts::Port::new(page.clone()),
            files,
            changes,
            uploads,
            first,
            answers,
            terminal,
            visible,
            on_screen,
            refresh,
            jobs,
            assets,
            originals: vault,
            output,
            page,
        }
    }
}

fn prefs_at(path: &Path) -> Value {
    fs::read(path)
        .ok()
        .filter(|bytes| bytes.len() <= 256 * 1024)
        .and_then(|v| serde_json::from_slice::<Value>(&v).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}
fn merge(path: &Path, patch: &Value) -> Response {
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    static WRITER: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _writer = WRITER.lock().map_err(|_| error("unavailable"))?;
    let mut value = prefs_at(path);
    let patch = patch.as_object().ok_or_else(|| error("denied"))?;
    for (key, v) in patch {
        value[key] = v.clone()
    }
    let bytes = serde_json::to_vec(&value).map_err(|_| error("internal"))?;
    if bytes.len() > 256 * 1024 {
        return Err(error("too_large"));
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::create_dir_all(path.parent().ok_or_else(|| error("internal"))?)
        .map_err(|_| error("denied"))?;
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .mode(0o600)
        .write(true)
        .open(&tmp)
        .map_err(|_| error("denied"))?;
    if file
        .write_all(&bytes)
        .and_then(|_| fs::rename(&tmp, path))
        .is_err()
    {
        let _ = fs::remove_file(tmp);
        return Err(error("denied"));
    }
    Ok(json!({}))
}

pub fn open(target: &str, reveal: bool) -> Response {
    let mut cmd = Command::new("/usr/bin/open");
    if reveal {
        cmd.arg("-R");
    }
    if cmd
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
    {
        Ok(json!({}))
    } else {
        Err(error("unavailable"))
    }
}
fn browser_url(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    matches!(scheme.to_ascii_lowercase().as_str(), "https" | "http")
        && !url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
        && !rest.starts_with(['/', '?', '#'])
        && !rest.is_empty()
}
fn handle(job: &Job, prefs: Option<&Path>) -> Response {
    let p = &job.params;
    match job.method.as_str() {
        "app.init" => Ok(
            json!({"version":concat!(env!("MUYUN_VERSION")," · Herdr ",env!("CARGO_PKG_VERSION")),"sources":[],"tags":[],"projects":[],"agents":[],"prefs":prefs.map(prefs_at).unwrap_or_else(||json!({})),"capabilities":{"changes":true,"changesStage":true,"changesRevert":true,"moveProject":false,"create":false,"stop":false,"submit":false}}),
        ),
        "prefs.set" => merge(prefs.ok_or_else(|| error("unavailable"))?, &p["patch"]),
        "app.openUrl" => {
            let url = string(p, "url", 8192)?;
            if !browser_url(url) {
                return Err(error("denied"));
            }
            open(url, false)
        }
        _ => Err(error("unsupported")),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn external_protocols_are_not_commands() {
        for url in ["https://example.org/你好", "http://localhost:8080/"] {
            assert!(browser_url(url))
        }
        for url in [
            "file:///a",
            "javascript:1",
            "data:,x",
            "mailto:a",
            "-a",
            "https:///a",
            "https://",
            "https://x\nfoo",
        ] {
            assert!(!browser_url(url))
        }
    }
    #[test]
    fn prefs_merge_preserves_opaque_values() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("prefs");
        merge(&path, &json!({"a":1,"b":false})).unwrap();
        merge(&path, &json!({"a":{"nested":true}})).unwrap();
        assert_eq!(prefs_at(&path), json!({"a":{"nested":true},"b":false}));
        assert!(merge(&path, &json!([])).is_err());
    }
}
