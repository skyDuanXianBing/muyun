//! Private, one-host-at-a-time stdio reader. No listener, write authority or transcript logging.
mod catalog;
mod cc101;
mod codex;
#[cfg(unix)]
mod compact;
#[cfg(unix)]
pub(super) use compact::compact_receipt;
mod failure;
mod listing;
mod live;
mod pi;
mod tasks;
#[cfg(test)]
mod tests;
mod timeline;
mod usage;
mod watch;

use super::{Identity, Record};
use catalog::{Catalog, Entry};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, BufRead, Read, Write},
    path::Path,
};
use timeline::Timeline;

type Result<T> = std::result::Result<T, &'static str>;
const STALE: &str = "binding_stale";
const DOWN: &str = "unavailable";
const LARGE: &str = "too_large";
const MAX_BYTES: u64 = 128 * 1024 * 1024;
const FRAME_LIMIT: usize = 8 * 1024 * 1024;

pub(crate) fn digest(parts: &[&[u8]]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    format!("{:x}", hash.finalize())
}
pub(super) fn session_id(source: &str, key: &Identity) -> String {
    // Segment suffixes and restore-time date directories aren't thread identity.
    let location = if source == "codex"
        && super::providers::codex::rollout_ids(&key.locator).is_some_and(|(id, _)| id == key.id)
    {
        super::providers::codex::root_of(&key.locator).unwrap_or(&key.locator)
    } else {
        &key.locator
    };
    digest(&[
        source.as_bytes(),
        key.account.as_bytes(),
        key.id.as_bytes(),
        location.as_os_str().as_encoded_bytes(),
    ])
}

#[cfg(unix)]
pub(super) fn codex_setting(key: &Identity) -> Option<(String, String)> {
    use std::io::{Seek, SeekFrom};
    let mut file = regular(&key.locator).ok()?;
    let len = file.metadata().ok()?.len();
    let start = len.saturating_sub(512 * 1024);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut tail = Vec::new();
    file.take(len - start).read_to_end(&mut tail).ok()?;
    let end = tail.iter().rposition(|b| *b == b'\n')?;
    let rows = tail[..end].split(|b| *b == b'\n').rev();
    for row in rows {
        if row.len() > 128 * 1024 || !row.windows(12).any(|w| w == b"turn_context") {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(row) else {
            continue;
        };
        if v["type"] == "turn_context" {
            let p = &v["payload"];
            return Some((p["model"].as_str()?.into(), p["effort"].as_str()?.into()));
        }
    }
    None
}
#[cfg(unix)]
pub(super) fn completed_codex(record: &Record) -> Option<(String, i64, Value)> {
    let entry = Entry {
        project: String::new(),
        source: "codex",
        record: record.clone(),
        id: String::new(),
    };
    let (watch, timeline) = watch::Watch::start(&entry, Value::Null, 20).ok()?;
    if watch.has_partial() {
        return None;
    }
    Some((
        timeline.answer?,
        timeline.completed_ms?,
        super::prediction::policy::context(&timeline.rows)?,
    ))
}

#[cfg(unix)]
pub(super) fn echo_cursor(key: &Identity) -> Option<(u64, u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let meta = regular(&key.locator).ok()?.metadata().ok()?;
    Some((meta.dev(), meta.ino(), meta.len()))
}

/// Match only the first new user record in this exact rollout. A tool
/// result or an assistant quoting the prompt is not proof of submission.
#[cfg(unix)]
pub(super) fn codex_echo(key: &Identity, cursor: (u64, u64, u64), text: &str) -> bool {
    verified_echo(key, cursor, text, false)
}
#[cfg(unix)]
pub(super) fn verified_echo(
    key: &Identity,
    (dev, ino, offset): (u64, u64, u64),
    text: &str,
    same_turn: bool,
) -> bool {
    use std::io::{BufReader, Seek, SeekFrom};
    use std::os::unix::fs::MetadataExt;
    let Ok(mut file) = regular(&key.locator) else {
        return false;
    };
    if !file
        .metadata()
        .is_ok_and(|m| m.dev() == dev && m.ino() == ino && m.len() > offset)
    {
        return false;
    }
    let mut head = Vec::new();
    if BufReader::new((&mut file).take(2 * 1024 * 1024))
        .read_until(b'\n', &mut head)
        .is_err()
    {
        return false;
    }
    let Ok(h) = serde_json::from_slice::<Value>(&head) else {
        return false;
    };
    let offset = if offset == 0 {
        head.len() as u64
    } else {
        offset
    };
    if h["type"] != "session_meta"
        || h["payload"]["id"] != key.id
        || file.seek(SeekFrom::Start(offset)).is_err()
    {
        return false;
    }
    let mut tail = vec![];
    if file.take(4 * 1024 * 1024).read_to_end(&mut tail).is_err() {
        return false;
    }
    for entry in tail.split_inclusive(|b| *b == b'\n') {
        if !entry.ends_with(b"\n") {
            return false;
        }
        let Ok(row) = serde_json::from_slice::<Value>(entry) else {
            return false;
        };
        if row["type"] == "session_meta" {
            return false;
        }
        if row["type"] != "response_item" && row["type"] != "event_msg" {
            continue;
        }
        let p = &row["payload"];
        if same_turn
            && matches!(
                p["type"].as_str(),
                Some(
                    "turn_aborted"
                        | "task_started"
                        | "task_complete"
                        | "turn_started"
                        | "turn_completed"
                        | "turn_complete"
                        | "turn_failed"
                        | "error"
                )
            )
        {
            return false;
        }
        let item = if p["type"] == "item_completed" {
            &p["item"]
        } else {
            p
        };
        if crate::history::providers::codex::context::injected(&row, item) {
            continue;
        }
        if matches!(item["type"].as_str(), Some("UserMessage" | "user_message"))
            || (item["type"] == "message" && item["role"] == "user")
        {
            if let Some((_, prompt)) = codex::image_prompt(&item["content"]) {
                return prompt == text
                    || prompt.strip_suffix(' ').is_none()
                        && text.strip_suffix(' ') == Some(prompt);
            }
            return item["message"] == text || timeline::text(&item["content"]) == text;
        }
    }
    false
}
pub(super) fn regular(path: &Path) -> Result<File> {
    if path.canonicalize().ok().as_deref() != Some(path)
        || !path.symlink_metadata().is_ok_and(|m| m.is_file())
    {
        return Err(STALE);
    }
    let mut opts = File::options();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = opts.open(path).map_err(|_| DOWN)?;
    if !file.metadata().is_ok_and(|m| m.is_file())
        || path.canonicalize().ok().as_deref() != Some(path)
    {
        return Err(STALE);
    }
    Ok(file)
}
fn bounded(input: impl Read) -> Result<Vec<u8>> {
    let mut b = Vec::new();
    input
        .take(MAX_BYTES + 1)
        .read_to_end(&mut b)
        .map_err(|_| DOWN)?;
    if b.len() as u64 > MAX_BYTES {
        return Err(LARGE);
    }
    Ok(b)
}
struct Open {
    id: String,
    binding: String,
    timeline: Timeline,
    watch: watch::Watch,
    visible_from: usize,
}
impl Open {
    fn page(&mut self, p: &Value, initial: bool) -> Result<Value> {
        let limit = limit(p, 500)?;
        let rows = &self.timeline.rows;
        let end = if initial {
            rows.len()
        } else {
            if p["binding"] != self.binding || p["sessionId"] != self.id {
                return Err(STALE);
            }
            let anchor = p["before"].as_str().ok_or(STALE)?;
            if self.watch.pages.anchor.as_deref() == Some(anchor) {
                0
            } else {
                rows.iter().position(|r| r["id"] == anchor).ok_or(STALE)?
            }
        };
        let mut start = end;
        let mut size = 0;
        while start > 0 && end - start < limit {
            size += serde_json::to_vec(&rows[start - 1])
                .map_err(|_| DOWN)?
                .len()
                + 1;
            if size > FRAME_LIMIT {
                if start == end {
                    return Err(LARGE);
                }
                break;
            }
            start -= 1;
        }
        self.visible_from = self.visible_from.min(start);
        let mut messages = std::collections::VecDeque::from(rows[start..end].to_vec());
        // A bounded long-turn suffix can be one very tall assistant row.
        // Do not eagerly decode another entire slice just to fill a row quota.
        if start == 0 && messages.len() < limit && !(initial && self.watch.pages.deferred) {
            self.watch.earlier(limit - messages.len())?;
            while messages.len() < limit {
                let Some(row) = self.watch.pages.cold.back() else {
                    break;
                };
                size += serde_json::to_vec(row).map_err(|_| DOWN)?.len() + 1;
                if size > FRAME_LIMIT {
                    if messages.is_empty() {
                        return Err(LARGE);
                    }
                    break;
                }
                if let Some(row) = self.watch.pages.cold.pop_back() {
                    messages.push_front(row)
                }
            }
        }
        let mut v = json!({"messages":messages});
        if start > 0 || self.watch.pages.has_more() {
            if let Some(first) = messages.front() {
                v["before"] = first["id"].clone();
                if start == 0 {
                    self.watch.pages.anchor = first["id"].as_str().map(str::to_owned)
                }
            }
        }
        Ok(v)
    }
}
fn limit(p: &Value, max: usize) -> Result<usize> {
    let n = p["limit"].as_u64().ok_or("unsupported")?;
    if n == 0 || n > max as u64 {
        return Err("unsupported");
    }
    Ok(n as usize)
}

#[derive(Default)]
struct Reader {
    catalog: Catalog,
    open: Option<Open>,
    generation: u64,
    events: Vec<Value>,
    originals: watch::original::Queue,
    watch_sources: bool,
}
impl Reader {
    fn request(&mut self, method: &str, p: &Value) -> Result<Value> {
        match method {
            "projects.set" => {
                if self.catalog.projects(p)? {
                    self.open = None;
                }
                self.catalog.attributes = p["attributes"].clone();
                self.watch_sources = p["watchSources"] == true;
                Ok(json!({"version":1}))
            }
            "agents.list" => self.catalog.agents(&mut self.events),
            "history.targets" => self.catalog.targets(p),
            "session.ref" => self
                .catalog
                .reference(p["sessionId"].as_str().ok_or(STALE)?),
            "history.attributes" => {
                self.catalog.attributes = p["attributes"].clone();
                Ok(json!({}))
            }
            method if catalog::listing(method) => self.catalog.scan_now(method, p),
            "transcript.read" if p.get("before").is_some() => {
                self.open.as_mut().ok_or(STALE)?.page(p, false)
            }
            "transcript.read" => {
                let id = p["sessionId"].as_str().ok_or(STALE)?;
                let entry = self.catalog.get(id)?;
                let (watch, timeline) =
                    watch::Watch::start(entry, self.catalog.session(entry), limit(p, 500)?)?;
                self.generation += 1;
                let mut view = Open {
                    watch,
                    visible_from: usize::MAX,
                    id: id.into(),
                    binding: format!("view-{}", self.generation),
                    timeline,
                };
                let mut out = view.page(p, true)?;
                out["session"] = self.catalog.session(entry);
                out["binding"] = json!(view.binding);
                out["seq"] = json!(0);
                out["controls"] = view.timeline.usage.controls();
                view.timeline.tasks.publish(&mut out);
                if let Some(model) = &view.timeline.cc101_model {
                    out["cc101_model"] = json!(model);
                }
                if matches!(entry.source, "cc101" | "codex") {
                    out["answer_anchor"] = json!(view.timeline.answer);
                }
                if let Some(s) = &view.timeline.suggestion {
                    out["suggestion"] = s.clone();
                }
                self.originals.clear();
                self.open = Some(view);
                Ok(out)
            }
            "transcript.original" | "transcript.take" => {
                // Catch a branch switch/replacement even between scheduled subscription ticks.
                if self.open.as_ref().is_some_and(|o| o.watch.local_changed()) {
                    self.tick();
                }
                let view = self.open.as_ref().ok_or(STALE)?;
                let entry = self.catalog.get(&view.id)?;
                if !view.watch.matches(&entry.record) {
                    return Err("history_stale");
                }
                self.originals.request(view, method, p)
            }
            "transcript.subscribe" => {
                let view = self.open.as_mut().ok_or(STALE)?;
                if p["sessionId"] != view.id
                    || p["binding"] != view.binding
                    || p["seq"] != view.watch.seq
                {
                    return Err(STALE);
                }
                view.watch.subscribed = true;
                Ok(json!({}))
            }
            "transcript.unsubscribe" => {
                if !self
                    .open
                    .as_ref()
                    .is_some_and(|o| p["binding"] == o.binding && p["sessionId"] == o.id)
                {
                    return Err(STALE);
                }
                self.open = None;
                self.originals.clear();
                Ok(json!({}))
            }
            _ => Err("unsupported"),
        }
    }
}

fn error(id: &str, code: &str) -> Value {
    json!({"id":id,"ok":false,"error":{"code":code,"message":"Reader request failed"}})
}
fn emit(out: &mut impl Write, frame: &Value) -> io::Result<()> {
    serde_json::to_writer(&mut *out, frame)?;
    out.write_all(b"\n")?;
    out.flush()
}
pub(crate) fn run() -> io::Result<()> {
    use std::{
        sync::mpsc::{self, RecvTimeoutError},
        time::{Duration, Instant},
    };
    let (tx, rx) = mpsc::sync_channel(8);
    let scans = listing::worker(tx.clone())?;
    let source_tx = tx.clone();
    let initial_sources = Instant::now();
    let mut next_sources = initial_sources;
    std::thread::Builder::new()
        .name("reader-input".to_owned())
        .spawn(move || {
            let mut input = io::stdin().lock();
            loop {
                let mut line = Vec::new();
                let Ok(n) = (&mut input)
                    .take(1024 * 1024 + 1)
                    .read_until(b'\n', &mut line)
                else {
                    break;
                };
                if n == 0
                    || n > 1024 * 1024
                    || !line.ends_with(b"\n")
                    || tx.send(listing::Input::Line(line)).is_err()
                {
                    break;
                }
            }
            let _ = tx.send(listing::Input::Closed);
        })?;
    let mut reader = Reader::default();
    let mut out = io::stdout().lock();
    let mut due = Instant::now();
    loop {
        let subscribed = reader.open.as_ref().is_some_and(|o| o.watch.subscribed);
        let wait = if subscribed {
            due.saturating_duration_since(Instant::now())
        } else {
            Duration::from_secs(3600)
        };
        let wait = if reader.catalog.live.pending() {
            wait.min(Duration::from_millis(35))
        } else {
            wait
        };
        let reply = match rx.recv_timeout(wait) {
            Ok(listing::Input::Closed) => break,
            Ok(input) => reader.dispatch(input, &scans),
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => None,
        };
        if reader.watch_sources && Instant::now() >= next_sources {
            let initial = next_sources == initial_sources;
            next_sources = Instant::now() + Duration::from_secs(30);
            let sender = source_tx.clone();
            std::thread::Builder::new()
                .name("installed-sources".into())
                .spawn(move || {
                    use super::providers::cc101::installed;
                    if initial {
                        let local = installed(false);
                        if local.as_array().is_some_and(|a| !a.is_empty()) {
                            let _ = sender.send(listing::Input::Sources(local));
                        }
                    }
                    let _ = sender.send(listing::Input::Sources(installed(true)));
                })?;
        }
        for event in reader.events.drain(..) {
            emit(&mut out, &event)?;
        }
        if let Some(v) = reply {
            emit(&mut out, &v)?;
        }
        reader.catalog.collect(&mut reader.events);
        if Instant::now() >= due {
            reader.tick();
            due = Instant::now() + Duration::from_millis(300);
        }
        for event in reader.events.drain(..) {
            emit(&mut out, &event)?;
        }
    }
    Ok(())
}
