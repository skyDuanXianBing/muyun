//! A bounded metadata poll of the entire current set, not a descriptor per
//! document. Detects replacement and recreation even when a vnode disappears.
use super::*;
use std::time::Duration;
enum Command {
    Set(Job),
    Focus(bool),
    #[cfg(test)]
    Count(SyncSender<usize>),
}
pub struct Watcher {
    tx: SyncSender<Command>,
    latest: Arc<AtomicU64>,
}
#[derive(Default)]
struct Snapshot(HashMap<PathBuf, Option<String>>);
fn stamp(p: &Path) -> Option<String> {
    p.metadata().ok().map(|m| revision(&m))
}
fn watch_paths(p: &Value) -> Result<Vec<&str>, Value> {
    let items = paths(p, 512)?;
    if items.iter().all(|v| Path::new(v).is_absolute()) {
        Ok(items)
    } else {
        Err(error("denied"))
    }
}
impl Snapshot {
    fn replace(&mut self, p: &Value) -> Response {
        // stat only on watcher thread
        let mut next = HashMap::new();
        for raw in watch_paths(p)? {
            let path = PathBuf::from(raw);
            let value = self.0.get(&path).cloned().unwrap_or_else(|| stamp(&path));
            next.insert(path, value);
        }
        self.0 = next;
        Ok(json!({}))
    }
    fn changes(&mut self) -> Vec<Value> {
        let mut events = vec![];
        for (path, prev) in &mut self.0 {
            let current = stamp(path);
            if current != *prev {
                let mut data =
                    json!({"path":path,"state":if current.is_some(){"changed"}else{"deleted"}});
                if let Some(rev) = &current {
                    data["rev"] = rev.clone().into()
                }
                events.push(json!({"event":"file.changed","data":data}));
                *prev = current;
            }
        }
        events
    }
}
impl Watcher {
    pub fn start(page: Arc<AtomicU64>, out: SyncSender<Delivery>) -> Self {
        let (tx, rx) = mpsc::sync_channel(64);
        let latest = Arc::new(AtomicU64::new(0));
        let requested = latest.clone();
        thread::spawn(move || {
            let mut generation = 0;
            let mut active = 0;
            let mut visible = true;
            let mut files = Snapshot::default();
            loop {
                match rx.recv_timeout(Duration::from_millis(350)) {
                    Ok(Command::Set(job)) => {
                        if job.page != page.load(Ordering::Acquire) {
                            continue;
                        }
                        if generation != job.page {
                            files.0.clear();
                            generation = job.page
                        }
                        let result = files.replace(&job.params);
                        if result.is_ok() {
                            active = job.id
                        }
                        if out
                            .send(Delivery::Reply(generation, job.id, result))
                            .is_err()
                        {
                            break;
                        }
                        wake()
                    }
                    Ok(Command::Focus(f)) => visible = f,
                    #[cfg(test)]
                    Ok(Command::Count(out)) => {
                        let _ = out.send(files.0.len());
                        continue;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => (),
                }
                if generation != page.load(Ordering::Acquire) {
                    files.0.clear();
                    continue;
                }
                if !visible || files.0.is_empty() || requested.load(Ordering::Acquire) != active {
                    continue;
                }
                let events = files.changes();
                if !events.is_empty() {
                    if out
                        .send(Delivery::Events(generation, Some(active), events))
                        .is_err()
                    {
                        break;
                    }
                    wake()
                }
            }
        });
        Self { tx, latest }
    }
    pub fn focus(&self, f: bool) {
        let _ = self.tx.try_send(Command::Focus(f));
    }
    pub fn current(&self) -> u64 {
        self.latest.load(Ordering::Acquire)
    }
    pub fn set(&self, job: Job) -> bool {
        // Retire the old ticket before returning to the WebKit event loop, not
        // after a slow stat. Invalid requests must leave the last set active.
        let valid = watch_paths(&job.params).is_ok();
        let old = self.current();
        if valid {
            self.latest.store(job.id, Ordering::Release)
        }
        if self.tx.try_send(Command::Set(job)).is_err() {
            self.latest.store(old, Ordering::Release);
            return false;
        }
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn large_directory_switch_rejects_queued_events_and_releases_all_watches() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("A");
        let b = tmp.path().join("B");
        for dir in [&a, &b] {
            fs::create_dir(dir).unwrap();
        }
        for n in 0..4096 {
            File::create(a.join(format!("page-{n}"))).unwrap();
        }
        let one = a.join("page-0");
        let two = b.join("page-B");
        fs::write(&two, "B").unwrap();
        let paths: Vec<_> = (0..100).map(|i| a.join(format!("page-{i}"))).collect();
        let (out, rx) = mpsc::sync_channel(128);
        let watcher = Watcher::start(Arc::new(AtomicU64::new(1)), out);
        let count = || {
            let (tx, n) = mpsc::sync_channel(1);
            watcher.tx.send(Command::Count(tx)).unwrap();
            n.recv_timeout(Duration::from_secs(2)).unwrap()
        };
        let set = |id, items: Value| {
            assert!(watcher.set(Job {
                id,
                page: 1,
                method: "files.watch".into(),
                params: json!({"paths":items})
            }));
            assert_eq!(watcher.current(), id);
            assert!(
                matches!(rx.recv_timeout(Duration::from_secs(2)), Ok(Delivery::Reply(1,j,Ok(_))) if j==id)
            );
        };
        let changes = || {
            let Delivery::Events(1, Some(id), events) =
                rx.recv_timeout(Duration::from_secs(2)).unwrap()
            else {
                panic!("missing change")
            };
            (id, events)
        };
        let scan = std::thread::spawn({
            let a = a.clone();
            move || super::super::directory::list(&a, None, 2000, &|| false).unwrap()
        });
        set(1, json!(paths));
        assert_eq!(count(), 100);
        fs::write(&one, "A").unwrap();
        let late_a = changes();
        set(2, json!([two]));
        assert_eq!(count(), 1);
        fs::write(&two, "B2").unwrap();
        let late_b = changes();
        set(3, json!([one]));
        assert_eq!(count(), 1);
        assert_ne!(late_a.0, watcher.current());
        assert_ne!(late_b.0, watcher.current());
        watcher.focus(false);
        assert_eq!(count(), 1);
        fs::write(&one, "A3").unwrap();
        fs::write(&two, "B3").unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(450)).is_err());
        watcher.focus(true);
        let (id, events) = changes();
        assert_eq!(id, watcher.current());
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["data"]["path"], json!(one));
        assert_eq!(events[0]["data"]["rev"], json!(stamp(&one)));
        set(4, json!([]));
        assert_eq!(count(), 0);
        let page = scan.join().unwrap();
        assert_eq!(page["entries"].as_array().unwrap().len(), 2000);
        assert_eq!(page["truncated"], true);
    }
    #[test]
    fn coalesces_rewrites_and_follows_replacement_deletion_and_recreation() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("doc");
        let mut s = Snapshot::default();
        fs::write(&p, "a").unwrap();
        s.replace(&json!({"paths":[p,p]})).unwrap();
        assert_eq!(s.0.len(), 1);
        fs::write(&p, "long").unwrap();
        fs::write(&p, "abc").unwrap();
        let first = s.changes();
        assert_eq!(first.len(), 1);
        assert!(s.changes().is_empty());
        let other = p.with_extension("tmp");
        fs::write(&other, "def").unwrap();
        fs::rename(other, &p).unwrap();
        assert_ne!(s.changes()[0]["data"]["rev"], first[0]["data"]["rev"]);
        fs::remove_file(&p).unwrap();
        assert_eq!(s.changes()[0]["data"]["state"], "deleted");
        fs::write(&p, "a").unwrap();
        assert_eq!(s.changes()[0]["data"]["state"], "changed");
        for i in 0..100 {
            s.replace(&json!({"paths":[p.with_extension(i.to_string())]}))
                .unwrap();
            assert_eq!(s.0.len(), 1)
        }
        s.replace(&json!({"paths":[]})).unwrap();
        assert!(s.0.is_empty())
    }
}
