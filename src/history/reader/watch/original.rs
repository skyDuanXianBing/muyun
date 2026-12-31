//! Only a rendered block can issue a reference. Its location stays in this
//! reader; neither the desktop page nor the caller gets a file/offset API.
use super::*;
use crate::history::reader::{digest, timeline::text};
use std::{
    collections::{HashMap, VecDeque},
    io::{BufRead, BufReader},
    time::Instant,
};
mod queue;
pub(in crate::history::reader) use queue::Queue;
const CHANGED: &str = "history_stale";
const DENIED: &str = "denied";
const LIMIT: usize = 4096;
const LINE: u64 = 16 * 1024 * 1024;
fn key() -> Option<String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).ok()?;
    Some(format!("{:032x}", u128::from_le_bytes(bytes)))
}

pub(in crate::history::reader) fn encoded(fields: &serde_json::Map<String, Value>) -> Option<&str> {
    if let Some(data) = fields.get("data").and_then(Value::as_str) {
        return Some(data);
    }
    let url = fields
        .get("image_url")
        .or_else(|| fields.get("url"))?
        .as_str()?;
    let (prefix, data) = url.split_once(";base64,")?;
    prefix.starts_with("data:image/").then_some(data)
}
pub(in crate::history::reader) fn size(data: &str) -> usize {
    (data.len() * 3 / 4).saturating_sub(data.len() - data.trim_end_matches('=').len())
}
fn item(row: &Value) -> &Value {
    match row["type"].as_str() {
        Some("message") => &row["message"],
        Some("event_msg") if row["payload"]["type"] == "item_completed" => &row["payload"]["item"],
        _ => &row["payload"],
    }
}
fn tool_body(item: &Value) -> &Value {
    if item["role"] == "toolResult" {
        &item["content"]
    } else if matches!(
        item["type"].as_str(),
        Some("CommandExecution" | "exec_command_end")
    ) {
        &item["aggregated_output"]
    } else {
        &item["output"]
    }
}
fn body(item: &Value) -> &Value {
    if item["content"].is_null() {
        &item["message"]
    } else {
        &item["content"]
    }
}
// Erase any source-supplied projection metadata before deriving our own.
pub(in crate::history::reader) fn prepare(row: &mut Value, line: &[u8], segment: usize) {
    let Some(obj) = row.as_object_mut() else {
        return;
    };
    obj.remove("_proof");
    obj.remove("_segment");
    let v = match row["type"].as_str() {
        Some("message") => &mut row["message"],
        Some("event_msg") if row["payload"]["type"] == "item_completed" => {
            &mut row["payload"]["item"]
        }
        Some("event_msg" | "response_item") => &mut row["payload"],
        _ => return,
    };
    let Some(fields) = v.as_object_mut() else {
        return;
    };
    fields.remove("originalBytes");
    fields.remove("_images");
    fields.remove("_remaining");
    fields.remove("_text");
    let mut eligible = v["role"] == "toolResult"
        || matches!(
            v["type"].as_str(),
            Some(
                "function_call_output"
                    | "custom_tool_call_output"
                    | "CommandExecution"
                    | "exec_command_end"
            )
        );
    if eligible {
        v["_text"] = (tool_body(v).is_string() || tool_body(v).is_array()).into();
        let items = tool_body(v)
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .filter_map(|(i, p)| {
                if !matches!(
                    p["type"].as_str(),
                    Some("image" | "input_image" | "Image" | "output_image")
                ) {
                    return None;
                }
                let n = size(encoded(p.as_object()?)?);
                (n > 0).then_some((i, n))
            });
        let mut slots = Vec::new();
        let mut remaining = 0;
        for (i, n) in items {
            if slots.len() < 8 {
                slots.push(json!([i, n]))
            } else {
                remaining += 1
            }
        }
        if !slots.is_empty() {
            v["_images"] = slots.into();
            v["_remaining"] = remaining.into();
        }
    }
    let k = if v["content"].is_null() {
        "message"
    } else {
        "content"
    };
    for part in v
        .get_mut(k)
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if let Some(fields) = part.as_object_mut() {
            fields.remove("originalBytes");
            eligible |= encoded(fields).is_some();
        }
    }
    if eligible {
        row["_proof"] = digest(&[line]).into();
        row["_segment"] = segment.into();
    }
}
#[derive(Clone)]
struct Location {
    offset: usize,
    segment: usize,
    proof: String,
}
#[derive(Clone)]
struct Grant {
    location: Location,
    message: String,
    block: String,
    index: usize,
    nested: Option<usize>,
    image: bool,
    bytes: u64,
}
#[derive(Default)]
pub(in crate::history::reader) struct Book {
    current: Option<Location>,
    pub(in crate::history::reader) part: usize,
    pub(in crate::history::reader) textual: bool,
    items: HashMap<String, Grant>,
    order: VecDeque<String>,
}
impl Book {
    pub(in crate::history::reader) fn at(&mut self, row: &Value, offset: usize) {
        self.part = 0;
        self.textual = false;
        self.current = row["_proof"].as_str().map(|v| Location {
            proof: v.to_owned(),
            offset,
            segment: row["_segment"].as_u64().unwrap_or_default() as usize,
        });
    }
    pub(in crate::history::reader) fn issue(
        &mut self,
        message: &Value,
        block: &str,
        index: usize,
        image: bool,
        bytes: u64,
    ) -> Option<String> {
        let grant = Grant {
            location: self.current.clone()?,
            message: message.as_str()?.into(),
            block: block.into(),
            index,
            nested: None,
            image,
            bytes,
        };
        let token = key()?;
        self.insert(token.clone(), grant);
        Some(token)
    }
    pub(in crate::history::reader) fn tool_images(
        &mut self,
        message: &Value,
        block: &str,
        item: &Value,
    ) -> Vec<Value> {
        item["_images"]
            .as_array()
            .into_iter()
            .flatten()
            .take(8)
            .filter_map(|pair| {
                let nested = pair[0].as_u64()? as usize;
                let n = pair[1].as_u64()?;
                let key = self.issue(message, block, self.part, true, n)?;
                self.items.get_mut(&key)?.nested = Some(nested);
                Some(json!({"imageRef":key,"originalBytes":n}))
            })
            .collect()
    }
    fn insert(&mut self, key: String, g: Grant) {
        if self.order.len() >= LIMIT {
            if let Some(k) = self.order.pop_front() {
                self.items.remove(&k);
            }
        }
        self.order.push_back(key.clone());
        self.items.insert(key, g);
    }
    pub(super) fn absorb(&mut self, mut older: Self) {
        for k in older.order {
            if let Some(g) = older.items.remove(&k) {
                self.insert(k, g)
            }
        }
    }
}

enum Source {
    Local(Version),
    Container(crate::history::providers::cc101::StreamEndpoint),
}
struct ReadJob {
    source: Source,
    record: Record,
    provider: &'static str,
    grant: Grant,
}
impl ReadJob {
    fn new(view: &Open, token: &str, p: &Value) -> Result<Self> {
        let watch = &view.watch;
        let grant = view
            .timeline
            .book
            .items
            .get(token)
            .or_else(|| watch.pages.book.items.get(token))
            .ok_or(DENIED)?;
        if p["messageId"] != grant.message
            || p["blockId"] != grant.block
            || p["image"] != grant.image
        {
            return Err(DENIED);
        }
        let source = match &watch.origin {
            Origin::Window { stream } => Source::Container(stream.endpoint()),
            Origin::Local { version, .. } => {
                let n = grant.location.segment;
                let v = if n == 0 {
                    version
                } else {
                    watch
                        .pages
                        .local
                        .as_ref()
                        .and_then(|c| c.versions.get(n))
                        .ok_or(CHANGED)?
                };
                Source::Local(v.clone())
            }
        };
        Ok(Self {
            source,
            record: watch.record.clone(),
            provider: watch.source,
            grant: grant.clone(),
        })
    }
    fn local(&self, v: &Version) -> Result<String> {
        let loc = &self.grant.location;
        let guard = || -> Result<()> {
            let now = Version::get(&v.path)?;
            #[cfg(unix)]
            if now.identity != v.identity {
                return Err(CHANGED);
            }
            if now.born != v.born || now.len < v.len || (now.len == v.len && now.mtime != v.mtime) {
                return Err(CHANGED);
            }
            Ok(())
        };
        guard()?;
        let (floor, _) =
            local::header(&v.path, self.provider, &self.record).map_err(|_| CHANGED)?;
        if (loc.offset as u64) < floor {
            return Err(CHANGED);
        }
        let mut raw = Vec::new();
        BufReader::new(local::input(&v.path, loc.offset as u64)?.take(LINE + 1))
            .read_until(b'\n', &mut raw)
            .map_err(|_| DOWN)?;
        if !raw.ends_with(b"\n") || digest(&[&raw]) != loc.proof {
            return Err(CHANGED);
        }
        guard()?;
        let row: Value = serde_json::from_slice(&raw).map_err(|_| CHANGED)?;
        let v = item(&row);
        if self.grant.image {
            let part = if let Some(i) = self.grant.nested {
                &tool_body(v)[i]
            } else {
                &body(v)[self.grant.index]
            };
            return part
                .as_object()
                .and_then(encoded)
                .map(String::from)
                .ok_or(CHANGED);
        }
        let output = if self.provider == "pi" && v["role"] == "toolResult" {
            &v["content"]
        } else {
            match v["type"].as_str() {
                Some("function_call_output" | "custom_tool_call_output") => &v["output"],
                Some("CommandExecution" | "exec_command_end") => &v["aggregated_output"],
                _ => return Err(CHANGED),
            }
        };
        Ok(text(output))
    }
    fn read(self, offset: usize) -> Result<String> {
        let g = &self.grant;
        let data = match &self.source {
            Source::Local(v) => self.local(v)?,
            Source::Container(endpoint) => {
                let mut stream =
                    Stream::pinned(&self.record.identity, &self.record.cwd, endpoint.clone())?;
                let args = json!([
                    g.location.offset,
                    g.index,
                    g.image,
                    g.location.proof,
                    g.nested,
                    offset,
                    g.bytes
                ]);
                let (_, bytes) = stream
                    .request(format!("R {args}\n").as_bytes())
                    .map_err(|e| if e == STALE { CHANGED } else { e })?;
                let chunk = String::from_utf8(bytes).map_err(|_| CHANGED)?;
                if !g.image {
                    if chunk.is_empty()
                        || chunk.len() > queue::TEXT
                        || offset + chunk.len() > g.bytes as usize
                    {
                        return Err(CHANGED);
                    }
                    return Ok(chunk);
                }
                chunk
            }
        };
        let bytes = if g.image {
            if !data.is_ascii() {
                return Err(CHANGED);
            }
            size(&data)
        } else {
            data.len()
        };
        if bytes as u64 != g.bytes {
            return Err(CHANGED);
        }
        if !g.image {
            let end = data.floor_char_boundary((offset + queue::TEXT).min(data.len()));
            return data
                .get(offset..end)
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
                .ok_or(CHANGED);
        }
        Ok(data)
    }
}
