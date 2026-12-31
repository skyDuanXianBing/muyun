use super::*;
use crate::api::schema::{Method, ResponseResult, TranscriptHint};
use std::time::Instant;

fn setup(count: usize) -> ClientShellState {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_endpoint_methods(Some(
        ["transcript.prediction", "transcript.accept_prediction"]
            .map(String::from)
            .into(),
    ));
    let mut snap = snapshot();
    let mut f = surface();
    let mut buf = Buffer::empty(Rect::new(0, 0, 64, 30));
    for i in 0..count {
        let mut pane = snap.panes[0].clone();
        pane.pane_id = format!("pane_{}", i + 1);
        pane.focused = i == 0;
        if i > 0 {
            snap.panes.push(pane.clone());
        }
        let mut a = endpoints::agent("example", AgentStatus::Idle, 2);
        a.agent = Some("codex".into());
        a.focused = i == 0;
        a.pane_id = pane.pane_id.clone();
        snap.agents.push(a);
        let mut p = f.panes[0].clone();
        p.pane_id = pane.pane_id;
        p.focused = i == 0;
        p.rect = SurfaceRect {
            x: 0,
            y: i as u16 * 2,
            width: 64,
            height: 2,
        };
        p.inner_rect = p.rect;
        if i == 0 {
            f.panes[0] = p;
        } else {
            f.panes.push(p);
        }
        buf.set_string(0, i as u16 * 2, "answer", Style::default());
        buf.set_string(0, i as u16 * 2 + 1, "› ", Style::default());
        buf.set_string(
            2,
            i as u16 * 2 + 1,
            "Try an example",
            Style::default().add_modifier(Modifier::DIM),
        );
    }
    let mut cursor = f.frame.cursor.take().unwrap();
    cursor.x = 2;
    f.frame = FrameData::from_ratatui_buffer_with_hyperlinks(&buf, Some(cursor), &[]);
    state.set_snapshot(Box::new(snap));
    state.set_pane_surface(f);
    state.compose(120, 40).unwrap();
    state
}
fn poll(state: &mut ClientShellState) -> ClientShellInput {
    let mut out = ClientShellInput::default();
    state.tick_prediction(Instant::now(), &mut out);
    out
}
fn issue(state: &mut ClientShellState) -> String {
    let out = poll(state);
    let [ClientShellAction::Endpoint { request, .. }] = &out.actions[..] else {
        panic!("expected read")
    };
    assert!(
        matches!(&request.method,Method::TranscriptPrediction(p) if p.pane_id=="pane_1" && p.binding.is_none())
    );
    request.id.clone()
}
fn reply(s: &mut ClientShellState, id: &str) -> bool {
    s.handle_endpoint_result(
        "boot-1",
        id,
        Ok(ResponseResult::TranscriptPrediction {
            suggestion: Some(TranscriptHint {
                id: "a".repeat(64),
                text: "继续？".into(),
            }),
            column: 2,
            row: 1,
            cols: 64,
        }),
    )
    .0
}
fn show(s: &mut ClientShellState) {
    let id = issue(s);
    assert!(reply(s, &id));
    let f = s.compose(120, 40).unwrap();
    assert!(s.prediction_painted());
    let at = f.cursor.as_ref().unwrap();
    let pos = usize::from(at.y) * usize::from(f.width) + usize::from(at.x);
    assert_eq!(f.cells[pos].symbol, "继");
    assert_eq!(f.cells[pos + 2].symbol, "续");
    assert_eq!(f.cells[pos].modifier, Modifier::DIM.bits());
    assert_eq!(s.pane_surface.as_ref().unwrap().frame.cells[66].symbol, "T");
}
fn forwarded(out: ClientShellInput) {
    assert!(out.actions.is_empty());
    assert!(
        matches!(out.requests.as_slice(),[ClientMessage::ClientShellPaneInput{pane_id,events}] if pane_id=="pane_1" && !events.is_empty())
    );
}
#[test]
fn prediction_only_accepts_a_painted_plain_tab_once() {
    let mut s = setup(1);
    show(&mut s);
    let out = s.handle_input_bytes(b"\t");
    assert!(out.requests.is_empty() && out.repaint);
    assert!(
        matches!(out.actions.as_slice(),[ClientShellAction::Endpoint{request,..}] if matches!(&request.method, Method::TranscriptAcceptPrediction(p) if p.pane_id=="pane_1" && p.suggestion_id=="a".repeat(64)))
    );
    assert!(!s.prediction_painted());
    forwarded(s.handle_input_bytes(b"\t"));
}
#[test]
fn prediction_does_not_intercept_slash_completion_or_other_keys() {
    let mut s = setup(1);
    show(&mut s);
    // The real Codex /mod + Tab -> /model completion owns the Tab.
    forwarded(s.handle_input_bytes(b"/mod"));
    assert!(!s.prediction_painted());
    forwarded(s.handle_input_bytes(b"\t"));
    for key in [b"\x1b[C".as_slice(), b"\x1b[Z", b"x"] {
        let mut s = setup(1);
        show(&mut s);
        forwarded(s.handle_input_bytes(key));
        assert!(!s.prediction_painted());
    }
}
#[test]
fn prediction_fences_stale_input_drafts_focus_and_capability() {
    let mut s = setup(1);
    let id = issue(&mut s);
    forwarded(s.handle_input_bytes(b"x"));
    assert!(!reply(&mut s, &id));
    forwarded(s.handle_input_bytes(b"\t"));
    let mut s = setup(1);
    let id = issue(&mut s);
    s.pane_surface.as_mut().unwrap().frame.cells[66].modifier = 0;
    assert!(reply(&mut s, &id));
    s.compose(120, 40).unwrap();
    assert!(!s.prediction_painted());
    forwarded(s.handle_input_bytes(b"\t"));
    for i in 0..4 {
        let mut s = setup(1);
        show(&mut s);
        match i {
            0 => s.snapshot.as_mut().unwrap().agents[0].agent_status = AgentStatus::Working,
            1 => s.snapshot.as_mut().unwrap().focused_pane_id = Some("elsewhere".into()),
            2 => s.pane_surface.as_mut().unwrap().panes[0].content_revision += 2,
            _ => s.outer_focused = Some(false),
        }
        let current = s
            .snapshot
            .as_ref()
            .unwrap()
            .focused_pane_id
            .clone()
            .unwrap();
        let out = s.handle_input_bytes(b"\t");
        assert!(out.actions.is_empty());
        assert!(
            matches!(&out.requests[..],[ClientMessage::ClientShellPaneInput{pane_id,..}] if pane_id==&current)
        );
    }
    let mut s = setup(1);
    s.set_endpoint_methods(Some(["transcript.prediction".into()].into()));
    assert!(poll(&mut s).actions.is_empty());
}
#[test]
#[ignore = "fixed-geometry paint profile"]
fn prediction_render_scale() {
    for count in [1, 15] {
        for active in [false, true] {
            let mut s = setup(count);
            if active {
                show(&mut s);
            }
            let mut times = Vec::new();
            for i in 0..120 {
                let start = Instant::now();
                std::hint::black_box(s.compose(120, 40).unwrap());
                if i >= 20 {
                    times.push(start.elapsed().as_nanos());
                }
            }
            assert_eq!(s.prediction_painted(), active);
            times.sort_unstable();
            eprintln!(
                "panes={count} active={active} median_ns={} p95_ns={}",
                times[50], times[95]
            );
        }
    }
}
