use super::{digest, Result, LARGE};
use serde_json::{json, Value};
use std::collections::HashMap;

const TOOL_LIMIT: usize = 20 * 1024;
fn clip(s: &str) -> &str {
    &s[..s.floor_char_boundary(TOOL_LIMIT.min(s.len()))]
}
pub(super) fn text(value: &Value) -> String {
    if let Some(s) = value.as_str() {
        return s.into();
    }
    if let Some(parts) = value.as_array() {
        return parts
            .iter()
            .filter_map(|v| v["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
    }
    if value.is_null() {
        String::new()
    } else {
        value.to_string()
    }
}

#[derive(Default)]
pub(super) struct Timeline {
    pub rows: Vec<Value>,
    pub(super) book: super::watch::original::Book,
    pub(super) pending_failure: Option<super::failure::Failure>,
    pub pi: super::pi::State,
    pub codex: super::codex::State,
    pub uuids: std::collections::HashSet<String>,
    pub revised: std::collections::BTreeSet<usize>,
    pub usage: super::usage::Usage,
    pub cc101_model: Option<String>,
    pub tasks: super::tasks::Tasks,
    pub suggestion: Option<Value>,
    pub answer: Option<String>,
    pub completed_ms: Option<i64>,
    pub title: Option<String>,
    calls: HashMap<String, (usize, usize, usize, usize)>,
    boundary: bool,
    tool_count: usize,
    omitted: bool,
    staged: HashMap<String, (usize, usize)>,
    reads: HashMap<String, String>,
}
impl Timeline {
    pub fn split(&mut self) {
        self.boundary = true;
    }
    pub fn begin(&mut self, id: &str, user: bool, ts: Option<i64>) {
        if user {
            self.staged.clear();
            self.reads.clear();
            self.flush_failure();
            self.suggestion = None;
        }
        if !user && !self.boundary && self.rows.last().is_some_and(|r| r["role"] == "assistant") {
            self.revised.insert(self.rows.len() - 1);
            return;
        }
        self.boundary = false;
        if !user {
            self.tool_count = 0;
            self.omitted = false;
        }
        let mut message = json!({"id":digest(&[id.as_bytes()]),"role":if user{"user"}else{"assistant"},"state":"done","blocks":[]});
        if let Some(t) = ts {
            message["ts"] = json!(t)
        }
        self.rows.push(message)
    }
    /// The agent recorded that the user stopped this turn. Nobody typed it.
    pub fn interrupted(&mut self, id: &str, ts: Option<i64>) {
        self.begin(id, true, ts);
        self.rows.last_mut().expect("begun row")["role"] = json!("system");
        self.block(json!({"type":"interrupted"}));
    }
    fn blocks(&mut self) -> &mut Vec<Value> {
        self.rows.last_mut().expect("begun row")["blocks"]
            .as_array_mut()
            .expect("block list")
    }
    pub fn block(&mut self, mut block: Value) {
        let row = self.rows.last().expect("begun row");
        let id = row["id"].as_str().expect("message id");
        block["id"] = json!(format!(
            "{id}:{}",
            row["blocks"].as_array().map_or(0, Vec::len)
        ));
        self.blocks().push(block)
    }
    pub fn prose(&mut self, s: &str, user: bool) {
        if !s.is_empty() {
            self.block(if user {
                json!({"type":"plain","text":s})
            } else {
                json!({"type":"text","md":s})
            });
        }
    }
    pub fn image_part(&mut self, part: &Value, index: usize) {
        let size = part["originalBytes"].as_u64().or_else(|| {
            part.as_object()
                .and_then(super::watch::original::encoded)
                .map(|s| super::watch::original::size(s) as u64)
        });
        let mut block = json!({"type":"image","name":"图片"});
        if let Some(n) = size.filter(|n| *n > 0) {
            block["originalBytes"] = n.into();
            if let Some(row) = self.rows.last() {
                let id = format!(
                    "{}:{}",
                    row["id"].as_str().unwrap_or_default(),
                    row["blocks"].as_array().map_or(0, Vec::len)
                );
                if let Some(key) = self.book.issue(&row["id"], &id, index, true, n) {
                    block["imageRef"] = key.into()
                }
            }
        }
        self.block(block)
    }
    // Match a generated placeholder to an embedded copy from the same turn.
    // A path string itself is never a read authority.
    pub fn staged_image(&mut self, path: &str) {
        let row = self.rows.len() - 1;
        let index = self.blocks().len();
        if self.staged.len() < 8 {
            self.staged.insert(digest(&[path.as_bytes()]), (row, index));
        }
        self.block(json!({"type":"image","name":"图片"}))
    }
    pub fn resolve_staged(&mut self, path: &str, metadata: &Value, nested: bool) {
        let Some((ri, bi)) = self.staged.remove(&digest(&[path.as_bytes()])) else {
            return;
        };
        let row = &self.rows[ri];
        let id = row["blocks"][bi]["id"].as_str().unwrap_or_default();
        let photo = if nested {
            self.book
                .tool_images(&row["id"], id, metadata)
                .into_iter()
                .next()
        } else {
            metadata["originalBytes"].as_u64().and_then(|n| {
                self.book
                    .issue(&row["id"], id, 0, true, n)
                    .map(|k| json!({"imageRef":k,"originalBytes":n}))
            })
        };
        if let Some(p) = photo {
            self.rows[ri]["blocks"][bi]["imageRef"] = p["imageRef"].clone();
            self.rows[ri]["blocks"][bi]["originalBytes"] = p["originalBytes"].clone();
            self.revised.insert(ri);
        }
    }
    pub fn finish(&mut self) {
        if self.blocks().is_empty() {
            self.rows.pop();
        }
    }
    pub fn call(&mut self, id: &str, name: &str, args: &Value) {
        let kind = match name.to_lowercase().as_str() {
            "read" | "read_file" => "read",
            "bash" | "shell" | "exec_command" | "shell_command" => "run",
            "edit" | "write" | "multiedit" | "apply_patch" => "edit",
            "search" | "grep" | "glob" | "find" => "search",
            "webfetch" | "websearch" | "web_search" => "web",
            _ => "other",
        };
        let target = [
            "path",
            "file_path",
            "command",
            "cmd",
            "query",
            "pattern",
            "url",
        ]
        .iter()
        .find_map(|k| args[*k].as_str())
        .or_else(|| args.as_str())
        .unwrap_or(name);
        let target = if kind == "read" && crate::history::title::staged_image(target) {
            if !id.is_empty()
                && self.staged.contains_key(&digest(&[target.as_bytes()]))
                && self.reads.len() < 8
            {
                self.reads.insert(id.into(), target.into());
            }
            "图片附件"
        } else {
            target
        };
        if self.tool_count >= 192 {
            if !self.omitted {
                self.block(json!({"type":"notice","text":"工具调用过多，后续调用已截断"}));
                self.omitted = true;
            }
            return;
        }
        self.tool_count += 1;
        // Results can add a file summary between two successive calls. Only
        // actual prose/notice/image boundaries split the visible run.
        let previous = self
            .blocks()
            .iter()
            .rposition(|b| b["type"] != "files")
            .filter(|&i| self.blocks()[i]["type"] == "tools");
        let bi = previous.unwrap_or_else(|| {
            self.block(json!({"type":"tools","calls":[]}));
            self.blocks().len() - 1
        });
        let row = self.rows.len() - 1;
        let blocks = self.blocks();
        let calls = blocks[bi]["calls"].as_array_mut().expect("tool list");
        let ci = calls.len();
        let short = |s: &str| s[..s.floor_char_boundary(1024.min(s.len()))].to_owned();
        calls.push(json!({"name":short(name),"target":short(target),"kind":kind,"state":"unknown","truncated":name.len()>1024||target.len()>1024}));
        if !id.is_empty() {
            self.calls
                .insert(id.to_owned(), (row, bi, ci, self.tool_count));
        }
    }
    pub fn tool_metadata(&mut self, id: &str, item: &Value) {
        if let Some(path) = self.reads.remove(id) {
            if item["_images"]
                .as_array()
                .is_some_and(|items| items.len() == 1)
                && item["isError"] != true
            {
                self.resolve_staged(&path, item, true);
            }
        }
        self.book.textual = item["_text"] == true;
        self.original_size(id, item["originalBytes"].as_u64());
        let Some(&(ri, bi, ci, _)) = self.calls.get(id) else {
            return;
        };
        let msg = &self.rows[ri];
        let images = self.book.tool_images(
            &msg["id"],
            msg["blocks"][bi]["id"].as_str().unwrap_or_default(),
            item,
        );
        if !images.is_empty() {
            let call = &mut self.rows[ri]["blocks"][bi]["calls"][ci];
            call["images"] = images.into();
            if let Some(n) = item["_remaining"].as_u64().filter(|n| *n > 0) {
                call["moreImages"] = n.into();
            }
        }
    }
    pub fn original_size(&mut self, id: &str, bytes: Option<u64>) {
        if let (Some(&(ri, bi, ci, _)), Some(bytes)) = (self.calls.get(id), bytes) {
            let call = &mut self.rows[ri]["blocks"][bi]["calls"][ci];
            call["originalBytes"] = bytes.into();
            if bytes > TOOL_LIMIT as u64 {
                call["truncated"] = true.into()
            }
        }
    }
    pub fn result(&mut self, id: &str, output: &str, failed: bool, diff: Option<&str>) {
        let Some((ri, bi, ci, ordinal)) = self.calls.remove(id) else {
            return;
        };
        self.revised.insert(ri);
        let call = &mut self.rows[ri]["blocks"][bi]["calls"][ci];
        // Pi's read acknowledgement can contain the full private cache
        // path even when its argument has already been projected.
        let output = if call["kind"] == "read" && call["target"] == "图片附件" {
            if failed {
                "图片读取失败"
            } else {
                "已读取图片"
            }
        } else {
            output
        };
        let cap = if ordinal > 16 { 2048 } else { TOOL_LIMIT };
        let private = call["kind"] == "read" && call["target"] == "图片附件";
        let n = if private {
            output.len() as u64
        } else {
            call["originalBytes"]
                .as_u64()
                .unwrap_or(output.len() as u64)
        };
        call["originalBytes"] = n.into();
        if n > cap as u64 && !private && self.book.textual {
            let message = &self.rows[ri];
            if let Some(key) = self.book.issue(
                &message["id"],
                message["blocks"][bi]["id"].as_str().unwrap_or_default(),
                self.book.part,
                false,
                n,
            ) {
                self.rows[ri]["blocks"][bi]["calls"][ci]["outputRef"] = key.into();
            }
        }
        let call = &mut self.rows[ri]["blocks"][bi]["calls"][ci];
        call["output"] = json!(&output[..output.floor_char_boundary(output.len().min(cap))]);
        call["state"] = json!(if failed { "failed" } else { "done" });
        if output.len() > cap {
            call["truncated"] = json!(true)
        }
        if let Some(d) = diff.filter(|_| !failed) {
            let path = call["target"].clone();
            Self::change(&mut self.rows[ri], path, d);
        }
    }
    pub(super) fn change(row: &mut Value, path: Value, diff: &str) {
        let mut added = 0;
        let mut removed = 0;
        for line in diff.lines() {
            if line.starts_with('+') && !line.starts_with("+++ ") {
                added += 1
            }
            if line.starts_with('-') && !line.starts_with("--- ") {
                removed += 1
            }
        }
        let id = row["id"].clone();
        let blocks = row["blocks"].as_array_mut().expect("blocks");
        let i=blocks.iter().position(|b|b["type"]=="files").unwrap_or_else(||{
            let i=blocks.len();
            blocks.push(json!({"type":"files","id":format!("{}:{i}",id.as_str().unwrap_or_default()),"files":[]}));
            i
        });
        let files = blocks[i]["files"].as_array_mut().expect("file summary");
        if let Some(file) = files.iter_mut().find(|f| f["path"] == path) {
            file["added"] = json!(file["added"].as_i64().unwrap_or_default() + added);
            file["removed"] = json!(file["removed"].as_i64().unwrap_or_default() + removed);
            let prev = file["diff"].as_str().unwrap_or_default();
            let patch = format!("{prev}\n{}", clip(diff));
            file["diff"] = json!(clip(&patch));
            if patch.len() > TOOL_LIMIT {
                file["truncated"] = json!(true);
            }
        } else if files.len() < 96 {
            files.push(json!({"path":path,"added":added,"removed":removed,"diff":clip(diff),"truncated":diff.len()>TOOL_LIMIT}));
        } else {
            blocks[i]["truncated"] = json!(true);
        }
    }
}
pub(super) fn records(data: &[u8]) -> impl Iterator<Item = Result<(usize, Value)>> + '_ {
    let mut offset = 0;
    data.split_inclusive(|&b| b == b'\n')
        .filter_map(move |line| {
            let pos = offset;
            offset += line.len();
            if !line.ends_with(b"\n") {
                return None;
            }
            if line.len() > 16 * 1024 * 1024 {
                return Some(Err(LARGE));
            }
            let mut v = serde_json::from_slice(line).ok()?;
            super::watch::original::prepare(&mut v, line, 0);
            Some(Ok((pos, v)))
        })
}
