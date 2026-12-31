use super::{matching::Ownership, providers, Evidence, HistoryService, Identity, Scope, Session};
use std::{collections::HashMap, path::PathBuf};

#[derive(Clone)]
pub(crate) struct Candidate {
    pub(super) identity: Identity,
    pub(super) fingerprint: u64,
    pub(crate) scope: Scope,
    pub(crate) key: String,
    pub(crate) provider: String,
    pub(crate) cwd: PathBuf,
}
// Provider adapters return account-qualified identities, never a title-based guess.
pub(super) enum Running {
    Known(Identity),
    Ambiguous(Vec<Identity>),
    ForegroundUnavailable,
    Excluded(Identity),
    TrustOnly(Identity),
}
#[cfg(test)]
pub(super) type Resolve = fn(&[u32]) -> Result<HashMap<u32, Running>, &'static str>;
// Preflight output is for this observation only, even if a pane survives
// a foreground job change or a /resume with the same process.
struct Observation {
    pid: u32,
    session: Option<Session>,
    settled: bool,
    trust_foreground: Option<(u32, u64)>,
    #[cfg(unix)]
    input_revision: Option<u64>,
    #[cfg(unix)]
    foreground: Option<(u32, u64)>,
}
impl Observation {
    fn capture(e: &Evidence) -> Self {
        Self {
            pid: e.pid,
            session: e.session.clone(),
            settled: e.settled,
            trust_foreground: e.trust_foreground,
            #[cfg(unix)]
            input_revision: e.input_revision,
            #[cfg(unix)]
            foreground: super::delivery::foreground(e),
        }
    }
    fn tracks_input(&self) -> bool {
        #[cfg(unix)]
        {
            self.input_revision.is_some()
        }
        #[cfg(not(unix))]
        {
            false
        }
    }
    fn current(&self, e: &Evidence) -> bool {
        #[cfg(unix)]
        if self.input_revision != e.input_revision
            || self.foreground != super::delivery::foreground(e)
        {
            return false;
        }
        self.pid == e.pid
            && self.session == e.session
            && self.trust_foreground == e.trust_foreground
    }
}

fn relevant(provider: &str, e: &Evidence) -> bool {
    e.provider == provider || (provider == "cc101" && e.provider == "claude")
}

pub(crate) struct Checked {
    pub(crate) candidate: Candidate,
    pub(crate) argv: Vec<String>,
    paths: HashMap<PathBuf, Option<PathBuf>>,
    running: Result<HashMap<u32, Running>, &'static str>,
    checked_terminals: HashMap<String, Observation>,
    // Only the desktop route uses process-derived Codex bindings. Keep
    // history.open's existing hook/launch-based policy unchanged.
    #[cfg(unix)]
    pub(super) codex_bindings: Option<super::delivery::CodexBindings>,
}
pub(crate) enum Decision {
    Create,
    Focus(String),
    Ambiguous(Vec<String>),
    Pending(Vec<String>),
    Unavailable,
}
#[derive(Default)]
pub(super) struct Launches(
    HashMap<String, (u32, String, Option<Identity>)>,
    HashMap<String, u32>,
);
impl Candidate {
    #[cfg(unix)]
    pub(crate) fn desktop_id(&self) -> String {
        super::reader::session_id(&self.provider, &self.identity)
    }

    // Runs on the preflight worker. Results are consumed exactly once on the App thread.
    pub(crate) fn check(self, panes: Vec<Evidence>) -> Result<Checked, &'static str> {
        if !self.cwd.is_absolute() || !self.cwd.is_dir() {
            return Err("original_folder_missing");
        }
        let argv = providers::resume_argv(&self.provider, &self.identity)?;
        if !Ownership::new(&self.scope).is_some_and(|owner| owner.contains(&self.cwd)) {
            return Err("history_stale");
        }
        if self.provider == "pi" {
            providers::verify_pi(&self.identity, self.fingerprint, &self.cwd)?;
        }
        let argv = argv
            .into_iter()
            .map(|s| s.into_string().map_err(|_| "history_unavailable"))
            .collect::<Result<_, _>>()?;
        let target = self.identity.clone();
        Ok(self.checked(argv, &panes, |pids| providers::resolve_open(pids, &target)))
    }
    pub(super) fn checked(
        self,
        argv: Vec<String>,
        panes: &[Evidence],
        resolve: impl FnOnce(&[u32]) -> Result<HashMap<u32, Running>, &'static str>,
    ) -> Checked {
        let checked_terminals = panes
            .iter()
            .filter(|e| relevant(&self.provider, e))
            .map(|e| (e.terminal.clone(), Observation::capture(e)))
            .collect();
        let paths = panes
            .iter()
            .filter(|e| self.provider == "pi" && e.provider == "pi")
            .filter_map(|e| match &e.session {
                Some(Session::Path(p)) => Some((p.clone(), pi_path(p, &self.identity, e.settled))),
                _ => None,
            })
            .collect();
        let checked_pids: Vec<_> = panes
            .iter()
            .filter(|e| matches!(e.provider.as_str(), "claude" | "cc101"))
            .map(|e| e.pid)
            .collect();
        let running = if self.provider == "cc101" && !checked_pids.is_empty() {
            resolve(&checked_pids)
        } else {
            Ok(HashMap::new())
        };
        Checked {
            candidate: self,
            #[cfg(unix)]
            codex_bindings: None,
            argv,
            paths,
            running,
            checked_terminals,
        }
    }
}
// Pi's session_start hook reports a reserved file before first persistence.
// Missing paths only exclude a target for a different UUID in the same store.
fn pi_path(path: &std::path::Path, target: &Identity, settled: bool) -> Option<PathBuf> {
    match path.canonicalize() {
        Ok(resolved) => return Some(resolved),
        Err(e) if settled && e.kind() == std::io::ErrorKind::NotFound => (),
        _ => return None,
    }
    if !path.is_absolute()
        || !path
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        return None;
    }
    let parent = path.parent()?;
    let root = target.locator.parent()?.parent()?;
    if parent.parent() != Some(root) || parent.canonicalize().ok()? != parent {
        return None;
    }
    static RESERVED: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}-[0-9]{2}-[0-9]{2}-[0-9]{3}Z_([a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12})\.jsonl$").expect("fixed Pi filename")
    });
    let captures = RESERVED.captures(path.file_name()?.to_str()?)?;
    (!captures[1].eq_ignore_ascii_case(&target.id)).then(|| path.to_path_buf())
}
impl HistoryService {
    pub(crate) fn isolate(&mut self, terminal: String, pid: u32) {
        self.initialize();
        self.launches.1.insert(terminal, pid);
    }
    pub(crate) fn isolated(&self, terminal: &str, pid: u32) -> bool {
        self.launches.1.get(terminal) == Some(&pid)
    }
    pub(crate) fn register_launch(&mut self, terminal: String, pid: u32, checked: &Checked) {
        let c = &checked.candidate;
        if c.provider == "cc101" {
            self.isolate(terminal.clone(), pid);
        }
        self.launches.0.insert(
            terminal,
            (pid, c.provider.clone(), Some(c.identity.clone())),
        );
    }
    pub(crate) fn reported_session(&mut self, terminal: &str, provider: &str) {
        if let Some((_, _, seed)) = self
            .launches
            .0
            .get_mut(terminal)
            .filter(|(_, p, _)| p == provider)
        {
            *seed = None;
        }
    }
    pub(crate) fn launch_provider(&self, terminal: &str, pid: u32) -> Option<&str> {
        self.launches
            .0
            .get(terminal)
            .filter(|entry| entry.0 == pid)
            .map(|entry| entry.1.as_str())
    }
    pub(crate) fn retain_terminals(&mut self, live: impl Fn(&str, u32) -> bool) {
        self.launches.0.retain(|t, v| live(t, v.0));
        self.launches.1.retain(|t, pid| live(t, *pid));
    }
    pub(super) fn launch_session(&self, e: &Evidence) -> Option<Session> {
        let (pid, p, id) = self.launches.0.get(&e.terminal)?;
        let id = id.as_ref()?;
        (*pid == e.pid && p == &e.provider).then(|| {
            if p == "pi" {
                Session::Path(id.locator.clone())
            } else {
                Session::Id(id.id.clone())
            }
        })
    }
    pub(crate) fn decide(
        &mut self,
        checked: &Checked,
        panes: &[Evidence],
        current: Option<&str>,
    ) -> Decision {
        let c = &checked.candidate;
        let mut known = Vec::new();
        let mut possible = Vec::new();
        for e in panes {
            let cc = c.provider == "cc101" && matches!(e.provider.as_str(), "claude" | "cc101");
            if !relevant(&c.provider, e) {
                continue;
            }
            #[cfg(unix)]
            let desktop = checked
                .codex_bindings
                .as_ref()
                .map(|bindings| bindings.matches(e));
            #[cfg(not(unix))]
            let desktop: Option<Option<bool>> = None;
            let observed = checked.checked_terminals.get(&e.terminal);
            let match_state = if observed.is_some_and(|o| !o.current(e)) {
                None
            } else if observed.is_none() && (cc || c.provider == "pi" || desktop.is_some()) {
                // Two opens can finish concurrently. An intervening launch
                // of this exact Pi record is positive evidence only.
                (c.provider == "pi"
                    && e.session.is_none()
                    && self
                        .launches
                        .0
                        .get(&e.terminal)
                        .is_some_and(|(pid, provider, id)| {
                            *pid == e.pid && provider == "pi" && id.as_ref() == Some(&c.identity)
                        }))
                .then_some(true)
            } else if let Some(found) = desktop {
                found
            } else if cc {
                // A native Claude hook alone is not proof of the cc101 account.
                match &checked.running {
                    Err(_) => None,
                    Ok(map) => match map.get(&e.pid) {
                        Some(Running::Known(id)) => match &e.session {
                            Some(Session::Id(native)) if native != &id.id => None,
                            _ => Some(id == &c.identity),
                        },
                        Some(Running::Ambiguous(ids))
                            if !ids.is_empty() && !ids.contains(&c.identity) =>
                        {
                            Some(false)
                        }
                        Some(Running::Ambiguous(_)) => None,
                        // A fresh CLI paused at its trust prompt isn't idle.
                        // Target-specific exclusion plus an unchanged input
                        // generation is stronger than the UI's idle flag.
                        // Observation::current and the transition check below
                        // still veto a changed process, input or session.
                        Some(Running::Excluded(target))
                            if e.settled
                                && target == &c.identity
                                && e.session.is_none()
                                && self.launch_session(e).is_none() =>
                        {
                            Some(false)
                        }
                        Some(Running::TrustOnly(target) | Running::Excluded(target))
                            if e.trust_foreground.is_some()
                                && observed.is_some_and(Observation::tracks_input)
                                && target == &c.identity
                                && e.session.is_none()
                                && self.launch_session(e).is_none() =>
                        {
                            Some(false)
                        }
                        Some(Running::TrustOnly(_) | Running::Excluded(_)) => None,
                        Some(Running::ForegroundUnavailable) => {
                            // Unknown is not a negative match. Keep the pane as a candidate
                            // for its project, or across projects if an ID ties it to this entry.
                            let session = e.session.clone().or_else(|| self.launch_session(e));
                            let related = e.workspace == c.scope.workspace_id
                                || !e.root.is_absolute()
                                || !e.cwd.is_absolute()
                                || e.root == c.scope.root
                                || e.cwd.starts_with(&c.scope.root)
                                || e.cwd == c.cwd
                                || matches!(session, Some(Session::Id(id)) if id == c.identity.id);
                            if !related {
                                continue;
                            }
                            None
                        }
                        None if e.provider == "cc101"
                            || e.root == c.scope.root
                            || e.cwd == c.cwd =>
                        {
                            None
                        }
                        None => Some(false),
                    },
                }
            } else if let Some(session) = &e.session {
                // A current report supersedes the creation-time identity, including on /resume.
                self.reported_session(&e.terminal, &e.provider);
                match session {
                    Session::Path(p) if p == &c.identity.locator => Some(true),
                    Session::Path(p) => checked
                        .paths
                        .get(p)
                        .and_then(Option::as_ref)
                        .map(|p| p == &c.identity.locator),
                    Session::Id(id) if id != &c.identity.id => Some(false),
                    Session::Id(_)
                        if c.provider == "pi"
                            && self.index_matches("pi", Some(session)).len() > 1 =>
                    {
                        None
                    }
                    Session::Id(_) => Some(true),
                }
            } else if let Some((_, _, id)) = self
                .launches
                .0
                .get(&e.terminal)
                .filter(|l| l.0 == e.pid && l.1 == e.provider)
            {
                id.as_ref().map(|id| id == &c.identity)
            } else {
                None
            };
            // Working -> idle is not a session change. A verified match
            // still reuses the pane, but a transition cannot justify creation.
            let match_state = match_state
                .filter(|found| *found || observed.is_none_or(|o| o.settled == e.settled));
            match match_state {
                Some(true) if e.focusable => known.push(e.pane.clone()),
                Some(true) => possible.push(e.pane.clone()),
                None if desktop.is_some()
                    || cc
                    || e.workspace == c.scope.workspace_id
                    || e.root == c.scope.root
                    || e.cwd == c.cwd
                    || e.session.is_some() =>
                {
                    possible.push(e.pane.clone())
                }
                _ => (),
            }
        }
        known.sort();
        known.dedup();
        // Reuse cannot create a duplicate. Unknown siblings veto creation,
        // never a unique positive match.
        if known.is_empty() && !possible.is_empty() {
            possible.retain(|p| !p.is_empty());
            possible.sort();
            possible.dedup();
            return if possible.is_empty() {
                Decision::Unavailable
            } else {
                Decision::Pending(possible)
            };
        }
        if known.len() == 1 {
            return Decision::Focus(known.remove(0));
        }
        if known.len() > 1 && current.is_some_and(|p| known.iter().any(|k| k == p)) {
            return Decision::Focus(current.unwrap_or_default().into());
        }
        if known.is_empty() {
            Decision::Create
        } else {
            Decision::Ambiguous(known)
        }
    }
}
