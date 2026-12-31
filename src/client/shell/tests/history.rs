use super::*;
use crate::api::schema::{
    HistoryItem, HistoryOpened, HistoryPage, HistorySource, Method, Request, ResponseResult,
};
use std::time::{Duration, Instant};
use MouseButton::Left;
use MouseEventKind::{Down, Drag, Up};

fn setup() -> ClientShellState {
    let mut s = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    s.set_endpoint_methods(Some(
        [
            "workspace.focus",
            "pane.focus",
            "history.list",
            "history.open",
            "history.active",
        ]
        .map(String::from)
        .into(),
    ));
    s.set_snapshot(Box::new(snapshot()));
    s.set_pane_surface(surface());
    s.sidebar_section_split = 0.75;
    paint(&mut s);
    s
}
fn paint(s: &mut ClientShellState) -> String {
    frame_rows(&s.compose(120, 48).unwrap())
        .join("\n")
        .replace(' ', "")
}
fn mouse(s: &mut ClientShellState, rect: Rect, kind: MouseEventKind) -> ClientShellInput {
    s.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
        kind,
        // Past the folder icon, on the name or title.
        column: rect.x + 10,
        row: rect.y,
        modifiers: KeyModifiers::empty(),
    })])
}
fn click(s: &mut ClientShellState, rect: Rect) -> ClientShellInput {
    let down = mouse(s, rect, Down(Left));
    assert!(down.actions.is_empty() && down.requests.is_empty());
    mouse(s, rect, Up(Left))
}
fn card(s: &mut ClientShellState, n: usize) -> ClientShellInput {
    let rect = s.hits.workspaces[n].rect;
    click(s, rect)
}
fn row(s: &mut ClientShellState, n: usize) -> ClientShellInput {
    let rect = s.hits.history[n].rect;
    click(s, rect)
}
fn tick(s: &mut ClientShellState, ms: u64) -> ClientShellInput {
    let mut out = ClientShellInput::default();
    s.tick_history(Instant::now() + Duration::from_millis(ms), &mut out);
    out
}
fn request(out: ClientShellInput) -> Request {
    assert_eq!(out.actions.len(), 1);
    let ClientShellAction::Endpoint { request, .. } = out.actions.into_iter().next().unwrap()
    else {
        panic!("expected endpoint request")
    };
    *request
}
fn list(s: &mut ClientShellState, ms: u64, limit: u8, cursor: Option<&str>) -> String {
    let req = request(tick(s, ms));
    let Method::HistoryList(p) = req.method else {
        panic!("expected list")
    };
    assert_eq!(p.limit, Some(limit));
    assert_eq!(p.cursor.as_deref(), cursor);
    req.id
}
fn page(start: usize, end: usize, next: bool) -> HistoryPage {
    HistoryPage {
        workspace_id: "ws_1".into(),
        revision: "r".into(),
        items: (start..end)
            .map(|i| HistoryItem {
                key: format!("k{i}"),
                provider: ["pi", "codex", "cc101"][i % 3].into(),
                title: format!("Example{i} 中文测试截断标题测试截断标题"),
                updated_ms: 0,
            })
            .collect(),
        next: next.then(|| format!("c{end}")),
        sources: vec![HistorySource {
            provider: "pi".into(),
            status: "ready".into(),
            reason: None,
        }],
    }
}
fn reply(s: &mut ClientShellState, id: &str, p: HistoryPage) -> String {
    let (_, actions) = s.handle_endpoint_result("boot-1", id, Ok(ResponseResult::HistoryPage(p)));
    assert!(actions.is_empty());
    paint(s)
}
fn failure(code: &str) -> Result<ResponseResult, ClientShellEndpointError> {
    Err(ClientShellEndpointError {
        code: Some(code.into()),
        message: "not for display".into(),
    })
}
fn expanded(s: &ClientShellState) -> Vec<&str> {
    s.history
        .shown(&ClientEndpointId::Local)
        .iter()
        .map(|p| p.workspace())
        .collect()
}
fn expand(s: &mut ClientShellState) -> String {
    assert!(card(s, 0).actions.is_empty());
    assert!(paint(s).contains("正在读取"));
    list(s, 1, 5, None)
}

#[test]
fn history_focus_needs_success_and_matching_snapshot_in_either_order() {
    for snapshot_first in [false, true] {
        let mut s = setup();
        let mut snap = snapshot();
        let mut second = snap.workspaces[0].clone();
        second.workspace_id = "ws_2".into();
        second.focused = false;
        snap.workspaces.push(second);
        s.set_snapshot(Box::new(snap.clone()));
        paint(&mut s);
        let focus = request(card(&mut s, 1));
        assert!(matches!(focus.method, Method::WorkspaceFocus(_)));
        let apply = |s: &mut ClientShellState| {
            let mut next = snap.clone();
            next.focused_workspace_id = Some("ws_2".into());
            next.workspaces[0].focused = false;
            next.workspaces[1].focused = true;
            s.set_snapshot(Box::new(next));
            paint(s);
        };
        if snapshot_first {
            apply(&mut s);
        }
        assert!(tick(&mut s, 50).actions.is_empty());
        s.handle_endpoint_result("boot-1", &focus.id, Ok(ResponseResult::Ok {}));
        if !snapshot_first {
            assert!(tick(&mut s, 50).actions.is_empty());
            apply(&mut s);
        }
        let req = request(tick(&mut s, 100));
        assert!(matches!(req.method,Method::HistoryList(p) if p.workspace_id=="ws_2"));
        paint(&mut s);
        assert_eq!(s.hits.history.len(), 1);
        assert!(card(&mut s, 1).actions.is_empty());
        let mut late = page(0, 5, true);
        late.workspace_id = "ws_2".into();
        reply(&mut s, &req.id, late);
        assert!(s.hits.history.is_empty());
        assert!(tick(&mut s, 60_000).actions.is_empty());
        card(&mut s, 1);
        paint(&mut s);
        assert_eq!(s.hits.history.len(), 1);
    }
}

#[test]
fn history_latest_click_wins_and_denied_focus_never_lists() {
    let mut s = setup();
    let mut snap = snapshot();
    let mut second = snap.workspaces[0].clone();
    second.workspace_id = "ws_2".into();
    second.focused = false;
    snap.workspaces.push(second);
    s.set_snapshot(Box::new(snap));
    paint(&mut s);
    let denied = request(card(&mut s, 1));
    s.handle_endpoint_result("boot-1", &denied.id, failure("endpoint_busy"));
    assert!(expanded(&s).is_empty() && tick(&mut s, 500).actions.is_empty());
    let old = request(card(&mut s, 1));
    let latest = request(card(&mut s, 0));
    s.handle_endpoint_result("boot-1", &old.id, Ok(ResponseResult::Ok {}));
    assert!(tick(&mut s, 100).actions.is_empty());
    s.handle_endpoint_result("boot-1", &latest.id, Ok(ResponseResult::Ok {}));
    let req = request(tick(&mut s, 100));
    assert!(matches!(req.method, Method::HistoryList(p) if p.workspace_id == "ws_1"));
    let mut changed = snapshot();
    changed.workspaces[0].new_workspace_cwd = "/another".into();
    s.set_snapshot(Box::new(changed));
    // The project moved to another directory: its sessions are read again.
    let text = reply(&mut s, &req.id, page(0, 5, false));
    assert!(text.contains("正在读取") && !text.contains("Example"));
    assert_eq!(s.hits.history.len(), 1);
    list(&mut s, 100, 5, None);
}

#[test]
fn history_requires_local_advertisement_and_fences_handoffs_and_reconnections() {
    let mut s = setup();
    s.set_endpoint_methods(None);
    assert!(matches!(
        request(card(&mut s, 0)).method,
        Method::WorkspaceFocus(_)
    ));
    assert!(expanded(&s).is_empty());
    let (mut s, remote) = endpoints::state_with_remote();
    s.set_endpoint_methods(Some(vec!["history.list".into(), "workspace.focus".into()]));
    paint(&mut s);
    assert!(matches!(
        card(&mut s, 0).actions.as_slice(),
        [ClientShellAction::ActivateEndpoint {
            endpoint_id: ClientEndpointId::Local,
            ..
        }]
    ));
    paint(&mut s);
    let id = list(&mut s, 5, 5, None);
    reply(&mut s, &id, page(0, 1, false));
    assert_eq!(s.hits.history.len(), 1);
    assert!(row(&mut s, 0).actions.is_empty());
    assert!(s.visible_endpoint_notice.is_some());
    assert!(s.activate_endpoint_projection(&remote));
    paint(&mut s);
    // Another machine is active: nothing to show or read, but nothing forgotten.
    assert!(s.hits.history.is_empty() && tick(&mut s, 60_000).actions.is_empty());
    let local = s
        .hits
        .workspaces
        .iter()
        .find(|h| h.endpoint_id.is_local())
        .unwrap()
        .rect;
    assert!(matches!(
        click(&mut s, local).actions.as_slice(),
        [ClientShellAction::ActivateEndpoint {
            target: Some(_),
            ..
        }]
    ));
    assert!(s.activate_endpoint_projection(&ClientEndpointId::Local));
    s.history_activation_complete();
    assert!(paint(&mut s).contains("Example0"));
    assert_eq!(expanded(&s), ["ws_1"]);
    let id = list(&mut s, 5, 5, None);
    s.set_endpoint_snapshot_for_generation(&ClientEndpointId::Local, 2, Box::new(snapshot()));
    reply(&mut s, &id, page(0, 1, false));
    assert!(expanded(&s).is_empty());
}

#[test]
fn history_loading_empty_partial_failures_retry_and_collapse() {
    let mut s = setup();
    let id = expand(&mut s);
    let mut p = page(0, 0, false);
    p.sources[0].status = "loading".into();
    let text = reply(&mut s, &id, p);
    assert!(text.contains("正在读取") && !text.contains("暂无历史"));
    let id = list(&mut s, 600, 5, None);
    assert!(reply(&mut s, &id, page(0, 0, false)).contains("暂无历史会话"));
    let id = list(&mut s, 6000, 5, None);
    let mut p = page(0, 5, false);
    p.sources.push(HistorySource {
        provider: "cc101".into(),
        status: "unavailable".into(),
        reason: None,
    });
    let text = reply(&mut s, &id, p);
    assert!(["Pi", "Codex", "cc101暂时读不到", "…", "年"]
        .iter()
        .all(|word| text.contains(word)));
    assert_eq!(s.hits.history.len(), 6);
    assert!(s.hits.history.iter().all(|h| h.rect.height == 1));
    assert_eq!(s.hits.history[0].rect.y, s.hits.workspaces[0].rect.bottom());
    row(&mut s, 5);
    let id = list(&mut s, 1, 5, None);
    s.handle_endpoint_result("boot-1", &id, failure("endpoint_timeout"));
    assert!(paint(&mut s).contains("读取超时"));
    assert!(tick(&mut s, 60000).actions.is_empty());
    row(&mut s, 5);
    let id = list(&mut s, 1, 5, None);
    s.mark_endpoint_disconnected(&ClientEndpointId::Local);
    s.handle_endpoint_result(
        "boot-1",
        &id,
        Ok(ResponseResult::HistoryPage(page(0, 5, false))),
    );
    assert!(expanded(&s).is_empty());
}

#[test]
fn history_more_appends_in_fives_and_rebuilds_stale_prefix_without_mixing() {
    for total in [1, 5, 6, 11, 31] {
        let mut s = setup();
        let id = expand(&mut s);
        reply(&mut s, &id, page(0, 5.min(total), total > 5));
        for n in (5..total).step_by(5) {
            // Additional pages need not fit below the first newly revealed row.
            s.workspace_scroll = s.hits.workspace_max_scroll;
            assert!(paint(&mut s).contains("展开更多"), "total={total} n={n}");
            let r = s.hits.history.last().unwrap().rect;
            click(&mut s, r);
            paint(&mut s);
            let id = list(&mut s, 2, 5, Some(&format!("c{n}")));
            assert!(tick(&mut s, 6000).actions.is_empty());
            reply(&mut s, &id, page(n, total.min(n + 5), total > n + 5));
        }
        assert!(!paint(&mut s).contains("展开更多"));
        assert_eq!(s.history.shown(&ClientEndpointId::Local)[0].len(), total);
        if total == 31 {
            assert!(s.hits.workspace_max_scroll > 0);
            s.workspace_scroll = s.hits.workspace_max_scroll;
            assert!(paint(&mut s).contains("Example30"));
            assert!(s.hits.history.last().unwrap().rect.bottom() <= s.hits.workspace_body.bottom());
            let id = list(&mut s, 6000, 25, None);
            reply(&mut s, &id, page(0, 25, true));
            assert!(tick(&mut s, 100).actions.is_empty());
        }
    }
    let mut s = setup();
    let id = expand(&mut s);
    reply(&mut s, &id, page(0, 5, true));
    row(&mut s, 5);
    let id = list(&mut s, 1, 5, Some("c5"));
    s.handle_endpoint_result("boot-1", &id, failure("history_stale"));
    let id = list(&mut s, 2, 10, None);
    let mut replacement = page(1, 11, false);
    replacement.revision = "new".into();
    let text = reply(&mut s, &id, replacement);
    assert!(!text.contains("Example0"));
    assert_eq!(s.hits.history.len(), 10);
}

#[test]
fn history_refresh_preserves_the_first_visible_key_and_skips_unchanged_redraws() {
    let mut s = setup();
    let id = expand(&mut s);
    reply(&mut s, &id, page(0, 5, true));
    let id = list(&mut s, 6000, 5, None);
    let (repaint, _) = s.handle_endpoint_result(
        "boot-1",
        &id,
        Ok(ResponseResult::HistoryPage(page(0, 5, true))),
    );
    assert!(!repaint);
    for n in (5..15).step_by(5) {
        row(&mut s, n);
        let id = list(&mut s, 2, 5, Some(&format!("c{n}")));
        reply(&mut s, &id, page(n, n + 5, true));
    }
    s.workspace_scroll = 4;
    let before = s.compose(120, 18).unwrap();
    let top = s.hits.workspace_body.y as usize;
    let line = frame_rows(&before)[top].clone();
    assert!(line.contains("Example3"));
    let id = list(&mut s, 6000, 15, None);
    let mut moved = page(1, 16, true);
    moved.revision = "new".into();
    s.handle_endpoint_result("boot-1", &id, Ok(ResponseResult::HistoryPage(moved)));
    let after = s.compose(120, 18).unwrap();
    assert_eq!(line, frame_rows(&after)[top]);
}

#[test]
fn history_press_cancels_on_drag_scroll_or_replacement_and_color_collapse() {
    let mut s = setup();
    s.workspace_colors.insert(
        "ws_1".into(),
        crate::client::shell::workspace_colors::WorkspaceColorTag::Red,
    );
    paint(&mut s);
    let id = expand(&mut s);
    reply(&mut s, &id, page(0, 5, true));
    let r = s.hits.history[0].rect;
    for k in [Drag(Left), MouseEventKind::ScrollDown] {
        mouse(&mut s, r, Down(Left));
        mouse(&mut s, r, k);
        let out = mouse(&mut s, r, Up(Left));
        assert!(out.actions.is_empty() && out.requests.is_empty());
    }
    let id = list(&mut s, 6000, 5, None);
    mouse(&mut s, r, Down(Left));
    let mut next = page(1, 6, true);
    next.revision = "next".into();
    reply(&mut s, &id, next);
    assert!(mouse(&mut s, r, Up(Left)).actions.is_empty());
    let header = s.hits.color_headers[0].rect;
    click(&mut s, header);
    paint(&mut s);
    // Hidden with its tag, so nothing is read until the tag opens again.
    assert!(s.hits.history.is_empty());
    assert!(tick(&mut s, 60_000).actions.is_empty());
    click(&mut s, header);
    assert!(paint(&mut s).contains("Example1"));
    list(&mut s, 60_000, 5, None);
}

#[test]
fn history_open_is_single_shot_and_uses_returned_location_without_focus_request() {
    for disposition in ["created", "focused"] {
        let mut s = setup();
        let id = expand(&mut s);
        reply(&mut s, &id, page(0, 1, false));
        let req = request(row(&mut s, 0));
        assert!(
            matches!(req.method,Method::HistoryOpen(p) if p.workspace_id=="ws_1" && p.key=="k0")
        );
        paint(&mut s);
        assert!(row(&mut s, 0).actions.is_empty());
        let target = HistoryOpened {
            disposition: disposition.into(),
            workspace_id: "ws_2".into(),
            tab_id: "tab_2".into(),
            pane_id: "pane_2".into(),
        };
        let (changed, actions) =
            s.handle_endpoint_result("boot-1", &req.id, Ok(ResponseResult::HistoryOpened(target)));
        assert!(changed && actions.is_empty());
        paint(&mut s);
        assert!(row(&mut s, 0).actions.is_empty());
        let mut snap = snapshot();
        snap.focused_workspace_id = Some("ws_2".into());
        snap.focused_tab_id = Some("tab_2".into());
        snap.focused_pane_id = Some("pane_2".into());
        s.set_snapshot(Box::new(snap));
        assert!(s.reveal_focused_tab && s.reveal_focused_workspace);
    }
}

fn active_reply(s: &mut ClientShellState, id: &str, title: &str) {
    use crate::api::schema::{HistoryActive, HistoryActiveItem};
    let items = vec![HistoryActiveItem {
        pane_id: "pane_1".into(),
        workspace_id: "ws_1".into(),
        provider: "pi".into(),
        title: Some(title.into()),
        project_folder: "demo".into(),
        status: "ready".into(),
    }];
    let (_, actions) = s.handle_endpoint_result(
        "boot-1",
        id,
        Ok(ResponseResult::HistoryActive(HistoryActive {
            revision: "r".into(),
            items,
        })),
    );
    assert!(actions.is_empty());
}

#[test]
fn history_active_debounces_visible_agents_and_uses_real_titles_across_refreshes() {
    let mut s = setup();
    let mut snap = snapshot();
    let mut a = endpoints::agent("alias", AgentStatus::Idle, 1);
    a.terminal_title_stripped = Some("π - directory".into());
    snap.agents.push(a.clone());
    let mut second = a.clone();
    second.pane_id = "pane_2".into();
    second.agent = Some("claude".into());
    second.terminal_title_stripped = Some("window fallback".into());
    snap.agents.push(second);
    s.set_snapshot(Box::new(snap.clone()));
    let text = paint(&mut s);
    assert!(text.contains("正在读取") && text.contains("windowfallback"));
    assert!(tick(&mut s, 0).actions.is_empty());
    assert!(tick(&mut s, 100).actions.is_empty());
    let req = request(tick(&mut s, 300));
    assert!(matches!(req.method,Method::HistoryActive(p) if p.pane_ids==["pane_1","pane_2"]));
    assert!(tick(&mut s, 6000).actions.is_empty());
    active_reply(&mut s, &req.id, "before");
    let text = paint(&mut s);
    assert!(text.contains("before") && text.contains("windowfallback"));
    let id = expand(&mut s);
    let mut p = page(0, 1, false);
    p.items[0].title = "before".into();
    reply(&mut s, &id, p.clone());
    let req = request(tick(&mut s, 5000));
    assert!(matches!(req.method, Method::HistoryList(_)));
    p.revision = "after".into();
    p.items[0].title = "after".into();
    reply(&mut s, &req.id, p);
    // Subsequent list work is not due yet, but the agent binding changed.
    snap.agents[0].state_change_seq += 1;
    s.set_snapshot(Box::new(snap.clone()));
    paint(&mut s);
    assert!(tick(&mut s, 0).actions.is_empty());
    let req = request(tick(&mut s, 300));
    assert!(matches!(req.method, Method::HistoryActive(_)));
    active_reply(&mut s, &req.id, "after");
    assert_eq!(paint(&mut s).matches("after").count(), 2);
    assert!(tick(&mut s, 300).actions.is_empty());
    card(&mut s, 0);
    paint(&mut s);
    let req = request(tick(&mut s, 6000));
    snap.agents[0].state_change_seq += 1;
    s.set_snapshot(Box::new(snap));
    active_reply(&mut s, &req.id, "late");
    let text = paint(&mut s);
    assert!(!text.contains("late") && !text.contains("after"));
    s.sidebar_collapsed = true;
    paint(&mut s);
    assert!(tick(&mut s, 10000).actions.is_empty());
}

#[test]
fn history_active_retries_and_keeps_only_bound_titles_until_ready() {
    use crate::api::schema::{HistoryActive, HistoryActiveItem};
    let mut s = setup();
    let mut snap = snapshot();
    snap.agents
        .push(endpoints::agent("alias", AgentStatus::Idle, 1));
    s.set_snapshot(Box::new(snap));
    assert!(paint(&mut s).contains("正在读取"));
    tick(&mut s, 0);
    let req = request(tick(&mut s, 300));
    active_reply(&mut s, &req.id, "original");
    for (status, wait, expected) in [
        ("unavailable", 6000, "original"),
        ("checking", 1200, "original"),
        ("ready", 1200, "未命名会话"),
    ] {
        let req = request(tick(&mut s, wait));
        let item = HistoryActiveItem {
            pane_id: "pane_1".into(),
            workspace_id: "ws_1".into(),
            provider: "pi".into(),
            title: None,
            project_folder: "demo".into(),
            status: status.into(),
        };
        s.handle_endpoint_result(
            "boot-1",
            &req.id,
            Ok(ResponseResult::HistoryActive(HistoryActive {
                revision: "new".into(),
                items: vec![item],
            })),
        );
        assert!(paint(&mut s).contains(expected));
    }
}

#[test]
fn history_active_local_only_and_ignores_missing_capability_and_stale_binding() {
    let (mut s, remote) = endpoints::state_with_remote();
    let mut snap = snapshot();
    snap.agents
        .push(endpoints::agent("alias", AgentStatus::Idle, 1));
    s.set_snapshot(Box::new(snap.clone()));
    let mut other = snap.clone();
    other.boot_id = "remote-boot".into();
    s.set_endpoint_snapshot(&remote, Box::new(other));
    paint(&mut s);
    assert!(tick(&mut s, 0).actions.is_empty() && tick(&mut s, 6000).actions.is_empty());
    s.set_endpoint_methods(Some(vec!["history.active".into()]));
    assert!(tick(&mut s, 0).actions.is_empty());
    let req = request(tick(&mut s, 300));
    assert!(matches!(req.method,Method::HistoryActive(p) if p.pane_ids==["pane_1"]));
    active_reply(&mut s, &req.id, "uniqueLocal");
    let text = paint(&mut s);
    assert_eq!(text.matches("uniqueLocal").count(), 1);
    assert!(text.contains("未命名会话"));
    let req = request(tick(&mut s, 6000));
    s.set_endpoint_snapshot_for_generation(&ClientEndpointId::Local, 2, Box::new(snap));
    s.set_pane_surface(surface());
    active_reply(&mut s, &req.id, "late");
    assert!(!paint(&mut s).contains("late"));
}

#[test]
#[ignore = "manual release profile: none, one or five projects expanded"]
fn history_render_scale_profile() {
    for count in [1, 15] {
        for expanded in [0, 1, 5] {
            let mut s = setup();
            let mut snap = snapshot();
            let template = snap.workspaces[0].clone();
            for i in 2..=6 {
                let mut w = template.clone();
                w.workspace_id = format!("ws_{i}");
                w.number = i;
                w.focused = false;
                snap.workspaces.push(w);
            }
            for i in 0..count {
                let mut pane = snap.panes[0].clone();
                if i > 0 {
                    pane.pane_id = format!("p{i}");
                    pane.focused = false;
                    snap.panes.push(pane.clone());
                }
                let mut agent = endpoints::agent("sample", AgentStatus::Idle, 1);
                agent.pane_id = pane.pane_id;
                agent.focused = pane.focused;
                snap.agents.push(agent);
            }
            s.set_snapshot(Box::new(snap));
            for i in 1..=expanded {
                s.workspace_scroll = 0;
                s.compose(120, 200).unwrap();
                let id = format!("ws_{i}");
                let icon = s
                    .hits
                    .workspaces
                    .iter()
                    .find(|h| h.workspace_id == id)
                    .unwrap()
                    .expander;
                for kind in [Down(Left), Up(Left)] {
                    s.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
                        kind,
                        column: icon.x + 1,
                        row: icon.y,
                        modifiers: KeyModifiers::empty(),
                    })]);
                }
                s.compose(120, 200).unwrap();
                let request = list(&mut s, 2, 5, None);
                let mut p = page(0, 5, true);
                p.workspace_id = id;
                reply(&mut s, &request, p);
            }
            assert_eq!(
                s.history
                    .shown(&ClientEndpointId::Local)
                    .iter()
                    .map(|p| p.len())
                    .sum::<usize>(),
                expanded * 6
            );
            s.workspace_scroll = 0;
            let mut samples = Vec::new();
            for i in 0..220 {
                let start = Instant::now();
                std::hint::black_box(s.compose(120, 40).unwrap());
                if i >= 20 {
                    samples.push(start.elapsed().as_nanos());
                }
            }
            samples.sort_unstable();
            eprintln!(
                "history panes={count} expanded={expanded} median_ns={} p95_ns={}",
                samples[100], samples[190]
            );
        }
    }
}

#[test]
fn history_ambiguity_requires_explicit_choice_and_errors_never_replay_open() {
    for code in [
        "history_ambiguous",
        "history_stale",
        "history_launch_failed",
        "endpoint_timeout",
        "endpoint_busy",
    ] {
        let mut s = setup();
        let id = expand(&mut s);
        reply(&mut s, &id, page(0, 1, false));
        let req = request(row(&mut s, 0));
        let (_, actions) = s.handle_endpoint_reply(
            vec!["gone".into(), "pane_1".into()],
            "boot-1",
            &req.id,
            failure(code),
        );
        assert!(actions.is_empty());
        let text = paint(&mut s);
        assert!(tick(&mut s,6000).actions.iter().all(|a|matches!(a,ClientShellAction::Endpoint{request,..} if matches!(request.method,Method::HistoryList(_)))));
        if code == "history_ambiguous" {
            assert!(text.contains("可能已在其他窗格打开"));
            assert!(
                matches!(request(row(&mut s,2)).method,Method::PaneFocus(p) if p.pane_id=="pane_1")
            );
        } else {
            assert!(!s
                .visible_endpoint_notice
                .as_ref()
                .unwrap()
                .body
                .contains("not for display"));
        }
    }
}
