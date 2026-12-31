use crate::api::schema::{PredictionSettingsParams, ResponseResult};
use serde::{Deserialize, Serialize};
use std::{fs, io::Write, path::Path};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Settings {
    pub enabled: bool,
    pub model: String,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            model: "auto".into(),
        }
    }
}
fn version(id: &str) -> Option<Vec<u32>> {
    let v = id.strip_prefix("gpt-")?.strip_suffix("-luna")?;
    if v.len() > 24 || !v.bytes().all(|b| b == b'.' || b.is_ascii_digit()) {
        return None;
    }
    v.split('.').map(|s| s.parse().ok()).collect()
}
fn models(cache: &[u8]) -> Option<Vec<String>> {
    let value: serde_json::Value = serde_json::from_slice(cache).ok()?;
    let mut names = value["models"]
        .as_array()?
        .iter()
        .filter(|m| {
            m["visibility"] == "list"
                && m["supported_reasoning_levels"]
                    .as_array()
                    .is_some_and(|levels| levels.iter().any(|l| l["effort"] == "low"))
        })
        .filter_map(|m| {
            m["slug"]
                .as_str()
                .filter(|s| version(s).is_some())
                .map(str::to_owned)
        })
        .collect::<Vec<_>>();
    names.sort_by_cached_key(|s| std::cmp::Reverse(version(s)));
    names.dedup();
    names.truncate(16);
    Some(names)
}
fn available() -> Vec<String> {
    super::super::providers::codex::home()
        .ok()
        .map(|p| p.join("models_cache.json"))
        .filter(|p| {
            p.symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.len() <= 16 * 1024 * 1024)
        })
        .and_then(|p| fs::read(p).ok())
        .and_then(|v| models(&v))
        .unwrap_or_default()
}
fn load(path: &Path) -> Option<Settings> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(Settings::default()),
        Ok(m) if m.is_file() && m.len() < 4096 => {
            serde_json::from_slice(&fs::read(path).ok()?).ok()
        }
        _ => None,
    }
}
fn path() -> std::path::PathBuf {
    crate::config::config_dir().join("codex-prediction.json")
}
pub(super) fn selected() -> Option<String> {
    let settings = load(&path())?;
    if !settings.enabled {
        return None;
    }
    available()
        .into_iter()
        .find(|id| settings.model == "auto" || id == &settings.model)
}
pub(super) fn configure(p: PredictionSettingsParams) -> Option<ResponseResult> {
    let path = path();
    let mut s = load(&path)?;
    let available = available();
    if p.enabled.is_some() || p.model.is_some() {
        if let Some(v) = p.enabled {
            s.enabled = v;
        }
        if let Some(v) = p.model {
            if v != "auto" && !available.contains(&v) {
                return None;
            }
            s.model = v;
        }
        let dir = path.parent()?;
        fs::create_dir_all(dir).ok()?;
        let tmp = dir.join(format!(".prediction-{}.tmp", std::process::id()));
        let mut file = crate::platform::create_private_state_file(&tmp).ok()?;
        let data = serde_json::to_vec(&s).ok()?;
        if file
            .write_all(&data)
            .and_then(|_| file.sync_all())
            .and_then(|_| crate::platform::replace_file(&tmp, &path))
            .is_err()
        {
            let _ = fs::remove_file(tmp);
            return None;
        }
    }
    Some(ResponseResult::TranscriptPredictionSettings {
        enabled: s.enabled,
        model: s.model,
        available,
    })
}
#[test]
fn only_visible_low_effort_luna_sorted_numerically() {
    let rows=["gpt-5.9-luna","gpt-5.10-luna","gpt-7-luna","gpt-8","gpt-6-luna"].map(|s|
        serde_json::json!({"slug":s,"visibility":if s=="gpt-7-luna" {"hide"}else{"list"},"supported_reasoning_levels":[{"effort":"low"}]}));
    let data = serde_json::to_vec(&serde_json::json!({"models":rows})).unwrap();
    assert_eq!(
        models(&data).unwrap(),
        ["gpt-6-luna", "gpt-5.10-luna", "gpt-5.9-luna"]
    );
    assert!(models(br#"{"models":[]}"#).unwrap().is_empty());
}
