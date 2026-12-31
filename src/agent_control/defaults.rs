//! The catalog is shared by an installation. Defaults are not: select
//! them only after resolving the target workspace, never from the first row.
pub(super) mod codex;
use super::catalog::Catalog;
use serde::Deserialize;
use serde_json::Value;
use std::{
    fs::File,
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

const LIMIT: u64 = 1024 * 1024;
type ReadResult<T> = Result<T, ()>;

fn read(path: &Path) -> ReadResult<Option<Vec<u8>>> {
    let file = match File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(()),
    };
    let meta = file.metadata().map_err(|_| ())?;
    if !meta.is_file() || meta.len() > LIMIT {
        return Err(());
    }
    let mut buf = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut buf).map_err(|_| ())?;
    if buf.len() as u64 > LIMIT {
        return Err(());
    }
    Ok(Some(buf))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Pi {
    default_provider: Option<String>,
    default_model: Option<String>,
    default_thinking_level: Option<String>,
}
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Claude {
    model: Option<String>,
    effort_level: Option<String>,
}

fn project(list: &mut Catalog, source: &str, root: &Path) -> ReadResult<()> {
    let (model, effort) = match source {
        "codex" => {
            let defaults = codex::resolve(root)?;
            (defaults.model, defaults.model_reasoning_effort)
        }
        "pi" => {
            let Some(data) = read(&root.join(".pi/settings.json"))? else {
                return Ok(());
            };
            let p: Pi = serde_json::from_slice(&data).map_err(|_| ())?;
            let model = match (p.default_provider, p.default_model) {
                (None, None) => None,
                (provider, id) => {
                    let prev = list
                        .0
                        .iter()
                        .find(|m| m.is_default)
                        .and_then(|m| m.id.split_once('/'));
                    let provider = provider.as_deref().or(prev.map(|p| p.0)).ok_or(())?;
                    let id = id.as_deref().or(prev.map(|p| p.1)).ok_or(())?;
                    Some(format!("{provider}/{id}"))
                }
            };
            (model, p.default_thinking_level)
        }
        id if crate::history::is_cc(id) => {
            // The wrapper mounts only the chosen project. Never expose
            // project files to the networkless account catalog helper.
            let mut p = Claude::default();
            for name in [".claude/settings.json", ".claude/settings.local.json"] {
                if let Some(data) = read(&root.join(name))? {
                    let local: Claude = serde_json::from_slice(&data).map_err(|_| ())?;
                    p.model = local.model.or(p.model);
                    p.effort_level = local.effort_level.or(p.effort_level);
                }
            }
            (p.model, p.effort_level)
        }
        _ => return Err(()),
    };
    if let Some(id) = model {
        if !list.0.iter().any(|m| m.id == id) {
            return Err(());
        }
        for m in &mut list.0 {
            m.is_default = m.id == id
        }
    }
    if let Some(level) = effort {
        for m in &mut list.0 {
            if source == "codex" || m.is_default {
                m.default_effort = m.efforts.contains(&level).then(|| level.clone());
            }
        }
    }
    Ok(())
}

pub(super) fn panel(base: &Catalog, source: &str, root: &Path) -> Value {
    let mut list = base.clone();
    if project(&mut list, source, root).is_err() {
        for m in &mut list.0 {
            m.is_default = false;
            m.default_effort = None
        }
    }
    list.launch_controls(source)
}

#[cfg(test)]
mod tests;
