//! Codex keeps dormant threads writable for minutes after /new, /resume
//! or /fork. Switching recreates the destination writer lock, even for an
//! old rollout. An append to a dormant thread does NOT recreate its lock.
use super::super::{rollout_ids, valid_id};
use crate::platform::CodexOverlap;
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{BufRead, BufReader, Read},
    os::unix::fs::MetadataExt,
    path::Path,
    time::SystemTime,
};

#[derive(Clone, Copy, PartialEq)]
enum Owner {
    Pending,
    User,
    Child,
}

struct Claim<'a> {
    id: &'a str,
    acquired: SystemTime,
    owner: Owner,
}

// No PID cache, file age heuristic or ordering by most recent message.
// A newer lock without its own rollout is an empty new thread, not
// permission to keep displaying the previous one.
fn choose<'a>(claims: impl Iterator<Item = Claim<'a>>, start: SystemTime) -> Option<&'a str> {
    let mut winner: Option<Claim<'a>> = None;
    for candidate in claims {
        if candidate.acquired < start {
            return None;
        }
        if candidate.owner == Owner::Child {
            continue;
        }
        if let Some(current) = &winner {
            if current.acquired == candidate.acquired {
                return None;
            }
            if current.acquired > candidate.acquired {
                continue;
            }
        }
        winner = Some(candidate);
    }
    winner.filter(|c| c.owner == Owner::User).map(|c| c.id)
}

fn role(payload: &serde_json::Value) -> Option<Owner> {
    let source = &payload["source"];
    if !super::super::user_source(&source.to_string())
        || !payload["agent_role"].is_null()
        || matches!(
            payload["thread_source"].as_str(),
            Some("subagent" | "guardian_review")
        )
    {
        return Some(Owner::Child);
    }
    (source == "cli" && payload["thread_source"] == "user").then_some(Owner::User)
}

fn read_owner(path: &Path, key: (u64, u64), id: &str) -> Option<Owner> {
    let file = File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if (meta.dev(), meta.ino()) != key {
        return None;
    }
    let mut line = Vec::new();
    BufReader::new(file.take(2 * 1024 * 1024))
        .read_until(b'\n', &mut line)
        .ok()?;
    if !line.ends_with(b"\n") {
        return None;
    }
    let row: serde_json::Value = serde_json::from_slice(&line).ok()?;
    if row["type"] != "session_meta" || row["payload"]["id"] != id {
        return None;
    }
    role(&row["payload"])
}

pub(super) fn current<'a>(home: &Path, group: &'a CodexOverlap) -> Option<&'a str> {
    let locks = home.canonicalize().ok()?.join("thread-writer-locks");
    let root = home.join("sessions").canonicalize().ok()?;
    let mut claims = HashMap::new();
    for (path, key) in &group.files {
        // Both lock and rollout must still name the exact vnode held by
        // the same foreground process. A replaced lock is not evidence.
        let meta = fs::symlink_metadata(path).ok()?;
        if !meta.is_file() || (meta.dev(), meta.ino()) != *key {
            return None;
        }
        if path.extension().is_some_and(|v| v == "lock") {
            let id = path.file_stem()?.to_str()?;
            if !valid_id(id) || path.parent() != Some(&locks) {
                return None;
            }
            let claim = Claim {
                id,
                acquired: meta.created().ok()?,
                owner: Owner::Pending,
            };
            if claims.insert(id, claim).is_some() {
                return None;
            }
        }
    }
    for (path, key) in &group.files {
        if path.extension().is_some_and(|v| v == "lock") {
            continue;
        }
        if !path.starts_with(&root) || path.canonicalize().ok()?.as_path() != path {
            return None;
        }
        let (id, _) = rollout_ids(path)?;
        let claim = claims.get_mut(id)?;
        if claim.owner != Owner::Pending {
            return None;
        }
        claim.owner = read_owner(path, *key, id)?;
    }
    choose(claims.into_values(), group.process_start)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn new_lock_is_not_a_binding_until_its_user_rollout_exists() {
        let at = |n| UNIX_EPOCH + Duration::from_secs(n);
        let old = || Claim {
            id: "old",
            acquired: at(2),
            owner: Owner::User,
        };
        let new = |owner| Claim {
            id: "new",
            acquired: at(3),
            owner,
        };
        assert_eq!(
            choose([old(), new(Owner::Pending)].into_iter(), at(1)),
            None
        );
        assert_eq!(
            choose([old(), new(Owner::User)].into_iter(), at(1)),
            Some("new")
        );
        assert_eq!(
            choose([new(Owner::User), old()].into_iter(), at(1)),
            Some("new")
        );
        assert_eq!(choose([old(), new(Owner::User)].into_iter(), at(3)), None);
        assert_eq!(choose([old(), old()].into_iter(), at(1)), None);
    }
    #[test]
    fn newer_agent_writer_never_becomes_the_cli_thread() {
        let user = role(&json!({"source":"cli","thread_source":"user"})).unwrap();
        assert!(role(&json!({"source":"unknown","thread_source":"user"})).is_none());
        for p in [
            json!({"source":{"subagent":{"thread_spawn":{}}},"thread_source":"user"}),
            json!({"source":"cli","thread_source":"subagent"}),
            json!({"source":"cli","thread_source":"user","agent_role":"worker"}),
            json!({"source":{"guardian_review":{}}}),
        ] {
            let agent = role(&p).unwrap();
            assert!(agent == Owner::Child);
            let new = Claim {
                id: "child",
                acquired: UNIX_EPOCH + Duration::from_secs(2),
                owner: agent,
            };
            let main = Claim {
                id: "main",
                acquired: UNIX_EPOCH + Duration::from_secs(1),
                owner: user,
            };
            assert_eq!(choose([new, main].into_iter(), UNIX_EPOCH), Some("main"));
        }
    }
}
