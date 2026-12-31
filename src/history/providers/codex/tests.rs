use super::*;
use rusqlite::params;
use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Child, Command, Stdio},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

const TABLE: &str = "CREATE TABLE threads(id TEXT PRIMARY KEY, cwd TEXT, name TEXT, title TEXT, rollout_path TEXT, recency_at_ms INTEGER, updated_at_ms INTEGER, updated_at INTEGER, source TEXT, thread_source TEXT, archived INTEGER, agent_role TEXT)";
const NOW: i64 = 1_700_000_000_000;
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "codex-history-%23-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&p).unwrap();
        let p = p.canonicalize().unwrap();
        fs::create_dir(p.join("sessions")).unwrap();
        fs::create_dir(p.join("project")).unwrap();
        let f = Self(p);
        f.db().execute_batch(TABLE).unwrap();
        f
    }
    fn db(&self) -> Connection {
        Connection::open(self.0.join("state_5.sqlite")).unwrap()
    }
    fn insert(&self, db: &Connection, n: usize, form: &str) -> PathBuf {
        let id = format!("00000000-0000-4000-8000-{n:012x}");
        let p = self.0.join("sessions").join(format!("rollout-{id}.jsonl"));
        let zst = suffix(&p, ".zst");
        if matches!(form, "plain" | "both") {
            fs::write(&p, b"not JSON").unwrap();
        }
        if matches!(form, "compressed" | "both" | "explicit") {
            fs::write(&zst, b"not zstd").unwrap();
        }
        let stored = if form == "explicit" { &zst } else { &p };
        db.execute(
            "INSERT INTO threads VALUES (?1,?2,'/named',?3,?4,?5,?6,?7,'cli','user',0,NULL)",
            params![
                id,
                self.0.join("project").to_str(),
                format!("$ ls\n/ask /tmp/path Find the answer. {}", "x".repeat(8000)),
                stored.to_str(),
                NOW,
                NOW + 10,
                NOW / 1000 + 1
            ],
        )
        .unwrap();
        p
    }
    fn scan(&self) -> Result<Batch, &'static str> {
        scan(&self.0, |cwd| cwd == self.0.join("project"))
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn live_rollout_has_priority_and_requires_unique_evidence() {
    use crate::platform::CodexProcess;
    let fixture = Fixture::new();
    let (a, b) = {
        let db = fixture.db();
        (
            fixture.insert(&db, 1, "plain"),
            fixture.insert(&db, 2, "plain"),
        )
    };
    let ids = [1, 2].map(|n| format!("00000000-0000-4000-8000-{n:012x}"));
    for (path, id) in [(&a, &ids[0]), (&b, &ids[1])] {
        let header = serde_json::json!({"type":"session_meta","payload":{"id":id,"cwd":fixture.0.join("project")}});
        fs::write(path, format!("{header}\n")).unwrap();
    }
    let lock=|id:&str|fixture.0.join("thread-writer-locks").join(format!("{id}.lock"));
    let live_title = || {
        let record = live::select(&fixture.0, CodexProcess {
            opened: vec![a.clone(),lock(&ids[0])], resume: vec![],overlap:None,service:None,
        }).unwrap();
        assert!(!record.title_pending);
        record.title
    };
    assert_eq!(live_title(), "/named");
    fixture.db().execute("UPDATE threads SET name=NULL WHERE id=?1", [&ids[0]]).unwrap();
    assert_eq!(live_title(), "Find the answer.");
    let pick = |opened, resume| {
        live::select(&fixture.0, CodexProcess { opened, resume, overlap:None,service:None }).map(|r| r.identity.locator)
    };
    // A stale resume argument cannot override a verified in-app switch.
    assert_eq!(pick(vec![b.clone(),lock(&ids[1])], vec![ids[0].clone()]), Some(b.clone()));
    assert_eq!(pick(vec![b.clone()], vec![ids[1].clone()]), None);
    assert_eq!(pick(vec![b.clone(),lock(&ids[0])], vec![]), None);
    assert_eq!(pick(vec![b.clone(),lock(&ids[0]),lock(&ids[1])], vec![]), None);
    assert_eq!(pick(vec![], vec![ids[0].clone()]), None);
    assert_eq!(pick(vec![lock(&ids[0])], vec![ids[0].clone()]), None);
    assert_eq!(pick(vec![a.clone(),b,lock(&ids[0])], vec![ids[0].clone()]), None);
    assert_eq!(pick(vec![], vec!["--last".into()]), None);
    let segment = a.with_file_name(format!(
        "rollout-2026-12-30T00-00-00-{}_{}.jsonl",
        ids[0], ids[1]
    ));
    fs::copy(&a, &segment).unwrap();
    fixture
        .db()
        .execute(
            "UPDATE threads SET rollout_path=?1 WHERE id=?2",
            params![segment.to_str(), ids[0]],
        )
        .unwrap();
    assert_eq!(current(&fixture.0,&ids[0]),Some(segment.clone()));
    assert_eq!(pick(vec![segment.clone(),lock(&ids[0])],vec![]),Some(segment.clone()));
    assert_eq!(pick(vec![segment.clone(),lock(&ids[1])],vec![]),None);
    assert_eq!(pick(vec![a.clone(),lock(&ids[0])], vec![ids[0].clone()]), Some(a.clone()));
    assert_eq!(fixture.scan().unwrap().records.len(), 2);
    fs::write(&segment, b"{}\n").unwrap();
    fs::write(a, b"{}\n").unwrap();
    assert_eq!(pick(vec![segment,lock(&ids[0])], vec![ids[0].clone()]), None);
}

#[test]
#[cfg(unix)]
fn writer_lock_only_excludes_an_unambiguous_distinct_thread() {
    let f = Fixture::new();
    let a = "00000000-0000-4000-8000-000000000001";
    let b = "00000000-0000-4000-8000-000000000002";
    let lock = |id: &str| f.0.join("thread-writer-locks").join(format!("{id}.lock"));
    let reported = crate::history::Session::Id(a.into());
    let check = |opened, settled, hook| {
        live::classify(
            &f.0,
            crate::platform::CodexProcess {
                opened,
                resume: vec![],
                overlap:None,service:None,
            },
            a,
            settled,
            hook,
        )
    };
    assert_eq!(check(vec![lock(b)], true, None), Some(false));
    assert_eq!(check(vec![lock(b)], false, None), None);
    assert_eq!(check(vec![lock(a)], true, None), None);
    assert_eq!(check(vec![lock(a), lock(b)], true, None), None);
    assert_eq!(check(vec![lock(b)], true, Some(&reported)), None);
    assert_eq!(check(vec![lock("bad")], true, None), None);
    assert_eq!(check(vec![f.0.join(format!("{b}.lock"))], true, None), None);
    assert_eq!(check(vec![], true, None), None);
}
#[test]
fn private_index_filters_before_returning_and_never_reads_transcripts() {
    let f = Fixture::new();
    let db = f.db();
    for (n, form) in [
        "plain",
        "compressed",
        "both",
        "explicit",
        "missing",
        "plain",
        "plain",
        "plain",
        "plain",
        "plain",
        "plain",
        "plain",
    ]
    .iter()
    .enumerate()
    {
        f.insert(&db, n, form);
    }
    db.execute_batch("UPDATE threads SET name=' \t' WHERE rowid=2; UPDATE threads SET recency_at_ms=-1 WHERE rowid=3; UPDATE threads SET name=NULL,recency_at_ms=1700000000,updated_at_ms=NULL WHERE rowid=4; UPDATE threads SET archived=1 WHERE rowid=6; UPDATE threads SET thread_source='guardian_review' WHERE rowid=7; UPDATE threads SET thread_source='subagent' WHERE rowid=8; UPDATE threads SET source='{\"subagent\":{\"other\":\"child\"}}' WHERE rowid=9; UPDATE threads SET agent_role='worker' WHERE rowid=10; UPDATE threads SET cwd='../wrong' WHERE rowid=11; UPDATE threads SET id='--last' WHERE rowid=12;").unwrap();
    drop(db);
    let dbfile = f.0.join("state_5.sqlite");
    let stamp = snapshot(&dbfile);
    let mut items = f.scan().unwrap().records;
    items.sort_by_key(|r| r.identity.id.clone());
    assert_eq!(items.len(), 4);
    assert_eq!(items[0].title, "/named");
    assert_eq!(items[1].title, "Find the answer.");
    assert_eq!(
        (
            items[0].updated_ms,
            items[2].updated_ms,
            items[3].updated_ms
        ),
        (NOW, NOW + 10, NOW + 1000)
    );
    assert!(items
        .iter()
        .all(|r| r.identity.locator.extension().unwrap() == "jsonl"));
    assert!(stamp == snapshot(&dbfile));
    assert!(!suffix(&dbfile, "-wal").exists());
    assert!(!suffix(&dbfile, "-shm").exists());
}
#[test]
fn compression_keeps_logical_identity_and_rechecks_on_refresh() {
    let f = Fixture::new();
    let p = f.insert(&f.db(), 1, "both");
    let duplicate = f.0.join("sessions/older");
    fs::create_dir(&duplicate).unwrap();
    fs::copy(&p, duplicate.join(p.file_name().unwrap())).unwrap();
    let mut listed = f.scan().unwrap().records;
    assert_eq!(listed.len(), 1);
    let first = listed.remove(0);
    fs::remove_file(&p).unwrap();
    let z = f.scan().unwrap().records.remove(0);
    assert!(first.identity == z.identity);
    assert_ne!(first.fingerprint, z.fingerprint);
    fs::rename(suffix(&p, ".zst"), &p).unwrap();
    assert!(first.identity == f.scan().unwrap().records.remove(0).identity);
    fs::remove_file(&p).unwrap();
    assert!(f.scan().unwrap().records.is_empty());
}
#[test]
fn outside_paths_bad_shapes_and_missing_indexes_are_not_recovered() {
    let f = Fixture::new();
    let db = f.db();
    let p = f.insert(&db, 1, "plain");
    let outside = f.0.join("elsewhere.jsonl");
    fs::rename(&p, &outside).unwrap();
    db.execute("UPDATE threads SET rollout_path=?1", [outside.to_str()])
        .unwrap();
    assert!(f.scan().unwrap().records.is_empty());
    db.execute(
        "UPDATE threads SET rollout_path=?1",
        [f.0.join("sessions/../elsewhere.jsonl").to_str()],
    )
    .unwrap();
    assert!(f.scan().unwrap().records.is_empty());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, &p).unwrap();
        db.execute("UPDATE threads SET rollout_path=?1", [p.to_str()])
            .unwrap();
        assert!(f.scan().unwrap().records.is_empty());
        let dir = f.0.join("sessions/link");
        std::os::unix::fs::symlink(&f.0, &dir).unwrap();
        db.execute(
            "UPDATE threads SET rollout_path=?1",
            [dir.join("elsewhere.jsonl").to_str()],
        )
        .unwrap();
        assert!(f.scan().unwrap().records.is_empty());
    }
    db.execute_batch("ALTER TABLE threads RENAME COLUMN archived TO changed")
        .unwrap();
    assert_eq!(f.scan().err(), Some(SCHEMA));
    drop(db);
    let path = f.0.join("state_5.sqlite");
    fs::write(&path, b"not a database").unwrap();
    assert!(f.scan().is_err());
    fs::remove_file(&path).unwrap();
    assert!(f.scan().is_err());
    assert!(!path.exists());
}
#[test]
fn unsupported_codex_schema_does_not_hide_pi_history() {
    use crate::history::{providers::Pi, HistoryService, Scope};
    struct LocalCodex(PathBuf);
    impl Provider for LocalCodex {
        fn name(&self) -> &'static str {
            Codex.name()
        }
        fn scan(&mut self, owner: &Ownership, _: usize) -> Result<Batch, &'static str> {
            scan(&self.0, |cwd| owner.contains(cwd))
        }
    }
    let f = Fixture::new();
    f.db().execute_batch("DROP TABLE threads").unwrap();
    let cwd = f.0.join("project");
    let pi = f.0.join("pi");
    fs::create_dir_all(pi.join("folder")).unwrap();
    fs::write(
        pi.join("folder/sample.jsonl"),
        format!(
            "{}\n{}\n",
            serde_json::json!({"type":"session","version":3,"cwd":cwd,"id":"synthetic"}),
            serde_json::json!({"type":"message","message":{"role":"user","content":"sample"}})
        ),
    )
    .unwrap();
    let scope = Scope {
        workspace_id: "ws".into(),
        root: cwd,
        checkout_key: None,
        other_roots: vec![],
    };
    let mut service = HistoryService::with_providers(vec![
        Box::new(Pi::at(pi)),
        Box::new(LocalCodex(f.0.clone())),
    ]);
    let start = Instant::now();
    loop {
        let page = service.list(scope.clone(), 5, None).unwrap();
        if page.sources.iter().all(|s| s.status != "loading") {
            assert_eq!(page.sources[1].status, "unavailable");
            assert_eq!(page.items.len(), 1);
            assert_eq!(page.items[0].provider, "pi");
            break;
        }
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn separate_resume_arguments_accept_only_account_and_full_uuid() {
    let mut identity = Identity {
        account: ACCOUNT.into(),
        id: "00000000-0000-4000-8000-000000000001".into(),
        locator: "/unused path;argument".into(),
    };
    assert_eq!(
        super::super::resume_argv("codex", &identity).unwrap(),
        ["codex", "resume", identity.id.as_str()]
    );
    identity.account = "another".into();
    assert!(resume_argv(&identity).is_err());
    identity.account = ACCOUNT.into();
    for bad in [
        "--last",
        "deadbeef",
        "00000000-0000-4000-8000-00000000000x",
        "00000000-0000-4000-8000-000000000001;echo",
    ] {
        identity.id = bad.into();
        assert!(resume_argv(&identity).is_err());
    }
}

fn snapshot(p: &Path) -> (Vec<u8>, SystemTime) {
    (
        fs::read(p).unwrap(),
        p.metadata().unwrap().modified().unwrap(),
    )
}
// The writer must be a different process: the stock VFS shares WAL mappings
// between connections in one process and that would not exercise readonly_shm.
const WRITER: &str = "history::providers::codex::tests::fixture_writer";
#[test]
#[ignore = "internal synthetic writer subprocess"]
fn fixture_writer() {
    let Some(path) = std::env::var_os("HERDR_SYNTHETIC_CODEX_DB") else {
        return;
    };
    let path = PathBuf::from(path).canonicalize().unwrap();
    let fixture = path.parent().unwrap();
    assert_eq!(path.file_name().unwrap(), "state_5.sqlite");
    assert_eq!(
        fixture.parent().unwrap(),
        std::env::temp_dir().canonicalize().unwrap()
    );
    assert!(fixture
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("codex-history-%23-"));
    let db = Connection::open(path).unwrap();
    if std::env::var_os("HERDR_SYNTHETIC_CODEX_BUSY").is_some() {
        db.execute_batch("BEGIN EXCLUSIVE").unwrap();
    } else {
        db.execute_batch(
            "PRAGMA journal_mode=WAL; UPDATE threads SET recency_at_ms=recency_at_ms+42",
        )
        .unwrap();
    }
    println!("WRITER_READY");
    std::io::stdout().flush().unwrap();
    std::io::stdin().read_exact(&mut [0]).ok();
}
fn writer(p: &Path, busy: bool) -> Child {
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args([WRITER, "--exact", "--ignored", "--nocapture"])
        .env("HERDR_SYNTHETIC_CODEX_DB", p)
        .env_remove("HERDR_SYNTHETIC_CODEX_BUSY")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    if busy {
        cmd.env("HERDR_SYNTHETIC_CODEX_BUSY", "1");
    }
    let mut child = cmd.spawn().unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    loop {
        line.clear();
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
        if line.contains("WRITER_READY") {
            break;
        }
    }
    child.stdout = Some(reader.into_inner());
    child
}
fn close_writer(mut child: Child) {
    drop(child.stdin.take());
    assert!(child.wait().unwrap().success());
}
fn inventory(root: &Path) -> std::collections::BTreeMap<OsString, (Vec<u8>, SystemTime)> {
    fs::read_dir(root)
        .unwrap()
        .flatten()
        .filter(|e| e.path().is_file())
        .map(|e| (e.file_name(), snapshot(&e.path())))
        .collect()
}
#[test]
fn checkpoint_and_sidecar_transitions_retry_without_writes() {
    let f = Fixture::new();
    f.insert(&f.db(), 1, "plain");
    let p = f.0.join("state_5.sqlite");
    // macOS may retain both checkpointed sidecars after the last close.
    let disappear = || {
        for ext in ["-wal", "-shm"] {
            if suffix(&p, ext).exists() {
                fs::remove_file(suffix(&p, ext)).unwrap();
            }
        }
    };
    close_writer(writer(&p, false));
    disappear();
    let only = suffix(&p, "-wal");
    fs::write(&only, b"synthetic partial sidecar").unwrap();
    let files = inventory(&f.0);
    assert!(f.scan().is_err());
    assert!(files == inventory(&f.0));
    fs::remove_file(only).unwrap();
    let mut active = None;
    let mut reads = 0;
    let mut during = None;
    let t = readonly::query(&f.0, |db| {
        let result = entries(db)?.0.remove(0).ms;
        reads += 1;
        if reads == 1 {
            active = Some(writer(&p, false));
            during = Some(inventory(&f.0));
        }
        Ok(result)
    })
    .unwrap();
    assert_eq!(t, NOW + 84);
    assert_eq!(reads, 2);
    assert!(during.unwrap() == inventory(&f.0));
    close_writer(active.take().unwrap());
    // Simulate a checkpoint and sidecar removal during a read without
    // relying on a particular system SQLite's persistent-WAL policy.
    let mut writer = Some(writer(&p, false));
    let mut seen = 0;
    let result = readonly::query(&f.0, |db| {
        seen += 1;
        if let Some(child) = writer.take() {
            close_writer(child);
            disappear();
            return Ok(0);
        }
        Ok(entries(db)?.0.remove(0).ms)
    })
    .unwrap();
    assert_eq!(result, NOW + 126);
    assert!(seen >= 2);
    let after = inventory(&f.0);
    assert_eq!(f.scan().unwrap().records[0].updated_ms, result);
    assert!(after == inventory(&f.0));
}
#[test]
fn locked_database_is_unavailable_and_live_wal_is_queried_without_writes() {
    let f = Fixture::new();
    f.insert(&f.db(), 1, "plain");
    let p = f.0.join("state_5.sqlite");
    let busy = writer(&p, true);
    assert_eq!(f.scan().err(), Some(UNAVAILABLE));
    close_writer(busy);
    let live = writer(&p, false);
    let files = [p.clone(), suffix(&p, "-wal"), suffix(&p, "-shm")];
    let stamps = files.each_ref().map(|p| snapshot(p));
    assert_eq!(f.scan().unwrap().records[0].updated_ms, NOW + 42);
    assert!(stamps == files.each_ref().map(|p| snapshot(p)));
    close_writer(live);
    // Some system SQLite builds keep sidecars after the last writer exits.
    // Model their disappearance explicitly, only in this synthetic fixture.
    if files[2].exists() {
        fs::remove_file(&files[2]).unwrap();
    }
    if files[1].exists() {
        assert!(f.scan().is_err());
        assert!(!files[2].exists());
        fs::remove_file(&files[1]).unwrap();
    }
    let checkpoint = snapshot(&p);
    assert_eq!(&checkpoint.0[18..20], &[2, 2]);
    assert_eq!(f.scan().unwrap().records[0].updated_ms, NOW + 42);
    assert!(checkpoint == snapshot(&p));
    assert!(!files[1].exists() && !files[2].exists());
}

#[test]
#[ignore = "manual read-only aggregate across workspaces; never run by default"]
fn real_codex_counts() {
    if std::env::var_os("HERDR_MEASURE_CODEX_HISTORY").as_deref() != Some(std::ffi::OsStr::new("1"))
    {
        return;
    }
    let start = Instant::now();
    let batch =
        scan(&home().expect("default Codex home"), |_| true).expect("read-only Codex source");
    assert!(!batch.limited);
    let plain = batch
        .records
        .iter()
        .filter(|r| regular(&r.identity.locator))
        .count();
    println!(
        "count={} plain={} compressed_only={} elapsed_us={}",
        batch.records.len(),
        plain,
        batch.records.len() - plain,
        start.elapsed().as_micros()
    );
}
