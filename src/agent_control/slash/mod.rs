//! Commands belong to a verified runtime, not a project or UI selection.
mod builtins;
#[cfg(test)]
mod tests;
use super::Result;
use crate::{
    api::{
        self,
        schema::{ResponseResult, SuccessResponse, TranscriptSubmitParams as Input},
    },
    history::{
        self,
        delivery::{Proof, Target},
    },
};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Arc, LazyLock},
};

pub(crate) fn discover(msg: api::ApiRequestMessage, target: Result<(Input, Target)>) {
    static SLOTS: LazyLock<Arc<tokio::sync::Semaphore>> =
        LazyLock::new(|| Arc::new(tokio::sync::Semaphore::new(2)));
    let reply = msg.respond_to;
    let id = msg.request.id;
    let fail = |code| {
        let _ = reply.send(crate::server::client_commands::error_response(
            id.clone(),
            code,
            "command list unavailable",
        ));
    };
    let (binding, target) = match target {
        Ok(t) => t,
        Err(code) => return fail(code),
    };
    let Ok(permit) = SLOTS.clone().try_acquire_owned() else {
        return fail("conflict");
    };
    let tx = reply.clone();
    let request = id.clone();
    if std::thread::Builder::new()
        .name("slash-read".into())
        .spawn(move || {
            let _permit = permit;
            let response = match list(&binding, target) {
                Ok(items) => serde_json::to_string(&SuccessResponse {
                    id: request,
                    result: ResponseResult::TranscriptSlash { items },
                })
                .unwrap_or_default(),
                Err(code) => crate::server::client_commands::error_response(
                    request,
                    code,
                    "command list unavailable",
                ),
            };
            let _ = tx.send(response);
        })
        .is_err()
    {
        fail("unavailable");
    }
}
fn list(binding: &Input, target: Target) -> Result<Vec<Value>> {
    let source = target.evidence.provider.clone();
    let cwd = target.evidence.cwd.clone();
    let proof = Proof::check(target, binding)?;
    let items = load(&source, &cwd, proof.foreground.0, &binding.session_id)?;
    proof.recheck(binding)?;
    Ok(items)
}
fn load(source: &str, cwd: &Path, pid: u32, session: &str) -> Result<Vec<Value>> {
    let source = if source == "claude" { "cc101" } else { source };
    let rows = match source {
        "pi" => serde_json::from_slice(&super::pi::probe(true)?).map_err(|_| "unavailable")?,
        "cc101" => {
            serde_json::from_slice(&history::cc101_slash(pid)?).map_err(|_| "unavailable")?
        }
        "codex" => history::prediction::codex_skills(cwd).map_err(|_| "unavailable")?,
        _ => return Err("unsupported"),
    };
    build(source, session, &rows)
}
fn label(v: &Value) -> Option<String> {
    let s = v.as_str()?.trim();
    if s.is_empty() || s.contains('/') || s.contains('\\') {
        return None;
    }
    Some(
        s.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(220)
            .collect(),
    )
}
fn atom(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with(['-', ':', '.'])
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || "-_.:".contains(c))
}
fn build(source: &str, session: &str, rows: &Value) -> Result<Vec<Value>> {
    let mut entries = BTreeMap::new();
    for (name, note) in builtins::entries(source) {
        let key = format!("/{name}");
        let mut item = json!({"name":key,"insert":key,"note":note,"kind":"command"});
        let opens = match name {
            "model" => Some("model"),
            "effort" | "thinking" => Some("effort"),
            "permissions" if source == "codex" => Some("mode"),
            "clear" | "new" => Some("new"),
            _ => None,
        };
        if let Some(action) = opens {
            item["opens"] = action.into();
        }
        if name == "compact" {
            item["confirm"] = "将压缩当前会话的上下文，部分细节可能丢失。".into();
        } else {
            item["terminal"] = true.into();
        }
        entries.insert(key, item);
    }
    for row in rows
        .as_array()
        .filter(|a| a.len() <= 1024)
        .ok_or("unavailable")?
    {
        let codex = source == "codex";
        if codex && row["enabled"] != true {
            continue;
        }
        let Some(name) = row["name"].as_str().filter(|s| atom(s)) else {
            continue;
        };
        let kind = if codex {
            "skill"
        } else {
            row["source"].as_str().unwrap_or_default()
        };
        let skill = kind == "skill";
        let (key, insert) = if codex {
            if name.contains(':') {
                continue;
            }
            (format!("/skill:{name}"), format!("${name}"))
        } else {
            (format!("/{name}"), format!("/{name}"))
        };
        if let Some(conflict) = entries.get_mut(&key) {
            conflict["terminal"] = true.into();
            conflict["note"] = "存在同名命令，请在终端核对".into();
            if let Some(obj) = conflict.as_object_mut() {
                obj.remove("confirm");
            }
            continue;
        }
        let note = label(&row["description"]).unwrap_or_else(|| {
            if skill {
                "调用技能"
            } else if kind == "prompt" {
                "使用自定义提示词"
            } else {
                "扩展命令，请在终端核对"
            }
            .into()
        });
        let mut item =
            json!({"name":key,"insert":insert,"note":note,"kind":if skill{"skill"}else{"command"}});
        if let Some(args) = label(&row["args"]) {
            item["args"] = args.into();
        }
        // Do not let a user-installed alias shadow a destructive built-in.
        if matches!(
            name,
            "exit"
                | "quit"
                | "logout"
                | "login"
                | "clear"
                | "new"
                | "reset"
                | "settings"
                | "config"
                | "permissions"
                | "trust"
                | "delete"
                | "update"
        ) || !matches!(kind, "prompt" | "skill")
            || row["restricted"] == true
            || (source == "pi" && skill && !name.starts_with("skill:"))
        {
            item["terminal"] = true.into();
        }
        entries.insert(key, item);
    }
    Ok(entries
        .into_values()
        .map(|mut item| {
            let stable = item.to_string();
            item["id"] = history::reader::digest(&[
                source.as_bytes(),
                session.as_bytes(),
                stable.as_bytes(),
            ])
            .into();
            item
        })
        .collect())
}
pub(crate) fn syntax(id: &str, text: &str) -> bool {
    id.len() == 64
        && id.bytes().all(|c| c.is_ascii_hexdigit())
        && text.len() <= 65536
        && text.starts_with(['/', '$'])
        && !text.chars().any(char::is_control)
}
fn allows(items: &[Value], id: &str, text: &str) -> Result<()> {
    if !syntax(id, text) {
        return Err("unsupported");
    }
    let item = items.iter().find(|i| i["id"] == id).ok_or("option_gone")?;
    let key = item["insert"].as_str().ok_or("unsupported")?;
    if item.get("opens").is_some()
        || item["terminal"] == true
        || !(text == key || text.strip_prefix(key).is_some_and(|s| s.starts_with(' ')))
    {
        return Err("unsupported");
    }
    Ok(())
}
pub(crate) fn verify(source: &str, cwd: &Path, pid: u32, p: &Input, id: &str) -> Result<()> {
    allows(&load(source, cwd, pid, &p.session_id)?, id, &p.text)
}
