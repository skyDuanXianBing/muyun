//! The foreground process must hold both the writable rollout and its
//! matching writer lock. Startup readers and resume argv are not ownership.
use super::{home, rollout, suffix, valid_id, Identity, Record, ACCOUNT};
use crate::platform::CodexProcess;
#[cfg(unix)]
mod overlap;
mod service;
pub(in crate::history) use service::blank;
use std::{
    collections::HashSet,
    fs::File,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
};

pub(in crate::history) fn resolve(pid: u32, token: u64) -> Option<Record> {
    observe(pid,token,None,None,None).0
}

pub(in crate::history) fn observe(pid:u32, token:u64, window:Option<&str>, hook:Option<&crate::history::Session>,ticket:Option<&str>)->(Option<Record>,bool){
    let (Some(before),Ok(root))=(crate::platform::codex_process(pid,token),home()) else{return (None,false)};
    let rec=if before.service.is_some(){service::record(&root,&before,window,hook,ticket)}
        else {read_record(&root,before.clone(),true)};
    let empty=rec.is_none() && hook.is_none() && before.service.as_ref().is_none_or(|s|s.clients==1)
        && blank(&before,&root).is_some_and(|id|super::current(&root,&id).is_none());
    if (rec.is_some()||empty) && crate::platform::codex_process(pid,token)!=Some(before){return (None,false);}
    (rec,empty)
}
// A writer lock is current-thread evidence before the first rollout.
// It never grants a transcript binding, a positive match, or a write.
#[cfg(unix)]
pub(in crate::history) fn open_match(
    pid: u32,
    token: u64,
    target: &str,
    settled: bool,
    hook: Option<&crate::history::Session>,
    window:Option<&str>,
    ready_by: std::time::Instant,
) -> Option<bool> {
    // The idle screen can precede creation of the initial writer lock.
    // Wait only for the first evidence, never retry a conflicting identity.
    let mut before = crate::platform::codex_process(pid, token)?;
    while settled
        && hook.is_none()
        && before.resume.is_empty()
        && !before.opened.iter().any(|p| {
            p.extension().is_some_and(|ext| ext == "lock") || super::rollout_ids(p).is_some()
        })
    {
        let left = ready_by.checked_duration_since(std::time::Instant::now())?;
        if left.is_zero() {
            return None;
        }
        std::thread::sleep(left.min(std::time::Duration::from_millis(100)));
        before = crate::platform::codex_process(pid, token)?;
    }
    let answer=if before.service.is_some(){
        let home=home().ok()?;
        if let Some(rec)=service::record(&home,&before,window,hook,None){
            if hook.is_some_and(|h|!matches!(h,crate::history::Session::Id(id) if id==&rec.identity.id)){return None;}
            rec.identity.id==target
        }else if !before.opened.iter().any(|p|p.file_stem().is_some_and(|s|s==target)||super::rollout_ids(p).is_some_and(|(id,_)|id==target)) && settled {false}
        else{return None;}
    }else{classify(&home().ok()?, before.clone(), target, settled, hook)?};
    (crate::platform::codex_process(pid, token)? == before).then_some(answer)
}

#[cfg(unix)]
pub(super) fn classify(
    home: &Path,
    evidence: CodexProcess,
    target: &str,
    settled: bool,
    hook: Option<&crate::history::Session>,
) -> Option<bool> {
    let writer = writer_id(home,&evidence)?;
    let agrees = |id: &str| match hook {
        None => true,
        Some(crate::history::Session::Id(h)) => id == h,
        _ => false,
    };
    let rollout = evidence.opened.iter().any(|p| {
        p.starts_with(home.join("sessions")) && p.extension().is_some_and(|v| v == "jsonl")
    });
    if !rollout && evidence.resume.is_empty() {
        return (settled && agrees(writer) && !writer.eq_ignore_ascii_case(target)).then_some(false);
    }
    let id = select(home, evidence)?.identity.id;
    if !agrees(&id) {
        return None;
    }
    // Resume argv alone may be stale after an in-app switch.
    if id == target {
        Some(true)
    } else {
        rollout.then_some(false)
    }
}

pub(in crate::history) fn prediction_record(pid:u32,token:u64)->Option<Record>{
    let before=crate::platform::codex_process(pid,token)?;
    if before.service.as_ref().is_some_and(|s|s.clients!=1||before.opened.len()!=2){return None;}
    let rec=read_record(&home().ok()?,before.clone(),false)?;
    (crate::platform::codex_process(pid,token)?==before).then_some(rec)
}

#[cfg(any(unix,test))]
pub(super) fn select(home: &Path, evidence: CodexProcess) -> Option<Record> {
    read_record(home,evidence,true)
}
fn writer_id<'a>(home:&Path,evidence:&'a CodexProcess)->Option<&'a str>{
    // libproc reports a physical path, even when HOME is an isolated
    // alias. Resolve only the account root, not an arbitrary lock symlink.
    let dir=home.canonicalize().ok()?.join("thread-writer-locks");
    #[cfg(unix)]
    if let Some(writers)=evidence.overlap.as_ref(){
        return overlap::current(home,writers);
    }
    let mut locks=evidence.opened.iter().filter(|p|p.extension().is_some_and(|v|v=="lock"));
    let lock=locks.next()?;
    let id=lock.file_stem()?.to_str()?;
    (locks.next().is_none() && lock.parent()==Some(dir.as_path()) && valid_id(id)).then_some(id)
}

fn read_record(home:&Path,evidence:CodexProcess,title_needed:bool)->Option<Record>{
    let expected=writer_id(home,&evidence)?.to_owned();
    let overlap=evidence.overlap.is_some();
    let root = home.join("sessions");
    if !root.symlink_metadata().ok()?.is_dir() {
        return None;
    }
    let canonical = root.canonicalize().ok()?;
    let files = evidence
        .opened
        .into_iter()
        .filter(|p| {
            (!overlap || super::rollout_ids(p).is_some_and(|(id,_)|id==expected))
                && (p.starts_with(&root) || p.starts_with(&canonical))
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("rollout-") && n.ends_with(".jsonl"))
        })
        .collect::<HashSet<_>>();
    if files.len()!=1{return None;}
    let path=files.into_iter().next()?;
    if super::rollout_ids(&path)?.0!=expected{return None;}
    let (locator, compressed, meta) = rollout(&root, &canonical, &path)?;
    let mut input: Box<dyn Read> = if compressed {
        let mut decoder =
            zstd::stream::read::Decoder::new(File::open(suffix(&locator, ".zst")).ok()?).ok()?;
        decoder.window_log_max(26).ok()?;
        Box::new(decoder)
    } else {
        Box::new(File::open(&locator).ok()?)
    };
    let mut line = vec![];
    BufReader::new((&mut input).take(2 * 1024 * 1024))
        .read_until(b'\n', &mut line)
        .ok()?;
    if !line.ends_with(b"\n") {
        return None;
    }
    let row: serde_json::Value = serde_json::from_slice(&line).ok()?;
    let id = row["payload"]["id"].as_str()?;
    let cwd = PathBuf::from(row["payload"]["cwd"].as_str()?);
    if row["type"] != "session_meta"
        || !cwd.is_absolute()
        || !valid_id(id)
        || expected != id
        || super::rollout_ids(&locator)?.0 != id
    {
        return None;
    }
    let payload=&row["payload"];
    if (!payload["source"].is_null() && !super::user_source(&payload["source"].to_string()))
        || payload["thread_source"].as_str().is_some_and(|v|v!="user")
        || !payload["agent_role"].is_null() {return None;}
    let title = if title_needed {super::readonly::query(home, |db| {
        db.query_row(
            "SELECT substr(name,1,1024),substr(title,1,1024) FROM main.threads WHERE id=?1",
            [id],
            |r| {
                let name = r.get_ref(0)?.as_str().ok().and_then(crate::history::title::name);
                let first = r.get_ref(1)?.as_str().unwrap_or("");
                Ok(name.unwrap_or_else(|| {
                    super::title::live_fallback(super::context::fallback_title(first))
                }))
            },
        )
        .map_err(|_| super::UNAVAILABLE)
    }) }else{ Ok(String::new()) };
    Some(Record {
        identity: Identity {
            account: ACCOUNT.into(),
            id: id.to_owned(),
            locator,
        },
        cwd,
        fingerprint: 0,
        title_pending: title.is_err(),
        title: title.unwrap_or_default(),
        updated_ms: meta
            .modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_millis() as i64,
    })
}
