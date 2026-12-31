//! Follow an exact Codex rollout edge only on reaching the beginning of the
//! current segment. Validate the entire referenced prefix, one line at a time.
use super::*;
use crate::history::providers::codex::{rollout_ids, root_of};
use serde::Deserialize;
#[derive(Deserialize)]
struct Position {
    ordinal: u64,
    #[serde(rename = "type")]
    kind: String,
}
impl Cursor {
    pub(super) fn segment(&mut self, record: &Record) -> Result<()> {
        let locator = &record.identity.locator;
        if self.chain.is_empty() {
            self.chain
                .insert(rollout_ids(locator).ok_or(STALE)?.1.into());
        }
        let base = &self.header["payload"]["history_base"];
        let previous = base["thread_id"].as_str().ok_or(STALE)?;
        let count = base["end_byte_offset"].as_u64().ok_or(STALE)?;
        let expected = self.header["ordinal"].as_u64().ok_or(STALE)?;
        if count == 0
            || expected != base["end_ordinal_exclusive"].as_u64().ok_or(STALE)?
            || self.chain.len() > 16
            || !self.chain.insert(previous.into())
        {
            return Err(STALE);
        }
        let paths = codex::parts::inventory(root_of(locator).ok_or(STALE)?).ok_or(STALE)?;
        let plain = paths.get(previous).and_then(Option::as_ref).ok_or(STALE)?;
        if rollout_ids(plain).ok_or(STALE)?.0 != record.identity.id {
            return Err(STALE);
        }
        let path = if plain
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            plain.with_extension("jsonl.zst")
        } else {
            plain.clone()
        };
        let version = Version::get(&path)?;
        let (floor, h) = header(&path, "codex", record)?;
        let mut ordinal = h["ordinal"].as_u64().ok_or(STALE)?;
        if h["payload"]["history_base"].is_null() && ordinal != 0 {
            return Err(STALE);
        }
        let mut position = floor;
        let mut file =
            BufReader::new(input(&path, floor)?.take(count.checked_sub(floor).ok_or(STALE)?));
        let mut line = Vec::new();
        while position < count {
            line.clear();
            let n = (&mut file)
                .take(LINE + 1)
                .read_until(b'\n', &mut line)
                .map_err(|_| DOWN)? as u64;
            if n > LINE || !line.ends_with(b"\n") {
                return Err(STALE);
            }
            let row: Position = serde_json::from_slice(&line).map_err(|_| STALE)?;
            ordinal = ordinal.checked_add(1).ok_or(STALE)?;
            if row.ordinal != ordinal || row.kind == "session_meta" {
                return Err(STALE);
            }
            position += n;
        }
        if ordinal.checked_add(1) != Some(expected) || Version::get(&path)? != version {
            return Err(STALE);
        }
        self.suffix = Suffix::default();
        self.versions.push(version.clone());
        self.path = path;
        self.floor = floor;
        self.stop = count;
        self.header = h;
        self.born = version.born;
        self.len = version.len;
        self.mtime = version.mtime;
        Ok(())
    }
}
