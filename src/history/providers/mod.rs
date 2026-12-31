use super::Provider;

macro_rules! sources {
    ($($module:ident::$ty:ident),+ $(,)?) => {
        $(pub(super) mod $module;)+
        pub(super) fn registered() -> Vec<Box<dyn Provider>> {
            vec![$(Box::new($module::$ty::default())),+]
        }
    }
}

sources!(pi::Pi, codex::Codex, cc101::Cc101);

use super::opening::Running;
use super::{active::Probe, cache::Probed, Record, Session};
pub(super) use pi::verify as verify_pi;
#[cfg(test)]
pub(super) use pi::Pi;
use std::collections::HashMap;

/// Called only from a source worker. Never infer an active thread from the
/// latest history row. Keep Docker discovery batched, even with many panes.
pub(super) fn process_records(
    source: &str,
    groups: &[(u32, u64)],
    cc: &mut cc101::LiveCache,
) -> HashMap<u32, Record> {
    match source {
        "cc101" if !groups.is_empty() => {
            cc.records(&groups.iter().map(|&(pid, _)| pid).collect::<Vec<_>>())
        }
        "codex" => groups
            .iter()
            .filter_map(|&(pid, start)| codex::live_record(pid, start).map(|r| (pid, r)))
            .collect(),
        _ => HashMap::new(),
    }
}

fn foreground(child: u32) -> Option<(u32, u64)> {
    let pid = crate::platform::foreground_process_group_id(child)?;
    Some((pid, crate::platform::process_start_token(pid)?))
}

fn probe_processes(
    source: &str,
    probes: Vec<Probe>,
    cc: &mut cc101::LiveCache,
) -> Vec<(Probe, Probed)> {
    process_batch(source, probes, foreground, |groups| {
        process_records(source, groups, cc)
    })
}

fn process_batch(
    source: &str,
    probes: Vec<Probe>,
    group: impl Fn(u32) -> Option<(u32, u64)>,
    query: impl FnOnce(&[(u32, u64)]) -> HashMap<u32, Record>,
) -> Vec<(Probe, Probed)> {
    let mut counts = HashMap::new();
    let targets: Vec<_> = probes
        .into_iter()
        .map(|p| {
            let fg = match &p {
                Probe::Process { child, .. } => group(*child),
                _ => None,
            };
            if let Some(g) = fg {
                *counts.entry(g).or_insert(0usize) += 1;
            }
            (p, fg)
        })
        .collect();
    let groups: Vec<_> = counts
        .iter()
        .filter_map(|(&g, &n)| (n == 1).then_some(g))
        .collect();
    let mut records = query(&groups);
    targets
        .into_iter()
        .map(|(p, fg)| {
            let result = (|| {
                let Probe::Process { child, session, .. } = &p else {
                    return Ok(None);
                };
                let g = fg.ok_or("source_unavailable")?;
                if counts[&g] != 1 || group(*child) != Some(g) {
                    return Err("history_ambiguous");
                }
                let record = records.remove(&g.0).ok_or("source_unavailable")?;
                if matches!(source, "cc101" | "codex")
                    && session
                        .as_ref()
                        .is_some_and(|s| !matches!(s, Session::Id(id) if *id == record.identity.id))
                {
                    return Err("history_ambiguous");
                }
                Ok(Some(record))
            })();
            (p, result)
        })
        .collect()
}

fn resolve_foreground(
    children: &[u32],
    group: impl Fn(u32) -> Option<u32>,
    query: impl FnOnce(&[u32]) -> Result<HashMap<u32, Running>, &'static str>,
) -> Result<HashMap<u32, Running>, &'static str> {
    use std::collections::HashSet;
    let mut out = HashMap::new();
    let mut seen = HashSet::new();
    let mut shared = HashSet::new();
    let mut pairs = Vec::new();
    for &child in children {
        if let Some(fg) = group(child) {
            if !seen.insert(fg) {
                shared.insert(fg);
            }
            pairs.push((child, fg));
        } else {
            out.insert(child, Running::ForegroundUnavailable);
        }
    }
    // A missing, shared or changed foreground group invalidates only its own panes.
    let pids: Vec<_> = pairs
        .iter()
        .map(|&(_, fg)| fg)
        .filter(|fg| !shared.contains(fg))
        .collect();
    let mut result = if pids.is_empty() {
        HashMap::new()
    } else {
        query(&pids)?
    };
    for (child, fg) in pairs {
        if shared.contains(&fg) || group(child) != Some(fg) {
            out.insert(child, Running::ForegroundUnavailable);
        } else if let Some(r) = result.remove(&fg) {
            out.insert(child, r);
        }
    }
    Ok(out)
}

pub(super) fn resolve_open(
    children: &[u32],
    target: &super::Identity,
) -> Result<HashMap<u32, Running>, &'static str> {
    resolve_foreground(
        children,
        crate::platform::foreground_process_group_id,
        |pids| query_account(pids, Some(target)),
    )
}
fn query_account(
    pids: &[u32],
    target: Option<&super::Identity>,
) -> Result<HashMap<u32, Running>, &'static str> {
    // Failure is not evidence that the requested session is closed.
    Ok(cc101::resolve_running(pids, target)?
        .into_iter()
        .map(|(pid, evidence)| {
            let running = match evidence {
                cc101::Running::Known(id) => Running::Known(id),
                cc101::Running::Excluded(id) => Running::Excluded(id),
                cc101::Running::TrustOnly(id) => Running::TrustOnly(id),
                cc101::Running::Ambiguous(ids) => Running::Ambiguous(ids),
            };
            (pid, running)
        })
        .collect())
}

pub(super) fn resume_argv(
    provider: &str,
    identity: &super::Identity,
) -> Result<Vec<std::ffi::OsString>, &'static str> {
    match provider {
        "pi" => pi::resume_argv(identity),
        "codex" => codex::resume_argv(identity),
        "cc101" => cc101::resume_argv(identity),
        _ => Err("history_unavailable"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_titles_recheck_foreground_and_reject_conflicting_hooks() {
        let probe = |child, session| Probe::Process {
            terminal: format!("t{child}"),
            child,
            session,
        };
        for source in ["cc101", "codex"] {
            let changed = std::cell::Cell::new(false);
            let rows = process_batch(
                source,
                vec![
                    probe(1, None),
                    probe(2, None),
                    probe(3, Some(Session::Id("other".into()))),
                ],
                |pid| Some((pid, u64::from(pid == 2 && changed.replace(true)))),
                |groups| {
                    assert_eq!(groups.len(), 3);
                    groups
                        .iter()
                        .map(|&(pid, _)| {
                            (
                                pid,
                                Record {
                                    identity: super::super::Identity {
                                        account: source.into(),
                                        id: pid.to_string(),
                                        locator: "path".into(),
                                    },
                                    cwd: "project".into(),
                                    title: format!("name-{pid}"),
                                    title_pending: false,
                                    updated_ms: 0,
                                    fingerprint: 0,
                                },
                            )
                        })
                        .collect()
                },
            );
            assert_eq!(
                rows[0].1.as_ref().unwrap().as_ref().unwrap().title,
                "name-1"
            );
            assert!(matches!(rows[1].1, Err("history_ambiguous")));
            if source == "cc101" {
                assert!(matches!(rows[2].1, Err("history_ambiguous")));
            }
        }
    }

    #[test]
    fn history_foreground_failures_do_not_discard_healthy_panes() {
        let mut calls = 0;
        let changed = std::cell::Cell::new(false);
        let result = resolve_foreground(
            &[1, 2, 3, 4, 5, 6],
            |pid| match pid {
                1 => None,
                2 | 3 => Some(20),
                4 if changed.replace(true) => Some(41),
                _ => Some(pid * 10),
            },
            |pids| {
                calls += 1;
                assert_eq!(pids, [40, 50, 60]);
                Ok([
                    (40, Running::Ambiguous(vec![])),
                    (50, Running::Ambiguous(vec![])),
                ]
                .into())
            },
        )
        .unwrap();
        assert_eq!(calls, 1);
        for pid in 1..=4 {
            assert!(matches!(
                result.get(&pid),
                Some(Running::ForegroundUnavailable)
            ));
        }
        assert!(matches!(result.get(&5), Some(Running::Ambiguous(_))));
        assert!(!result.contains_key(&6));
        assert!(resolve_foreground(&[1], Some, |_| Err("daemon_failed")).is_err());
        let missing =
            resolve_foreground(&[1], |_| None, |_| panic!("no usable foreground")).unwrap();
        assert!(matches!(
            missing.get(&1),
            Some(Running::ForegroundUnavailable)
        ));
    }
}
