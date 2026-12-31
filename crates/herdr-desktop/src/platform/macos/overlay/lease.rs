//! Reserve both identities before attempting either control or observe. A
//! provisional session can become permanent while its terminal remains open.
use super::*;
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};
static OWNERS: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);
pub(in crate::platform::macos) struct Lease(String);
impl Lease {
    pub(super) fn claim(session: &str, terminal: &str) -> std::result::Result<Self, Value> {
        let mut slots = OWNERS.lock().map_err(|_| error("unavailable"))?;
        if slots.contains_key(terminal) || slots.values().any(|s| s == session) {
            return Err(error("conflict"));
        }
        slots.insert(terminal.into(), session.into());
        Ok(Self(terminal.into()))
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        if let Ok(mut slots) = OWNERS.lock() {
            slots.remove(&self.0);
        }
    }
}
#[test]
fn other_windows_cannot_observe_or_claim_an_existing_terminal() {
    let lease = Lease::claim("s", "t").unwrap();
    assert!(Lease::claim("new", "t").is_err());
    assert!(Lease::claim("s", "other").is_err());
    drop(lease);
    assert!(Lease::claim("s", "t").is_ok());
}
