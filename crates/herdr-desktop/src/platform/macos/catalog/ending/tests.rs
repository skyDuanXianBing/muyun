use super::*;
fn permit() -> Permit {
    Permit {
        draft: true,
        ticket: "one".into(),
        target: json!({"session_id":"s"}),
        page: 1,
        expires: Instant::now() + Duration::from_secs(60),
        revision: "rev".into(),
        state: "working".into(),
        queued: 1,
    }
}
#[test]
fn only_a_confirmed_same_page_ticket_can_be_spent_once() {
    let mut c = Catalog::new(Roots::default(), None);
    let current = AtomicU64::new(1);
    let mut job = Job {
        page: 1,
        id: 1,
        method: "session.end".into(),
        params: json!({"sessionId":"s","ticket":"one"}),
    };
    c.ending = Some(permit());
    assert_eq!(c.end(&job, &current).unwrap_err()["code"], "needs_confirm");
    job.params["confirm"] = true.into();
    assert_eq!(c.end(&job, &current).unwrap_err()["code"], "binding_stale");
    assert!(permit().consume(&job, Instant::now()).is_ok());
    assert!(permit()
        .consume(&job, Instant::now() + Duration::from_secs(61))
        .is_err());
    job.page = 2;
    assert!(permit().consume(&job, Instant::now()).is_err());
    job.page = 1;
    job.params["sessionId"] = "other".into();
    assert!(permit().consume(&job, Instant::now()).is_err());
    let _first = Guard::acquire("guard").unwrap();
    assert!(Guard::acquire("guard").is_err());
}

#[test]
fn reopen_refusal_does_not_spend_or_extend_the_grant() {
    let mut c = Catalog::new(Roots::default(), None);
    let current = AtomicU64::new(1);
    let job = Job {
        page: 1,
        id: 2,
        method: "session.reopen".into(),
        params: json!({"sessionId":"retry"}),
    };
    let expires = Instant::now() + Duration::from_secs(60);
    c.recently_closed.insert(
        "retry".into(),
        Closed {
            spent: Default::default(),
            page: 1,
            workspace: "w".into(),
            source: "cc101".into(),
            expires,
        },
    );
    for _ in 0..2 {
        assert_eq!(c.reopen(&job, &current).unwrap_err()["code"], "unavailable");
        assert_eq!(c.recently_closed["retry"].expires, expires);
    }
    current.store(2, Ordering::Release);
    assert_eq!(
        c.reopen(&job, &current).unwrap_err()["code"],
        "binding_stale"
    );
    current.store(1, Ordering::Release);
    c.recently_closed.get_mut("retry").unwrap().expires = Instant::now();
    assert_eq!(
        c.reopen(&job, &current).unwrap_err()["code"],
        "binding_stale"
    );
}

#[test]
fn closed_view_is_only_for_the_original_page_and_verified_recent_cc101() {
    let mut c = Catalog::new(Roots::default(), None);
    let job = Job {
        page: 4,
        id: 7,
        method: "session.open".into(),
        params: json!({"sessionId":"s"}),
    };
    let open = |c: &mut Catalog| c.closed_view(&job, "s", error("not_found"));
    assert!(open(&mut c).is_err());
    let grant = Closed {
        page: 4,
        workspace: "w".into(),
        source: "cc101".into(),
        expires: Instant::now() + Duration::from_secs(45),
        spent: Default::default(),
    };
    for other in [
        Closed {
            page: 3,
            ..grant.clone()
        },
        Closed {
            source: "pi".into(),
            ..grant.clone()
        },
        Closed {
            expires: Instant::now(),
            ..grant.clone()
        },
    ] {
        c.recently_closed.insert("s".into(), other);
        assert!(open(&mut c).is_err());
    }
    c.recently_closed.insert("s".into(), grant.clone());
    assert!(c.closed_view(&job, "s", error("binding_stale")).is_err());
    let page = open(&mut c).unwrap();
    assert_eq!(page["resumeOnly"], true);
    assert_eq!(page["session"]["projectId"], "w");
    assert_eq!(page["canSubmit"], false); // no launch, never invent permission
    c.close().unwrap();
    grant.consume();
    assert!(open(&mut c).is_err());
}

#[test]
fn sending_is_excluded_but_preflight_is_still_pending() {
    let mut data = json!({"type":"transcript_controls","state":"working","queue_revision":"rev","queue":[
       {"id":"a","sending":true,"removable":false,"delivery":"queue","text":"already started"},
       {"id":"b","sending":false,"removable":false,"delivery":"queue","text":"preflight"}
    ]});
    let s = Snapshot::parse(&data).unwrap();
    assert!(s.draft);
    let mut clean = permit();
    clean.draft = false;
    assert!(!s.matches(&clean));
    data["composer"] = "empty".into();
    assert!(Snapshot::parse(&data).unwrap().matches(&clean));
    assert_eq!(s.waiting, ["preflight"]);
    assert!(s.matches(&permit()));
    data["queue_revision"] = "other".into();
    assert!(!Snapshot::parse(&data).unwrap().matches(&permit()));
    data["queue"][1]["sending"] = true.into();
    assert!(Snapshot::parse(&data).is_err());
    data["queue"] = json!([{"id":"b","sending":false,"delivery":"queue","text":"preflight"}]);
    data["state"] = "idle".into();
    assert!(Snapshot::parse(&data).unwrap().matches(&permit()));
    data["state"] = "blocked".into();
    assert!(!Snapshot::parse(&data).unwrap().matches(&permit()));
    data["queue_revision"] = Value::Null;
    assert!(Snapshot::parse(&data).is_err());
}
