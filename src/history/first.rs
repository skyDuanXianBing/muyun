//! Authorization for a server-created blank terminal. A provisional reader
//! ID alone is never a credential, and this registry is not persisted.
use super::{
    delivery::{Result, Target, STALE},
    providers, Identity, Session,
};
use crate::api::schema::{FirstSubmitParams, TranscriptStartParams};
use std::{
    collections::HashMap,
    path::PathBuf,
    time::{Duration, Instant},
};

#[cfg(test)]
mod tests;
#[derive(Default)]
pub(crate) struct Starts {
    clicks: HashMap<String, Instant>,
    grants: HashMap<String, Lease>,
    codex: HashMap<String, (Instant, u64)>,
}

pub(crate) struct Lease {
    pub tab: String,
    pub(super) source: String,
    workspace: String,
    pane: String,
    terminal: String,
    client: String,
    pid: u32,
    revision: u64,
    until: Instant,
}
impl Starts {
    pub fn reserve(&mut self, client: &str) -> Result<String> {
        if client.is_empty() || client.len() > 128 || client.chars().any(char::is_control) {
            return Err("denied");
        }
        let now = Instant::now();
        self.clicks.retain(|_, until| *until > now);
        self.grants.retain(|_, lease| lease.until > now);
        self.codex.retain(|_, (until, _)| *until > now);
        if self.clicks.contains_key(client) {
            return Err("duplicate_request");
        }
        if self.clicks.len() >= 4096 || self.grants.len() >= 128 {
            return Err("conflict");
        }
        let token = crate::platform::new_start_token().map_err(|_| "unavailable")?;
        self.clicks
            .insert(client.to_owned(), now + Duration::from_secs(600));
        Ok(token)
    }
    pub fn grant(&mut self, token: String, lease: Lease) {
        if lease.source == "codex" {
            self.codex
                .insert(lease.terminal.clone(), (lease.until, lease.revision));
        }
        self.grants.insert(token, lease);
    }
    pub fn codex_revision(&self, terminal: &str) -> Option<u64> {
        self.codex
            .get(terminal)
            .filter(|(until, _)| *until > Instant::now())
            .map(|(_, rev)| *rev)
    }
    pub fn consume(&mut self, p: &FirstSubmitParams) -> Result<Lease> {
        let lease = self.grants.get(&p.start_token).ok_or(STALE)?;
        if lease.until <= Instant::now() {
            return Err("timeout");
        }
        if lease.client != p.client_id
            || lease.workspace != p.workspace_id
            || lease.pane != p.pane_id
            || lease.terminal != p.terminal_id
            || lease.source != p.source
        {
            return Err(STALE);
        }
        if p.attachments.is_empty() {
            return Err("unsupported_type");
        }
        self.codex.remove(&lease.terminal);
        self.grants.remove(&p.start_token).ok_or(STALE)
    }
}
impl Lease {
    pub fn new(
        p: &TranscriptStartParams,
        pane: String,
        tab: String,
        terminal: String,
        pid: u32,
        revision: u64,
    ) -> Self {
        Self {
            client: p.client_id.clone(),
            tab,
            source: p.source.clone(),
            workspace: p.workspace_id.clone(),
            pane,
            terminal,
            pid,
            revision,
            until: Instant::now() + Duration::from_secs(180),
        }
    }
    pub fn matches(&self, t: &Target) -> bool {
        let e = &t.evidence;
        let stage = if self.until <= Instant::now() {
            "expired"
        } else if self.pane != e.pane
            || self.workspace != e.workspace
            || self.terminal != e.terminal
        {
            "target"
        } else if self.pid != e.pid {
            "child"
        } else if self.revision != t.revision {
            "input"
        } else if !e.settled {
            "settling"
        } else if self.source != e.provider
            && !(super::is_cc(&self.source) && matches!(e.provider.as_str(), "claude" | "cc101"))
        {
            "source"
        } else {
            return true;
        };
        tracing::info!(
            reason = STALE,
            stage,
            consumed = true,
            "first lease rejected"
        );
        false
    }
}

// Fixed CLI vocabulary, never flags or shell code supplied as values.
pub fn allowed(source: &str, args: &[String]) -> bool {
    if (!matches!(source, "pi" | "codex") && !super::is_cc(source))
        || args.len() > 8
        || !args.len().is_multiple_of(2)
    {
        return false;
    }
    let mut args = args;
    let flag = if source == "codex" { "-m" } else { "--model" };
    if let [f, value, rest @ ..] = args {
        if f == flag {
            if value.len() > 420
                || source != "pi" && value.contains('/')
                || !value.split('/').all(|s| {
                    s.len() <= 160
                        && s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
                        && s.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                })
            {
                return false;
            }
            args = rest
        }
    }
    let flag = match source {
        "pi" => "--thinking",
        "codex" => "-c",
        _ => "--effort",
    };
    if let [f, value, rest @ ..] = args {
        if f == flag {
            let level = if source == "codex" {
                value
                    .strip_prefix("model_reasoning_effort=\"")
                    .and_then(|s| s.strip_suffix('"'))
            } else {
                Some(value.as_str())
            };
            if !matches!(
                level,
                Some(
                    "off"
                        | "minimal"
                        | "low"
                        | "medium"
                        | "high"
                        | "xhigh"
                        | "max"
                        | "ultra"
                        | "persistent"
                )
            ) {
                return false;
            }
            args = rest
        }
    }
    args.is_empty()
        || source == "codex"
            && matches!(args,[a,b,c,d] if a=="-s"&&matches!(b.as_str(),"read-only"|"workspace-write")&&c=="-a"&&d=="on-request")
}

pub(super) fn identity(t: &Target) -> Option<Identity> {
    let e = &t.evidence;
    let (pid, token) = t.foreground;
    if !e.settled {
        return None;
    }
    match e.provider.as_str() {
        "pi" => {
            let job = crate::detect::foreground_job(e.pid)?;
            if job.process_group_id != pid
                || !matches!(
                    crate::detect::identify_agent_in_job(&job),
                    Some((crate::detect::Agent::Pi, _))
                )
            {
                return None;
            }
            let Session::Path(path) = e.session.as_ref()? else {
                return None;
            };
            let root = std::env::home_dir()?
                .join(".pi/agent/sessions")
                .canonicalize()
                .ok()?;
            let parent = path.parent()?;
            if parent.parent() != Some(&root)
                || parent.canonicalize().ok() != Some(parent.into())
                || !path
                    .symlink_metadata()
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            {
                return None;
            }
            let id = path.file_stem()?.to_str()?.rsplit_once('_')?.1;
            if !uuid(id) {
                return None;
            }
            Some(Identity {
                account: "pi".into(),
                id: id.into(),
                locator: path.clone(),
            })
        }
        "codex" => {
            let proc = crate::platform::codex_process(pid, token).or_else(|| {
                tracing::info!(reason = STALE, stage = "process", "first identity rejected");
                None
            })?;
            let owner = codex_owner(pid, token).or_else(|| {
                tracing::info!(reason = STALE, stage = "owner", "first identity rejected");
                None
            })?;
            if !proc.resume.is_empty() {
                return None;
            }
            if proc.service.is_some() {
                let id = providers::codex::live::blank(&proc, &providers::codex::home().ok()?)?;
                if e.session
                    .as_ref()
                    .is_some_and(|h| !matches!(h,Session::Id(v) if v==&id))
                {
                    return None;
                }
                return Some(Identity {
                    account: "codex".into(),
                    id,
                    locator: owner,
                });
            }
            let root = std::env::home_dir()?.join(".codex/thread-writer-locks");
            let mut locks = proc.opened.iter().filter(|s| {
                s.parent() == Some(&root) && s.extension().is_some_and(|s| s == "lock")
            });
            let id = match locks.next() {
                Some(s) => s.file_stem()?.to_str()?,
                None if e.session.is_none() => "",
                _ => {
                    tracing::info!(
                        reason = STALE,
                        stage = "session_without_lock",
                        "first identity rejected"
                    );
                    return None;
                }
            };
            if (!id.is_empty() && !uuid(id))
                || e.session
                    .as_ref()
                    .is_some_and(|hook| !matches!(hook,Session::Id(v) if v==id))
                || locks.next().is_some()
                || proc
                    .opened
                    .iter()
                    .any(|s| providers::codex::rollout_ids(s).is_some())
            {
                tracing::info!(
                    reason = STALE,
                    stage = "lock_or_rollout",
                    "first identity rejected"
                );
                return None;
            }
            Some(Identity {
                account: "codex".into(),
                id: id.into(),
                locator: owner,
            })
        }
        "cc101" | "claude" => providers::cc101::fresh(pid),
        _ => None,
    }
}
pub(super) fn codex_owner(pid: u32, token: u64) -> Option<PathBuf> {
    let (owner, stamp) = crate::platform::first_codex_owner(pid, token)?;
    Some(PathBuf::from(format!("owner:{owner}:{stamp}")))
}

fn uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}
