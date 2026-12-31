//! Physical lineage for paginated rollouts. Never use cwd, file mtime or
//! forked_from_id as a prefix selector. Offsets refer to decompressed bytes.
use super::{records, regular, Record, Timeline, Value, MAX_BYTES};
use crate::history::providers::codex::{rollout_ids, root_of};
use std::{
    collections::{HashMap, HashSet},
    io::Read,
    path::{Path, PathBuf},
};

const DEPTH: usize = 16;
const MAX_FILES: usize = 65_536;

pub(in crate::history::reader) fn inventory(
    root: &Path,
) -> Option<HashMap<String, Option<PathBuf>>> {
    let mut dirs = vec![(root.to_owned(), 0)];
    let mut budget = MAX_FILES;
    let mut found = HashMap::new();
    while let Some((dir, depth)) = dirs.pop() {
        if dir.canonicalize().ok()? != dir {
            return None;
        }
        for item in dir.read_dir().ok()? {
            budget = budget.checked_sub(1)?;
            let item = item.ok()?;
            let kind = item.file_type().ok()?;
            let path = item.path();
            if kind.is_dir() && depth < 3 {
                dirs.push((path, depth + 1));
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            let Some((_, id)) = rollout_ids(&path) else {
                continue;
            };
            let plain = if path.extension().is_some_and(|s| s == "zst") {
                path.with_extension("")
            } else {
                path.clone()
            };
            let slot = found
                .entry(id.to_owned())
                .or_insert_with(|| Some(plain.clone()));
            if slot.as_ref() != Some(&plain) {
                *slot = None
            }
        }
    }
    Some(found)
}
fn prefix(path: &Path, n: u64) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    if path
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        let input = regular(&path.with_extension("jsonl.zst")).ok()?;
        let mut z = zstd::stream::read::Decoder::new(input.take(MAX_BYTES)).ok()?;
        z.window_log_max(26).ok()?;
        z.take(n).read_to_end(&mut data).ok()?;
    } else {
        regular(path).ok()?.take(n).read_to_end(&mut data).ok()?;
    }
    (data.len() as u64 == n && data.ends_with(b"\n")).then_some(data)
}

fn collect(record: &Record, header: &Value, total: u64) -> Option<Vec<Vec<u8>>> {
    let path = &record.identity.locator;
    let (_, current) = rollout_ids(path)?;
    let mut seen = HashSet::from([current.to_owned()]);
    let mut remaining = MAX_BYTES.checked_sub(total)?;
    let mut parts = Vec::new();
    let files = inventory(root_of(path)?)?;
    let mut position = header["payload"]["history_base"].clone();
    let mut expected = header["ordinal"].as_u64()?;
    while !position.is_null() {
        let physical = position["thread_id"].as_str()?;
        let count = position["end_byte_offset"].as_u64()?;
        if count == 0
            || position["end_ordinal_exclusive"].as_u64()? != expected
            || parts.len() >= DEPTH
            || !seen.insert(physical.to_owned())
        {
            return None;
        }
        remaining = remaining.checked_sub(count)?;
        let prev = files.get(physical)?.as_ref()?;
        let (logical, _) = rollout_ids(prev)?;
        if logical != record.identity.id {
            return None;
        }
        let data = prefix(prev, count)?;
        let mut lines = records(&data);
        let (pos, first) = lines.next()?.ok()?;
        if pos != 0 || first["type"] != "session_meta" || first["payload"]["id"] != logical {
            return None;
        }
        let start = first["ordinal"].as_u64()?;
        let mut ordinal = start.checked_add(1)?;
        for line in lines {
            let (_, v) = line.ok()?;
            if v["ordinal"].as_u64()? != ordinal || v["type"] == "session_meta" {
                return None;
            }
            ordinal = ordinal.checked_add(1)?;
        }
        if ordinal != expected
            || data.iter().filter(|&&b| b == b'\n').count() as u64 != ordinal - start
        {
            return None;
        }
        expected = start;
        position = first["payload"]["history_base"].clone();
        if position.is_null() && start != 0 {
            return None;
        }
        parts.push(data);
    }
    Some(parts)
}

pub(super) fn preceding(record: &Record, h: &Value, size: u64) -> Timeline {
    let mut history = Timeline::default();
    if h["payload"]["history_base"].is_null() {
        return history;
    }
    if let Some(parts) = collect(record, h, size) {
        let mut good = true;
        for data in parts.into_iter().rev() {
            if super::apply(&mut history, records(&data).skip(1), 0).is_err() {
                good = false;
                break;
            }
        }
        if good {
            return history;
        }
    }
    let mut fallback = Timeline::default();
    fallback.begin("unavailable-prefix", false, None);
    fallback.block(
        serde_json::json!({"type":"notice","text":"部分早期记录缺失或无法核实，仅显示当前记录。"}),
    );
    fallback.split();
    fallback
}
