//! A newly launched Pi can advertise idle before its integration reports
//! the session path. Keep the one consumed ticket in the original job.
use super::{
    delivery::{Target, STALE},
    Job, Method, Proof, Result, Step,
};
use crate::{
    api::schema::{TranscriptFile, TranscriptSubmitParams},
    history::first::Lease,
};
use std::time::{Duration, Instant};

pub(super) struct PiWait {
    lease: Lease,
    foreground: (u32, u64),
    files: Vec<TranscriptFile>,
    until: Instant,
}

impl PiWait {
    pub(super) fn begin(
        lease: Lease,
        target: &Target,
        files: Vec<TranscriptFile>,
        end: Instant,
    ) -> Result<Step> {
        if !lease.matches(target) {
            return Err(STALE);
        }
        Self {
            lease,
            foreground: target.foreground,
            files,
            until: end.min(Instant::now() + Duration::from_secs(2)),
        }
        .pause()
    }
    fn pause(self) -> Result<Step> {
        let left = self
            .until
            .checked_duration_since(Instant::now())
            .ok_or(STALE)?;
        std::thread::sleep(left.min(Duration::from_millis(85)));
        Ok(Step::PiPath(Box::new(self)))
    }
    pub(super) fn poll(self, job: &Job, target: Target) -> Result<Step> {
        let Method::TranscriptSubmit(p) = &job.msg.request.method else {
            return Err(STALE);
        };
        if self.foreground != target.foreground
            || !self.lease.matches(&target)
            || Instant::now() >= self.until
        {
            return Err(STALE);
        }
        // Only absence is pending. A different provider, a reported ID
        // instead of a path, a malformed path or a real file fails closed.
        if target.evidence.session.is_none() {
            return self.pause();
        }
        let proof = Proof::check_first(target, &self.lease)?;
        attach(proof, p, "pi", &self.files, Some(self.lease.tab))
    }
}

pub(super) fn attach(
    mut proof: Proof,
    p: &TranscriptSubmitParams,
    source: &str,
    files: &[TranscriptFile],
    first_tab: Option<String>,
) -> Result<Step> {
    if !files.is_empty() {
        let plan =
            crate::history::attachments::Plan::new(source, proof.foreground.0, files, &p.text)
                .and_then(|plan| {
                    plan.verify()?;
                    Ok(plan)
                });
        let plan = match plan {
            Ok(plan) => plan,
            Err(code) => {
                tracing::info!(
                    stage = "attachment",
                    reason = code,
                    "desktop attachment rejected"
                );
                if let Some(tab) = first_tab.filter(|_| matches!(source, "pi" | "codex")) {
                    if let Ok(fresh) = proof.recheck(p) {
                        return Ok(Step::RejectedBlank(Box::new(fresh), tab, code));
                    }
                }
                return Err(code);
            }
        };
        proof.files = Some(plan);
        proof = proof.recheck(p)?;
    }
    Ok(Step::Body(proof))
}

#[cfg(test)]
#[test]
fn pi_wait_never_extends_an_expired_or_changed_launch() {
    let start=serde_json::from_value(serde_json::json!({"workspace_id":"w","source":"pi","client_id":"one","shell":"/bin/zsh","cwd":"/tmp"})).unwrap();
    let lease = || Lease::new(&start, "p".into(), "tab".into(), "term".into(), 7, 0);
    let mut target = Target {
        evidence: crate::history::Evidence {
            pane: "p".into(),
            workspace: "w".into(),
            terminal: "term".into(),
            root: "/tmp".into(),
            cwd: "/tmp".into(),
            pid: 7,
            provider: "pi".into(),
            session: None,
            settled: true,
            trust_foreground: None,
            input_revision: Some(0),
            window: None,
            focusable: true,
        },
        foreground: (8, 99),
        revision: 0,
        root: None,
    };
    let until = Instant::now() + Duration::from_secs(3);
    assert!(matches!(
        PiWait::begin(lease(), &target, vec![], Instant::now()),
        Err(STALE)
    ));
    let Ok(Step::PiPath(held)) = PiWait::begin(lease(), &target, vec![], until) else {
        panic!("missing path should wait")
    };
    assert!(held.until < until);
    target.revision = 1;
    assert!(matches!(
        PiWait::begin(lease(), &target, vec![], until),
        Err(STALE)
    ));
    target.revision = 0;
    target.evidence.terminal = "other".into();
    assert!(matches!(
        PiWait::begin(lease(), &target, vec![], until),
        Err(STALE)
    ));
}
