use super::super::{matching::Ownership, title, Batch, Identity, Provider, Record};
use serde_json::Value;
use std::{
    collections::{hash_map::DefaultHasher, HashMap, HashSet},
    fs::{self, File, Metadata},
    hash::{Hash, Hasher},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

const HEADER: u64 = 16 * 1024;
const FIRST: u64 = 2 * 1024 * 1024;
const TAIL: u64 = 64 * 1024;
const STEP: u64 = 256 * 1024;
// Limit each list candidate to 4 MiB, sharing PASS with the rest of the page.
const LIST_SLICES: usize = 16;
const FILES: usize = 8192;
const PASS: u64 = 32 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Stamp {
    size: u64,
    modified: SystemTime,
    born: Option<SystemTime>,
    #[cfg(unix)]
    file_id: (u64, u64),
}
impl Stamp {
    fn same_file(&self, other: &Self) -> bool {
        #[cfg(unix)]
        if self.file_id != other.file_id {
            return false;
        }
        self.born == other.born
    }
    fn of(m: &Metadata) -> io::Result<Self> {
        Ok(Self {
            size: m.len(),
            modified: m.modified()?,
            born: m.created().ok(),
            #[cfg(unix)]
            file_id: {
                use std::os::unix::fs::MetadataExt;
                (m.dev(), m.ino())
            },
        })
    }
}
struct Header {
    cwd: PathBuf,
    id: String,
    start: i64,
}
struct Detail {
    first: String,
    activity: i64,
    named: Option<String>,
    checked: u64,
    before: u64,
    complete: u64,
}
struct Cached {
    stamp: Stamp,
    header: Option<Header>,
    detail: Option<Detail>,
    hidden: bool,
    first_offset: u64,
    oversize: bool,
    partial: bool,
}
type Candidates = Vec<(PathBuf, Stamp)>;

#[derive(Default)]
pub(in crate::history) struct Pi {
    root: Option<PathBuf>,
    files: HashMap<PathBuf, Cached>,
    live_names: HashMap<PathBuf, (Stamp, String, Detail)>,
}
impl Pi {
    #[cfg(test)]
    pub(in crate::history) fn at(root: PathBuf) -> Self {
        Self {
            root: Some(root),
            ..Default::default()
        }
    }
    fn paths(&self) -> Result<(Candidates, bool), &'static str> {
        let root = self.root_dir()?;
        match root.symlink_metadata() {
            Ok(m) if m.is_dir() => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((vec![], false)),
            _ => return Err("source_unavailable"),
        };
        let root = root.canonicalize().map_err(|_| "source_unavailable")?;
        let mut files = vec![];
        let mut limited = false;
        for (n, dir) in fs::read_dir(&root)
            .map_err(|_| "source_unavailable")?
            .enumerate()
        {
            if n >= FILES {
                limited = true;
                break;
            }
            let dir = dir.map_err(|_| "source_unavailable")?;
            if !dir.file_type().map_err(|_| "source_unavailable")?.is_dir() {
                continue;
            }
            let entries = fs::read_dir(dir.path()).map_err(|_| "source_unavailable")?;
            for entry in entries {
                let entry = entry.map_err(|_| "source_unavailable")?;
                let p = entry.path();
                if p.extension().is_none_or(|e| e != "jsonl") {
                    continue;
                }
                let Ok(m) = p.symlink_metadata() else {
                    limited = true;
                    continue;
                };
                if !m.is_file() {
                    continue;
                }
                if files.len() >= FILES {
                    return Ok((files, true));
                }
                if let Ok(s) = Stamp::of(&m) {
                    files.push((p, s))
                } else {
                    limited = true
                }
            }
        }
        Ok((files, limited))
    }
}
/// Enumeration uses real directories and regular files only. Recheck the path and
/// opened file's stamp before reading; a replaced candidate is retried next scan.
fn open(p: &Path, s: Stamp) -> io::Result<File> {
    if p.canonicalize()? != p || !p.symlink_metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let f = File::open(p)?;
    let m = f.metadata()?;
    if !m.is_file() || Stamp::of(&m)? != s || p.canonicalize()? != p {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(f)
}
pub(in crate::history) fn ms(v: &Value) -> Option<i64> {
    v.as_i64()
        .filter(|m| (100_000_000_000..=99_999_999_999_999).contains(m))
        .or_else(|| {
            let t = OffsetDateTime::parse(v.as_str()?, &Rfc3339).ok()?;
            i64::try_from(t.unix_timestamp_nanos() / 1_000_000).ok()
        })
}
fn header(f: &File) -> Option<Header> {
    let mut line = Vec::new();
    BufReader::new(f.take(HEADER))
        .read_until(b'\n', &mut line)
        .ok()?;
    if line.last() != Some(&b'\n') {
        return None;
    }
    let j: Value = serde_json::from_slice(&line).ok()?;
    if j["type"] != "session" || j["version"] != 3 {
        return None;
    }
    let cwd = PathBuf::from(j["cwd"].as_str()?);
    let id = j["id"].as_str()?;
    if !cwd.is_absolute() || id.is_empty() || id.len() > 256 || id.chars().any(char::is_control) {
        return None;
    }
    Some(Header {
        cwd,
        id: id.into(),
        start: ms(&j["timestamp"]).unwrap_or_default(),
    })
}
fn activity(j: &Value) -> Option<i64> {
    if j["type"] != "message"
        || !matches!(j["message"]["role"].as_str(), Some("user" | "assistant"))
    {
        return None;
    }
    ms(&j["message"]["timestamp"]).or_else(|| ms(&j["timestamp"]))
}
fn named(line: &[u8]) -> Option<Option<String>> {
    if !std::str::from_utf8(line).is_ok_and(|s| s.contains("session_info")) {
        return None;
    }
    let j: Value = serde_json::from_slice(line).ok()?;
    if j["type"] != "session_info" {
        return None;
    }
    Some(title::name(j["name"].as_str()?))
}
enum First {
    User(String),
    Hidden,
    Pending,
    Oversize,
}
fn first(f: &mut File, size: u64, budget: &mut u64, offset: &mut u64) -> io::Result<First> {
    let start = *offset;
    f.seek(SeekFrom::Start(start))?;
    let cap = FIRST.min(size.saturating_sub(start)).min(*budget);
    let mut r = BufReader::new(f.take(cap));
    let mut line = vec![];
    let mut used = 0;
    loop {
        line.clear();
        let n = r.read_until(b'\n', &mut line)?;
        used += n as u64;
        if n == 0 || line.last() != Some(&b'\n') {
            *budget = budget.saturating_sub(used);
            return Ok(if start + cap >= size {
                First::Hidden
            } else if *offset == start && cap == FIRST {
                First::Oversize
            } else {
                First::Pending
            });
        }
        *offset = start + used;
        let Ok(j) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        if j["type"] != "message" || j["message"]["role"] != "user" {
            continue;
        }
        let c = &j["message"]["content"];
        let text = c.as_str().map(str::to_owned).unwrap_or_else(|| {
            c.as_array()
                .into_iter()
                .flatten()
                .filter(|b| b["type"] == "text")
                .filter_map(|b| b["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        });
        *budget = budget.saturating_sub(used);
        return Ok(if title::child(&text) {
            First::Hidden
        } else {
            let (images,body)=title::photo_text(&text);
            First::User(if images>0&&body.is_empty(){"图片".into()}else{title::first_sentence(body)})
        });
    }
}
// Use only the verified descriptor and the current branch's latest hint.
// A missing parent, partial write or tail outside the budget is not evidence.
fn recent_hint(file:&mut File,size:u64)->Option<String>{
    let start=size.saturating_sub(TAIL);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut buf=Vec::new();
    file.take(TAIL+1).read_to_end(&mut buf).ok()?;
    if buf.len() as u64!=size-start || !buf.ends_with(b"\n"){return None}
    let data=if start==0{&buf[..]}else{&buf[buf.iter().position(|b|*b==b'\n')?+1..]};
    let mut parent:Option<String>=None;
    for line in data.rsplit(|b|*b==b'\n').filter(|l|!l.is_empty()){
        let row:Value=serde_json::from_slice(line).ok()?;
        if parent.as_ref().is_some_and(|id|row["id"]!=*id){continue}
        if row["type"]=="custom" && row["customType"]=="prompt-suggest/v1"{
            return row["data"]["text"].as_str().filter(|s|!s.trim().is_empty()).map(str::to_owned);
        }
        if row["type"]=="message" && row["message"]["role"]=="user"{return None}
        parent=Some(row["parentId"].as_str()?.to_owned());
    }
    None
}

/// Read complete JSONL records only. Discard an initial fragment and retain the
/// last complete newline offset for append. Window buffers never enter the cache.
fn tail(f: &mut File, size: u64) -> io::Result<(Option<Option<String>>, Option<i64>, u64)> {
    let start = size.saturating_sub(TAIL);
    f.seek(SeekFrom::Start(start.saturating_sub(1)))?;
    let mut data = Vec::new();
    f.take(TAIL + 1).read_to_end(&mut data)?;
    let base = start.saturating_sub(1);
    let Some(end) = data.iter().rposition(|b| *b == b'\n') else {
        // A giant trailing fragment can hide the preceding complete records.
        // Reverse refinement skips it in bounded slices instead of declaring no name.
        return Ok((None, None, size));
    };
    let begin = if start > 0 {
        data.iter()
            .position(|b| *b == b'\n')
            .map_or(end + 1, |i| i + 1)
    } else {
        0
    };
    let mut name = None;
    let mut time = None;
    if begin <= end {
        for line in data[begin..end].rsplit(|b| *b == b'\n') {
            if name.is_none() {
                name = named(line)
            }
            if time.is_none() {
                time = serde_json::from_slice(line)
                    .ok()
                    .as_ref()
                    .and_then(activity)
            }
            if name.is_some() && time.is_some() {
                break;
            }
        }
    }
    Ok((name, time, base + end as u64 + 1))
}
/// Search newest first. An ordinary record crossing a slice boundary is reread
/// in full on the next slice. Never cache raw bytes between scans.
fn refine(f: &mut File, d: &mut Detail, budget: &mut u64) -> io::Result<()> {
    let size = (d.before.saturating_sub(d.checked)).min(STEP).min(*budget);
    if size == 0 {
        return Ok(());
    }
    let from = d.before - size;
    let base = from.saturating_sub(u64::from(from > d.checked));
    f.seek(SeekFrom::Start(base))?;
    let mut bytes = Vec::new();
    f.take(d.before - base).read_to_end(&mut bytes)?;
    *budget = budget.saturating_sub(d.before - base);
    let begin = if from == d.checked {
        0
    } else {
        bytes
            .iter()
            .position(|b| *b == b'\n')
            .map_or(bytes.len(), |i| i + 1)
    };
    if let Some(end) = bytes
        .iter()
        .rposition(|b| *b == b'\n')
        .filter(|i| *i >= begin)
    {
        for line in bytes[begin..end].rsplit(|b| *b == b'\n') {
            if let Some(name) = named(line) {
                d.named = name;
                d.checked = d.complete;
                return Ok(());
            }
        }
    }
    // No complete line: advance over a huge record in bounded pieces.
    let boundary = base + begin as u64;
    d.before = if boundary < d.before {
        boundary.max(from)
    } else {
        from
    };
    if d.before <= d.checked {
        d.checked = d.complete
    }
    Ok(())
}

impl Provider for Pi {
    fn name(&self) -> &'static str {
        "pi"
    }
    fn supports_probe(&self) -> bool {
        true
    }
    fn probe(
        &mut self,
        probe: &crate::history::active::Probe,
    ) -> Result<Option<Record>, &'static str> {
        use crate::history::active::Probe;
        let session = match probe {
            Probe::Path(path) => super::super::Session::Path(path.clone()),
            Probe::Id(id) => super::super::Session::Id(id.clone()),
            Probe::Process { .. } => return Ok(None),
        };
        self.live_record(&session).ok_or("source_unavailable").map(Some)
    }
    fn scan(&mut self, owner: &Ownership, depth: usize) -> Result<Batch, &'static str> {
        let (paths, limited) = self.paths()?;
        self.read_paths(paths, limited, depth, |cwd| owner.contains(cwd))
    }
}

pub(in crate::history) fn verify(
    id: &Identity,
    fingerprint: u64,
    cwd: &Path,
) -> Result<(), &'static str> {
    let stamp = id
        .locator
        .symlink_metadata()
        .and_then(|m| Stamp::of(&m))
        .map_err(|_| "history_stale")?;
    let mut hash = DefaultHasher::new();
    stamp.hash(&mut hash);
    if hash.finish() != fingerprint {
        return Err("history_stale");
    }
    let file = open(&id.locator, stamp).map_err(|_| "history_stale")?;
    header(&file)
        .filter(|h| h.id == id.id && h.cwd == cwd)
        .map(|_| ())
        .ok_or("history_stale")
}
pub(in crate::history) fn resume_argv(
    identity: &Identity,
) -> Result<Vec<std::ffi::OsString>, &'static str> {
    if identity.account != "pi" || !identity.locator.is_absolute() {
        return Err("history_stale");
    }
    Ok(vec![
        "pi".into(),
        "--session".into(),
        identity.locator.clone().into_os_string(),
    ])
}

impl Pi {
    fn root_dir(&self) -> Result<PathBuf, &'static str> {
        self.root
            .clone()
            .or_else(|| std::env::home_dir().map(|p| p.join(".pi/agent/sessions")))
            .ok_or("source_unavailable")
    }
    /// Active panes may be assigned tasks or use a checkout nested below the
    /// workspace. Their trusted hook reference, not list membership, owns them.
    pub(in crate::history) fn live_record(
        &mut self,
        reference: &super::super::Session,
    ) -> Option<Record> {
        let (mut record, mut file, stamp) = self.resolve_record(reference)?;
        let path = &record.identity.locator;
        if self.live_names.len() >= 256 && !self.live_names.contains_key(path) {
            self.live_names.clear();
        }
        let previous = self.live_names.remove(path).filter(|(old, id, _)| {
            id == &record.identity.id && (*old == stamp ||
                (old.born == stamp.born && old.size < stamp.size))
        });
        let (old, mut detail) = match previous {
            Some((old, _, d)) => (Some(old), d),
            None => (None, Detail {
                first: String::new(), activity: 0, named: None, checked: 0, before: 0, complete: 0,
            }),
        };
        // Unlike list membership, a verified live name does not require a
        // first user message. Never project a delegated prompt as its title.
        if old != Some(stamp) {
            let (name, _, end) = tail(&mut file, stamp.size).ok()?;
            // If the entire append was covered by the tail, don't restart
            // an unfinished search every time a busy session grows.
            let covered = old.is_some() && stamp.size.saturating_sub(detail.complete) < TAIL;
            if let Some(name) = name {
                detail.named = name;
                detail.checked = end;
            } else if covered && detail.checked == detail.complete {
                detail.checked = end;
            }
            if !covered || detail.checked == end {
                detail.before = end;
            }
            detail.complete = end;
        }
        // Keep only offsets and sanitized metadata. Continue an unfinished
        // reverse search on the next poll, never loading the transcript.
        let was_pending = detail.checked < detail.complete;
        let mut budget = 16 * 1024 * 1024;
        while detail.checked < detail.complete && budget > 0 {
            refine(&mut file, &mut detail, &mut budget).ok()?;
        }
        record.title_pending = detail.checked < detail.complete;
        if !record.title_pending && detail.named.is_none() && detail.first.is_empty()
            && (old != Some(stamp) || was_pending) {
            let mut offset = 0;
            let mut head_budget = FIRST;
            if let First::User(text) = first(&mut file, stamp.size, &mut head_budget, &mut offset).ok()? {
                detail.first = text;
            }
        }
        record.title = detail.named.clone()
            .unwrap_or_else(|| title::live_fallback(detail.first.clone()));
        self.live_names.insert(path.clone(), (stamp, record.identity.id.clone(), detail));
        Some(record)
    }
    #[cfg(unix)]
    pub(in crate::history) fn submission_record(
        &self, reference: &super::super::Session, hint: &mut Option<String>,
    ) -> Option<Record> {
        let (record, mut file, stamp) = self.resolve_record(reference)?;
        *hint = recent_hint(&mut file, stamp.size);
        Some(record)
    }
    fn resolve_record(&self, reference: &super::super::Session) -> Option<(Record, File, Stamp)> {
        let root = self.root_dir().ok()?.canonicalize().ok()?;
        let (path, stamp) = match reference {
            super::super::Session::Path(p) => {
                let m = p.symlink_metadata().ok()?;
                if !m.is_file() || !p.parent()?.symlink_metadata().ok()?.is_dir() {
                    return None;
                }
                (p.canonicalize().ok()?, Stamp::of(&m).ok()?)
            }
            super::super::Session::Id(id) => {
                let (paths, limited) = self.paths().ok()?;
                if limited {
                    return None;
                }
                let mut hits = paths.into_iter().filter(|(p, s)| {
                    open(p, *s)
                        .ok()
                        .and_then(|f| header(&f))
                        .is_some_and(|h| h.id == *id)
                });
                let hit = hits.next()?;
                if hits.next().is_some() {
                    return None;
                }
                hit
            }
        };
        if path.parent()?.parent()? != root || path.extension()? != "jsonl" {
            return None;
        }
        let file = open(&path, stamp).ok()?;
        let h = header(&file)?;
        let mut hasher = DefaultHasher::new();
        stamp.hash(&mut hasher);
        Some((Record {
            identity: Identity {
                account: "pi".into(),
                id: h.id,
                locator: path,
            },
            cwd: h.cwd,
            title: String::new(),
            title_pending: false,
            updated_ms: stamp.modified.duration_since(UNIX_EPOCH).ok()?.as_millis() as i64,
            fingerprint: hasher.finish(),
        }, file, stamp))
    }
    fn read_paths(
        &mut self,
        mut paths: Candidates,
        limited: bool,
        depth: usize,
        contains: impl Fn(&Path) -> bool,
    ) -> Result<Batch, &'static str> {
        let mut batch = Batch {
            limited,
            ..Default::default()
        };
        if !limited {
            let alive: HashSet<_> = paths.iter().map(|(p, _)| p).collect();
            self.files.retain(|p, _| alive.contains(p));
        }
        paths.sort_by(|a, b| b.1.modified.cmp(&a.1.modified).then_with(|| a.0.cmp(&b.0)));
        let mut ownership = HashMap::new();
        let mut candidates = Vec::new();
        let mut budget = PASS;
        for (path, stamp) in paths {
            if self.files.len() >= FILES && !self.files.contains_key(&path) {
                batch.limited = true;
                continue;
            }
            if self.files.get(&path).is_none_or(|c| c.stamp != stamp) {
                if budget < HEADER {
                    batch.refining = true;
                    continue;
                }
                let Ok(f) = open(&path, stamp) else {
                    batch.limited = true;
                    continue;
                };
                let h = header(&f);
                budget -= HEADER.min(stamp.size);
                let prev = self.files.remove(&path);
                let keep = prev.filter(|c| {
                    stamp.size > c.stamp.size
                        && c.stamp.same_file(&stamp)
                        && h.as_ref()
                            .zip(c.header.as_ref())
                            .is_some_and(|(a, b)| a.id == b.id && a.cwd == b.cwd)
                });
                let detail = keep.and_then(|c| c.detail);
                // A previously empty/partial file can acquire its first user message.
                let hidden = false;
                self.files.insert(
                    path.clone(),
                    Cached {
                        stamp,
                        header: h,
                        detail,
                        hidden,
                        first_offset: 0,
                        oversize: false,
                        partial: true,
                    },
                );
            }
            let Some(c) = self.files.get_mut(&path) else {
                continue;
            };
            let Some(h) = &c.header else { continue };
            if c.hidden
                || !*ownership
                    .entry(h.cwd.clone())
                    .or_insert_with(|| contains(&h.cwd))
            {
                continue;
            }
            if c.oversize {
                batch.limited = true;
                continue;
            }
            if c.partial {
                if budget < TAIL {
                    batch.refining = true;
                    continue;
                }
                let Ok(mut f) = open(&path, stamp) else {
                    batch.limited = true;
                    continue;
                };
                let fallback = stamp
                    .modified
                    .duration_since(UNIX_EPOCH)
                    .ok()
                    .and_then(|d| d.as_millis().try_into().ok())
                    .unwrap_or(h.start);
                if c.detail.is_none() {
                    match first(&mut f, stamp.size, &mut budget, &mut c.first_offset) {
                        Ok(First::User(first)) => {
                            c.detail = Some(Detail {
                                first,
                                activity: fallback,
                                named: None,
                                checked: 0,
                                before: 0,
                                complete: 0,
                            })
                        }
                        Ok(First::Hidden) => {
                            c.hidden = true;
                            continue;
                        }
                        Ok(First::Pending) => {
                            batch.refining = true;
                            continue;
                        }
                        Ok(First::Oversize) => {
                            c.oversize = true;
                            batch.limited = true;
                            continue;
                        }
                        Err(_) => {
                            batch.limited = true;
                            continue;
                        }
                    }
                }
                let Some(d) = &mut c.detail else { continue };
                let Ok((n, t, complete)) = tail(&mut f, stamp.size) else {
                    batch.limited = true;
                    continue;
                };
                budget = budget.saturating_sub(TAIL.min(stamp.size));
                if let Some(n) = n {
                    d.named = n;
                    d.checked = complete
                } else if stamp.size <= TAIL {
                    d.named = None;
                    d.checked = complete
                }
                d.complete = complete;
                d.before = complete;
                if let Some(t) = t {
                    d.activity = t
                }
                c.partial = false;
            }
            if let Some(d) = &c.detail {
                candidates.push((d.activity, path))
            }
        }
        candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        // Include tied timestamps at the page boundary: public opaque keys break ties.
        let threshold = candidates
            .get(depth.saturating_sub(1))
            .map_or(i64::MIN, |v| v.0);
        for (activity, path) in candidates {
            let Some(c) = self.files.get_mut(&path) else {
                continue;
            };
            let (Some(h), Some(d)) = (&c.header, &mut c.detail) else {
                continue;
            };
            if activity >= threshold && d.checked < d.complete {
                if let Ok(mut f) = open(&path, c.stamp) {
                    for _ in 0..LIST_SLICES {
                        if budget == 0 || d.checked >= d.complete {
                            break;
                        }
                        if refine(&mut f, d, &mut budget).is_err() {
                            batch.limited = true;
                            break;
                        }
                    }
                } else {
                    batch.limited = true
                }
                batch.refining |= d.checked < d.complete;
            }
            let mut hash = DefaultHasher::new();
            c.stamp.hash(&mut hash);
            batch.records.push(Record {
                identity: Identity {
                    account: "pi".into(),
                    id: h.id.clone(),
                    locator: path,
                },
                cwd: h.cwd.clone(),
                fingerprint: hash.finish(),
                title_pending: d.checked < d.complete,
                title: d.named.clone().unwrap_or_else(|| d.first.clone()),
                updated_ms: d.activity,
            });
        }
        Ok(batch)
    }
}
