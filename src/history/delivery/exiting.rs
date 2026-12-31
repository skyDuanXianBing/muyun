//! Closing a pane only drops the PTY. Until the old foreground identity
//! is gone the same transcript must not be launched again, even by a
//! different client, workspace, or a history.open checked before the close.
use super::{providers::cc101::ExitContainer, HashMap, Proof, Result, STALE};
use std::sync::{
    atomic::{AtomicU8, Ordering},
    Arc,
};
use std::time::{Duration, Instant};

const PENDING: u8 = 0;
const READING: u8 = 1;
const GONE: u8 = 2;
const MAX_TRACKED: usize = 256;

#[derive(Default)]
pub(crate) struct Exits(HashMap<String, ExitWatch>);

#[derive(Clone)]
pub(crate) struct ExitWatch {
    foreground: (u32, u64),
    container: Option<Arc<Container>>,
}

struct Container {
    target: ExitContainer,
    state: AtomicU8,
    workspace: String,
    identity: super::Identity,
    cwd: std::path::PathBuf,
    expires: Instant,
}

// Only a consumed, verified end can mint this. No record locator, volume
// path or container identity is accepted from a client.
pub(crate) struct ClosedRecord(Arc<Container>);

impl ClosedRecord {
    pub(super) fn check(
        self,
        scope: super::Scope,
        panes: Vec<super::Evidence>,
        source: &str,
    ) -> Result<super::Checked> {
        let old = &self.0;
        if super::providers::cc101::source(&old.identity.account)? != source
            || old.expires <= Instant::now()
            || scope.workspace_id != old.workspace
            || old.state.load(Ordering::Acquire) != GONE
        {
            return Err(STALE);
        }
        if !super::Ownership::for_resume(&scope).is_some_and(|owner| owner.contains(&old.cwd)) {
            return Err("original_folder_missing");
        }
        old.target.verify_record(&old.identity, &old.cwd)?;
        super::Candidate {
            scope,
            key: super::session_id("cc101", &old.identity),
            provider: "cc101".into(),
            identity: old.identity.clone(),
            cwd: old.cwd.clone(),
            fingerprint: 0,
        }
        .check(panes)
    }
}

impl Container {
    // Only one observation in flight, during the bounded close wait or
    // when a subsequent manual resume asks about this specific record.
    // No daemon call, blocking wait or process enumeration on the app loop.
    fn observe(self: &Arc<Self>) {
        if self
            .state
            .compare_exchange(PENDING, READING, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let check = Arc::clone(self);
        if std::thread::Builder::new()
            .name("history-container-exit".into())
            .spawn(move || {
                let next = if check.target.gone() { GONE } else { PENDING };
                check.state.store(next, Ordering::Release);
            })
            .is_err()
        {
            self.state.store(PENDING, Ordering::Release);
        }
    }
}

fn departed(expected: u64, observed: Option<u64>, exists: impl FnOnce() -> bool) -> bool {
    match observed {
        Some(token) => token != expected,
        None => !exists(),
    }
}

impl ExitWatch {
    #[cfg(test)]
    pub(crate) fn fixture(foreground: (u32, u64)) -> Self {
        Self {
            foreground,
            container: None,
        }
    }

    // On the end preflight worker only. A final proof.matches() on the app
    // thread still checks the same foreground and input generation.
    pub(crate) fn capture(proof: &Proof) -> Result<Self> {
        let container = match proof.evidence.provider.as_str() {
            "cc101" | "claude" => Some(Arc::new(Container {
                target: ExitContainer::capture(proof.foreground.0, &proof.key.account)
                    .ok_or(STALE)?,
                state: AtomicU8::new(PENDING),
                workspace: proof.evidence.workspace.clone(),
                identity: proof.key.clone(),
                cwd: proof.record_cwd.clone().ok_or(STALE)?,
                expires: Instant::now() + Duration::from_secs(300),
            })),
            "pi" | "codex" => None,
            _ => return Err(STALE),
        };
        Ok(Self {
            foreground: proof.foreground,
            container,
        })
    }

    pub(crate) fn gone(&self) -> bool {
        let (pid, token) = self.foreground;
        departed(token, crate::platform::process_start_token(pid), || {
            crate::platform::process_exists(pid)
        }) && self
            .container
            .as_ref()
            .is_none_or(|c| c.state.load(Ordering::Acquire) == GONE)
    }

    pub(crate) fn observe(&self) {
        if let Some(container) = &self.container {
            container.observe();
        }
    }
}

impl Exits {
    pub(crate) fn check(&mut self, id: &str) -> Result<()> {
        if let Some(watch) = self.0.get(id) {
            if !watch.gone() {
                watch.observe();
                return Err("still_exiting");
            }
        }
        Ok(())
    }

    // The per-session delivery reservation serializes attempts. Verification
    // can fail before launch; only a positive result on the writer spends it.
    pub(crate) fn record(&self, id: &str, workspace: &str) -> Option<ClosedRecord> {
        let watch = self.0.get(id)?;
        let old = watch.container.as_ref()?;
        if old.workspace != workspace
            || !watch.gone()
            || old.expires <= Instant::now()
            || super::session_id("cc101", &old.identity) != id
        {
            return None;
        }
        Some(ClosedRecord(Arc::clone(old)))
    }

    pub(crate) fn opened(&mut self, id: &str) {
        // Called on the writer immediately after the final check and
        // successful reuse/creation, never from a preflight worker.
        self.0.remove(id);
    }

    pub(crate) fn before_close(&mut self, id: &str) -> Result<()> {
        if self.0.len() >= MAX_TRACKED {
            self.0.retain(|_, watch| !watch.gone());
        }
        // Never evict a live guard. A refusal before the close is not
        // still_exiting: that code means a confirmed pane removal.
        if self.0.len() >= MAX_TRACKED || self.check(id).is_err() {
            return Err("conflict");
        }
        Ok(())
    }

    pub(crate) fn closed(&mut self, id: &str, watch: ExitWatch) {
        watch.observe();
        self.0.insert(id.to_owned(), watch);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_requires_absence_or_a_different_start_token() {
        assert!(!departed(9, Some(9), || false));
        assert!(!departed(9, None, || true));
        assert!(departed(9, Some(10), || true));
        assert!(departed(9, None, || false));
    }

    #[test]
    fn guards_are_session_scoped_and_never_evicted_to_make_room() {
        let pid = std::process::id();
        let token = crate::platform::process_start_token(pid).unwrap();
        let watch = ExitWatch {
            foreground: (pid, token),
            container: None,
        };
        let mut exits = Exits::default();
        exits.closed("a", watch.clone());
        assert_eq!(exits.check("a"), Err("still_exiting"));
        assert_eq!(exits.before_close("a"), Err("conflict"));
        assert_eq!(exits.check("other"), Ok(()));
        for i in 1..MAX_TRACKED {
            exits.closed(&i.to_string(), watch.clone());
        }
        assert_eq!(exits.before_close("new"), Err("conflict"));
        assert_eq!(exits.check("a"), Err("still_exiting"));
        exits.0.get_mut("a").unwrap().foreground.1 ^= 1;
        assert_eq!(exits.check("a"), Ok(()));
        assert_eq!(exits.before_close("new"), Ok(()));
    }
}
