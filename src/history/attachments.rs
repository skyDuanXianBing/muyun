//! Desktop-only file admission. No caller-defined destination, no shell,
//! no shared clipboard. File IO always runs on a delivery worker.
use super::{delivery::Result, providers::cc101};
use crate::api::schema::TranscriptFile;
use std::{
    collections::hash_map::RandomState,
    fs::{self, File, Metadata},
    hash::BuildHasher,
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

#[cfg(test)]
mod tests;
const EXPIRED: &str = "attachment_expired";
const TYPE: &str = "unsupported_type";
const DENIED: &str = "denied";
const LIMIT: u64 = 20 * 1024 * 1024;

fn directory(p: &Path) -> Result<()> {
    let m = p.symlink_metadata().map_err(|_| EXPIRED)?;
    if !m.is_dir()
        || m.uid() != crate::platform::effective_uid()
        || m.mode() & 0o777 != 0o700
        || p.canonicalize().ok().as_deref() != Some(p)
    {
        return Err(DENIED);
    }
    Ok(())
}
fn random(s: &str) -> bool {
    (6..=96).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}
fn valid_file(m: &Metadata) -> bool {
    m.is_file()
        && m.nlink() == 1
        && m.uid() == crate::platform::effective_uid()
        && m.mode() & 0o777 == 0o600
}
fn open_file(path: &Path) -> Result<File> {
    let f = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| EXPIRED)?;
    if !f.metadata().is_ok_and(|m| valid_file(&m)) {
        return Err(DENIED);
    }
    Ok(f)
}
fn lease(root: &Path) -> Result<()> {
    directory(root)?;
    let lock = open_file(&root.join(".active"))?;
    match lock.try_lock() {
        Err(std::fs::TryLockError::WouldBlock) => Ok(()),
        _ => Err(EXPIRED),
    }
}
fn revision(m: &Metadata) -> (u64, u64, u64, i64, i64) {
    (m.dev(), m.ino(), m.len(), m.ctime(), m.ctime_nsec())
}
struct Pinned {
    path: PathBuf,
    file: File,
    meta: Metadata,
}
impl Pinned {
    fn check(&self) -> Result<()> {
        let now = self.path.symlink_metadata().map_err(|_| EXPIRED)?;
        if !valid_file(&now)
            || revision(&now) != revision(&self.meta)
            || self.path.canonicalize().ok().as_ref() != Some(&self.path)
        {
            return Err(EXPIRED);
        }
        Ok(())
    }
}
fn root() -> Result<PathBuf> {
    Ok(std::env::home_dir()
        .ok_or(DENIED)?
        .join("Library/Caches/local.muyun.desktop/attachments"))
}
fn admit(base: &Path, item: &TranscriptFile) -> Result<Pinned> {
    if item.size > LIMIT {
        return Err("too_large");
    }
    let p = Path::new(&item.path);
    let dir = p.parent().ok_or(DENIED)?;
    if dir.parent() != Some(base)
        || !dir
            .file_name()
            .and_then(|v| v.to_str())
            .and_then(|s| s.strip_prefix("draft-"))
            .is_some_and(random)
        || !p
            .file_stem()
            .and_then(|v| v.to_str())
            .and_then(|s| s.strip_prefix("file-"))
            .is_some_and(random)
    {
        return Err(DENIED);
    }
    if item.name.is_empty()
        || item.name.len() > 255
        || matches!(item.name.as_str(), "." | "..")
        || item.name.contains(['/', '\\'])
        || item.name.chars().any(char::is_control)
    {
        return Err("name_invalid");
    }
    directory(base)?;
    lease(dir)?;
    let mut file = open_file(p)?;
    let meta = file.metadata().map_err(|_| EXPIRED)?;
    if meta.len() != item.size || p.canonicalize().ok().as_deref() != Some(p) {
        return Err(EXPIRED);
    }
    let mut h = [0u8; 16];
    file.read_exact(&mut h).map_err(|_| TYPE)?;
    let valid = match (p.extension().and_then(|s| s.to_str()), item.mime.as_str()) {
        (Some("png"), "image/png") => h.starts_with(b"\x89PNG\r\n\x1a\n") && &h[12..] == b"IHDR",
        (Some("jpg"), "image/jpeg") => h.starts_with(b"\xff\xd8\xff"),
        (Some("webp"), "image/webp") => h.starts_with(b"RIFF") && &h[8..12] == b"WEBP",
        _ => false,
    };
    if !valid {
        return Err(TYPE);
    }
    std::io::Seek::rewind(&mut file).map_err(|_| EXPIRED)?;
    Ok(Pinned {
        path: p.to_owned(),
        file,
        meta,
    })
}

struct Copy(Pinned);
impl Drop for Copy {
    fn drop(&mut self) {
        if self.0.check().is_ok() {
            let _ = fs::remove_file(&self.0.path);
        }
    }
}
fn bridge_copy(dir: &Path, p: &Pinned) -> Result<Copy> {
    let ext = p.path.extension().and_then(|s| s.to_str()).ok_or(TYPE)?;
    let name = format!(
        "muyun-{:016x}{:016x}.{ext}",
        RandomState::new().hash_one(1),
        RandomState::new().hash_one(2)
    );
    let path = dir.join(name);
    let mut file = File::options()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&path)
        .map_err(|_| TYPE)?;
    let written = std::io::copy(&mut (&p.file).take(LIMIT + 1), &mut file)
        .and_then(|n| file.flush().map(|_| n));
    let meta = file.metadata().map_err(|_| TYPE)?;
    let copy = Copy(Pinned { file, path, meta });
    if written.ok() != Some(p.meta.len()) {
        return Err(EXPIRED);
    }
    p.check()?;
    copy.0.check()?;
    Ok(copy)
}

pub(crate) fn supported(source: &str, pid: u32) -> bool {
    match source {
        "codex" => true,
        "cc101" | "claude" => cc101::clipboard(pid).is_ok_and(|(_, path)| directory(&path).is_ok()),
        _ => false,
    }
}

pub(crate) struct Plan {
    inputs: Vec<Pinned>,
    copies: Vec<Copy>,
    parts: Vec<(String, String)>,
    index: usize,
    pi_models: Option<Vec<String>>,
}
impl Plan {
    pub fn new(source: &str, pid: u32, files: &[TranscriptFile], text: &str) -> Result<Self> {
        if files.is_empty()
            || files.len() > 8
            || files
                .iter()
                .try_fold(0u64, |sum, f| sum.checked_add(f.size))
                .is_none_or(|n| n > 4 * LIMIT)
        {
            return Err("too_large");
        }
        let base = root()?;
        let inputs = files
            .iter()
            .map(|f| admit(&base, f))
            .collect::<Result<Vec<_>>>()?;
        let mut parts = vec![];
        let mut copies = vec![];
        let mut pi_models = None;
        match source {
            "pi" => {
                pi_models = Some(crate::agent_control::pi_image_models()?);
                let mut body = files
                    .iter()
                    .map(|f| f.path.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                body.push('\n');
                if text.is_empty() {
                    body.push_str("请用 read 查看图片。")
                } else {
                    body.push_str(text)
                }
                parts.push((body.clone(), body));
            }
            "codex" => {
                let mut body = String::new();
                for (i, f) in files.iter().enumerate() {
                    body.push_str(&format!("[Image #{}] ", i + 1));
                    parts.push((f.path.clone(), body.clone()));
                }
                if !text.is_empty() {
                    body.push_str(text);
                    parts.push((text.into(), body))
                }
            }
            "cc101" | "claude" => {
                let (id, dir) = cc101::clipboard(pid).map_err(|_| TYPE)?;
                directory(&dir)?;
                let mut names = vec![];
                for p in &inputs {
                    let copy = bridge_copy(&dir, p)?;
                    let name = copy
                        .0
                        .path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .ok_or(TYPE)?;
                    names.push((format!("/ccbt/clipboard/{name}"), p.meta.len()));
                    copies.push(copy);
                }
                cc101::visible(&id, &names).map_err(|_| TYPE)?;
                let mut body = names
                    .iter()
                    .map(|(s, _)| format!("@{s}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                if !text.is_empty() {
                    body.push('\n');
                    body.push_str(text)
                }
                parts.push((body.clone(), body));
            }
            _ => return Err(TYPE),
        }
        Ok(Self {
            inputs,
            copies,
            parts,
            index: 0,
            pi_models,
        })
    }
    pub fn permits_screen(&self, screen: &str) -> bool {
        self.pi_models
            .as_ref()
            .is_none_or(|models| crate::agent_control::live::image_allowed(screen, models))
    }
    pub fn verify(&self) -> Result<()> {
        for p in &self.inputs {
            lease(p.path.parent().ok_or(EXPIRED)?)?;
            p.check()?
        }
        for c in &self.copies {
            c.0.check()?
        }
        Ok(())
    }
    // The caller must have observed the exact image prefix being erased,
    // including the native preview. No file or lease is acquired anew.
    pub fn restart_cleared_codex(&mut self) -> Result<()> {
        if self.index == 0 || !self.prior().is_some_and(|s| s.starts_with("[Image #1] ")) {
            return Err(EXPIRED);
        }
        self.verify()?;
        self.index = 0;
        Ok(())
    }
    pub fn next(&mut self) -> bool {
        self.index += 1;
        self.index < self.parts.len()
    }
    pub fn part(&self) -> Option<(&str, &str)> {
        self.parts
            .get(self.index)
            .map(|(p, e)| (p.as_str(), e.as_str()))
    }
    pub fn prior(&self) -> Option<&str> {
        self.index
            .checked_sub(1)
            .and_then(|i| self.parts.get(i))
            .map(|p| p.1.as_str())
    }
    pub fn sent(mut self) {
        // The CLI may open the file asynchronously after reading Enter.
        // Clean up only our pinned copies, or let session teardown win.
        if !self.copies.is_empty() {
            let files = std::mem::take(&mut self.copies);
            let _ = std::thread::Builder::new()
                .name("attachment-expiry".into())
                .spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(120));
                    drop(files);
                });
        }
    }
}
