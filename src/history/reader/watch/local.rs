//! Local JSONL cursor. Seek backward over complete lines only. A zstd stream
//! has no seek table: retain a bounded suffix, replay for earlier ranges.
use super::{pages::Row, *};
use std::{
    fs::File,
    io::{BufRead, BufReader},
};
const CHUNK: u64 = 256 * 1024;
const LINE: u64 = 16 * 1024 * 1024;

pub(super) fn edges(mut file: File, len: u64) -> Result<(Vec<u8>, Vec<u8>)> {
    let mut first = vec![0; len.min(4096) as usize];
    file.read_exact(&mut first).map_err(|_| STALE)?;
    file.seek(SeekFrom::Start(len.saturating_sub(4096)))
        .map_err(|_| DOWN)?;
    let mut tail = vec![0; first.len()];
    file.read_exact(&mut tail).map_err(|_| STALE)?;
    Ok((first, tail))
}
pub(super) fn input(path: &Path, offset: u64) -> Result<Box<dyn Read>> {
    let mut file = regular(path)?;
    if path.extension().is_some_and(|s| s == "zst") {
        let mut decoder = zstd::stream::read::Decoder::new(file).map_err(|_| DOWN)?;
        decoder.window_log_max(26).map_err(|_| DOWN)?;
        if std::io::copy(&mut (&mut decoder).take(offset), &mut std::io::sink())
            .map_err(|_| DOWN)?
            != offset
        {
            return Err(STALE);
        }
        Ok(Box::new(decoder))
    } else {
        file.seek(SeekFrom::Start(offset)).map_err(|_| DOWN)?;
        Ok(Box::new(file))
    }
}
pub(super) fn header(path: &Path, source: &str, record: &Record) -> Result<(u64, Value)> {
    let mut line = Vec::new();
    BufReader::new(input(path, 0)?.take(2 * 1024 * 1024))
        .read_until(b'\n', &mut line)
        .map_err(|_| DOWN)?;
    if !line.ends_with(b"\n") {
        return Err(STALE);
    }
    let h: Value = serde_json::from_slice(&line).map_err(|_| STALE)?;
    let item = if source == "pi" {
        if h["type"] != "session" || h["version"] != 3 {
            return Err(STALE);
        }
        &h
    } else {
        if h["type"] != "session_meta" {
            return Err(STALE);
        }
        &h["payload"]
    };
    if item["id"] != record.identity.id
        || item["cwd"].as_str().map(Path::new) != Some(record.cwd.as_path())
    {
        return Err(STALE);
    }
    Ok((line.len() as u64, h))
}
// A zstd frame is forward-only. During the mandatory decode to EOF keep
// the last window, then seek backward in memory. A miss replays up to that
// earlier offset, not once per chunk, and never writes transcript data.
#[derive(Default)]
struct Suffix {
    ring: Vec<u8>,
    end: u64,
}
impl Suffix {
    fn fill(&mut self, path: &Path, limit: u64) -> Result<u64> {
        let mut stream = input(path, 0)?.take(limit);
        let size = LINE as usize + CHUNK as usize;
        self.ring.resize(size, 0);
        self.end = 0;
        loop {
            let start = (self.end % size as u64) as usize;
            let n = stream.read(&mut self.ring[start..]).map_err(|_| DOWN)?;
            if n == 0 {
                return Ok(self.end);
            }
            self.end += n as u64;
        }
    }
    fn range(&mut self, path: &Path, lo: u64, end: u64) -> Result<Vec<u8>> {
        let mut data = vec![0; (end - lo) as usize];
        if path.extension().is_none_or(|s| s != "zst") {
            input(path, lo)?.read_exact(&mut data).map_err(|_| STALE)?;
            return Ok(data);
        }
        let retained = self.end.saturating_sub(self.ring.len() as u64);
        if (lo < retained || end > self.end) && self.fill(path, end)? != end {
            return Err(STALE);
        }
        let at = (lo % self.ring.len() as u64) as usize;
        let (first, rest) = data.split_at_mut((self.ring.len() - at).min((end - lo) as usize));
        first.copy_from_slice(&self.ring[at..at + first.len()]);
        rest.copy_from_slice(&self.ring[..rest.len()]);
        Ok(data)
    }
}
// Return a line-aligned suffix, extending only for a single crossing line.
fn chunk(path: &Path, floor: u64, end: u64, suffix: &mut Suffix) -> Result<(u64, Vec<u8>)> {
    let mut n = CHUNK;
    loop {
        let start = end.saturating_sub(n).max(floor);
        let mut data = suffix.range(path, start, end)?;
        if start == floor {
            return Ok((start, data));
        }
        if let Some(i) = data[..data.len().saturating_sub(1)]
            .iter()
            .position(|b| *b == b'\n')
        {
            data.drain(..=i);
            return Ok((start + i as u64 + 1, data));
        }
        if n > LINE {
            return Err(LARGE);
        }
        n = (n * 2).min(LINE + 1);
    }
}

enum Parent {
    Next,
    Id(String),
    Root,
}
pub(super) struct Cursor {
    source: &'static str,
    path: PathBuf,
    born: Option<SystemTime>,
    len: u64,
    mtime: SystemTime,
    floor: u64,
    stop: u64,
    parent: Parent,
    suffix: Suffix,
    header: Value,
    chain: std::collections::HashSet<String>,
    pub(super) missing_prefix: bool,
    pub(super) versions: Vec<Version>,
}
impl Cursor {
    pub(super) fn new(
        version: &Version,
        record: &Record,
        source: &'static str,
        partial: &mut Vec<u8>,
    ) -> Result<Self> {
        let path = &version.path;
        let (floor, header) = header(path, source, record)?;
        let mut suffix = Suffix::default();
        let n = if path.extension().is_some_and(|s| s == "zst") {
            suffix.fill(path, u64::MAX)?
        } else {
            version.len
        };
        if n < floor {
            return Err(STALE);
        }
        let mut stop = n;
        if n > floor && suffix.range(path, n - 1, n)? != b"\n" {
            let (start, bytes) = chunk(path, floor, n, &mut suffix)?;
            let end = complete(&bytes);
            partial.extend_from_slice(&bytes[end..]);
            stop = start + end as u64;
        }
        Ok(Self {
            source,
            path: path.clone(),
            born: version.born,
            len: version.len,
            mtime: version.mtime,
            floor,
            stop,
            parent: Parent::Next,
            suffix,
            header,
            chain: Default::default(),
            missing_prefix: false,
            versions: vec![version.clone()],
        })
    }
    pub(super) fn end(&self) -> usize {
        self.stop as usize
    }
    pub(super) fn more(&self) -> bool {
        (self.stop > self.floor && !matches!(self.parent, Parent::Root))
            || (self.source == "codex" && !self.header["payload"]["history_base"].is_null())
    }
    pub(super) fn previous(&mut self, record: &Record) -> Result<Vec<Row>> {
        if self.stop == self.floor {
            if self.segment(record).is_err() {
                self.header = Value::Null;
                self.missing_prefix = true;
                return Ok(Vec::new());
            }
            if self.stop == self.floor {
                return Ok(Vec::new());
            }
        }
        let now = Version::get(&self.path)?;
        if now.born != self.born
            || now.len < self.len
            || (now.len == self.len && now.mtime != self.mtime)
        {
            return Err(STALE);
        }
        let (start, data) = chunk(&self.path, self.floor, self.stop, &mut self.suffix)?;
        if !data.ends_with(b"\n") {
            return Err(STALE);
        }
        let mut rows = Vec::new();
        let mut end = data.len();
        while end > 0 {
            let lo = data[..end - 1]
                .iter()
                .rposition(|b| *b == b'\n')
                .map_or(0, |i| i + 1);
            let line = &data[lo..end];
            end = lo;
            if line.len() as u64 > LINE {
                return Err(LARGE);
            }
            let Ok(mut row) = serde_json::from_slice::<Value>(line) else {
                continue;
            };
            if self.source == "pi" {
                if row["type"] == "session" {
                    return Err(STALE);
                }
                let Some(id) = row["id"]
                    .as_str()
                    .filter(|id| !id.is_empty() && id.len() < 512)
                else {
                    continue;
                };
                match &self.parent {
                    Parent::Root => break,
                    Parent::Id(wanted) if wanted != id => continue,
                    _ => (),
                }
                self.parent = match row.get("parentId") {
                    None => Parent::Next,
                    Some(Value::Null) => Parent::Root,
                    Some(Value::String(id)) => Parent::Id(id.clone()),
                    _ => return Err(STALE),
                };
            } else if row["type"] == "session_meta" {
                return Err(STALE);
            }
            super::original::prepare(&mut row, line, self.versions.len() - 1);
            project(&mut row);
            rows.push((start as usize + lo, row));
        }
        self.stop = start;
        if self.stop == self.floor && matches!(self.parent, Parent::Id(_)) {
            return Err(STALE);
        }
        rows.reverse();
        Ok(rows)
    }
}
mod segment;
pub(super) fn project(row: &mut Value) {
    let (item, key) = if row["type"] == "message" && row["message"]["role"] == "toolResult" {
        (&mut row["message"], "content")
    } else if matches!(row["type"].as_str(), Some("event_msg" | "response_item")) {
        let v = if row["payload"]["type"] == "item_completed" {
            &mut row["payload"]["item"]
        } else {
            &mut row["payload"]
        };
        let key = if v["aggregated_output"].is_null() {
            "output"
        } else {
            "aggregated_output"
        };
        (v, key)
    } else {
        (&mut Value::Null, "")
    };
    if !key.is_empty() && !item[key].is_null() {
        let output = super::super::timeline::text(&item[key]);
        if output.len() > 20480 {
            item["originalBytes"] = output.len().into();
            item[key] = output[..output.floor_char_boundary(20480)].into();
        }
    }
    fn compact(value: &mut Value) {
        match value {
            Value::Array(items) => {
                for item in items {
                    compact(item)
                }
            }
            Value::Object(fields) => {
                if matches!(
                    fields.get("type").and_then(Value::as_str),
                    Some("image" | "input_image" | "Image" | "LocalImage" | "local_image")
                ) {
                    let bytes = super::original::encoded(fields).map(super::original::size);
                    fields.retain(|k, _| k == "type");
                    if let Some(n) = bytes {
                        fields.insert("originalBytes".into(), n.into());
                    }
                    return;
                }
                for value in fields.values_mut() {
                    compact(value)
                }
            }
            _ => (),
        }
    }
    compact(row);
}
