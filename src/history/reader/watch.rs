mod local;
pub(super) mod original;
mod pages;
#[cfg(test)]
mod tests;
use super::{
    bounded, cc101, codex, pi, regular, timeline::records, Entry, Open, Reader, Result, Timeline,
    DOWN, FRAME_LIMIT, LARGE, MAX_BYTES, STALE,
};
use crate::history::{providers::cc101::Stream, Record};
use serde_json::{json, Value};
use std::{
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(PartialEq, Clone)]
struct Version {
    path: PathBuf,
    born: Option<SystemTime>,
    #[cfg(unix)]
    identity: (u64, u64),
    mtime: SystemTime,
    len: u64,
}
impl Version {
    fn get(path: &Path) -> Result<Self> {
        let meta = path.symlink_metadata().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                "not_found"
            } else {
                DOWN
            }
        })?;
        if !meta.is_file() {
            return Err(STALE);
        }
        Ok(Self {
            path: path.into(),
            born: meta.created().ok(),
            #[cfg(unix)]
            identity: {
                use std::os::unix::fs::MetadataExt;
                (meta.dev(), meta.ino())
            },
            mtime: meta.modified().map_err(|_| DOWN)?,
            len: meta.len(),
        })
    }
}

enum Origin {
    Local {
        version: Version,
        head: Vec<u8>,
        boundary: Vec<u8>,
    },
    Window {
        stream: Box<Stream>,
    },
}
pub(super) struct Watch {
    pub pages: pages::Pages,
    origin: Origin,
    source: &'static str,
    record: Record,
    partial: Vec<u8>,
    offset: usize,
    pub session: Value,
    pub subscribed: bool,
    pub seq: u64,
    next_check: std::time::Instant,
}
fn boundary(data: &[u8]) -> Vec<u8> {
    data[data.len().saturating_sub(4096)..].to_vec()
}
fn complete(data: &[u8]) -> usize {
    data.iter().rposition(|&c| c == b'\n').map_or(0, |i| i + 1)
}
impl Watch {
    pub(super) fn local_changed(&self) -> bool {
        matches!(&self.origin,Origin::Local{version,..} if Version::get(&version.path).as_ref()!=Ok(version))
    }
    pub(super) fn matches(&self, record: &Record) -> bool {
        self.record.identity == record.identity && self.record.cwd == record.cwd
    }
    pub fn start(entry: &Entry, session: Value, limit: usize) -> Result<(Self, Timeline)> {
        let record = &entry.record;
        let mut pages = pages::Pages::default();
        let mut partial = vec![];
        let mut offset = 0;
        let mut origin = match entry.source {
            "cc101" => {
                pages.more = true;
                Origin::Window {
                    stream: Box::new(Stream::open(
                        &record.identity,
                        &record.cwd,
                        session["live"] == false,
                    )?),
                }
            }
            "pi" | "codex" => {
                let path = if entry.source == "pi" {
                    record.identity.locator.clone()
                } else {
                    codex::path(record)
                };
                let version = Version::get(&path)?;
                let file = regular(&path)?;
                let (head, tail) = local::edges(file, version.len)?;
                Origin::Local {
                    version,
                    head,
                    boundary: tail,
                }
            }
            _ => return Err("unsupported"),
        };
        let small = match &origin {
            Origin::Local { version, head, .. } => {
                version.len <= 512 * 1024
                    && version.path.extension().is_none_or(|v| v != "zst")
                    && (entry.source == "pi"
                        || head
                            .split_inclusive(|b| *b == b'\n')
                            .next()
                            .is_some_and(|line| {
                                line.ends_with(b"\n")
                                    && !line.windows(12).any(|s| s == b"history_base")
                            }))
            }
            _ => false,
        };
        let mut timeline = if small {
            let data = if entry.source == "pi" {
                bounded(regular(&record.identity.locator)?)?
            } else {
                codex::read(record)?
            };
            offset = complete(&data);
            partial.extend_from_slice(&data[offset..]);
            if entry.source == "pi" {
                pi::decode(&data, record)?
            } else {
                codex::decode(&data, record)?
            }
        } else {
            if let Origin::Local { version, .. } = &origin {
                let cursor = local::Cursor::new(version, record, entry.source, &mut partial)?;
                offset = cursor.end();
                pages.more = cursor.more();
                pages.local = Some(cursor);
            }
            let mut timeline = pages.read(&mut origin, entry.source, record, limit)?;
            while timeline.rows.is_empty() && pages.has_more() {
                let older = pages.read(&mut origin, entry.source, record, limit)?;
                if older.rows.is_empty() && !pages.has_more() {
                    break;
                }
                timeline = older;
            }
            timeline
        };
        if let Origin::Local { version, .. } = &origin {
            if Version::get(&version.path)? != *version {
                return Err(STALE);
            }
        }
        timeline.usage.expire();
        timeline.settle(&session);
        timeline.revised.clear();
        timeline.title = None;
        let watch = Self {
            pages,
            origin,
            source: entry.source,
            record: record.clone(),
            offset,
            partial,
            session,
            subscribed: false,
            seq: 0,
            next_check: std::time::Instant::now() + std::time::Duration::from_secs(1),
        };
        Ok((watch, timeline))
    }
    #[cfg(unix)]
    pub(super) fn has_partial(&self) -> bool {
        !self.partial.is_empty()
    }
    fn drain(&mut self, timeline: &mut Timeline) -> Result<bool> {
        match &mut self.origin {
            Origin::Local {
                version,
                head,
                boundary: tail,
            } => {
                let path = if self.source == "codex" {
                    codex::path(&self.record)
                } else {
                    self.record.identity.locator.clone()
                };
                let current = Version::get(&path)?;
                if current == *version {
                    return Ok(false);
                }
                if version.path != current.path
                    || version.born != current.born
                    || current.len <= version.len
                    || path.extension().is_some_and(|s| s == "zst")
                {
                    return Err(STALE);
                }
                if current.len - version.len > MAX_BYTES {
                    return Err(LARGE);
                }
                let mut f = regular(&path)?;
                for (pos, check) in [(0, &*head), (version.len - tail.len() as u64, &*tail)] {
                    f.seek(SeekFrom::Start(pos)).map_err(|_| DOWN)?;
                    let mut buf = vec![0; check.len()];
                    f.read_exact(&mut buf).map_err(|_| DOWN)?;
                    if &buf != check {
                        return Err(STALE);
                    }
                }
                let n = current.len - version.len;
                let start = self.partial.len();
                if f.take(n).read_to_end(&mut self.partial).map_err(|_| DOWN)? as u64 != n {
                    return Err(STALE);
                }
                let delta = &self.partial[start..];
                if head.len() < 4096 {
                    head.extend_from_slice(&delta[..delta.len().min(4096 - head.len())]);
                }
                tail.extend_from_slice(&delta[delta.len().saturating_sub(4096)..]);
                *tail = boundary(tail);
                *version = current;
            }
            Origin::Window { stream } => {
                let (_, data) = stream.request(b"?\n")?;
                if data.is_empty() {
                    return Ok(false);
                }
                cc101::apply(timeline, cc101::projected(&data), &self.record, true)?;
                return Ok(true);
            }
        }
        let end = complete(&self.partial);
        if self.partial.len() - end > 16 * 1024 * 1024 {
            return Err(LARGE);
        }
        if end == 0 {
            return Ok(false);
        }
        let delta = &self.partial[..end];
        match self.source {
            "pi" => pi::append(timeline, delta, self.offset)?,
            "codex" => codex::apply(timeline, records(delta), self.offset)?,
            _ => return Err(STALE),
        }
        self.offset += end;
        self.partial.drain(..end);
        Ok(true)
    }
}
impl Open {
    fn update(&mut self, mut session: Value) -> Result<Option<Value>> {
        let prior = self.timeline.rows.len();
        let suggestion = self.timeline.suggestion.clone();
        let answer = self.timeline.answer.clone();
        let usage = self.timeline.usage.clone();
        let task_version = self.timeline.tasks.version();
        let model = self.timeline.cc101_model.clone();
        if session["live"] == true
            && matches!(&self.watch.origin,Origin::Window{stream} if stream.offline())
        {
            // Resume must rebind to the verified live stream, not poll a static snapshot.
            return Err(STALE);
        }
        self.watch.drain(&mut self.timeline)?;
        self.timeline.usage.expire();
        self.timeline.settle(&session);
        if let Some(title) = self.timeline.title.take() {
            session["title"] = json!(title);
        }
        let mut changed = std::mem::take(&mut self.timeline.revised);
        changed.extend(prior..self.timeline.rows.len());
        let mut ops = vec![];
        let mut bytes = 0;
        for index in changed {
            if index < self.visible_from {
                continue;
            }
            let message = &self.timeline.rows[index];
            bytes += serde_json::to_vec(message).map_err(|_| DOWN)?.len() + 64;
            if bytes > FRAME_LIMIT {
                return Err(LARGE);
            }
            ops.push(json!({"op":"upsert","message":message}));
        }
        if ops.is_empty()
            && model == self.timeline.cc101_model
            && task_version == self.timeline.tasks.version()
            && usage == self.timeline.usage
            && suggestion == self.timeline.suggestion
            && answer == self.timeline.answer
            && self.watch.session == session
        {
            return Ok(None);
        }
        self.watch.seq += 1;
        let mut data =
            json!({"sessionId":self.id,"binding":self.binding,"seq":self.watch.seq,"ops":ops});
        if self.watch.session != session {
            data["session"] = session.clone();
            self.watch.session = session;
        }
        let model_changed = model != self.timeline.cc101_model;
        if model_changed {
            data["cc101_model"] = json!(self.timeline.cc101_model);
        }
        if model_changed
            || task_version != self.timeline.tasks.version()
            || usage != self.timeline.usage
        {
            data["controls"] = self.timeline.usage.controls();
            self.timeline.tasks.publish(&mut data);
        }
        if answer != self.timeline.answer {
            data["answer_anchor"] = json!(self.timeline.answer);
        }
        if suggestion != self.timeline.suggestion {
            data["suggestion"] = json!(self.timeline.suggestion);
        }
        Ok(Some(json!({"event":"session.patch","data":data})))
    }
}
impl Reader {
    pub(super) fn tick(&mut self) {
        let Some(open) = self.open.as_mut().filter(|o| o.watch.subscribed) else {
            return;
        };
        let id = open.id.clone();
        if open.watch.source == "codex" && std::time::Instant::now() >= open.watch.next_check {
            self.catalog.refresh_segment(&id);
            open.watch.next_check = std::time::Instant::now() + std::time::Duration::from_secs(1);
        }
        let current = self.catalog.get(&id).and_then(|e| {
            if e.record.identity != open.watch.record.identity {
                return Err(STALE);
            }
            Ok(self.catalog.session(e))
        });
        let old = open.watch.session["title"].clone();
        match current.and_then(|session| open.update(session)) {
            Ok(Some(event)) => {
                if old != open.watch.session["title"] {
                    if let Some(title) = open.watch.session["title"].as_str() {
                        self.catalog.retitle(&id, title);
                    }
                    self.events.push(json!({"event":"history.changed","data":{"projectId":open.watch.session["projectId"]}}));
                }
                self.events.push(event);
            }
            Ok(None) => (),
            Err(_) => {
                self.open = None;
                self.originals.clear();
                self.events
                    .push(json!({"event":"session.reset","data":{"sessionId":id}}));
            }
        }
    }
}
