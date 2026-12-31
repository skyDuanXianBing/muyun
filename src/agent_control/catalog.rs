use super::Result;
use serde::Deserialize;
use serde_json::{json, Value};

const MISSING: &str = "unavailable";
pub(super) const DEFAULT: &str = "@default";
const ORDER: [&str; 9] = [
    "off",
    "minimal",
    "low",
    "medium",
    "high",
    "xhigh",
    "max",
    "ultra",
    "persistent",
];

#[derive(Clone, Default)]
pub(super) struct Model {
    pub id: String,
    pub label: Option<String>,
    pub resolved: Option<String>,
    pub overflow: bool,
    pub is_default: bool,
    pub default_effort: Option<String>,
    pub efforts: Vec<String>,
    pub vision: bool,
    pub context_window: Option<u64>,
}
#[derive(Clone)]
pub(super) struct Catalog(pub Vec<Model>);

fn atom(s: &str) -> bool {
    (1..=160).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}
fn levels(levels: Vec<String>) -> Vec<String> {
    ORDER
        .into_iter()
        .filter(|s| levels.iter().any(|v| v == s))
        .map(String::from)
        .collect()
}
impl Catalog {
    pub fn controls(&self, source: &str) -> Value {
        let options = self
            .0
            .iter()
            .map(|m| {
                let mut item = json!({"id":m.id,"label":m.label.as_ref().unwrap_or(&m.id),"efforts":m.efforts});
                if m.overflow{item["group"]=json!("More models")}
                if let Some(e)=m.default_effort.as_ref().filter(|e|m.efforts.contains(e)){
                    item["defaultEffort"]=json!(e)
                }
                if source == "pi" {
                    item["imageInput"] = json!(m.vision);
                    if let Some((group, label)) = m.id.split_once('/') {
                        item["group"] = json!(group);
                        if m.label.is_none(){item["label"] = json!(label)}
                    }
                }
                item
            })
            .collect::<Vec<_>>();
        let mut controls = json!({"can":{}});
        if !options.is_empty() {
            controls["model"] = json!({"options":options,"settable":true});
        } else {
            for k in ["model", "effort"] {
                controls[k] = json!({"state":"error","options":[],"settable":false})
            }
        }
        let efforts = levels(
            self.0
                .iter()
                .flat_map(|m| m.efforts.iter().cloned())
                .collect(),
        );
        if !efforts.is_empty() {
            controls["effort"] = json!({"options":efforts.iter().map(|s|json!({"id":s,"label":s})).collect::<Vec<_>>(),"settable":true});
        }
        if source == "codex" {
            controls["mode"] = json!({"settable":true,"options":[
                {"id":"read-only","label":"只读"},
                {"id":"workspace-write","label":"允许修改工作区（按需审批）"}
            ]});
        }
        controls
    }

    pub fn launch_controls(&self, source: &str) -> Value {
        let mut controls = self.controls(source);
        // No overrides is a real selection distinct from a particular model.
        // Do not treat the first item or the catalog's recommended setting as
        // the user's configured default (profiles and wrappers may differ).
        if let Some(model) = self.0.iter().find(|m| m.is_default) {
            controls["model"]["default"] = json!(model.id);
            controls["model"]["current"] = json!(model.id);
            if let Some(e) = model
                .default_effort
                .as_ref()
                .filter(|e| model.efforts.contains(e))
            {
                controls["effort"]["default"] = json!(e);
                controls["effort"]["current"] = json!(e);
            }
        }
        if let Some(picker) = controls.get_mut("mode") {
            if let Some(list) = picker["options"].as_array_mut() {
                list.insert(0, json!({"id":DEFAULT,"label":"沿用当前默认"}));
                picker["current"] = json!(DEFAULT);
            }
        }
        controls
    }
}

#[derive(Deserialize)]
struct PiModel {
    provider: String,
    model: String,
    #[serde(default)]
    current: bool,
    #[serde(default)]
    thinking: Option<String>,
    efforts: Vec<String>,
    #[serde(default)]
    vision: bool,
    #[serde(default, rename = "contextWindow")]
    context_window: Option<u64>,
}

pub(super) fn pi(data: &[u8]) -> Result<Catalog> {
    let rows: Vec<PiModel> = serde_json::from_slice(data).map_err(|_| MISSING)?;
    Ok(Catalog(
        rows.into_iter()
            .filter(|m| atom(&m.provider) && m.model.len() <= 256 && m.model.split('/').all(atom))
            .map(|m| Model {
                id: format!("{}/{}", m.provider, m.model),
                efforts: levels(m.efforts),
                vision: m.vision,
                is_default: m.current,
                default_effort: m.thinking,

                context_window: m
                    .context_window
                    .filter(|n| (1..=9_007_199_254_740_991).contains(n)),
                ..Default::default()
            })
            .collect(),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CodexList {
    data: Vec<CodexModel>,
    next_cursor: Option<serde::de::IgnoredAny>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CodexModel {
    model: String,
    display_name: String,
    hidden: bool,
    default_reasoning_effort: Option<String>,
    supported_reasoning_efforts: Vec<Reason>,
}
#[derive(Deserialize)]
struct Reason {
    #[serde(rename = "reasoningEffort")]
    effort: String,
}

pub(super) fn codex(list: CodexList) -> Result<Catalog> {
    if list.next_cursor.is_some() || list.data.len() > 512 {
        return Err(MISSING);
    }
    let mut ids = std::collections::HashSet::new();
    let mut rows = Vec::new();
    for m in list.data.into_iter().filter(|m| !m.hidden) {
        if !atom(&m.model) || !ids.insert(m.model.clone()) {
            return Err(MISSING);
        }
        let label = (!m.display_name.is_empty()
            && m.display_name.len() <= 128
            && m.display_name
                .chars()
                .all(|x| x.is_ascii_alphanumeric() || " .-_".contains(x)))
        .then_some(m.display_name);
        rows.push(Model {
            id: m.model,
            label,
            default_effort: m.default_reasoning_effort,
            efforts: levels(
                m.supported_reasoning_efforts
                    .into_iter()
                    .map(|v| v.effort)
                    .collect(),
            ),
            ..Default::default()
        });
    }
    Ok(Catalog(rows))
}

mod claude;
pub(super) use claude::claude;

pub(super) fn load(source: &str) -> Result<Catalog> {
    match source {
        "pi" => pi(&super::pi::query()?),
        "codex" => codex(super::codex_rpc::models().map_err(|_| MISSING)?),
        id if crate::history::is_cc(id) => {
            claude(&crate::history::cc101_models(id).map_err(|_| MISSING)?)
        }
        _ => Err("unsupported"),
    }
}
