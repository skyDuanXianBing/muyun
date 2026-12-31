use super::*;
use crate::api::schema::{TranscriptQueueParams, TranscriptTarget};

fn input(i: usize, j: usize) -> Input {
    Input {
        session_id: format!("{i:064x}"),
        pane_id: "p".into(),
        terminal_id: "t".into(),
        workspace_id: "w".into(),
        client_id: format!("c{j}"),
        text: format!("sensitive-{j}"),
        expires_at_ms: 1,
    }
}
const FG: (u32, u64) = (42, 99);
fn params(p: &Input, id: &str) -> TranscriptQueueParams {
    TranscriptQueueParams {
        target: TranscriptTarget {
            workspace_id: p.workspace_id.clone(),
            pane_id: p.pane_id.clone(),
            terminal_id: p.terminal_id.clone(),
            session_id: p.session_id.clone(),
        },
        queue_id: id.into(),
        client_id: "click".into(),
        expires_at_ms: 1,
        index: None,
        text: None,
    }
}

#[test]
fn command_identity_survives_handoff_and_stale_options_pause_without_consuming() {
    let mut q = Queues::default();
    let mut p = input(0, 0);
    p.text = "$docs hello".into();
    let cmd = "a".repeat(64);
    let id = q.enqueue(&p, FG, 4, None, Some(cmd.clone())).unwrap();
    let mut edit = params(&p, &id);
    edit.text = Some("turned into ordinary text".into());
    assert_eq!(
        q.change(&Method::TranscriptQueueEdit(edit), &p, FG, 4, false),
        Err("unsupported")
    );
    let saved: Vec<Saved> =
        serde_json::from_value(serde_json::to_value(q.save()).unwrap()).unwrap();
    assert_eq!(saved[0].items[0].command.as_ref(), Some(&cmd));
    let line = q.lines.get_mut(&p.session_id).unwrap();
    let (tx, receipt) = mpsc::channel();
    line.flight = Some(Flight {
        receipt,
        started: false,
    });
    tx.send(r#"{"error":{"code":"option_gone"}}"#.into())
        .unwrap();
    line.collect();
    assert_eq!(line.data.pause.as_deref(), Some("option_gone"));
    assert_eq!(line.data.items[0].command.as_ref(), Some(&cmd));
}

#[test]
fn bounds_identity_and_redaction() {
    let mut q = Queues::default();
    q.enqueue(&input(0, 0), FG, 4, None, None).unwrap();
    assert_eq!(
        q.enqueue(&input(0, 0), FG, 4, None, None),
        Err("duplicate_request")
    );
    assert_eq!(q.enqueue(&input(0, 1), (42, 98), 4, None, None), Err(STALE));
    for i in 0..8 {
        for j in usize::from(i == 0)..8 {
            q.enqueue(&input(i, j), FG, 4, None, None).unwrap();
        }
        assert_eq!(q.enqueue(&input(i, 9), FG, 4, None, None), Err("conflict"));
    }
    assert_eq!(q.enqueue(&input(9, 0), FG, 4, None, None), Err("conflict"));
    let saved: Vec<Saved> =
        serde_json::from_slice(&serde_json::to_vec(&q.save()).unwrap()).unwrap();
    assert_eq!(saved.len(), 8);
    assert!(saved.iter().all(|r| r.items[7].input.text == "sensitive-7"));
    let mut edit = params(&input(0, 0), "row");
    edit.text = Some("sensitive-text".into());
    assert!(!format!("{:?}", Method::TranscriptQueueEdit(edit)).contains("sensitive"));
}
#[test]
fn no_cross_binding_or_edits_in_flight() {
    let mut q = Queues::default();
    let p = input(0, 0);
    let a = q.enqueue(&p, FG, 4, None, None).unwrap();
    let b = q.enqueue(&input(0, 1), FG, 4, None, None).unwrap();
    let mut edit = params(&p, &b);
    edit.text = Some("/exit".into());
    assert_eq!(
        q.change(&Method::TranscriptQueueEdit(edit), &p, FG, 4, false),
        Err("unsupported")
    );
    let mut mov = params(&p, &b);
    mov.index = Some(0);
    let change = Method::TranscriptQueueMove(mov);
    let mut other = p.clone();
    other.terminal_id = "other".into();
    assert_eq!(q.change(&change, &other, FG, 4, false), Err(STALE));
    q.change(&change, &p, FG, 4, false).unwrap();
    assert_eq!(q.lines[&p.session_id].data.items[0].id, b);
    let (tx, receipt) = mpsc::channel();
    q.lines.get_mut(&p.session_id).unwrap().flight = Some(Flight {
        receipt,
        started: true,
    });
    assert_eq!(
        q.change(
            &Method::TranscriptQueueRemove(params(&p, &b)),
            &p,
            FG,
            4,
            false
        ),
        Err("queue_gone")
    );
    drop(tx);
    let line = q.lines.get_mut(&p.session_id).unwrap();
    line.collect();
    assert_eq!(line.data.items.len(), 1);
    assert_eq!(line.data.items[0].id, a);
    assert_eq!(line.data.pause.as_deref(), Some("uncertain"));
}
#[test]
fn stop_pauses_the_bound_queue_and_preserves_all_items() {
    let mut q = Queues::default();
    let p = input(0, 0);
    let head = q.enqueue(&p, FG, 5, None, None).unwrap();
    q.enqueue(&input(0, 1), FG, 5, None, None).unwrap();
    let mut stale = p.clone();
    stale.terminal_id = "other".into();
    q.stop(&stale);
    assert!(q.lines[&p.session_id].data.pause.is_none());
    q.stop(&p);
    let line = &q.lines[&p.session_id];
    assert_eq!(line.data.pause.as_deref(), Some("stopped"));
    assert_eq!(line.data.items.len(), 2);
    assert_eq!(line.data.items[0].id, head);
}
#[test]
fn failure_pauses_whole_line_until_explicit_resume() {
    let mut q = Queues::default();
    let p = input(0, 0);
    let a = q.enqueue(&p, FG, 4, None, None).unwrap();
    q.enqueue(&input(0, 1), FG, 4, None, None).unwrap();
    let (tx, receipt) = mpsc::channel();
    let line = q.lines.get_mut(&p.session_id).unwrap();
    line.flight = Some(Flight {
        receipt,
        started: false,
    });
    tx.send(r#"{"error":{"code":"quota"}}"#.into()).unwrap();
    line.collect();
    assert_eq!(line.data.pause.as_deref(), Some("quota"));
    assert_eq!(line.data.items.len(), 2);
    let resume = Method::TranscriptQueueResume(params(&p, &a));
    assert_eq!(q.change(&resume, &p, FG, 5, true), Err("agent_working"));
    q.change(&resume, &p, FG, 5, false).unwrap();
    assert_eq!(q.lines[&p.session_id].data.revision, 5);
    let gate = Gate {
        last: Some([3; 32]),
        approved: false,
        revision: 4,
        foreground: FG,
    };
    assert_eq!(gate.settled(Ok([3; 32])), Err("status_unknown"));
    assert_eq!(gate.settled(Err("source_error")), Err("source_error"));
    assert_eq!(gate.settled(Ok([4; 32])), Ok(Some([4; 32])));
}
