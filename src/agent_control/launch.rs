use super::{catalog::Catalog, Result};
use crate::api::schema::LaunchOptionsParams;

pub(super) fn args(p: &LaunchOptionsParams, catalog: &Catalog) -> Result<Vec<String>> {
    let source = p.target.source.as_str();
    let mut args = Vec::new();
    let mut candidates = &catalog.0[..];
    if let Some(id) = p
        .model
        .as_ref()
        .filter(|id| id.as_str() != super::catalog::DEFAULT)
    {
        let model = candidates
            .iter()
            .find(|m| &m.id == id)
            .ok_or("option_gone")?;
        candidates = std::slice::from_ref(model);
        args.extend([
            if source == "codex" { "-m" } else { "--model" }.into(),
            model.id.clone(),
        ]);
    }
    if let Some(effort) = p
        .effort
        .as_ref()
        .filter(|v| v.as_str() != super::catalog::DEFAULT)
    {
        if !candidates.iter().any(|m| m.efforts.contains(effort)) {
            return Err("option_gone");
        }
        let (flag, value) = match source {
            "pi" => ("--thinking", effort.clone()),
            "codex" => ("-c", format!("model_reasoning_effort=\"{effort}\"")),
            id if crate::history::is_cc(id) => ("--effort", effort.clone()),
            _ => return Err("unsupported"),
        };
        args.extend([flag.to_owned(), value]);
    }
    if let Some(mode) = p.mode.as_deref().filter(|v| *v != super::catalog::DEFAULT) {
        match (source, mode) {
            ("codex", "workspace-write" | "read-only") => {
                args.extend(["-s", mode, "-a", "on-request"].map(String::from))
            }
            _ => return Err("option_gone"),
        }
    }
    Ok(args)
}
