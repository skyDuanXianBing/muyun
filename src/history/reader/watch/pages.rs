//! Backward cursor independent of the live append cursor. Decode in forward
//! order, splitting on turn boundaries so tool calls, results and response
//! mirrors stay together. Only the current cold page and live tail are kept.
use super::*;
use std::collections::{HashSet, VecDeque};

pub(super) type Row = (usize, Value);
#[derive(Default)]
pub(in crate::history::reader) struct Pages {
    pub more: bool,
    pub deferred: bool,
    pub(super) book: super::original::Book,
    pending: Vec<Row>,
    pub cold: VecDeque<Value>,
    pub anchor: Option<String>,
    pub(super) local: Option<super::local::Cursor>,
    seen: HashSet<String>,
}
fn user(source: &str, row: &Value) -> bool {
    match source {
        "cc101" => {
            row["type"] == "user"
                && row["isMeta"] != true
                && row["message"]["content"].as_array().is_none_or(|parts| {
                    parts
                        .iter()
                        .any(|b| b["type"] == "text" || b["type"] == "image")
                })
        }
        "pi" => row["type"] == "message" && row["message"]["role"] == "user",
        _ => {
            let p = &row["payload"];
            let item = if p["type"] == "item_completed" {
                &p["item"]
            } else {
                p
            };
            (item["role"] == "user"
                || matches!(item["type"].as_str(), Some("user_message" | "UserMessage")))
                && !crate::history::providers::codex::context::injected(row, item)
        }
    }
}
impl Pages {
    pub fn has_more(&self) -> bool {
        self.more || !self.pending.is_empty() || !self.cold.is_empty()
    }
    pub(super) fn read(
        &mut self,
        origin: &mut Origin,
        source: &str,
        record: &Record,
        limit: usize,
    ) -> Result<Timeline> {
        let mut turns = 0;
        let mut rows = Vec::new();
        let mut bytes = 0usize;
        let mut last_user = false;
        let mut unresolved = HashSet::new();
        let mut newest = None;
        self.deferred = false;
        loop {
            if self.pending.is_empty() {
                if !self.more {
                    break;
                }
                match origin {
                    Origin::Window { stream } => {
                        let (more, body) =
                            stream.request(if stream.started() { b"B\n" } else { b"T\n" })?;
                        self.more = more;
                        self.pending = cc101::projected(&body).collect::<Result<_>>()?;
                    }
                    Origin::Local { .. } => {
                        let cursor = self.local.as_mut().ok_or(STALE)?;
                        self.pending = cursor.previous(record)?;
                        self.more = cursor.more();
                    }
                }
            }
            let Some((pos, row)) = self.pending.pop() else {
                continue;
            };
            let is_user = user(source, &row);
            // The container projects large tools and images down to a few
            // bytes. Stop at a complete turn based on the raw span too.
            if source == "cc101"
                && newest.get_or_insert(pos).saturating_sub(pos) >= 4 * 1024 * 1024
                && last_user
            {
                self.pending.push((pos, row));
                self.deferred = true;
                break;
            }
            // Codex can have an adjacent response/event pair for one user
            // turn. Keep its older lane on the same side of the split.
            if last_user
                && (turns >= limit.min(32) || bytes >= 1024 * 1024 || rows.len() >= 512)
                && !(source == "codex" && is_user && rows.len() < 1024)
            {
                self.pending.push((pos, row));
                break;
            }
            // A single Codex turn can span hundreds of MiB. Prefer the
            // completed model-step boundary over the old hard cut through
            // tool output. Reading backwards, include each result's call
            // before allowing a split. Keep this step's token counts.
            if source == "codex" {
                let p = &row["payload"];
                let item = if p["type"] == "item_completed" {
                    &p["item"]
                } else {
                    p
                };
                if let Some(id) = item["call_id"].as_str() {
                    match item["type"].as_str() {
                        Some("function_call_output" | "custom_tool_call_output") => {
                            unresolved.insert(id.to_owned());
                        }
                        Some("function_call" | "custom_tool_call" | "local_shell_call") => {
                            unresolved.remove(id);
                        }
                        _ => (),
                    }
                }
                if turns == 0
                    && (bytes >= 1024 * 1024 || rows.len() >= 512)
                    && row["type"] == "event_msg"
                    && p["type"] == "token_count"
                    && unresolved.is_empty()
                {
                    self.pending.push((pos, row));
                    self.deferred = true;
                    break;
                }
            }
            if source == "cc101" {
                if row["type"] != "ai-title" && row["sessionId"] != record.identity.id {
                    return Err(STALE);
                }
                if let Some(uuid) = row["uuid"].as_str() {
                    if !self.seen.insert(uuid.to_owned()) {
                        continue;
                    }
                }
            }
            if is_user {
                turns += 1;
            }
            last_user = is_user;
            bytes += serde_json::to_vec(&row).map_err(|_| DOWN)?.len();
            rows.push((pos, row));
            if bytes >= 6 * 1024 * 1024 || rows.len() >= 4096 {
                self.deferred = true;
                break;
            }
        }
        let mut out = Timeline::default();
        if let Some(cursor) = self.local.as_mut() {
            if std::mem::take(&mut cursor.missing_prefix) {
                out.begin("unavailable-prefix", false, None);
                out.block(
                    json!({"type":"notice","text":"部分早期记录缺失或无法核实，仅显示当前记录。"}),
                );
                out.split();
            }
        }
        let entries = rows.into_iter().rev();
        match source {
            "cc101" => cc101::apply(&mut out, entries.map(Ok), record, true)?,
            "codex" => codex::apply(&mut out, entries.map(Ok), 0)?,
            "pi" => {
                for (pos, row) in entries {
                    let id = row["id"].as_str().ok_or(STALE)?.to_owned();
                    pi::apply(&mut out, id, &row, pos);
                }
            }
            _ => return Err("unsupported"),
        }
        Ok(out)
    }
}
impl Watch {
    pub(in crate::history::reader) fn earlier(&mut self, count: usize) -> Result<()> {
        while self.pages.cold.len() < count && (self.pages.more || !self.pages.pending.is_empty()) {
            let mut older = self.pages.read(
                &mut self.origin,
                self.source,
                &self.record,
                count - self.pages.cold.len(),
            )?;
            older.flush_failure();
            self.pages.book.absorb(older.book);
            for row in older.rows.into_iter().rev() {
                self.pages.cold.push_front(row);
            }
            if !self.pages.cold.is_empty() {
                break;
            }
        }
        Ok(())
    }
}
