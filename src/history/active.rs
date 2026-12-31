use super::{cache::HistoryService, title};
use crate::api::schema::{HistoryActive, HistoryActiveItem};
use std::{
    collections::{HashMap, HashSet},
    hash::BuildHasher,
    path::PathBuf,
    time::Instant,
};

#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) enum Session {
    Path(PathBuf),
    Id(String),
}
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) enum Probe {
    Path(PathBuf),
    Id(String),
    Process {
        terminal: String,
        child: u32,
        session: Option<Session>,
    },
}
#[derive(Clone)]
pub(crate) struct Evidence {
    pub pane: String,
    pub workspace: String,
    pub root: PathBuf,
    pub cwd: PathBuf,
    pub terminal: String,
    pub pid: u32,
    pub provider: String,
    pub session: Option<Session>,
    pub settled: bool,
    pub trust_foreground: Option<(u32, u64)>,
    #[cfg(unix)]
    pub input_revision: Option<u64>,
    pub window: Option<String>,
    pub focusable: bool,
}
impl HistoryService {
    pub(crate) fn active(&mut self, panes: Vec<Evidence>) -> HistoryActive {
        self.initialize();
        let now = Instant::now();
        self.collect(now);
        let mut items = Vec::new();
        let mut refresh = HashMap::<&'static str, HashSet<Probe>>::new();
        for mut e in panes {
            if e.provider == "claude" {
                e.provider = "cc101".into();
            }
            let session = e.session.clone().or_else(|| {
                (e.provider == "pi")
                    .then(|| self.launch_session(&e))
                    .flatten()
            });
            let provider = self.probe_provider(&e.provider);
            let probe = match e.provider.as_str() {
                "pi" => session.as_ref().map(|s| match s {
                    Session::Path(path) => Probe::Path(path.clone()),
                    Session::Id(id) => Probe::Id(id.clone()),
                }),
                "codex" | "cc101" => Some(Probe::Process {
                    terminal: e.terminal.clone(),
                    child: e.pid,
                    session: session.clone(),
                }),
                _ => None,
            };
            let mut name = None;
            let mut status = "unavailable";
            if let Some((source, probe)) = provider.zip(probe) {
                let cached = self.probes.get(&(source, probe.clone()));
                if let Some((_, found)) = cached {
                    name = found.title.clone();
                    status = found.status;
                } else {
                    status = "checking";
                    // A previously indexed Pi path is an exact hit. The current
                    // foreground, not cwd or resume argv, owns process titles.
                    if matches!(probe, Probe::Path(_)) {
                        let hits = self.index_matches(source, session.as_ref());
                        if hits.len() == 1 {
                            name = Some(hits[0].1.clone());
                        }
                    }
                }
                if cached.is_none_or(|(due, _)| *due <= now) {
                    refresh.entry(source).or_default().insert(probe);
                }
            }
            if status != "ambiguous" && name.is_none() {
                name = title::window(&e.provider, e.window.as_deref());
            }
            items.push(HistoryActiveItem {
                pane_id: e.pane.clone(),
                workspace_id: e.workspace.clone(),
                project_folder: e
                    .root
                    .file_name()
                    .and_then(|d| d.to_str())
                    .unwrap_or("")
                    .into(),
                provider: e.provider.clone(),
                title: name,
                status: status.into(),
            });
        }
        for (provider, keys) in refresh {
            self.request_probes(provider, keys.into_iter().collect());
        }
        HistoryActive {
            revision: format!("a{:016x}", self.boot.hash_one(&items)),
            items,
        }
    }
}
