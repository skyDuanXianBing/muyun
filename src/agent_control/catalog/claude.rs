//! The examples in --help are not the model list. The official CLI returns
//! both the main rows and the collapsed rows in a single initialize reply.
use super::{atom, levels, Catalog, Model, Result, MISSING};
use serde::Deserialize;
use std::collections::HashSet;

#[derive(Deserialize)]
struct List {
    version: String,
    models: Vec<Row>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    value: String,
    resolved_model: String,
    display_name: String,
    #[serde(default)]
    overflow: bool,
    #[serde(default)]
    supports_effort: bool,
    #[serde(default)]
    supported_effort_levels: Vec<String>,
}
fn versioned(label: &str) -> bool {
    let Some((family, version)) = label.split_once(' ') else {
        return false;
    };
    atom(family)
        && family.bytes().all(|b| b.is_ascii_alphabetic())
        && version.len() <= 20
        && version
            .split('.')
            .all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
}

pub(in crate::agent_control) fn claude(data: &[u8]) -> Result<Catalog> {
    let list: List = serde_json::from_slice(data).map_err(|_| MISSING)?;
    if !atom(&list.version) || !(2..=128).contains(&list.models.len()) {
        return Err(MISSING);
    }
    let mut defaults = list.models.iter().filter(|m| m.value == "default");
    let default = defaults.next().ok_or(MISSING)?.resolved_model.clone();
    if defaults.next().is_some() || !atom(&default) {
        return Err(MISSING);
    }
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    let mut result = Vec::new();
    for row in list.models {
        if row.value == "default" {
            continue;
        }
        if !atom(&row.value)
            || !atom(&row.resolved_model)
            || !versioned(&row.display_name)
            || !ids.insert(row.value.clone())
            || !names.insert(row.display_name.clone())
        {
            return Err(MISSING);
        }
        let advertised = row.supported_effort_levels.len();
        let efforts = levels(row.supported_effort_levels);
        if row.supports_effort == efforts.is_empty() || efforts.len() != advertised {
            return Err(MISSING);
        }
        result.push(Model {
            id: row.value,
            label: Some(row.display_name),
            overflow: row.overflow,
            is_default: row.resolved_model == default,
            resolved: Some(row.resolved_model),
            efforts,
            ..Default::default()
        })
    }
    if result.iter().filter(|m| m.is_default).count() != 1 {
        return Err(MISSING);
    }
    Ok(Catalog(result))
}
