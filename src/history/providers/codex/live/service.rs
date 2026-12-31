//! A shared daemon's newest lock belongs to *some* client. It need not
//! belong to this TUI. Never apply foreground-only lock ordering across clients.
use super::{read_record,valid_id,CodexProcess,Path,Record};
use super::super::rollout_ids;
use crate::history::Session;

fn lock(path:&Path)->Option<&str>{
    let id=path.file_stem()?.to_str()?;
    (path.extension()?=="lock" && valid_id(id)).then_some(id)
}

fn pair(e:&CodexProcess,id:&str)->Option<CodexProcess>{
    let opened=e.opened.iter().filter(|p|lock(p)==Some(id)||rollout_ids(p).is_some_and(|x|x.0==id)).cloned().collect::<Vec<_>>();
    if opened.len()!=2{return None;}
    Some(CodexProcess{opened,..Default::default()})
}

fn title_matches(record:&Record,window:&str,cwd:&Path)->bool{
    if record.title_pending||record.title.is_empty()||record.cwd!=cwd{return false;}
    let Some(folder)=cwd.file_name().and_then(|s|s.to_str()) else{return false};
    window==record.title || window.strip_suffix(folder).and_then(|s|s.strip_suffix(" | "))==Some(record.title.as_str())
}

pub(super) fn record(home:&Path,e:&CodexProcess,window:Option<&str>,hook:Option<&Session>,ticket:Option<&str>)->Option<Record>{
    let service=e.service.as_ref()?;
    // libproc names physical paths. Resolve the same account directory
    // for SQLite NOFOLLOW too, never follow an individual database link.
    let root=home.canonicalize().ok()?;
    let home=root.as_path();
    if let Some(id)=ticket.filter(|s|valid_id(s)){
        return read_record(home,pair(e,id)?,true);
    }
    if service.clients==1 && e.opened.len()==2 && e.overlap.is_none(){
        let rec=read_record(home,e.clone(),true)?;
        // An old daemon can retain the last writer while the next TUI
        // is connecting. Its startup target may veto, never grant, access.
        if e.resume.iter().any(|id|valid_id(id)&&id!=&rec.identity.id){return None;}
        if e.resume.is_empty() && hook.is_none() &&
            e.opened.iter().find(|p|lock(p).is_some())?.symlink_metadata().ok()?.created().ok()?<service.client_start &&
            !window.is_some_and(|w|title_matches(&rec,w.trim(),&rec.cwd)){return None;}
        return Some(rec);
    }
    let mut hit=None;
    let cwd=crate::platform::pane_process_cwd(service.client)?;
    for id in e.opened.iter().filter_map(|p|lock(p)){
        let Some(one)=pair(e,id) else{continue};
        let Some(record)=read_record(home,one,true) else{continue};
        let corroborated=match hook{
            Some(Session::Id(h))=>h==id,
            Some(_)=>false,
            None=>window.is_some_and(|s|title_matches(&record,s.trim(),&cwd)),
        };
        if corroborated{
            if hit.is_some(){return None;}
            hit=Some(record);
        }
    }
    hit
}

// A newly allocated, empty writer lock is positive evidence. Failure
// to observe a rollout alone (including a detached TUI) is not.
pub(in crate::history) fn blank(e:&CodexProcess,home:&Path)->Option<String>{
    if !e.resume.is_empty(){return None;}
    let root=home.canonicalize().ok()?.join("thread-writer-locks");
    let mut locks=e.opened.iter().filter(|path|path.parent()==Some(&root)&&lock(path).is_some()&&!e.opened.iter().any(|p|rollout_ids(p).map(|v|v.0)==lock(path)));
    let path=locks.next()?;
    if locks.next().is_some(){return None;}
    if let Some(peer)=&e.service{
        if path.symlink_metadata().ok()?.created().ok()?<peer.client_start{return None;}
    }else if e.opened.len()!=1{return None;}
    Some(lock(path)?.to_owned())
}

#[test]
fn shared_writers_do_not_lend_each_other_locks_or_empty_threads() {
    let a="00000000-0000-4000-8000-000000000001";
    let b="00000000-0000-4000-8000-000000000002";
    let lock=|id:&str|std::path::PathBuf::from(format!("/locks/{id}.lock"));
    let file=|id:&str|std::path::PathBuf::from(format!("/sessions/rollout-2026-01-01T00-00-00-{id}.jsonl"));
    let mut e=CodexProcess{opened:vec![file(a),lock(b)],..Default::default()};
    assert!(pair(&e,a).is_none() && pair(&e,b).is_none());
    e.opened.extend([lock(a),file(b)]);
    assert_eq!(pair(&e,a).expect("own pair").opened,vec![file(a),lock(a)]);
    e.opened.push(file(a));
    assert!(pair(&e,a).is_none());
}
