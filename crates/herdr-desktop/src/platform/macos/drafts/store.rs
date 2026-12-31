//! Bounded local text drafts. No attachment bytes, paths, names or command IDs.
use super::*;
use std::{
    fs::{self, File, OpenOptions, Permissions},
    io::{ErrorKind, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

const LIMIT: usize = 64 * 1024;
const COUNT: usize = 100;
const AGE: u64 = 30 * 24 * 3600;
// A JSON escape can expand one byte to six.
const MAX_FILE: u64 = 42 * 1024 * 1024;

pub(super) struct Store {
    path: PathBuf,
    scope: Option<String>,
}
fn unavailable() -> Value {
    error("unavailable")
}

fn address(p: &Value) -> Response {
    let key = match (p.get("sessionId"), p.get("projectId")) {
        (Some(_), None) => "sessionId",
        (None, Some(_)) => "projectId",
        _ => return Err(error("denied")),
    };
    let id = string(p, key, 256)?;
    if id.chars().any(char::is_control) || id.contains('/') {
        return Err(error("denied"));
    }
    Ok(json!({(key):id}))
}
fn content(p: &Value) -> Response {
    let text = p["text"].as_str().ok_or_else(|| error("denied"))?;
    if text.len() > LIMIT {
        return Err(error("too_large"));
    }
    let mut draft = json!({"text":text});
    if let Some(files) = p.get("files") {
        draft["files"] = files
            .as_u64()
            .filter(|n| (1..=8).contains(n))
            .ok_or_else(|| error("denied"))?
            .into();
    }
    if let Some(mark) = p.get("unsure") {
        let at = mark["at"]
            .as_u64()
            .filter(|t| (1..=9_007_199_254_740_991).contains(t))
            .ok_or_else(|| error("denied"))?;
        let images = mark["images"]
            .as_u64()
            .filter(|n| *n <= 8)
            .ok_or_else(|| error("denied"))?;
        let mut clean = json!({"at":at,"images":images});
        if mark.get("after").is_some() {
            let id = string(mark, "after", 256)?;
            if id.chars().any(char::is_control) {
                return Err(error("denied"));
            }
            clean["after"] = id.into();
        }
        draft["unsure"] = clean;
    }
    Ok(draft)
}
impl Store {
    pub(super) fn local() -> Option<Self> {
        let launch = crate::pty::Launch::bundled().ok()?;
        let path = PathBuf::from(std::env::var_os("HOME")?)
            .join("Library/Application Support")
            .join(env!("CFBundleIdentifier"))
            .join("drafts.json");
        Some(Self {
            path,
            scope: launch.session,
        })
    }
    fn read(&self) -> Result<Vec<Value>, Value> {
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&self.path)
        {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(vec![]),
            Err(_) => return Err(unavailable()),
        };
        let meta = file.metadata().map_err(|_| unavailable())?;
        if !meta.is_file() || meta.len() > MAX_FILE || meta.mode() & 0o077 != 0 || meta.nlink() != 1
        {
            return Err(unavailable());
        }
        let mut bytes = Vec::new();
        file.take(MAX_FILE + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| unavailable())?;
        let rows: Vec<Value> = serde_json::from_slice(&bytes).map_err(|_| unavailable())?;
        if rows.len() > COUNT
            || rows.iter().any(|r| {
                !r["saved"].is_u64()
                    || address(&r["address"]).is_err()
                    || content(&r["draft"]).is_err()
            })
        {
            return Err(unavailable());
        }
        Ok(rows)
    }
    fn save(&self, rows: &[Value]) -> Result<(), Value> {
        let dir = self.path.parent().ok_or_else(unavailable)?;
        fs::create_dir_all(dir).map_err(|_| unavailable())?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|_| unavailable())?;
        tmp.as_file()
            .set_permissions(Permissions::from_mode(0o600))
            .map_err(|_| unavailable())?;
        serde_json::to_writer(&mut tmp, rows).map_err(|_| unavailable())?;
        tmp.as_file().sync_all().map_err(|_| unavailable())?;
        tmp.persist(&self.path).map_err(|_| unavailable())?;
        // Do not report a committed rename as a failed edit if directory sync
        // is not supported on the volume.
        let _ = File::open(dir).and_then(|dir| dir.sync_all());
        Ok(())
    }
    pub(super) fn request(&self, method: &str, p: &Value) -> Result<(Value, Option<Value>), Value> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| unavailable())?
            .as_secs();
        self.at(method, p, now)
    }
    fn at(&self, method: &str, p: &Value, now: u64) -> Result<(Value, Option<Value>), Value> {
        let mut rows = self.read()?;
        let before = rows.len();
        rows.retain(|r| now.saturating_sub(r["saved"].as_u64().unwrap_or_default()) < AGE);
        let mut dirty = rows.len() != before;
        let same = |row: &Value, key: &Value| {
            row["scope"].as_str() == self.scope.as_deref() && row["address"] == *key
        };
        let mut result = json!({});
        let mut changed = None;
        match method {
            "draft.get" => {
                let key = address(p)?;
                if let Some(row) = rows.iter().find(|r| same(r, &key)) {
                    result["draft"] = content(&row["draft"])?;
                }
            }
            "draft.set" | "append" | "rollback" => {
                let mut key = address(p)?;
                if p.get("unsure").is_some() && key.get("sessionId").is_none() {
                    return Err(error("denied"));
                }
                let mut draft = content(p)?;
                if method != "draft.set" {
                    let row = rows.iter().find(|r| same(r, &key));
                    let previous =
                        row.map_or("", |r| r["draft"]["text"].as_str().unwrap_or_default());
                    let text = draft["text"].as_str().ok_or_else(unavailable)?;
                    if method == "append" {
                        let suffix = if previous.is_empty() {
                            text.to_owned()
                        } else {
                            format!("\n\n{text}")
                        };
                        if previous.len() + suffix.len() > LIMIT {
                            return Err(error("too_large"));
                        }
                        result = json!({"sessionId":key["sessionId"],"text":suffix,"offset":previous.len()});
                        draft["text"] = format!("{previous}{suffix}").into();
                    } else {
                        // Do not restore an old copy over edits made while the
                        // server decided. Remove only this exact insertion.
                        let pos = p["offset"].as_u64().ok_or_else(unavailable)? as usize;
                        let Some(rest) = previous.get(pos..).and_then(|s| s.strip_prefix(text))
                        else {
                            return Ok((json!({}), None));
                        };
                        draft["text"] = format!("{}{rest}", &previous[..pos]).into();
                    }
                    if let Some(count) = row.and_then(|r| r["draft"].get("files")) {
                        draft["files"] = count.clone();
                    }
                }
                rows.retain(|r| !same(r, &key));
                if draft["text"] != "" {
                    if rows.len() == COUNT {
                        rows.remove(0);
                    }
                    rows.push(json!({"scope":self.scope,"address":key,"saved":now,"draft":draft}));
                }
                dirty = true;
                key["text"] = draft["text"].clone();
                if let Some(mark) = draft.get("unsure") {
                    key["unsure"] = mark.clone();
                }
                changed = Some(key);
            }
            "rename" => {
                let from = address(&json!({"sessionId":p["from"]}))?;
                let to = address(&json!({"sessionId":p["session"]["id"]}))?;
                if let Some(i) = rows.iter().position(|r| same(r, &from)) {
                    if rows.iter().any(|r| same(r, &to)) {
                        rows.remove(i);
                    } else {
                        rows[i]["address"] = to;
                    }
                    dirty = true;
                }
            }
            "prune" => (),
            _ => return Err(error("unsupported")),
        }
        if dirty {
            self.save(&rows)?;
        }
        Ok((result, changed))
    }
}

#[cfg(test)]
mod tests;
