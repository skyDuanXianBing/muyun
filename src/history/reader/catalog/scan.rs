//! The scan worker only owns provider caches. The reader installs its results
//! before replying, so opening a row, session.ref and history.targets always
//! resolve against the same catalog as the list. No second reader or IPC IDs.
use super::*;

pub(in crate::history::reader) fn listing(method: &str) -> bool {
    matches!(
        method,
        "history.list" | "history.search" | "history.archived" | "history.hidden"
    )
}

pub(in crate::history::reader) struct Scan {
    projects: Arc<Vec<Project>>,
    results: Vec<(String, Result<Index>)>,
    cc101_epoch: u64,
}

impl Scan {
    pub(in crate::history::reader) fn run(
        mut self,
        worker: &mut Catalog,
        method: &str,
        p: &Value,
    ) -> Result<Self> {
        let single = method == "history.list";
        let depth = if method == "history.search" {
            p["query"].as_str().ok_or("unsupported")?;
            25
        } else {
            limit(p, if single { 25 } else { 2000 })?.min(25)
        };
        let intent = match p.get("cc101") {
            None => None,
            Some(Value::String(s))
                if single
                    && matches!(s.as_str(), "discover" | "retry")
                    && p["cursor"].is_null() =>
            {
                Some(s.as_str())
            }
            _ => return Err("unsupported"),
        };
        for pr in self.projects.iter() {
            if single && p["projectId"] != pr.id {
                continue;
            }
            let scope = Scope {
                workspace_id: pr.id.clone(),
                root: pr.path.clone(),
                checkout_key: None,
                other_roots: self
                    .projects
                    .iter()
                    .filter(|other| other.id != pr.id)
                    .map(|other| other.path.clone())
                    .collect(),
            };
            self.results.push((
                pr.id.clone(),
                worker.scan_project(&scope, depth, intent, self.cc101_epoch),
            ));
        }
        if single && self.results.is_empty() {
            return Err("not_found");
        }
        Ok(self)
    }
}

impl Catalog {
    pub(in crate::history::reader) fn plan(&self) -> Scan {
        Scan {
            projects: self.projects.clone(),
            results: Vec::new(),
            cc101_epoch: self.cc101_epoch,
        }
    }

    fn scan_project(
        &mut self,
        scope: &Scope,
        depth: usize,
        intent: Option<&str>,
        epoch: u64,
    ) -> Result<Index> {
        let owner = Ownership::new(scope).ok_or(DOWN)?;
        let mut index = Index::default();
        // Overlap local header/title reads with the container inventory.
        // One helper at most, only while a user-requested scan is running.
        let Some((first, rest)) = self.sources.split_first_mut() else {
            return Ok(index);
        };
        let mut include = |source: &'static str, result: Result<crate::history::Batch>| match result
        {
            Ok(batch) => {
                if let Some(reason) = batch.partial {
                    index.cc101_needs_window = reason == "cc101_window_unavailable";
                    if !index.cc101_needs_window {
                        index.cc101_error = Some("unavailable");
                    }
                    index.failed.push(source);
                }
                if batch.limited {
                    index.failed.push(source);
                }
                for record in batch.records {
                    let id = session_id(source, &record.identity);
                    index.entries.push(Entry {
                        project: scope.workspace_id.clone(),
                        source,
                        record,
                        id,
                    });
                }
            }
            Err(reason) => {
                if matches!(source, "pi" | "codex") && !providers::cc101::local_cli(source) {
                    index.stale_codex |= source == "codex";
                    return;
                }
                index.cc101_needs_window |=
                    source == "cc101" && reason == "cc101_window_unavailable";
                if source == "cc101" && !index.cc101_needs_window {
                    index.cc101_error = Some(match reason {
                        "docker_unavailable" => "docker_unavailable",
                        "cc101_image_unavailable" => "image_unavailable",
                        "cc101_volume_unavailable" => "volume_unavailable",
                        "cc101_subpath_unsupported"
                        | "docker_not_local"
                        | "unsupported_platform" => "unsupported",
                        "docker_timeout" => "timeout",
                        "cc101_mount_unverified"
                        | "cc101_invalid_metadata"
                        | "cc101_window_unverified" => "unverified",
                        _ => "unavailable",
                    });
                }
                index.stale_codex |= source == "codex";
                index.failed.push(source);
            }
        };
        if rest.is_empty() {
            include(
                first.name(),
                first.scan_catalog(&owner, depth, intent, epoch),
            );
        } else {
            std::thread::scope(|scope| {
                let source = first.name();
                let task = scope.spawn(|| first.scan_catalog(&owner, depth, intent, epoch));
                for other in rest {
                    include(
                        other.name(),
                        other.scan_catalog(&owner, depth, intent, epoch),
                    );
                }
                include(source, task.join().unwrap_or(Err(DOWN)));
            });
        }
        Ok(index)
    }

    pub(in crate::history::reader) fn scan_now(
        &mut self,
        method: &str,
        p: &Value,
    ) -> Result<Value> {
        let scan = self.plan().run(self, method, p)?;
        self.install(scan, method, p)
    }

    pub(in crate::history::reader) fn install(
        &mut self,
        scan: Scan,
        method: &str,
        p: &Value,
    ) -> Result<Value> {
        // Even A -> B -> A must not make an old scan current again.
        if !Arc::ptr_eq(&self.projects, &scan.projects) {
            return Err(STALE);
        }
        for (pid, result) in scan.results {
            let mut index = match result {
                Ok(index) => index,
                Err(e) => {
                    self.index.remove(&pid);
                    if method == "history.list" {
                        return Err(e);
                    }
                    continue;
                }
            };
            // Preserve this project's last good Codex result across a WAL transition.
            if index.stale_codex {
                if let Some(old) = self.index.get_mut(&pid) {
                    index
                        .entries
                        .extend(old.entries.extract_if(.., |e| e.source == "codex"));
                }
            }
            // Keep a retained page's warning even if the optional CLI
            // disappeared between scans. PATH checks stay on the worker.
            if index.stale_codex
                && !index.failed.contains(&"codex")
                && index.entries.iter().any(|e| e.source == "codex")
            {
                index.failed.push("codex");
            }
            index.entries.sort_by(|a, b| {
                b.record
                    .updated_ms
                    .cmp(&a.record.updated_ms)
                    .then_with(|| a.id.cmp(&b.id))
            });
            self.index.insert(pid, index);
        }
        match method {
            "history.search" => self.search(p),
            "history.list" => self.page(p, false, false),
            "history.archived" | "history.hidden" => self.page(p, true, method == "history.hidden"),
            _ => Err("unsupported"),
        }
    }
}
