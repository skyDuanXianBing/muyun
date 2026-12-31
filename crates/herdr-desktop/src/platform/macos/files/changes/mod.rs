//! One serial Git worker per window. There is no repository work until a
//! panel opens. Queries can be superseded; mutations are never retried.
mod git;
mod list;
#[cfg(test)]
mod tests;
mod write;
use super::*;
use git::Git;
use std::time::{Duration, Instant};

const MAX_DIFF: usize = 2 * 1024 * 1024;
fn large(size: u64) -> Value {
    json!({"code":"too_large","message":"too_large","size":size})
}
#[derive(Default)]
struct Generation {
    list: AtomicU64,
    diff: AtomicU64,
    watch: AtomicU64,
}
fn run(roots: &Roots, method: &str, p: &Value, cancelled: &dyn Fn() -> bool) -> Response {
    if method == "changes.revert" && p["confirm"] != true {
        return Err(error("needs_confirm"));
    }
    let id = string(p, "projectId", 256)?;
    let root = roots
        .lock()
        .ok()
        .and_then(|r| r.get(id).cloned())
        .ok_or_else(|| error("workspace_not_found"))?;
    if !root.is_absolute() || !root.is_dir() || root.canonicalize().ok().as_ref() != Some(&root) {
        return Err(error("changes_stale"));
    }
    let stale = || cancelled() || !roots.lock().is_ok_and(|r| r.get(id) == Some(&root));
    let git = Git::new(&root, &stale);
    let prefix = git.probe()?;
    match method {
        "changes.list" => list::read(&git, &prefix),
        "changes.diff" => list::diff(&git, &prefix, p),
        "changes.stage" | "changes.unstage" | "changes.revert" => {
            write::apply(&git, &prefix, method, p)
        }
        _ => Err(error("unsupported")),
    }
}
pub struct Changes {
    access: Arc<Generation>,
    worker: SyncSender<Job>,
}
struct Watch {
    id: u64,
    page: u64,
    project: String,
    rev: Option<String>,
    next: Instant,
}
impl Changes {
    pub fn start(roots: Roots, page: Arc<AtomicU64>, out: SyncSender<Delivery>) -> Self {
        let access = Arc::<Generation>::default();
        let gen = access.clone();
        let (worker, rx) = mpsc::sync_channel::<Job>(16);
        thread::spawn(move || {
            let mut watch: Option<Watch> = None;
            loop {
                let delay = watch.as_ref().map_or(Duration::from_secs(3600), |w| {
                    w.next.saturating_duration_since(Instant::now())
                });
                let job = match rx.recv_timeout(delay) {
                    Ok(job) => job,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        let Some(w) = &mut watch else { continue };
                        let stale = || {
                            gen.watch.load(Ordering::Acquire) != w.id
                                || page.load(Ordering::Acquire) != w.page
                        };
                        if stale() {
                            watch = None;
                            continue;
                        }
                        let p = json!({"projectId":w.project});
                        let started = Instant::now();
                        let result = run(&roots, "changes.list", &p, &stale);
                        let heavy = !result.as_ref().is_ok_and(|v| v["truncated"] != true)
                            || started.elapsed() > Duration::from_millis(300);
                        w.next = Instant::now() + Duration::from_secs(if heavy { 6 } else { 1 });
                        if stale() {
                            watch = None;
                            continue;
                        }
                        let rev = result
                            .as_ref()
                            .ok()
                            .and_then(|v| v["rev"].as_str())
                            .map(str::to_owned);
                        if w.rev != rev {
                            w.rev = rev;
                            if out.send(Delivery::Changes(w.page, w.id, p)).is_err() {
                                break;
                            }
                            wake()
                        }
                        continue;
                    }
                };
                let (serial, owner) = (job.id, job.page);
                let method = job.method.as_str();
                let stale = || {
                    page.load(Ordering::Acquire) != owner
                        || match method {
                            "changes.watch" => gen.watch.load(Ordering::Acquire) != serial,
                            "changes.list" => gen.list.load(Ordering::Acquire) != serial,
                            "changes.diff" => gen.diff.load(Ordering::Acquire) != serial,
                            _ => false,
                        }
                };
                let result = if stale() {
                    Err(error("unavailable"))
                } else if method == "changes.watch" {
                    watch = job.params["projectId"].as_str().map(|project| Watch {
                        id: serial,
                        page: owner,
                        project: project.into(),
                        rev: None,
                        next: Instant::now() + Duration::from_secs(1),
                    });
                    Ok(json!({}))
                } else {
                    let result = run(&roots, method, &job.params, &stale);
                    if method == "changes.list" {
                        if let (Some(w), Ok(v)) = (&mut watch, &result) {
                            if job.params["projectId"] == w.project {
                                w.rev = v["rev"].as_str().map(str::to_owned)
                            }
                        }
                    }
                    result
                };
                if out.send(Delivery::Reply(owner, serial, result)).is_err() {
                    break;
                }
                wake()
            }
        });
        Self { access, worker }
    }
    pub fn active(&self) -> u64 {
        self.access.watch.load(Ordering::Acquire)
    }
    pub fn submit(&self, job: Job) -> bool {
        match job.method.as_str() {
            "changes.list" => self.access.list.store(job.id, Ordering::Release),
            "changes.diff" => self.access.diff.store(job.id, Ordering::Release),
            "changes.watch" => {
                if !matches!(job.params.get("projectId"), Some(Value::Null))
                    && string(&job.params, "projectId", 256).is_err()
                {
                    return false;
                }
                self.access.watch.store(job.id, Ordering::Release);
                if job.params["projectId"].is_null() {
                    self.access.list.store(0, Ordering::Release);
                    self.access.diff.store(0, Ordering::Release);
                }
            }
            _ => (),
        }
        self.worker.try_send(job).is_ok()
    }
}
