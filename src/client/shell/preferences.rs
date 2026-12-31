use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT_TEMP_FILE: AtomicU64 = AtomicU64::new(1);

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub(super) struct ClientRemoteCollapsedGroups {
    pub(super) profile_id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) collapsed_groups: Vec<String>,
}

/// Bumped when new sidebar geometry defaults must reach people who once dragged
/// the old layout. Saved sizes from an older layout are ignored; everything else
/// in the file still applies, and the next save records the current version.
const SIDEBAR_LAYOUT_VERSION: u32 = 1;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(super) struct ClientChromePreferences {
    #[serde(default)]
    pub(super) sidebar_layout_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) sidebar_width: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) sidebar_section_split: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) sidebar_collapsed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) agent_panel_sort: Option<crate::config::AgentPanelSortConfig>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) collapsed_groups: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) remote_collapsed_groups: Vec<ClientRemoteCollapsedGroups>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) collapsed_color_groups: Vec<String>,
    /// Workspace id -> color tag name for the local endpoint (CF-005).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub(super) workspace_colors: std::collections::BTreeMap<String, String>,
    /// Color tag name -> custom display name (CF-005).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub(super) workspace_color_names: std::collections::BTreeMap<String, String>,
    /// Explicit groups survive without members. Legacy tags follow in palette order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) color_group_order: Vec<String>,
    #[serde(flatten)]
    pub(super) extra: std::collections::BTreeMap<String, serde_json::Value>,
}

pub(super) fn path_for_local_endpoint(socket_path: &Path) -> PathBuf {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in socket_path.to_string_lossy().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    crate::config::state_dir()
        .join("client-shell")
        .join(format!("local-{hash:016x}.json"))
}

/// SSH preferences belong to the target/session, not its per-process bridge socket.
pub(super) fn path_for_remote_endpoint(target: &str, session: &str) -> PathBuf {
    use sha2::{Digest as _, Sha256};

    let mut hash = Sha256::new();
    for part in [target, session] {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part.as_bytes());
    }
    crate::config::state_dir()
        .join("client-shell")
        .join(format!("remote-{:x}.json", hash.finalize()))
}

pub(super) fn load(path: &Path) -> Option<ClientChromePreferences> {
    read(path).ok()
}

fn read(path: &Path) -> Result<ClientChromePreferences, String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Default::default()),
        Err(e) => return Err(format!("failed to read client shell state: {e}")),
    };
    let mut preferences: ClientChromePreferences = serde_json::from_slice(&bytes)
        .map_err(|e| format!("failed to decode client shell state: {e}"))?;
    if preferences.sidebar_layout_version < SIDEBAR_LAYOUT_VERSION {
        preferences.sidebar_width = None;
        preferences.sidebar_section_split = None;
    }
    Ok(preferences)
}

// Never lock the JSON inode: rename replaces it. Writers always re-read under
// a stable sibling lock. Readers only see complete versions via atomic rename.
pub(super) fn update(
    path: &Path,
    change: impl FnOnce(&mut ClientChromePreferences) -> Result<(), String>,
) -> Result<ClientChromePreferences, String> {
    let parent = path
        .parent()
        .ok_or_else(|| format!("invalid client shell state path: {}", path.display()))?;
    std::fs::create_dir_all(parent)
        .map_err(|error| format!("failed to create client shell state directory: {error}"))?;
    let lock = std::fs::File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path.with_extension("json.lock"))
        .map_err(|e| e.to_string())?;
    let start = std::time::Instant::now();
    loop {
        match lock.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock)
                if start.elapsed() < std::time::Duration::from_millis(200) =>
            {
                std::thread::sleep(std::time::Duration::from_millis(2))
            }
            Err(e) => return Err(format!("client shell state lock: {e}")),
        }
    }
    let mut preferences = read(path)?;
    change(&mut preferences)?;
    preferences.sidebar_layout_version = preferences
        .sidebar_layout_version
        .max(SIDEBAR_LAYOUT_VERSION);
    let content = serde_json::to_vec_pretty(&preferences)
        .map_err(|error| format!("failed to encode client shell state: {error}"))?;
    let sequence = NEXT_TEMP_FILE.fetch_add(1, Ordering::Relaxed);
    let mut temp_name = path
        .file_name()
        .ok_or_else(|| format!("invalid client shell state path: {}", path.display()))?
        .to_os_string();
    temp_name.push(format!(".tmp-{}-{sequence}", std::process::id()));
    let temp_path = parent.join(temp_name);
    use std::io::Write;
    let mut file = std::fs::File::create_new(&temp_path).map_err(|e| e.to_string())?;
    file.write_all(&content)
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&temp_path);
        })
        .map_err(|error| format!("failed to write client shell state: {error}"))?;
    std::fs::rename(&temp_path, path).map_err(|error| {
        let _ = std::fs::remove_file(&temp_path);
        format!("failed to replace client shell state: {error}")
    })?;
    Ok(preferences)
}

#[cfg(test)]
pub(super) fn store(path: &Path, preferences: ClientChromePreferences) -> Result<(), String> {
    update(path, |disk| {
        *disk = preferences;
        Ok(())
    })
    .map(drop)
}

pub(super) fn merge(
    path: &Path,
    before: &ClientChromePreferences,
    local: &ClientChromePreferences,
) -> Result<ClientChromePreferences, String> {
    update(path, |disk| {
        macro_rules! field {
            ($key:ident) => {
                if before.$key != local.$key {
                    disk.$key.clone_from(&local.$key);
                }
            };
        }
        field!(sidebar_width);
        field!(sidebar_section_split);
        field!(sidebar_collapsed);
        field!(agent_panel_sort);
        field!(remote_collapsed_groups);
        merge_set(
            &before.collapsed_groups,
            &local.collapsed_groups,
            &mut disk.collapsed_groups,
        );
        merge_set(
            &before.collapsed_color_groups,
            &local.collapsed_color_groups,
            &mut disk.collapsed_color_groups,
        );
        merge_map(
            &before.workspace_colors,
            &local.workspace_colors,
            &mut disk.workspace_colors,
        )?;
        merge_map(
            &before.workspace_color_names,
            &local.workspace_color_names,
            &mut disk.workspace_color_names,
        )
    })
}

fn merge_set(before: &[String], local: &[String], disk: &mut Vec<String>) {
    if before == local {
        return;
    }
    disk.retain(|key| !before.contains(key) || local.contains(key));
    for key in local {
        if !before.contains(key) && !disk.contains(key) {
            disk.push(key.clone());
        }
    }
    disk.sort();
}

type Mapping = std::collections::BTreeMap<String, String>;
fn merge_map(before: &Mapping, local: &Mapping, disk: &mut Mapping) -> Result<(), String> {
    for key in before
        .keys()
        .chain(local.keys().filter(|key| !before.contains_key(*key)))
    {
        if before.get(key) == local.get(key) || disk.get(key) == local.get(key) {
            continue;
        }
        if before.get(key) != disk.get(key) {
            return Err("Color changed in another window. Try again.".into());
        }
        if let Some(value) = local.get(key) {
            disk.insert(key.clone(), value.clone());
        } else {
            disk.remove(key);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_paths_are_stable_and_distinct() {
        let first = path_for_local_endpoint(Path::new("/run/herdr/one.sock"));
        let again = path_for_local_endpoint(Path::new("/run/herdr/one.sock"));
        let second = path_for_local_endpoint(Path::new("/run/herdr/two.sock"));
        assert_eq!(first, again);
        assert_ne!(first, second);
    }

    #[test]
    fn remote_preferences_distinguish_targets_sessions_and_component_boundaries() {
        let original = path_for_remote_endpoint("dev@build", "agents");
        assert_eq!(original, path_for_remote_endpoint("dev@build", "agents"));
        assert_ne!(original, path_for_remote_endpoint("other@build", "agents"));
        assert_ne!(original, path_for_remote_endpoint("dev@build", "other"));
        assert_ne!(
            path_for_remote_endpoint("ab", "c"),
            path_for_remote_endpoint("a", "bc")
        );
        assert_ne!(
            original,
            path_for_local_endpoint(Path::new("dev@build/agents"))
        );
    }

    #[test]
    fn legacy_preferences_default_remote_collapses() {
        let preferences: ClientChromePreferences =
            serde_json::from_str(r#"{"collapsed_groups":["/repo"]}"#)
                .expect("legacy client chrome preferences");

        assert_eq!(preferences.collapsed_groups, ["/repo"]);
        assert!(preferences.remote_collapsed_groups.is_empty());
    }

    #[test]
    fn concurrent_stores_leave_complete_preferences() {
        let path = std::env::temp_dir().join(format!(
            "herdr-shell-concurrent-preferences-{}.json",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let writers = (20..28)
            .map(|width| {
                let path = path.clone();
                std::thread::spawn(move || {
                    store(
                        &path,
                        ClientChromePreferences {
                            sidebar_width: Some(width),
                            ..ClientChromePreferences::default()
                        },
                    )
                })
            })
            .collect::<Vec<_>>();
        for writer in writers {
            writer.join().expect("preference writer").expect("store");
        }
        assert!(load(&path)
            .and_then(|saved| saved.sidebar_width)
            .is_some_and(|width| (20..28).contains(&width)));
        std::fs::remove_file(path).expect("remove preferences");
    }

    #[test]
    fn repeated_store_replaces_existing_preferences() {
        let path = std::env::temp_dir().join(format!(
            "herdr-shell-preferences-{}.json",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        store(
            &path,
            ClientChromePreferences {
                sidebar_width: Some(24),
                ..ClientChromePreferences::default()
            },
        )
        .expect("first preference store");
        store(
            &path,
            ClientChromePreferences {
                sidebar_width: Some(32),
                ..ClientChromePreferences::default()
            },
        )
        .expect("replacement preference store");
        assert_eq!(load(&path).and_then(|saved| saved.sidebar_width), Some(32));
        std::fs::remove_file(path).expect("remove preferences");
    }
}
