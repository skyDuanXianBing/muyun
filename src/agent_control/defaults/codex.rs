//! config/read knows whether a project layer is trusted. Never apply a
//! project file directly. No thread, authentication query or model request.
use super::{read, ReadResult};
use serde::Deserialize;
#[cfg(test)]
use std::fs;
use std::{
    collections::hash_map::RandomState,
    hash::BuildHasher,
    os::unix::fs::MetadataExt,
    path::Path,
    sync::{LazyLock, Mutex},
};

#[derive(Default, Deserialize, Clone)]
pub(in crate::agent_control) struct Defaults {
    pub model: Option<String>,
    pub model_reasoning_effort: Option<String>,
}
#[derive(Deserialize)]
struct Settings {
    #[serde(flatten)]
    values: Defaults,
    // Legacy profile = ... rejects startup on current standalone Codex.
    // Never treat the top-level values in that file as effective defaults.
    profile: Option<serde::de::IgnoredAny>,
}

fn layer(path: &Path) -> ReadResult<Defaults> {
    let Some(data) = read(path)? else {
        return Ok(Defaults::default());
    };
    let selected: Settings =
        toml::from_str(std::str::from_utf8(&data).map_err(|_| ())?).map_err(|_| ())?;
    if selected.profile.is_some() {
        return Err(());
    }
    Ok(selected.values)
}
fn inputs(root: &Path, home: &Path) -> ReadResult<(Defaults, Option<u64>)> {
    static KEY: LazyLock<RandomState> = LazyLock::new(RandomState::new);
    let user = home.join(".codex/config.toml");
    let global = layer(&user)?;
    let mut paths = vec![user.clone()];
    for dir in root.ancestors() {
        let project = dir.join(".codex/config.toml");
        if project != user {
            let p = layer(&project)?;
            if p.model.is_some() || p.model_reasoning_effort.is_some() {
                paths.push(project)
            }
        }
        if dir.join(".git").exists() || dir == home {
            break;
        }
    }
    if paths.len() == 1 {
        return Ok((global, None));
    }
    let stamp = paths
        .iter()
        .map(|path| {
            path.metadata().ok().map(|m| {
                (
                    m.dev(),
                    m.ino(),
                    m.mtime(),
                    m.mtime_nsec(),
                    m.ctime(),
                    m.ctime_nsec(),
                )
            })
        })
        .collect::<Vec<_>>();
    Ok((global, Some(KEY.hash_one((root, paths, stamp)))))
}

pub(super) fn resolve(root: &Path) -> ReadResult<Defaults> {
    static LAST: Mutex<Option<(u64, Defaults)>> = Mutex::new(None);
    let home = std::env::home_dir().ok_or(())?;
    let root = root.canonicalize().map_err(|_| ())?;
    let (global, scope) = inputs(&root, &home)?;
    let Some(key) = scope else { return Ok(global) };
    // Only a workspace with an actual override reaches the serialized
    // helper. The common path never waits for this mutex.
    let mut last = LAST.lock().map_err(|_| ())?;
    if let Some((_, v)) = last.as_ref().filter(|(k, _)| *k == key) {
        return Ok(v.clone());
    }
    let selected = crate::agent_control::codex_rpc::config(&root)?;
    if inputs(&root, &home)?.1 != Some(key) {
        return Err(());
    }
    *last = Some((key, selected.clone()));
    Ok(selected)
}

#[test]
fn project_settings_control_when_a_cli_is_needed_and_invalidate_its_result() {
    let home = std::env::temp_dir().join(format!(
        "herdr-config-{}",
        crate::platform::new_start_token().unwrap()
    ));
    fs::create_dir(&home).unwrap();

    let repo = home.join("repo");
    fs::create_dir_all(repo.join(".git")).unwrap();
    fs::create_dir(repo.join(".codex")).unwrap();
    fs::create_dir(home.join(".codex")).unwrap();
    let user = home.join(".codex/config.toml");
    fs::write(
        &user,
        "model='base'\nmodel_reasoning_effort='high'\n[profiles.test]\nmodel='unused'",
    )
    .unwrap();
    let cfg = repo.join(".codex/config.toml");
    fs::write(&cfg, "other='ignored'").unwrap();
    let (v, none) = inputs(&repo, &home).unwrap();
    assert_eq!(v.model.as_deref(), Some("base"));
    assert_eq!(v.model_reasoning_effort.as_deref(), Some("high"));
    assert!(none.is_none());
    fs::write(&cfg, "model='project'").unwrap();
    let first = inputs(&repo, &home).unwrap().1.unwrap();
    fs::rename(&cfg, repo.join("old")).unwrap();
    fs::write(&cfg, "model_reasoning_effort='medium'").unwrap();
    assert_ne!(inputs(&repo, &home).unwrap().1.unwrap(), first);
    fs::write(&cfg, "not toml").unwrap();
    assert!(inputs(&repo, &home).is_err());
    fs::remove_file(&cfg).unwrap();
    fs::write(&user, "profile='old'\nmodel='base'").unwrap();
    assert!(inputs(&repo, &home).is_err());
    fs::remove_dir_all(home).unwrap();
}
