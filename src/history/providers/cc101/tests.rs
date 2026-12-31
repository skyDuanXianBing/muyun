use super::*;
use std::{cell::RefCell, collections::VecDeque, time::Instant};
const UUID: &str = "10000000-0000-0000-0000-000000000001";
fn key() -> String {
    format!("-sample/{UUID}.jsonl")
}
struct Fake {
    replies: RefCell<VecDeque<Result<String, Error>>>,
    calls: RefCell<Vec<Vec<String>>>,
}
impl Exec for Fake {
    fn call(&self, a: &[&str], _: &[u8]) -> Result<Vec<u8>, Error> {
        self.calls
            .borrow_mut()
            .push(a.iter().map(|x| x.to_string()).collect());
        self.replies
            .borrow_mut()
            .pop_front()
            .expect("unexpected call")
            .map(String::into_bytes)
    }
}
fn local(f: &Fake) -> Local<'_, Fake> {
    Local::fixture(f)
}
fn fake(rs: Vec<Result<String, Error>>) -> Fake {
    Fake {
        replies: RefCell::new(rs.into()),
        calls: RefCell::default(),
    }
}
fn windows(n: usize) -> Vec<Result<String, Error>> {
    let ids = (0..n).map(|i| format!("{i:064x}")).collect::<Vec<_>>();
    let rows = ids
        .iter()
        .enumerate()
        .map(|(i, id)| {
            json!([
                id,
                format!("/cc101-sample-{}", 123 + i),
                format!("sha256:{}", "a".repeat(64)),
                true,
                "/sample",
                true,
                [["/home/dev/.claude", true], null]
            ])
            .to_string()
        })
        .collect::<Vec<_>>();
    vec![Ok(ids.join("\n")), Ok(rows.join("\n"))]
}
#[test]
fn desktop_live_workers_share_inventory_without_list_filtering() {
    let mut rs = windows(2);
    for n in 1..=2 {
        let k = key().replace("001.jsonl", &format!("00{n}.jsonl"));
        rs.push(Ok(json!({k:{"stamp":[1,100,1,1],"head":0,"head_done":true,"back":0,"floor":0,"cwd":"/sample","first":"【角色：worker】","name":"","ms":0,"got_name":false,"got_time":false,"limited":false}}).to_string()));
    }
    let f = fake(rs);
    let items = live_windows(&local(&f), &[123, 124], &mut LiveCache::default(),false);
    assert_eq!(items.len(), 2);
    assert!(items[&123].identity != items[&124].identity);
    assert_eq!(f.calls.borrow().len(), 4);
}
#[test]
fn desktop_projects_share_one_bounded_inventory_and_expiry_fails_closed() {
    let mut replies = windows(1);
    replies.push(Ok("{}".into()));
    let f = fake(replies);
    let mut cc = Cc101::desktop();
    cc.refresh(|| Ok(local(&f)), &[]).unwrap();
    cc.refresh::<Fake>(|| panic!("second project reconnected"), &[key()]).unwrap();
    assert_eq!(f.calls.borrow().len(), 3);
    cc.inventory.as_mut().unwrap().0 -= Duration::from_secs(3);
    assert_eq!(cc.refresh::<Fake>(|| Err("offline"), &[]), Err("offline"));
    assert_eq!(cc.refresh::<Fake>(|| panic!("reconnected"), &[]), Err("offline"));
}

#[test]
fn passive_desktop_scan_never_creates_a_helper() {
    let f = fake(vec![Ok(String::new())]);
    assert_eq!(
        Cc101::desktop().read(&local(&f), &[]),
        Err("cc101_window_unavailable")
    );
    assert_eq!(f.calls.borrow().len(), 1);
}
#[test]
fn one_volume_one_exec_even_with_two_windows() {
    let mut rs = windows(2);
    rs.push(Ok("{}".into()));
    let f = fake(rs);
    Cc101::default().read(&local(&f), &[]).unwrap();
    assert_eq!(f.calls.borrow().len(), 3);
}
#[test]
fn exiting_window_retries_only_one_sibling() {
    let mut rs = windows(3);
    rs.extend([Err("exited"), Ok("{}".into())]);
    let f = fake(rs);
    Cc101::default().read(&local(&f), &[]).unwrap();
    assert_eq!(f.calls.borrow().len(), 4);
}
#[test]
fn pid_maps_per_window_not_shared_volume() {
    let mut rs = windows(3);
    rs.extend([
        Ok(json!([key()]).to_string()),
        Ok(json!([
            key(),
            format!("-sample/{}.jsonl", UUID.replace("001", "002"))
        ])
        .to_string()),
    ]);
    let f = fake(rs);
    let mut result = resolve(&local(&f), &[123, 124, 999], None).unwrap();
    assert!(matches!(result.remove(&123),Some(Running::Known(i)) if i.id==UUID));
    assert!(matches!(result.remove(&124),Some(Running::Ambiguous(v)) if v.len()==2));
    assert!(result.is_empty());
}
#[test]
fn reject_missing_daemon_image_old_engine_and_submount() {
    let f = fake(vec![Err("docker_unavailable")]);
    assert!(local(&f).windows().is_err());
    let f = fake(vec![Err("missing image"),Ok("1.54".into())]);
    assert_eq!(local(&f).pin_image(), Err("cc101_image_unavailable"));
    let f = fake(vec![Ok(ACCOUNT.into()), Ok("1.44 1.54".into())]);
    assert_eq!(
        local(&f).helper(json!({})),
        Err("cc101_subpath_unsupported")
    );
    let mut rs = windows(1);
    rs[1] = Ok(rs[1]
        .as_ref()
        .unwrap()
        .replace("\"/sample\",true", "\"/sample\",false"));
    let f = fake(rs);
    assert!(local(&f).windows().is_err());
}
#[test]
fn empty_window_exclusion_is_target_specific_and_failure_is_local() {
    let mut rs = windows(4);
    rs.extend([
        Ok(json!({"excluded":key()}).to_string()),
        Err("timeout"),
        Ok(json!([key()]).to_string()),
        Ok(json!({"excluded":"different"}).to_string()),
    ]);
    let f = fake(rs);
    let target = identity(&key()).unwrap();
    let r = resolve(&local(&f), &[123, 124, 125, 126], Some(&target)).unwrap();
    assert!(matches!(&r[&123],Running::Excluded(t) if *t==target));
    assert!(matches!(&r[&124],Running::Ambiguous(v) if v.is_empty()));
    assert!(matches!(&r[&125],Running::Known(t) if *t==target));
    assert!(matches!(&r[&126],Running::Ambiguous(v) if v.is_empty()));
}
#[test]
fn incomplete_probe_is_not_a_negative_match() {
    for reply in [
        Err("timeout"),
        Ok("[]".into()),
        Ok("[\"../../bad\"]".into()),
    ] {
        let mut rs = windows(1);
        rs.push(reply);
        let f = fake(rs);
        assert!(
            matches!(resolve(&local(&f), &[123],None).unwrap().get(&123),Some(Running::Ambiguous(v)) if v.is_empty())
        );
    }
}
#[test]
fn offline_inventory_does_not_reuse_an_unverified_mount_or_failed_window_query() {
    let f=fake(vec![Err("docker_unavailable")]);
    assert_eq!(Cc101::desktop().discover(&local(&f),0),Err("docker_unavailable"));
    assert_eq!(f.calls.borrow().len(),1);
    let f=fake(vec![Ok(String::new()),Ok("b".repeat(64)),Ok("[]".into())]);
    assert_eq!(Cc101::desktop().discover(&local(&f),0),Err("cc101_mount_unverified"));
    assert!(!f.calls.borrow().iter().any(|c|c.iter().any(|a|a=="run" || a=="exec")));
}

#[test]
fn helper_is_pinned_and_read_only() {
    let f = fake(vec![
        Ok(String::new()),
        Ok(ACCOUNT.into()),
        Ok("1.54 1.45".into()),
        Ok("{}".into()),
    ]);
    Cc101::default().read(&local(&f), &[]).unwrap();
    let calls = f.calls.borrow();
    let run = &calls[3];
    for arg in [
        "--rm",
        "--network=none",
        "--read-only",
        "--pull=never",
        "--cap-drop=ALL",
        "--security-opt=no-new-privileges",
        "type=volume,src=cc101-home,dst=/projects,readonly,volume-nocopy,volume-subpath=projects",
    ] {
        assert!(run.iter().any(|a| a == arg));
    }
    assert!(run.iter().any(|a| a.starts_with("sha256:")));
    assert!(!run.iter().any(|a| a.contains("latest")));
}
#[test]
fn missing_volume_and_timeout_fail_closed() {
    let f = fake(vec![Ok(String::new()), Err("gone")]);
    assert!(Cc101::default().read(&local(&f), &[]).is_err());
    assert_eq!(f.calls.borrow().len(), 2);
    let id = "f".repeat(64);
    let f = fake(vec![
        Ok(ACCOUNT.into()),
        Ok("1.54 1.54".into()),
        Err("docker_timeout"),
        Ok(id.clone()),
        Ok(String::new()),
    ]);
    assert_eq!(local(&f).helper(json!({})).unwrap_err(), "docker_timeout");
    assert!(f.calls.borrow()[4].ends_with(&["rm".into(), "--force".into(), id]));
}
#[test]
fn same_native_id_different_volumes_never_share_bindings_or_launchers() {
    let mut ids = std::collections::HashSet::new();
    for source in ["cc60", "cc70", "cc101", "cc234567"] {
        let key = identity_in(&key(), source).unwrap();
        assert_eq!(key.account, format!("{source}-home"));
        assert!(ids.insert(crate::history::reader::session_id("cc101", &key)));
        assert!(Path::new(&resume_argv(&key).unwrap()[0]).ends_with(format!(".local/bin/{source}")));
    }
    assert!(identity(&key()).unwrap() == identity_in(&key(), "cc101").unwrap());
    for bad in [
        "cc",
        "cc0",
        "cc060",
        "cc-60",
        "cc60net",
        "cc60;touch",
        "claude",
        "CC60",
        "cc６０",
        "cc1/../cc2",
    ] {
        assert!(identity_in(&key(), bad).is_err());
    }
}

#[test]
fn source_mismatch_and_project_lookalikes_are_not_valid_windows() {
    for replacement in ["/cc70-sample-123", "/cc101-other-123"] {
        let mut rs = windows(1);
        rs[1] = Ok(rs[1]
            .as_ref()
            .unwrap()
            .replace("/cc101-sample-123", replacement));
        assert!(local(&fake(rs)).windows().is_err());
    }
    let mut rs = windows(1);
    rs[1] = Ok(rs[1].as_ref().unwrap().replace("/cc101-", "/cc60-"));
    let f = fake(rs);
    let w = local(&f).scope("cc60").unwrap().windows().unwrap();
    assert_eq!(w[0].source, "cc60");
    assert!(f.calls.borrow()[0].iter().any(|s| s == "volume=cc60-home"));
    assert!(f.calls.borrow()[1]
        .iter()
        .any(|s| s.contains("cc60-home:/home/dev/.claude")));
}

#[test]
fn resume_preserves_wrapper_name_and_rejects_malformed_identity() {
    let mut i = identity(&key()).unwrap();
    let a = super::super::resume_argv("cc101", &i).unwrap();
    assert!(Path::new(&a[0]).ends_with(".local/bin/cc101"));
    assert_eq!(a[1], "--resume");
    assert_eq!(a[2], UUID);
    i.account = "foreign".into();
    assert!(resume_argv(&i).is_err());
    assert!(identity("../x.jsonl").is_err());
}
#[test]
fn synthetic_probe_fixtures() {
    if !crate::platform::CC101_LOCAL_DOCKER {
        return;
    }
    for name in ["probe_test.py","models_test.py"]{
        let script=Path::new(env!("CARGO_MANIFEST_DIR")).join("src/history/providers/cc101").join(name);
        assert!(std::process::Command::new("python3").args(["-IB"]).arg(script).status().unwrap().success());
    }
}
#[test]
#[ignore = "authorized desktop inventory only; no helper, filenames or IDs"]
fn desktop_inventory_sizes() {
    let mut cc = Cc101::desktop();
    cc.refresh(|| Local::connect(&Cli), &[]).expect("inventory");
    // Optional private stdin from a listing probe. Output only byte counts in
    // the given order; don't report even opaque session IDs or backing paths.
    if std::env::var_os("HERDR_PROBE_VISIBLE_SIZES").is_some() {
        let requested: Vec<String> = serde_json::from_reader(std::io::stdin().lock()).unwrap();
        let sizes: HashMap<_, _> = cc.states.iter().map(|(k,s)| {
            (crate::history::reader::session_id("cc101", &identity(k).unwrap()), s.stamp[1])
        }).collect();
        let lengths: Vec<_> = requested.iter().map(|key| sizes.get(key).copied().unwrap_or(0)).collect();
        println!("visible bytes {lengths:?}");
        return;
    }
    let mut sizes = cc.states.values().map(|s| s.stamp[1]).collect::<Vec<_>>();
    sizes.sort_unstable_by(|a,b| b.cmp(a));
    println!("desktop volume largest bytes {:?}", &sizes[..sizes.len().min(5)]);
}

#[test]
#[ignore = "authorized, read-only local cc101 smoke; counts and elapsed times only"]
fn cc101_local_readonly_smoke() {
    let local = Local::connect(&Cli).expect("local daemon/image unavailable");
    let ws = local.windows().expect("window discovery failed");
    assert!(!ws.is_empty(), "no live window");
    let query = json!({"mode":"window","previous":{},"priority":[]});
    let mut source = Cc101::default();
    let start = Instant::now();
    source
        .apply(
            &local
                .window(&ws[0], query.clone())
                .expect("window read failed"),
        )
        .expect("invalid metadata");
    println!(
        "window records={} elapsed_ms={}",
        source.states.values().filter(|s| !s.cwd.is_empty()).count(),
        start.elapsed().as_millis()
    );
    assert_eq!(local.helper_count().unwrap(), 0);
    let start = Instant::now();
    source
        .apply(&local.helper(query).expect("helper read failed"))
        .expect("invalid metadata");
    println!(
        "helper records={} elapsed_ms={}",
        source.states.values().filter(|s| !s.cwd.is_empty()).count(),
        start.elapsed().as_millis()
    );
    let count = local.helper_count().unwrap();
    println!("residual_helpers={count}");
    assert_eq!(count, 0);
    let start = Instant::now();
    let r = resolve(&local, &ws.iter().map(|w| w.pid).collect::<Vec<_>>(), None)
        .expect("identity probe failed");
    println!(
        "window_count={} known={} ambiguous={} elapsed_ms={}",
        ws.len(),
        r.values()
            .filter(|v| matches!(v, Running::Known(_)))
            .count(),
        r.values()
            .filter(|v| matches!(v, Running::Ambiguous(_)))
            .count(),
        start.elapsed().as_millis()
    );
    assert_eq!(r.len(), ws.len());
}
