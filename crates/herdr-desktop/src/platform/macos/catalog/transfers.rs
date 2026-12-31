//! Cancellable folder discovery and Git checkout. Only the catalog thread
//! admits a finished checkout, after the last cancellation check.
use super::{super::service::Delivery, *};
use std::{
    fs,
    io::Read,
    os::unix::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU8, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
};

struct Scan {
    page: u64,
    reply: u64,
    id: String,
    stop: Arc<AtomicBool>,
    task: JoinHandle<Response>,
}
struct Checkout {
    state: Value,
    params: Value,
    stop: Arc<AtomicBool>,
    percent: Arc<AtomicU8>,
    last: Instant,
    task: JoinHandle<Result<tempfile::TempDir, Value>>,
}
#[derive(Default)]
pub struct Transfers {
    scan: Option<Scan>,
    checkout: Option<Checkout>,
}
impl Drop for Transfers {
    fn drop(&mut self) {
        if let Some(job) = self.scan.take() {
            job.stop.store(true, Ordering::Release);
        }
        if let Some(job) = self.checkout.take() {
            job.stop.store(true, Ordering::Release);
            let _ = job.task.join();
        }
    }
}
fn scan(root: &Path, tree: &Value, stop: &AtomicBool) -> Response {
    let mut stack = vec![(root.to_owned(), 0)];
    let start = Instant::now();
    let mut items = vec![];
    let mut visited = 0;
    while let Some((parent, depth)) = stack.pop() {
        let Ok(dir) = fs::read_dir(parent) else {
            continue;
        };
        for entry in dir.flatten() {
            visited += 1;
            if stop.load(Ordering::Acquire)
                || visited > 20000
                || items.len() >= 200
                || start.elapsed() >= Duration::from_secs(5)
            {
                return Ok(json!({"items":items,"truncated":true}));
            }
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if name.starts_with('.')
                || name == "node_modules"
                || !entry.file_type().is_ok_and(|t| t.is_dir())
            {
                continue;
            }
            if path
                .join(".git")
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() || m.is_dir())
            {
                if let Some(raw) = path.to_str() {
                    items.push(admission::describe(raw, tree))
                }
            } else if depth < 2 {
                stack.push((path, depth + 1))
            }
        }
    }
    Ok(json!({"items":items}))
}
fn validate_url(url: &str) -> Result<bool, Value> {
    let bad = || error("url_invalid");
    if url.is_empty() || url.starts_with('-') || url.chars().any(char::is_control) {
        return Err(bad());
    }
    if Path::new(url).is_absolute() {
        admission::directory(url)?;
        return Ok(true);
    }
    if url.contains(['?', '#']) {
        return Err(error("url_has_password"));
    }
    if url.chars().any(char::is_whitespace) || url.contains('\\') {
        return Err(bad());
    }
    let host = if let Some(rest) = url.strip_prefix("git@") {
        let (host, path) = rest.split_once(':').ok_or_else(bad)?;
        if path.is_empty() || path.starts_with('-') {
            return Err(bad());
        }
        host
    } else {
        let (scheme, rest) = url.split_once("://").ok_or_else(bad)?;
        if !matches!(scheme, "https" | "http" | "ssh") {
            return Err(bad());
        }
        let (authority, path) = rest.split_once('/').ok_or_else(bad)?;
        if path.is_empty() {
            return Err(bad());
        }
        let authority = if scheme == "ssh" {
            authority.strip_prefix("git@").unwrap_or(authority)
        } else {
            authority
        };
        if authority.contains(['@', '%']) {
            return Err(error("url_has_password"));
        }
        if let Some((host, port)) = authority.split_once(':') {
            port.parse::<u16>().map_err(|_| bad())?;
            host
        } else {
            authority
        }
    };
    if host.is_empty()
        || host.starts_with('-')
        || !host
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-_".contains(&c))
    {
        return Err(bad());
    }
    Ok(false)
}
fn checkout(
    url: &str,
    local: bool,
    target: &Path,
    stop: &AtomicBool,
    progress: Arc<AtomicU8>,
) -> Result<tempfile::TempDir, Value> {
    let dir = tempfile::Builder::new()
        .prefix(".muyun-clone-")
        .tempdir_in(target.parent().ok_or_else(|| error("denied"))?)
        .map_err(|_| error("denied"))?;
    let mut cmd = Command::new("/usr/bin/git");
    for (key, _) in std::env::vars_os() {
        if key.as_encoded_bytes().starts_with(b"GIT_") {
            cmd.env_remove(key);
        }
    }
    let mut child = cmd
        .current_dir(dir.path())
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "/usr/bin/false")
        .env("GIT_SSH_COMMAND", "/usr/bin/ssh -oBatchMode=yes")
        .env(
            "GIT_ALLOW_PROTOCOL",
            if local { "file" } else { "https:http:ssh" },
        )
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "clone",
            "--no-local",
            "--progress",
            "--template=",
            "--",
            url,
            "checkout",
        ])
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| error("git_missing"))?;
    let stderr = child.stderr.take().ok_or_else(|| error("unavailable"))?;
    let messages = thread::spawn(move || {
        let mut auth = false;
        let mut line = Vec::new();
        for byte in std::io::BufReader::new(stderr)
            .bytes()
            .map_while(Result::ok)
        {
            if matches!(byte, b'\r' | b'\n') {
                let s = String::from_utf8_lossy(&line);
                auth |= [
                    "Authentication failed",
                    "could not read Username",
                    "Permission denied",
                    "terminal prompts disabled",
                ]
                .iter()
                .any(|v| s.contains(v));
                if let Some(n) = s
                    .strip_prefix("Receiving objects:")
                    .and_then(|v| v.split_once('%'))
                    .and_then(|(v, _)| v.trim().parse::<u8>().ok())
                {
                    progress.store(n.min(100), Ordering::Release)
                }
                line.clear();
            } else if line.len() < 4096 {
                line.push(byte)
            }
        }
        auth
    });
    let start = Instant::now();
    loop {
        if stop.load(Ordering::Acquire) || start.elapsed() > Duration::from_secs(1800) {
            // SAFETY: this unreaped child owns its own process group. No shell or
            // inherited process group is targeted, even if git has just exited.
            unsafe {
                libc::kill(-(child.id() as i32), libc::SIGKILL);
            }
            let _ = child.wait();
            return Err(error("timeout"));
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                let auth = messages.join().unwrap_or(false);
                if status.success() {
                    return Ok(dir);
                }
                return Err(error(if auth {
                    "auth_required"
                } else if local {
                    "not_repo"
                } else {
                    "network"
                }));
            }
            Ok(None) => thread::sleep(Duration::from_millis(50)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error("unavailable"));
            }
        }
    }
}
impl Transfers {
    pub fn init(&self, data: &mut Value) {
        if let Some(job) = &self.checkout {
            data["clones"] = json!([job.state])
        }
    }
    pub fn start(&mut self, catalog: &Catalog, job: &Job) -> Result<Option<Value>, Value> {
        let p = &job.params;
        let stop = Arc::new(AtomicBool::new(false));
        let token = stop.clone();
        match job.method.as_str() {
            "folder.scan" => {
                if self.scan.is_some() {
                    return Err(error("busy"));
                }
                let path = admission::directory(string(p, "path", 4096)?)?;
                let tree = catalog.tree.clone();
                if !tree["projects"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|r| r["path"] == json!(path)))
                {
                    return Err(error("denied"));
                }
                let id = string(p, "scanId", 256)?.to_owned();
                self.scan = Some(Scan {
                    page: job.page,
                    reply: job.id,
                    id,
                    stop,
                    task: thread::spawn(move || scan(&path, &tree, &token)),
                });
                return Ok(None);
            }
            "folder.scanStop" => {
                if let Some(s) = self
                    .scan
                    .as_ref()
                    .filter(|s| s.page == job.page && s.id == p["scanId"])
                {
                    s.stop.store(true, Ordering::Release)
                }
            }
            "clone.start" => {
                if self.checkout.is_some() {
                    return Err(error("busy"));
                }
                let url = string(p, "url", 4096)?.to_owned();
                let local = validate_url(&url)?;
                let path = admission::destination(p)?;
                groups::validate(&catalog.tree, &p["tagId"])?;
                let id = format!("clone-{}-{}", job.page, job.id);
                let state =
                    json!({"jobId":id,"name":p["name"],"state":"running","phase":"正在克隆"});
                let percent = Arc::new(AtomicU8::new(255));
                let progress = percent.clone();
                self.checkout = Some(Checkout {
                    state,
                    params: controls::fields(p, &["parent", "name", "tagId"]),
                    stop,
                    percent,
                    last: Instant::now(),
                    task: thread::spawn(move || checkout(&url, local, &path, &token, progress)),
                });
                return Ok(Some(json!({"jobId":id})));
            }
            "clone.cancel" => {
                let task = self
                    .checkout
                    .as_ref()
                    .filter(|s| s.state["jobId"] == p["jobId"])
                    .ok_or_else(|| error("not_found"))?;
                task.stop.store(true, Ordering::Release)
            }
            _ => return Err(error("unsupported")),
        }
        Ok(Some(json!({})))
    }
    pub fn poll(&mut self, catalog: &mut Catalog, page: u64) -> Option<Delivery> {
        if self.scan.as_ref().is_some_and(|s| s.task.is_finished()) {
            let s = self.scan.take()?;
            return Some(Delivery::Reply(
                s.page,
                s.reply,
                s.task.join().unwrap_or_else(|_| Err(error("unavailable"))),
            ));
        }
        let task = self.checkout.as_mut()?;
        if page == 0 {
            return None;
        }
        if !task.task.is_finished() {
            let percent = task.percent.load(Ordering::Acquire);
            if task.last.elapsed() >= Duration::from_millis(220)
                && percent <= 100
                && task.state["percent"] != percent
            {
                task.last = Instant::now();
                task.state["percent"] = percent.into();
                task.state["phase"] = "正在接收对象".into();
                catalog
                    .events
                    .push(json!({"event":"clone.state","data":task.state}));
            }
            return None;
        }
        let task = self.checkout.take()?;
        let mut state = controls::fields(&task.state, &["jobId", "name"]);
        let result = task
            .task
            .join()
            .unwrap_or_else(|_| Err(error("unavailable")));
        if task.stop.load(Ordering::Acquire) {
            state["state"] = "cancelled".into()
        } else {
            let p = &task.params;
            let done = result.and_then(|dir| {
                let path = admission::destination(p)?;
                if path.parent() != dir.path().parent() {
                    return Err(error("conflict"));
                }
                // POSIX directory rename cannot replace a non-empty directory or a file.
                fs::rename(dir.path().join("checkout"), &path)
                    .map_err(|_| error("target_exists"))?;
                admission::admit(
                    catalog
                        .launch
                        .as_ref()
                        .ok_or_else(|| error("unavailable"))?,
                    path.to_str().ok_or_else(|| error("denied"))?,
                    &p["tagId"],
                    None,
                )
            });
            match done {
                Ok(v) => {
                    catalog.tree_changed();
                    state["state"] = "done".into();
                    state["projectId"] = v["projectId"].clone();
                }
                Err(e) => {
                    state["state"] = "failed".into();
                    state["code"] = e["code"].clone();
                }
            }
        }
        catalog
            .events
            .push(json!({"event":"clone.state","data":state}));
        None
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_direct_git_transports_no_credentials() {
        for s in [
            "--upload-pack=cmd",
            "ext::anything",
            "https://a:b@example.org/a",
            "https://token@example.org/a",
            "ssh://-o/a",
            "git@host:-bad",
            "https://host/repo?secret=1",
        ] {
            assert!(validate_url(s).is_err(), "{s}")
        }
        for s in [
            "git@host:path/repo.git",
            "https://host:8080/repo",
            "ssh://git@host/path",
        ] {
            assert_eq!(validate_url(s), Ok(false))
        }
    }
    #[test]
    fn cancellation_leaves_user_directory_untouched() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("out");
        fs::create_dir(&target).unwrap();
        let stopped = AtomicBool::new(true);
        let result = checkout(
            tmp.path().to_str().unwrap(),
            true,
            &target,
            &stopped,
            Arc::new(AtomicU8::new(255)),
        );
        assert!(result.is_err());
        assert!(target.is_dir());
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
    }
    #[test]
    fn scan_does_not_follow_links_or_descend_into_repos() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        for name in [
            "one/.git",
            "one/child/.git",
            ".hidden/.git",
            "node_modules/child/.git",
            "b/c/two/.git",
            "d/e/f/g/.git",
        ] {
            fs::create_dir_all(root.join(name)).unwrap()
        }
        std::os::unix::fs::symlink(root.join("one"), root.join("link")).unwrap();
        let rows = scan(&root, &json!({}), &AtomicBool::new(false)).unwrap();
        assert_eq!(rows["items"].as_array().unwrap().len(), 2);
        assert_eq!(
            scan(&root, &json!({}), &AtomicBool::new(true)).unwrap()["truncated"],
            true
        );
    }
}
