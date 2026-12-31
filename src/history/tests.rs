use super::*;
use crate::api::schema::HistoryPage;
use serde_json::json;
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::Path,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "history-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&p).unwrap();
        Self(p.canonicalize().unwrap())
    }
    fn dir(&self, p: &str) -> PathBuf {
        let p = self.0.join(p);
        fs::create_dir_all(&p).unwrap();
        p
    }
    fn scope(&self) -> Scope {
        Scope {
            workspace_id: "ws".into(),
            root: self.dir("project"),
            checkout_key: None,
            other_roots: vec![self.dir("project/nested")],
        }
    }
    fn file(&self, scope: &Scope, id: &str, text: &str, ms: i64) -> PathBuf {
        let p = self.dir("sessions/encoded").join(format!("{id}.jsonl"));
        let mut f = fs::File::create(&p).unwrap();
        for j in [
            json!({"type":"session","version":3,"id":id,"cwd":scope.root,"timestamp":"2024-01-01T00:00:00Z"}),
            json!({"type":"model_change"}),
            json!({"type":"thinking_level_change"}),
            json!({"type":"message","message":{"role":"system","content":"system"}}),
            json!({"type":"message","message":{"role":"user","timestamp":ms,"content":[{"type":"text","text":text}]}}),
        ] {
            writeln!(f, "{j}").unwrap()
        }
        p
    }
    fn service(&self) -> HistoryService {
        HistoryService::with_providers(vec![Box::new(providers::Pi::at(self.0.join("sessions")))])
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn append(p: &Path, text: &str) {
    let mut f = OpenOptions::new().append(true).open(p).unwrap();
    f.write_all(text.as_bytes()).unwrap();
}
fn ready(s: &mut HistoryService, scope: &Scope) -> HistoryPage {
    let start = Instant::now();
    loop {
        let page = s.list(scope.clone(), 5, None).unwrap();
        if page.sources[0].status != "loading" {
            return page;
        }
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(5));
    }
}
fn evidence(provider: &str, scope: &Scope, session: Option<Session>) -> Evidence {
    Evidence {
        pane: "fixture-pane".into(),
        workspace: scope.workspace_id.clone(),
        root: scope.root.clone(),
        cwd: scope.root.clone(),
        terminal: "fixture-terminal".into(),
        pid: 123,
        settled: true,
        trust_foreground: None,
        #[cfg(unix)]
        input_revision: Some(1),
        provider: provider.into(),
        session,
        window: None,
        focusable: true,
    }
}
#[test]
fn history_active_pi_path_and_id_refresh_without_reopening_workspace() {
    let f = Fixture::new();
    let scope = f.scope();
    let original = f.file(&scope, "fixture", "initial", 1700000000000);
    let hint = scope
        .root
        .to_str()
        .unwrap()
        .trim_start_matches(['/', '\\'])
        .replace(['/', '\\', ':'], "-");
    let path = f
        .dir(&format!("sessions/--{hint}--"))
        .join("quote ' 空格.jsonl");
    fs::rename(original, &path).unwrap();
    let mut s = f.service();
    let e = evidence("pi", &scope, Some(Session::Id("fixture".into())));
    let await_title = |s: &mut HistoryService, e: &Evidence, expected: &str| {
        let start = Instant::now();
        loop {
            let a = s.active(vec![e.clone()]);
            if a.items[0].title.as_deref() == Some(expected) {
                return a.revision;
            }
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    await_title(&mut s, &e, "initial");
    let page = ready(&mut s, &scope);
    let mut e = e;
    e.session = Some(Session::Path(path.clone()));
    let rev = await_title(&mut s, &e, "initial");
    assert_eq!(s.active(vec![e.clone()]).revision, rev);
    let c = s.candidate(&scope, &page.items[0].key).unwrap();
    let checked = c.clone().check(vec![]).unwrap();
    assert_eq!(
        checked.argv,
        vec!["pi", "--session", path.to_str().unwrap()]
    );
    append(&path, "{\"type\":\"session_info\",\"name\":\"updated\"}\n");
    assert!(matches!(c.check(vec![]), Err("history_stale")));
    s.probes.clear(); // deterministic expiration, not a full list scan
    assert_ne!(await_title(&mut s, &e, "updated"), rev);
    assert_eq!(
        s.list(scope.clone(), 5, None).unwrap().items[0].title,
        "updated"
    );
    e.session = None;
    e.window = Some("π - project".into());
    assert!(s.active(vec![e.clone()]).items[0].title.is_none());
    e.window = Some("π - short - project".into());
    assert_eq!(s.active(vec![e]).items[0].title.as_deref(), Some("short"));
}

#[test]
fn active_titles_do_not_require_a_list_hit() {
    let f = Fixture::new();
    let scope = f.scope();
    let path = f.file(&scope, "delegated", "【角色：worker】 test", 1700000000000);
    append(&path, "{\"type\":\"session_info\",\"name\":\"交接标题\"}\n");
    append(
        &path,
        &format!("{{\"body\":\"{}\"}}\n", "x".repeat(900_000)),
    );
    let mut service = f.service();
    assert!(ready(&mut service, &scope).items.is_empty());
    let pane = evidence("pi", &scope, Some(Session::Path(path.clone())));
    let start = Instant::now();
    loop {
        let reply = service.active(vec![pane.clone()]);
        let item = &reply.items[0];
        if item.status != "checking" {
            assert_eq!(item.title.as_deref(), Some("交接标题"));
            assert_eq!(item.status, "ready");
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut pi = providers::Pi::at(f.0.join("sessions"));
    let reference = Session::Path(path.clone());
    assert_eq!(pi.live_record(&reference).unwrap().title, "交接标题");
    append(&path, "{\"type\":\"session_info\",\"name\":\"新标题\"}\n");
    for _ in 0..18 {
        append(
            &path,
            &format!("{{\"body\":\"{}\"}}\n", "x".repeat(1_000_000)),
        );
    }
    let mut cold = providers::Pi::at(f.0.join("sessions"));
    assert!(cold.live_record(&reference).unwrap().title_pending);
    let done = cold.live_record(&reference).unwrap();
    assert!(!done.title_pending);
    assert_eq!(done.title, "新标题");
    append(&path, "{\"type\":\"session_info\",\"name\":\"\"}\n");
    assert!(cold.live_record(&reference).unwrap().title.is_empty());
}

#[test]
fn active_titles_cold_start_probes_both_process_sources() {
    for name in ["cc101", "codex"] {
        let provider = providers::registered()
            .into_iter()
            .find(|p| p.name() == name)
            .unwrap();
        assert!(provider.supports_probe(), "{name}: no cold-start lookup");
    }
}

#[cfg(unix)]
#[test]
fn cc101_reopen_with_six_idle_siblings_and_an_unrelated_trust_prompt() {
    use super::opening::Running;
    let f = Fixture::new();
    let scope = f.scope();
    let mut service = f.service();
    let identity = |id: &str| Identity {
        account: "cc101".into(),
        id: id.into(),
        locator: id.into(),
    };
    let c = Candidate {
        identity: identity("target"),
        fingerprint: 1,
        scope: scope.clone(),
        key: "key".into(),
        provider: "cc101".into(),
        cwd: scope.root.clone(),
    };
    let mut panes = (0..6)
        .map(|i| {
            let mut e = evidence("cc101", &scope, Some(Session::Id(format!("peer{i}"))));
            e.pid += i;
            e.pane = format!("pane{i}");
            e.terminal = format!("sibling{i}");
            e
        })
        .collect::<Vec<_>>();
    let mut trust = evidence("cc101", &scope, None);
    trust.pid += 6;
    trust.workspace = "other".into();
    trust.root = f.dir("other");
    trust.cwd = trust.root.clone();
    trust.settled = false;
    trust.trust_foreground = Some((456, 7));
    panes.push(trust);
    let check = |last| {
        c.clone().checked(vec![], &panes, |p| {
            assert_eq!(p.len(), 7);
            let mut map = std::collections::HashMap::new();
            for (i, pid) in p[..6].iter().enumerate() {
                map.insert(*pid, Running::Known(identity(&format!("peer{i}"))));
            }
            map.insert(p[6], last);
            Ok(map)
        })
    };
    let excluded = check(Running::TrustOnly(identity("target")));
    assert!(matches!(
        service.decide(&excluded, &panes, None),
        Decision::Create
    ));
    for risk in [
        Running::Ambiguous(vec![identity("target")]),
        Running::Excluded(identity("wrong")),
    ] {
        assert!(matches!(
            service.decide(&check(risk), &panes, None),
            Decision::Pending(_)
        ));
    }
    assert!(matches!(
        service.decide(&check(Running::Known(identity("target"))), &panes, None),
        Decision::Focus(_)
    ));
    let mut changed = panes.clone();
    changed[6].trust_foreground = None;
    assert!(matches!(
        service.decide(&excluded, &changed, None),
        Decision::Pending(_)
    ));
    changed[6].trust_foreground = Some((456, 8));
    assert!(matches!(
        service.decide(&excluded, &changed, None),
        Decision::Pending(_)
    ));
    changed[6].trust_foreground = Some((456, 7));
    changed[6].input_revision = Some(2);
    assert!(matches!(
        service.decide(&excluded, &changed, None),
        Decision::Pending(_)
    ));
    changed[6].input_revision = Some(1);
    changed[6].session = Some(Session::Id("target".into()));
    assert!(matches!(
        service.decide(&excluded, &changed, None),
        Decision::Pending(_)
    ));
}

#[test]
fn history_provider_evidence_is_account_and_runtime_scoped() {
    use super::opening::Running;
    struct CodexProbe;
    impl Provider for CodexProbe {
        fn name(&self) -> &'static str {
            "codex"
        }
        fn supports_probe(&self) -> bool {
            true
        }
        fn scan(&mut self, _: &Ownership, _: usize) -> Result<Batch, &'static str> {
            panic!("active must not scan the database")
        }
        fn probe(&mut self, p: &active::Probe) -> Result<Option<Record>, &'static str> {
            let active::Probe::Process {
                session: Some(Session::Id(id)),
                ..
            } = p
            else {
                return Err("source_unavailable");
            };
            Ok(Some(Record {
                identity: Identity {
                    account: "codex".into(),
                    id: id.clone(),
                    locator: "synthetic".into(),
                },
                cwd: "fixture".into(),
                fingerprint: 1,
                title: "fixture".into(),
                title_pending: false,
                updated_ms: 0,
            }))
        }
    }
    let f = Fixture::new();
    let scope = f.scope();
    let mut s = f.service();
    let mut fake = HistoryService::with_providers(vec![Box::new(CodexProbe)]);
    let start = Instant::now();
    loop {
        let a = fake.active(vec![evidence(
            "codex",
            &scope,
            Some(Session::Id("fixture".into())),
        )]);
        if a.items[0].status == "ready" {
            assert_eq!(a.items[0].title.as_deref(), Some("fixture"));
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(2));
        std::thread::sleep(Duration::from_millis(5));
    }
    fn identity() -> Identity {
        Identity {
            account: "cc101".into(),
            id: "fixture".into(),
            locator: "fixture".into(),
        }
    }
    let c = Candidate {
        identity: identity(),
        fingerprint: 1,
        scope: scope.clone(),
        key: "key".into(),
        provider: "cc101".into(),
        cwd: scope.root.clone(),
    };
    let e = evidence("claude", &scope, Some(Session::Id("fixture".into())));
    let panes = vec![e.clone()];
    let idle = c
        .clone()
        .checked(vec![], &[], |_| panic!("no cc101 candidates"));
    assert!(matches!(s.decide(&idle, &[], None), Decision::Create));
    let checked = c.clone().checked(vec![], &panes, |p| {
        Ok([(p[0], Running::Known(identity()))].into())
    });
    assert!(matches!(
        s.decide(&checked, &panes, None),
        Decision::Focus(_)
    ));
    let mut fresh = e.clone();
    fresh.pane = "fresh".into();
    fresh.terminal = "fresh-terminal".into();
    fresh.pid += 1;
    fresh.session = None;
    let pair = [e.clone(), fresh.clone()];
    let safe = c.clone().checked(vec![], &pair, |p| {
        Ok([
            (p[0], Running::Known(identity())),
            (p[1], Running::Excluded(identity())),
        ]
        .into())
    });
    assert!(matches!(s.decide(&safe,&pair,None),Decision::Focus(p) if p==e.pane));
    assert!(matches!(
        s.decide(&safe, &pair[1..], None),
        Decision::Create
    ));
    let unknown = c.clone().checked(vec![], &pair, |p| {
        Ok([
            (p[0], Running::Known(identity())),
            (p[1], Running::Ambiguous(vec![])),
        ]
        .into())
    });
    assert!(matches!(s.decide(&unknown,&pair,None),Decision::Focus(p) if p==e.pane));
    assert!(matches!(s.decide(&unknown,&pair[1..],None),Decision::Pending(p) if p==["fresh"]));
    let mut completed = pair.clone();
    completed[0].settled = false;
    assert!(matches!(s.decide(&unknown,&completed,None),Decision::Focus(p) if p==e.pane));
    let mut switching = fresh.clone();
    switching.settled = false;
    assert!(matches!(
        s.decide(&safe, &[switching], None),
        Decision::Pending(_)
    ));
    #[cfg(unix)]
    {
        let mut changed = fresh.clone();
        changed.input_revision = Some(2);
        assert!(matches!(
            s.decide(&safe, &[changed], None),
            Decision::Pending(_)
        ));
    }
    let duplicate = c.clone().checked(vec![], &pair, |p| {
        Ok([
            (p[0], Running::Known(identity())),
            (p[1], Running::Known(identity())),
        ]
        .into())
    });
    assert!(matches!(s.decide(&duplicate,&pair,None),Decision::Ambiguous(p) if p.len()==2));
    fresh.session = Some(Session::Id("fixture".into()));
    assert!(matches!(s.decide(&safe,&[fresh],None),Decision::Pending(p) if p==["fresh"]));
    let mut reused = e.clone();
    reused.terminal = "new-runtime".into();
    assert!(matches!(
        s.decide(&checked, &[reused], None),
        Decision::Pending(_)
    ));
    for resolver in [
        (|_: &[u32]| Err("unavailable")) as super::opening::Resolve,
        |p| Ok([(p[0], Running::Ambiguous(vec![identity()]))].into()),
    ] {
        let checked = c.clone().checked(vec![], &panes, resolver);
        assert!(
            matches!(s.decide(&checked,&panes,None),Decision::Pending(v) if v==[e.pane.clone()])
        );
    }
    let mut other = evidence("claude", &scope, None);
    other.workspace = "unrelated".into();
    other.root = f.dir("unrelated");
    other.cwd = other.root.clone();
    other.terminal = "unavailable".into();
    other.pane = "unavailable-pane".into();
    other.pid += 1;
    let checked = c.clone().checked(vec![], &[e.clone(), other.clone()], |p| {
        Ok([
            (p[0], Running::Known(identity())),
            (p[1], Running::ForegroundUnavailable),
        ]
        .into())
    });
    assert!(
        matches!(s.decide(&checked, &[e.clone(), other.clone()], None), Decision::Focus(p) if p == e.pane)
    );
    assert!(matches!(
        s.decide(&checked, std::slice::from_ref(&other), None),
        Decision::Create
    ));
    other.session = Some(Session::Id("fixture".into()));
    assert!(
        matches!(s.decide(&checked, std::slice::from_ref(&other), None), Decision::Pending(v) if v == [other.pane.clone()])
    );
    other.session = None;
    other.cwd = scope.root.join("nested");
    assert!(matches!(
        s.decide(&checked, &[other], None),
        Decision::Pending(_)
    ));

    let mut c = c;
    c.provider = "codex".into();
    let checked = c.checked(vec![], &[], |_| panic!("Codex must not query Docker"));
    let mut e = evidence("codex", &scope, Some(Session::Id("fixture".into())));
    e.workspace = "other".into();
    assert!(matches!(
        s.decide(&checked, &[e.clone()], None),
        Decision::Focus(_)
    ));
    e.session = Some(Session::Id("different".into()));
    assert!(matches!(s.decide(&checked, &[e], None), Decision::Create));
}
#[test]
fn pi_reserved_hook_path_excludes_only_a_distinct_stable_session() {
    let f = Fixture::new();
    let scope = f.scope();
    let mut service = f.service();
    let native = "00000000-0000-4000-8000-000000000001";
    let path = f.file(&scope, native, "test", 1700000000000);
    let c = Candidate {
        provider: "pi".into(),
        identity: Identity {
            account: "pi".into(),
            id: native.into(),
            locator: path.clone(),
        },
        fingerprint: 0,
        scope: scope.clone(),
        key: "a".into(),
        cwd: scope.root.clone(),
    };
    let name = |id: &str| format!("2026-12-30T10-00-00-000Z_{id}.jsonl");
    let fresh = path.with_file_name(name("00000000-0000-4000-8000-000000000002"));
    let pane = |p: PathBuf| evidence("pi", &scope, Some(Session::Path(p)));
    let check = |e: &Evidence| {
        c.clone()
            .checked(vec![], std::slice::from_ref(e), |_| panic!())
    };
    let mut e = pane(fresh.clone());
    let initial = check(&e);
    assert!(matches!(
        service.decide(&initial, std::slice::from_ref(&e), None),
        Decision::Create
    ));
    e.settled = false;
    assert!(matches!(
        service.decide(&check(&e), &[e], None),
        Decision::Pending(_)
    ));
    for invalid in [
        path.with_file_name(name(native)),
        path.with_file_name("unknown.jsonl"),
        f.dir("elsewhere/outside").join(fresh.file_name().unwrap()),
    ] {
        let p = pane(invalid);
        assert!(matches!(
            service.decide(&check(&p), &[p], None),
            Decision::Pending(_)
        ));
    }
    let resumed = pane(path);
    assert!(matches!(
        service.decide(&initial, std::slice::from_ref(&resumed), None),
        Decision::Pending(_)
    ));
    assert!(matches!(
        service.decide(&check(&resumed), &[resumed], None),
        Decision::Focus(_)
    ));
}
#[test]
fn history_first_page_filters_before_paging_and_is_read_only() {
    let f = Fixture::new();
    let scope = f.scope();
    let base = 1_700_000_000_000;
    for n in 0..7 {
        f.file(
            &scope,
            &n.to_string(),
            "/ask /tmp/demo 修复页面。不要显示第二句",
            base + n,
        );
    }
    f.file(
        &scope,
        "child",
        " \u{feff}【角色：logic-engineer】任务",
        base + 40,
    );
    let named = f.file(&scope, "top", "first sentence. next", base + 10);
    append(&named,"bad line\n{\"type\":\"session_info\",\"name\":\"ignored\"}\n{\"type\":\"session_info\",\"name\":\"/manual title\"}\n{\"type\":\"session_info\",\"name\":\"unfinished");
    let bytes = fs::read(&named).unwrap();
    let mut child = scope.clone();
    child.root = f.dir("project/nested");
    f.file(&child, "nested", "nested", base + 90);
    child.root = f.dir("project/unopened-checkout");
    fs::write(child.root.join(".git"), "gitdir: fake").unwrap();
    f.file(&child, "checkout", "checkout", base + 91);
    child.root = f.dir("project-suffix");
    f.file(&child, "sibling", "sibling", base + 92);
    let deep = f.file(&scope, "deep", "deep", base + 93);
    fs::rename(&deep, f.dir("sessions/encoded/deep").join("deep.jsonl")).unwrap();
    #[cfg(unix)]
    {
        let external = f.file(&scope, "external", "external", base + 94);
        let dest = f.dir("external").join("real.jsonl");
        fs::rename(&external, &dest).unwrap();
        std::os::unix::fs::symlink(&dest, &external).unwrap();
        std::os::unix::fs::symlink(f.dir("external"), f.0.join("sessions/linked")).unwrap();
    }
    let mut service = f.service();
    let cold = service.list(scope.clone(), 5, None).unwrap();
    assert_eq!(cold.sources[0].status, "loading");
    let page = ready(&mut service, &scope);
    assert_eq!(page.items.len(), 5);
    assert_eq!(page.items[0].title, "/manual title");
    assert_eq!(page.items[1].title, "修复页面。");
    assert_eq!(page.items[1].updated_ms, base + 6);
    assert_eq!(page.sources[0].status, "ready");
    let next = service
        .list(scope.clone(), 5, page.next.as_deref())
        .unwrap();
    assert_eq!(next.items.len(), 3);
    assert!(next.next.is_none());
    assert_eq!(page.revision, next.revision);
    assert_eq!(fs::read(named).unwrap(), bytes);
    let public = serde_json::to_string(&page).unwrap();
    assert!(!public.contains("jsonl") && !public.contains("project") && !public.contains("第二句"));
    child.workspace_id = "other".into();
    assert!(matches!(
        service.list(child, 5, page.next.as_deref()),
        Err("history_stale")
    ));
    assert!(matches!(
        service.list(scope, 26, None),
        Err("invalid_params")
    ));
}
#[test]
fn history_names_outside_tail_and_explicit_clear_on_append() {
    let f = Fixture::new();
    let scope = f.scope();
    let p = f.file(&scope, "test", "fallback. next", 1_700_000_000_000);
    append(
        &p,
        "{\"type\":\"session_info\",\"name\":\"older valid name\"}\n",
    );
    let padding = "{\"type\":\"custom\",\"data\":\"padding padding padding\"}\n".repeat(2200);
    append(&p, &padding);
    let mut pi = providers::Pi::at(f.0.join("sessions"));
    let owner = Ownership::new(&scope).unwrap();
    let batch = pi.scan(&owner, 5).unwrap();
    assert_eq!(batch.records[0].title, "older valid name");
    append(&p,"{\"type\":\"session_info\",\"name\":\"\"}\n{\"type\":\"message\",\"timestamp\":\"2024-01-02T00:00:00Z\",\"message\":{\"role\":\"assistant\"}}\n");
    let b = pi.scan(&owner, 5).unwrap();
    assert_eq!(b.records[0].title, "fallback.");
    assert_eq!(b.records[0].updated_ms, 1704153600000);
}
#[test]
fn history_pi_refines_multiple_bounded_slices_without_losing_an_older_name() {
    let f = Fixture::new();
    let scope = f.scope();
    let p = f.file(&scope, "large", "fallback.", 1_700_000_000_000);
    append(&p, "{\"type\":\"session_info\",\"name\":\"early name\"}\n");
    let line = format!(
        "{{\"type\":\"custom\",\"data\":\"{}\"}}\n",
        "a".repeat(1024)
    );
    append(&p, &line.repeat(5000));
    let mut pi = providers::Pi::at(f.0.join("sessions"));
    let owner = Ownership::new(&scope).unwrap();
    let first = pi.scan(&owner, 5).unwrap();
    assert!(first.refining);
    assert_eq!(first.records[0].title, "fallback.");
    let settled = pi.scan(&owner, 5).unwrap();
    assert!(!settled.refining);
    assert_eq!(settled.records[0].title, "early name");
}

#[test]
fn history_empty_and_source_failure_distinguished() {
    let f = Fixture::new();
    let scope = f.scope();
    let page = ready(&mut f.service(), &scope);
    assert!(page.items.is_empty() && page.next.is_none());
    assert_eq!(page.sources[0].status, "ready");
    fs::write(f.0.join("sessions"), "not a directory").unwrap();
    let page = ready(&mut f.service(), &scope);
    assert_eq!(page.sources[0].status, "unavailable");
}
#[test]
fn history_title_is_bounded_and_does_not_emit_terminal_controls() {
    assert_eq!(
        title::first_sentence(
            "```sh\nls\n```\n> /go --verbose https://example.invalid /tmp/path 修复 v1.2。 后续"
        ),
        "修复 v1.2。"
    );
    assert_eq!(
        title::name("\x1b]0;secret\x07 /Manual\u{202e} \x1b[31mName\x1b[0m").unwrap(),
        "/Manual Name"
    );
    assert_eq!(title::first_sentence("git status"), "未命名会话");
    assert_eq!(title::name(&"界".repeat(99)).unwrap().chars().count(), 32);
}

#[test]
fn history_partial_sources_single_flight_and_snapshot_isolation() {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc, Arc,
    };
    struct Slow {
        calls: Arc<AtomicUsize>,
        gate: mpsc::Receiver<()>,
    }
    impl Provider for Slow {
        fn name(&self) -> &'static str {
            "synthetic"
        }
        fn scan(&mut self, _: &Ownership, _: usize) -> Result<Batch, &'static str> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let _ = self.gate.recv();
            Err("source_unavailable")
        }
    }
    let f = Fixture::new();
    let scope = f.scope();
    f.file(&scope, "id", "first", 1_700_000_000_000);
    let calls = Arc::new(AtomicUsize::new(0));
    let (tx, gate) = mpsc::channel();
    let mut s = HistoryService::with_providers(vec![
        Box::new(providers::Pi::at(f.0.join("sessions"))),
        Box::new(Slow {
            calls: calls.clone(),
            gate,
        }),
    ]);
    let old = ready(&mut s, &scope);
    assert_eq!(old.items.len(), 1);
    assert_eq!(old.sources[1].status, "loading");
    for _ in 0..10 {
        assert_eq!(s.list(scope.clone(), 5, None).unwrap(), old)
    }
    tx.send(()).unwrap();
    let start = Instant::now();
    loop {
        let p = s.list(scope.clone(), 5, None).unwrap();
        if p.sources[1].status == "unavailable" {
            assert_eq!(p.items, old.items);
            assert_ne!(p.revision, old.revision);
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(2));
        std::thread::yield_now()
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(old.sources[1].status, "loading");
}

#[test]
fn history_failure_keeps_previous_success_and_invalidates_cursor() {
    struct Flaky(bool);
    impl Provider for Flaky {
        fn name(&self) -> &'static str {
            "mock"
        }
        fn ttl(&self) -> Duration {
            Duration::ZERO
        }
        fn scan(&mut self, _: &Ownership, _: usize) -> Result<Batch, &'static str> {
            if std::mem::replace(&mut self.0, true) {
                return Err("busy");
            }
            Ok(Batch {
                records: (0..6)
                    .map(|n| Record {
                        identity: Identity {
                            account: "mock".into(),
                            id: n.to_string(),
                            locator: "fixture".into(),
                        },
                        cwd: "fixture".into(),
                        fingerprint: 1,
                        title: "short".into(),
                        title_pending: false,
                        updated_ms: 1_700_000_000_000 + n,
                    })
                    .collect(),
                ..Default::default()
            })
        }
    }
    let f = Fixture::new();
    let scope = f.scope();
    let mut s = HistoryService::with_providers(vec![Box::new(Flaky(false))]);
    let old = ready(&mut s, &scope);
    let start = Instant::now();
    loop {
        let p = s.list(scope.clone(), 5, None).unwrap();
        if p.sources[0].status == "stale" {
            assert_eq!(p.items, old.items);
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(2));
        std::thread::yield_now()
    }
    assert!(matches!(
        s.list(scope, 5, old.next.as_deref()),
        Err("history_stale")
    ));
}

#[test]
fn history_waits_for_first_user_and_rechecks_empty_or_replaced_files() {
    let f = Fixture::new();
    let scope = f.scope();
    let owner = Ownership::new(&scope).unwrap();
    let p = f.dir("sessions/plain").join("wait.jsonl");
    fs::write(
        &p,
        format!(
            "{}\n",
            json!({"type":"session","version":3,"cwd":scope.root,"id":"same"})
        ),
    )
    .unwrap();
    let mut pi = providers::Pi::at(f.0.join("sessions"));
    assert!(pi.scan(&owner, 5).unwrap().records.is_empty());
    append(
        &p,
        "{\"type\":\"message\",\"message\":{\"role\":\"user\",\"content\":\"answer\"}}",
    );
    assert!(pi.scan(&owner, 5).unwrap().records.is_empty());
    append(&p, "\n");
    assert_eq!(pi.scan(&owner, 5).unwrap().records[0].title, "answer");
    let duplicate = f.file(&scope, "same", "different", 1_700_000_000_000);
    assert_eq!(pi.scan(&owner, 5).unwrap().records.len(), 2);
    fs::remove_file(duplicate).unwrap();
    fs::write(&p, "bad header\n").unwrap();
    assert!(pi.scan(&owner, 5).unwrap().records.is_empty());
}

#[test]
fn history_registered_sources_merge_by_activity_and_fail_independently() {
    struct Source(&'static str, Option<i64>);
    impl Provider for Source {
        fn name(&self) -> &'static str {
            self.0
        }
        fn supports_probe(&self) -> bool {
            self.0 == "cc101"
        }
        fn probe(&mut self, p: &active::Probe) -> Result<Option<Record>, &'static str> {
            assert!(matches!(
                p,
                active::Probe::Process {
                    child: 123,
                    session: None,
                    ..
                }
            ));
            Ok(Some(Record {
                identity: Identity {
                    account: self.0.into(),
                    id: "shared".into(),
                    locator: "fixture".into(),
                },
                title: format!("{} live", self.0),
                title_pending: false,
                cwd: "fixture".into(),
                fingerprint: 0,
                updated_ms: 0,
            }))
        }
        fn scan(&mut self, _: &Ownership, _: usize) -> Result<Batch, &'static str> {
            Ok(Batch {
                records: vec![Record {
                    identity: Identity {
                        account: self.0.into(),
                        id: "shared".into(),
                        locator: "fixture".into(),
                    },
                    cwd: "fixture".into(),
                    fingerprint: 1,
                    title: format!("{} title", self.0),
                    title_pending: false,
                    updated_ms: self.1.ok_or("offline")?,
                }],
                ..Default::default()
            })
        }
    }
    let f = Fixture::new();
    let scope = f.scope();
    for docker in [Some(2), None] {
        let mut service = HistoryService::with_providers(
            providers::registered()
                .iter()
                .map(|provider| {
                    let ms = match provider.name() {
                        "pi" => Some(1),
                        "codex" => Some(3),
                        "cc101" => docker,
                        _ => unreachable!(),
                    };
                    Box::new(Source(provider.name(), ms)) as Box<dyn Provider>
                })
                .collect(),
        );
        let start = Instant::now();
        let page = loop {
            let page = service.list(scope.clone(), 5, None).unwrap();
            if page.sources.iter().all(|s| s.status != "loading") {
                break page;
            }
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
        };
        let names: Vec<_> = page.items.iter().map(|i| i.provider.as_str()).collect();
        if docker.is_some() {
            assert_eq!(names, ["codex", "cc101", "pi"]);
            // All three sources deliberately share an ID and locator. The isolated
            // Claude pane needs the cc101 account proof, not a native resume hook.
            let cc = service.candidate(&scope, &page.items[1].key).unwrap();
            let pane = evidence("cc101", &scope, None);
            let active = loop {
                let active = service.active(vec![pane.clone()]);
                if active.items[0].status != "checking" {
                    break active;
                }
                assert!(start.elapsed() < Duration::from_secs(5));
                std::thread::sleep(Duration::from_millis(5));
            };
            assert_eq!(active.items[0].title.as_deref(), Some("cc101 live"));
            assert_eq!(active.items[0].status, "ready");
            assert!(service.candidate(&scope, &page.items[1].key).is_ok());
            let checked = cc.checked(vec![], std::slice::from_ref(&pane), |pids| {
                Ok([(
                    pids[0],
                    opening::Running::Known(Identity {
                        account: "cc101".into(),
                        id: "shared".into(),
                        locator: "fixture".into(),
                    }),
                )]
                .into())
            });
            assert!(
                matches!(service.decide(&checked, &[pane], None), Decision::Focus(p) if p == "fixture-pane")
            );
        } else {
            assert_eq!(names, ["codex", "pi"]);
            assert!(page
                .sources
                .iter()
                .any(|s| s.provider == "cc101" && s.status == "unavailable"));
        }
    }
}

// One cold page, polling the same service while its background workers are loading.
#[test]
#[ignore = "authorized read-only history.list smoke; counts and elapsed time only"]
fn history_real_sources_page() {
    let scope = Scope {
        workspace_id: "benchmark".into(),
        root: PathBuf::from(
            std::env::var_os("HISTORY_TIMING_WORKSPACE").expect("select workspace"),
        ),
        checkout_key: None,
        other_roots: vec![],
    };
    // Observe the actual worker passes without instrumenting the production cache.
    struct Timed(Box<dyn Provider>, Instant);
    impl Provider for Timed {
        fn name(&self) -> &'static str {
            self.0.name()
        }
        fn ttl(&self) -> Duration {
            self.0.ttl()
        }
        fn scan(&mut self, owner: &Ownership, depth: usize) -> Result<Batch, &'static str> {
            let start = Instant::now();
            let batch = self.0.scan(owner, depth)?;
            println!(
                "{} batch_us={} scan_us={} count={} refining={}",
                self.name(),
                self.1.elapsed().as_micros(),
                start.elapsed().as_micros(),
                batch.records.len(),
                batch.refining
            );
            Ok(batch)
        }
    }
    let start = Instant::now();
    let mut service = HistoryService::with_providers(
        providers::registered()
            .into_iter()
            .map(|p| Box::new(Timed(p, start)) as Box<dyn Provider>)
            .collect(),
    );
    let mut first = std::collections::HashSet::new();
    let mut ready = std::collections::HashSet::new();
    loop {
        let page = service.list(scope.clone(), 25, None).unwrap();
        let elapsed = start.elapsed();
        for source in &page.sources {
            let name = &source.provider;
            if page.items.iter().any(|item| &item.provider == name) && first.insert(name.clone()) {
                println!("{name} visible_us={}", elapsed.as_micros());
            }
            if source.status == "ready" && ready.insert(name.clone()) {
                println!("{name} ready_us={}", elapsed.as_micros());
            }
        }
        if page.sources.iter().all(|s| s.status != "loading") {
            assert!(page.sources.iter().all(|s| s.status == "ready"));
            let sorted = page
                .items
                .windows(2)
                .all(|w| w[0].updated_ms >= w[1].updated_ms);
            for source in &page.sources {
                let count = page
                    .items
                    .iter()
                    .filter(|i| i.provider == source.provider)
                    .count();
                println!("{} page_count={count}", source.provider);
            }
            println!("sorted={sorted} elapsed_us={}", elapsed.as_micros());
            assert!(sorted);
            return;
        }
        assert!(elapsed < Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(5));
    }
}

// Manual, explicitly authorized numeric-only timing; never part of normal tests.
#[test]
#[ignore]
fn history_real_pi_timing() {
    let mut s = HistoryService::with_providers(vec![Box::new(providers::Pi::default())]);
    let root =
        PathBuf::from(std::env::var_os("HISTORY_TIMING_WORKSPACE").expect("select workspace"));
    let scope = Scope {
        workspace_id: "benchmark".into(),
        root,
        checkout_key: None,
        other_roots: vec![],
    };
    let start = Instant::now();
    loop {
        let p = s.list(scope.clone(), 5, None).unwrap();
        assert_ne!(p.sources[0].status, "unavailable");
        if !p.items.is_empty() || p.sources[0].status == "ready" {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(1));
    }
    let cold = start.elapsed();
    let start = Instant::now();
    std::hint::black_box(s.list(scope, 5, None).unwrap());
    println!(
        "first_us={} cached_us={}",
        cold.as_micros(),
        start.elapsed().as_micros()
    );
}
