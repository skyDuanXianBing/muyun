//! Server-side preflights for write-only desktop actions. Filesystem and
//! daemon probes run off the App thread. No transcript data leaves the server.
use super::{
    providers, reader::session_id, Candidate, Checked, Evidence, Identity, Ownership, Provider,
    Scope, Session,
};
use crate::api::schema::{BackgroundResumeParams, TranscriptSubmitParams};
use std::{
    collections::HashMap,
    path::PathBuf,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
pub(crate) type Result<T> = std::result::Result<T, &'static str>;
pub(crate) const STALE: &str = "binding_stale";
pub(crate) fn plain_text(text: &str) -> bool {
    text.len() <= 64 * 1024
        && !text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
        && !text.trim_start().starts_with(['/', '!', '>'])
}
mod exiting;
pub(crate) use exiting::{ClosedRecord, ExitWatch, Exits};
mod outcome;
mod pending;

#[derive(Default)]
pub(crate) struct Receipts {
    recent: HashMap<(bool, String, String), Instant>,
    active: HashMap<String, Instant>,
    drafts: HashMap<String, (Instant, [u8; 32])>,
    suggestion_reads: HashMap<String, Instant>,
}
impl Receipts {
    pub(crate) fn allow_suggestion(&mut self, terminal: &str) -> bool {
        let now = Instant::now();
        self.suggestion_reads.retain(|_, until| *until > now);
        if self.suggestion_reads.len() >= 32 || self.suggestion_reads.contains_key(terminal) {
            return false;
        }
        self.suggestion_reads
            .insert(terminal.into(), now + Duration::from_millis(500));
        true
    }
    pub(crate) fn issue_draft(&mut self, digest: [u8; 32]) -> Option<String> {
        let now = Instant::now();
        self.drafts
            .retain(|_, (expires, d)| *expires > now && d != &digest);
        if self.drafts.len() >= 256 {
            return None;
        }
        let token = crate::platform::new_start_token().ok()?;
        self.drafts
            .insert(token.clone(), (now + Duration::from_secs(90), digest));
        Some(token)
    }
    pub(crate) fn consume_draft(&mut self, token: &str) -> Result<[u8; 32]> {
        self.drafts
            .remove(token)
            .filter(|(t, _)| *t > Instant::now())
            .map(|(_, d)| d)
            .ok_or("terminal_draft")
    }
    pub(crate) fn reserve(
        &mut self,
        submit: bool,
        session: &str,
        client: &str,
        expires: u64,
    ) -> Result<Instant> {
        let now = Instant::now();
        let clock = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "timeout")?
            .as_millis() as u64;
        let ms = expires.saturating_sub(clock);
        if ms == 0 || ms > 15000 {
            return Err("timeout");
        }
        if session.starts_with("tmp-") {
            return Err("first_message_requires_terminal");
        }
        if session.len() != 64
            || !session.bytes().all(|c| c.is_ascii_hexdigit())
            || client.is_empty()
            || client.len() > 128
            || client.chars().any(char::is_control)
        {
            return Err(STALE);
        }
        self.recent.retain(|_, until| *until > now);
        self.active.retain(|_, until| *until > now);
        let key = (submit, session.into(), client.into());
        if self.recent.contains_key(&key) {
            return Err("duplicate_request");
        }
        if self.active.contains_key(session) || self.recent.len() >= 4096 {
            return Err("busy");
        }
        let end = now + Duration::from_millis(ms);
        self.recent.insert(key, now + Duration::from_secs(600));
        self.active.insert(session.into(), end);
        Ok(end)
    }
    pub(crate) fn finish(&mut self, session: &str, end: Instant) {
        if self.active.get(session) == Some(&end) {
            self.active.remove(session);
        }
    }
}
pub(crate) fn resume(
    p: &BackgroundResumeParams,
    scope: Scope,
    panes: Vec<Evidence>,
    test_dir: Option<PathBuf>,
    closed: Option<ClosedRecord>,
) -> Result<Checked> {
    if let Some(closed) = closed {
        return closed.check(scope, panes, &p.source);
    }
    let mut provider: Box<dyn Provider> = match p.source.as_str() {
        "pi" => {
            #[cfg(test)]
            if let Some(root) = test_dir {
                return find(&mut providers::pi::Pi::at(root), p, scope, panes);
            }
            #[cfg(not(test))]
            let _ = test_dir;
            Box::new(providers::pi::Pi::default())
        }
        id if providers::cc101::is_cc(id) => Box::new(providers::cc101::Cc101::account(id)?),
        "codex" => Box::new(providers::codex::Codex),
        _ => return Err("unsupported"),
    };
    find(&mut *provider, p, scope, panes)
}
fn find(
    provider: &mut dyn Provider,
    p: &BackgroundResumeParams,
    scope: Scope,
    panes: Vec<Evidence>,
) -> Result<Checked> {
    let owner = Ownership::for_resume(&scope).ok_or("original_folder_missing")?;
    // Never authorize from the reader's cached index. Repeat the project and
    // identity checks against the current volume, then run the normal conflict checks.
    let batch = provider
        .scan_catalog(&owner, 1, Some("discover"), 0)
        .map_err(|_| "unavailable")?;
    let mut hits = batch
        .records
        .into_iter()
        .filter(|r| session_id(provider.name(), &r.identity) == p.session_id);
    let record = hits.next().ok_or(STALE)?;
    if hits.next().is_some() {
        return Err("history_ambiguous");
    }
    let bindings =
        (p.source == "codex").then(|| CodexBindings::inspect(&panes, &record.identity.id));
    if !record.cwd.is_dir() {
        return Err("original_folder_missing");
    }
    let mut checked = Candidate {
        scope,
        key: p.session_id.clone(),
        identity: record.identity,
        provider: provider.name().into(),
        cwd: record.cwd,
        fingerprint: record.fingerprint,
    }
    .check(panes)
    .map_err(|e| {
        if e == "original_folder_missing" {
            e
        } else {
            STALE
        }
    })?;
    checked.codex_bindings = bindings;
    Ok(checked)
}

pub(super) struct CodexBindings(HashMap<String, ((u32, u64), bool)>);
impl CodexBindings {
    fn inspect(panes: &[Evidence], target: &str) -> Self {
        // Share the startup grace period across all panes in this preflight.
        let ready_by = Instant::now() + Duration::from_secs(3);
        Self(
            panes
                .iter()
                .filter(|e| e.provider == "codex")
                .filter_map(|e| {
                    let group = foreground(e)?;
                    let found = providers::codex::live::open_match(
                        group.0,
                        group.1,
                        target,
                        e.settled,
                        e.session.as_ref(),
                        e.window.as_deref(),
                        ready_by,
                    )?;
                    Some((e.terminal.clone(), (group, found)))
                })
                .collect(),
        )
    }
    pub(super) fn matches(&self, e: &Evidence) -> Option<bool> {
        let (group, found) = self.0.get(&e.terminal)?;
        (foreground(e) == Some(*group)).then_some(*found)
    }
}

pub(crate) struct Target {
    pub evidence: Evidence,
    pub foreground: (u32, u64),
    pub revision: u64,
    #[cfg(test)]
    pub root: Option<PathBuf>,
}
pub(crate) struct SuggestionRead {
    pub target: Target,
    pub text: String,
}

impl SuggestionRead {
    /// Container, account and conversation evidence are obtained off the App
    /// thread. No assistant content is sent back from the container.
    pub(crate) fn verify(&self, p: &crate::api::schema::TranscriptSuggestionParams) -> bool {
        let Some((key, answer)) = providers::cc101::answer(self.target.foreground.0) else {
            return false;
        };
        self.target
            .evidence
            .session
            .as_ref()
            .is_none_or(|s| matches!(s, Session::Id(id) if *id == key.id))
            && session_id("cc101", &key) == p.session_id
            && super::reader::digest(&[answer.as_bytes()]) == p.answer_anchor
    }
    pub(crate) fn finish(
        self,
        now: Self,
        p: &crate::api::schema::TranscriptSuggestionParams,
    ) -> Option<crate::api::schema::TranscriptHint> {
        if self.target.foreground != now.target.foreground
            || self.target.evidence.pid != now.target.evidence.pid
            || self.target.evidence.session != now.target.evidence.session
            || self.target.revision != now.target.revision
            || self.text != now.text
        {
            return None;
        }
        let id = super::reader::digest(&[
            p.terminal_id.as_bytes(),
            p.session_id.as_bytes(),
            p.answer_anchor.as_bytes(),
            self.text.as_bytes(),
        ]);
        Some(crate::api::schema::TranscriptHint {
            id,
            text: self.text,
        })
    }
}

// A dismissal authorizes only Esc on an otherwise ordinary submission.
// Steering instead requires the same active turn throughout both writes.
pub(crate) enum InputMode {
    Ordinary,
    MayDismiss,
    ResumePaste,
    DismissAfterRetraction,
    // Never a submit: undo this request's own verified attachment paste.
    UndoAttachment,
    Steer(u64),
}

pub(crate) struct Proof {
    #[cfg(test)]
    root: Option<PathBuf>,
    evidence: Evidence,
    pub revision: u64,
    pub foreground: (u32, u64),
    key: Identity,
    record_cwd: Option<std::path::PathBuf>,
    pub suggestion: Option<String>,
    pub files: Option<super::attachments::Plan>,
    pub verified_command: bool,
    first: bool,
    first_start: Option<SystemTime>,
    // Keep the cursor out of non-Codex proof and completion payloads.
    codex_from: Option<Box<(u64, u64, u64)>>,
    service: Option<Box<crate::platform::CodexService>>,
}
pub(crate) fn foreground(e: &Evidence) -> Option<(u32, u64)> {
    let pid = crate::platform::foreground_process_group_id(e.pid)?;
    Some((pid, crate::platform::process_start_token(pid)?))
}
// The most recent model and the model that supplied the level can
// differ after one or more model-only local commands.
pub(crate) type PanelSetting = providers::cc101::PanelSetting;

fn service(e: &Evidence, fg: (u32, u64)) -> Result<Option<Box<crate::platform::CodexService>>> {
    if e.provider != "codex" {
        return Ok(None);
    }
    Ok(crate::platform::codex_process(fg.0, fg.1)
        .ok_or(STALE)?
        .service)
}

impl Proof {
    pub(crate) fn check_first(target: Target, lease: &super::first::Lease) -> Result<Self> {
        if !lease.matches(&target) {
            return Err(STALE);
        }
        let proof = Self::fresh(target)?;
        if providers::cc101::is_cc(&lease.source) && proof.cc_source()? != lease.source {
            return Err(STALE);
        }
        Ok(proof)
    }
    pub(crate) fn cc_source(&self) -> Result<&str> {
        providers::cc101::source(&self.key.account)
    }
    fn fresh(target: Target) -> Result<Self> {
        let service = service(&target.evidence, target.foreground)?;
        let key = super::first::identity(&target).ok_or_else(|| {
            tracing::info!(
                reason = STALE,
                stage = "identity",
                consumed = true,
                "first proof rejected"
            );
            STALE
        })?;
        if foreground(&target.evidence) != Some(target.foreground) {
            return Err(STALE);
        }
        Ok(Self {
            #[cfg(test)]
            root: target.root,
            evidence: target.evidence,
            foreground: target.foreground,
            revision: target.revision,
            key,
            record_cwd: None,
            first: true,
            verified_command: false,
            first_start: Some(SystemTime::now()),
            suggestion: None,
            files: None,
            codex_from: None,
            service,
        })
    }
    pub(crate) fn check(target: Target, p: &TranscriptSubmitParams) -> Result<Self> {
        Self::check_panel(target, p, None)
    }
    pub(crate) fn check_panel(
        target: Target,
        p: &TranscriptSubmitParams,
        setting: Option<&mut Option<PanelSetting>>,
    ) -> Result<Self> {
        let Target {
            evidence: e,
            foreground: initial,
            revision,
            #[cfg(test)]
            root,
        } = target;
        if e.workspace != p.workspace_id || e.pane != p.pane_id || e.terminal != p.terminal_id {
            return Err(STALE);
        }
        let fg = foreground(&e).filter(|fg| *fg == initial).ok_or(STALE)?;
        let service = service(&e, fg)?;
        let mut suggestion = None;
        let (source, record) = match e.provider.as_str() {
            "pi" => {
                let job = crate::detect::foreground_job(e.pid).ok_or(STALE)?;
                if job.process_group_id != fg.0
                    || !matches!(
                        crate::detect::identify_agent_in_job(&job),
                        Some((crate::detect::Agent::Pi, _))
                    )
                {
                    return Err(STALE);
                }
                #[cfg(test)]
                let pi = root.clone().map(providers::pi::Pi::at).ok_or(STALE)?;
                #[cfg(not(test))]
                let pi = providers::pi::Pi::default();
                (
                    "pi",
                    pi.submission_record(e.session.as_ref().ok_or(STALE)?, &mut suggestion),
                )
            }
            "codex" => (
                "codex",
                providers::codex::live::observe(
                    fg.0,
                    fg.1,
                    e.window.as_deref(),
                    e.session.as_ref(),
                    None,
                )
                .0,
            ),
            "cc101" | "claude" => (
                "cc101",
                match setting {
                    Some(out) => providers::cc101::panel_record(fg.0, out),
                    None => providers::cc101::live_records(&[fg.0]).remove(&fg.0),
                },
            ),
            _ => return Err("unsupported"),
        };
        let rec = record.ok_or(STALE)?;
        if session_id(source, &rec.identity) != p.session_id || foreground(&e) != Some(fg) {
            return Err(STALE);
        }
        if matches!(source, "cc101" | "codex")
            && e.session
                .as_ref()
                .is_some_and(|s| !matches!(s,Session::Id(id) if id==&rec.identity.id))
        {
            return Err(STALE);
        }
        // A compressed-only file has no trustworthy append cursor; a subsequent
        // uncompressed twin must not be mistaken for fresh user input.
        let codex_from = if source == "codex" {
            super::reader::echo_cursor(&rec.identity)
        } else {
            None
        };
        Ok(Self {
            #[cfg(test)]
            root,
            evidence: e,
            foreground: fg,
            revision,
            key: rec.identity,
            record_cwd: Some(rec.cwd),
            suggestion,
            files: None,
            first: false,
            verified_command: false,
            first_start: None,
            codex_from: codex_from.map(Box::new),
            service,
        })
    }
    pub(crate) fn recheck(self, p: &TranscriptSubmitParams) -> Result<Self> {
        let target = Target {
            evidence: self.evidence,
            foreground: self.foreground,
            revision: self.revision,
            #[cfg(test)]
            root: self.root,
        };
        let mut checked = if self.first {
            Self::fresh(target)?
        } else {
            Self::check(target, p)?
        };
        if checked.foreground != self.foreground
            || self.key != checked.key
            || self.service != checked.service
        {
            if self.first {
                tracing::info!(
                    reason = STALE,
                    stage = "identity_changed",
                    consumed = true,
                    "first proof rejected"
                )
            }
            return Err(STALE);
        }
        checked.first_start = self.first_start;
        checked.verified_command = self.verified_command;
        // The new cursor excludes any prompt observed before authorizing Enter.
        if let Some(files) = self.files {
            files.verify()?;
            checked.files = Some(files);
        }
        Ok(checked)
    }
    pub(crate) fn is_pi(&self) -> bool {
        self.evidence.provider == "pi"
    }
    pub(crate) fn is_codex(&self) -> bool {
        self.evidence.provider == "codex"
    }
    pub(crate) fn is_first(&self) -> bool {
        self.first
    }
    pub(crate) fn codex_setting(&self) -> Option<(String, String)> {
        if self.evidence.provider != "codex" {
            return None;
        }
        super::reader::codex_setting(&self.key)
    }
    pub(crate) fn matches(&self, target: &Target) -> bool {
        let now = &target.evidence;
        let e = &self.evidence;
        e.terminal == now.terminal
            && e.pid == now.pid
            && e.pane == now.pane
            && e.workspace == now.workspace
            && e.provider == now.provider
            && e.session == now.session
            && (self.service.is_none() || self.first || e.window == now.window)
            && target.foreground == self.foreground
            && target.revision == self.revision
    }
    pub(crate) fn steer_echo(&self, text: &str, end: Instant, accepted: bool) -> bool {
        if accepted || self.evidence.provider == "pi" {
            return accepted
                && Instant::now() < end
                && foreground(&self.evidence) == Some(self.foreground);
        }
        let Some(&cursor) = self.codex_from.as_deref() else {
            return false;
        };
        while Instant::now() < end {
            if foreground(&self.evidence) != Some(self.foreground) {
                return false;
            }
            if super::reader::verified_echo(&self.key, cursor, text, true) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(120));
        }
        false
    }
    pub(crate) fn compact_echo(&self, sent: SystemTime, deadline: Instant) -> bool {
        let Some(&cursor) = self.codex_from.as_deref() else {
            return false;
        };
        let millis = |t: SystemTime| {
            t.duration_since(SystemTime::UNIX_EPOCH)
                .ok()
                .and_then(|d| i64::try_from(d.as_millis()).ok())
        };
        let Some(start) = millis(sent) else {
            return false;
        };
        while Instant::now() < deadline {
            if foreground(&self.evidence) != Some(self.foreground) {
                return false;
            }
            let Some(now) = millis(SystemTime::now()) else {
                return false;
            };
            match super::reader::compact_receipt(&self.key, cursor, start, now) {
                Some(true) => {
                    return Instant::now() < deadline
                        && foreground(&self.evidence) == Some(self.foreground)
                }
                None => return false,
                Some(false) => std::thread::sleep(
                    Duration::from_millis(120)
                        .min(deadline.saturating_duration_since(Instant::now())),
                ),
            }
        }
        false
    }
    pub(crate) fn is_codex_compact(&self, text: &str) -> bool {
        self.verified_command
            && self.evidence.provider == "codex"
            && text.split_once(' ').map_or(text, |v| v.0) == "/compact"
    }
    pub(crate) fn echo(&self, text: &str, deadline: Instant) -> bool {
        if self.first && self.evidence.provider == "codex" {
            let end = deadline.min(Instant::now() + Duration::from_secs(3));
            while Instant::now() < end {
                if foreground(&self.evidence) != Some(self.foreground) {
                    return false;
                }
                if let Some(rec) = providers::codex::live::observe(
                    self.foreground.0,
                    self.foreground.1,
                    None,
                    None,
                    Some(&self.key.id),
                )
                .0
                {
                    if (!self.key.id.is_empty() && rec.identity.id != self.key.id)
                        || super::first::codex_owner(self.foreground.0, self.foreground.1).as_ref()
                            != Some(&self.key.locator)
                        || !rec
                            .identity
                            .locator
                            .metadata()
                            .and_then(|m| m.created())
                            .is_ok_and(|created| {
                                self.first_start.is_some_and(|start| created >= start)
                            })
                    {
                        return false;
                    }
                    if let Some((dev, ino, _)) = super::reader::echo_cursor(&rec.identity) {
                        if super::reader::codex_echo(&rec.identity, (dev, ino, 0), text) {
                            return true;
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(100))
            }
            return false;
        }
        let Some(&offset) = self.codex_from.as_deref() else {
            return self.evidence.provider != "codex";
        };
        let end = deadline.min(Instant::now() + Duration::from_secs(2));
        while Instant::now() < end {
            if super::reader::codex_echo(&self.key, offset, text) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        false
    }
}

#[test]
fn clear_proof_is_single_use_and_superseded_by_a_new_refusal() {
    let mut receipts = Receipts::default();
    let old = receipts.issue_draft([1; 32]).unwrap();
    let next = receipts.issue_draft([1; 32]).unwrap();
    assert_eq!(receipts.consume_draft(&old), Err("terminal_draft"));
    assert_eq!(receipts.consume_draft(&next), Ok([1; 32]));
    assert!(receipts.consume_draft(&next).is_err());
}
#[test]
fn duplicate_and_expired_operations_are_refused() {
    let mut ledger = Receipts::default();
    let id = "a".repeat(64);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    assert_eq!(ledger.reserve(true, &id, "a", now), Err("timeout"));
    let end = ledger.reserve(true, &id, "a", now + 5000).unwrap();
    assert_eq!(ledger.reserve(true, &id, "b", now + 5000), Err("busy"));
    ledger.finish(&id, end);
    assert_eq!(
        ledger.reserve(true, &id, "a", now + 5000),
        Err("duplicate_request")
    );
    assert!(ledger.reserve(false, &id, "a", now + 5000).is_ok());
}
