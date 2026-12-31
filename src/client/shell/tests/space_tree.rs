//! The color tag → project → session tree of the expanded sidebar.
use super::*;
use crate::api::schema::{
    HistoryItem, HistoryPage, HistorySource, Method, Request, ResponseResult,
};
use crate::client::shell::workspace_colors::WorkspaceColorTag::{Blue, Green, Red};
use std::time::{Duration, Instant};
use MouseButton::Left;
use MouseEventKind::{Down, Drag, Up};

const PROJECTS: [(&str, &str); 6] = [
    ("p1", "herdr"),
    ("p2", "paper-draft"),
    ("p3", "website"),
    ("p4", "analysis"),
    ("p5", "notes"),
    ("p6", "scratch"),
];

fn tree_snapshot(focused: &str) -> ClientShellSnapshot {
    let mut snap = snapshot();
    let template = snap.workspaces[0].clone();
    snap.workspaces = PROJECTS
        .iter()
        .enumerate()
        .map(|(i, (id, label))| {
            let mut w = template.clone();
            w.workspace_id = (*id).into();
            w.label = (*label).into();
            w.new_workspace_cwd = format!("/sample/{label}");
            w.number = i + 1;
            w.focused = *id == focused;
            w.agent_status = if *id == "p2" {
                AgentStatus::Working
            } else {
                AgentStatus::Idle
            };
            w
        })
        .collect();
    snap.focused_workspace_id = Some(focused.into());
    snap
}

fn focus(s: &mut ClientShellState, id: &str) {
    s.set_snapshot(Box::new(tree_snapshot(id)));
}

fn setup() -> ClientShellState {
    let mut s = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    s.set_endpoint_methods(Some(
        [
            "workspace.focus",
            "workspace.move",
            "history.list",
            "history.open",
        ]
        .map(String::from)
        .into(),
    ));
    s.workspace_colors.extend(
        [("p1", Red), ("p2", Red), ("p3", Blue), ("p4", Green)].map(|(id, c)| (id.into(), c)),
    );
    focus(&mut s, "p1");
    s.set_pane_surface(surface());
    paint(&mut s);
    s
}

fn paint(s: &mut ClientShellState) -> Vec<String> {
    frame_rows(&s.compose(130, 60).unwrap())
}

fn mouse_at(s: &mut ClientShellState, x: u16, y: u16, kind: MouseEventKind) -> ClientShellInput {
    s.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
        kind,
        column: x,
        row: y,
        modifiers: KeyModifiers::empty(),
    })])
}

fn click_at(s: &mut ClientShellState, x: u16, y: u16) -> ClientShellInput {
    let down = mouse_at(s, x, y, Down(Left));
    assert!(down.actions.is_empty() && down.requests.is_empty());
    let out = mouse_at(s, x, y, Up(Left));
    paint(s);
    out
}

fn hit<'a>(s: &'a ClientShellState, id: &str) -> &'a WorkspaceHit {
    s.hits
        .workspaces
        .iter()
        .find(|h| h.workspace_id == id)
        .expect("project row")
}

fn click_name(s: &mut ClientShellState, id: &str) -> ClientShellInput {
    let rect = hit(s, id).rect;
    click_at(s, rect.x + 12, rect.y)
}

fn click_folder(s: &mut ClientShellState, id: &str) -> ClientShellInput {
    let icon = hit(s, id).expander;
    click_at(s, icon.x + 1, icon.y)
}

fn expanded(s: &ClientShellState) -> Vec<String> {
    s.history
        .shown(&ClientEndpointId::Local)
        .iter()
        .map(|p| p.workspace().to_owned())
        .collect()
}

fn request(out: ClientShellInput) -> Request {
    assert_eq!(out.actions.len(), 1);
    match out.actions.into_iter().next() {
        Some(ClientShellAction::Endpoint { request, .. }) => *request,
        _ => panic!("expected endpoint request"),
    }
}

fn tick(s: &mut ClientShellState, ms: u64) -> ClientShellInput {
    let mut out = ClientShellInput::default();
    s.tick_history(Instant::now() + Duration::from_millis(ms), &mut out);
    out
}

/// The next list request: its id and project.
fn list(s: &mut ClientShellState, ms: u64) -> (String, String) {
    let req = request(tick(s, ms));
    match req.method {
        Method::HistoryList(p) => (req.id, p.workspace_id),
        _ => panic!("expected a list request"),
    }
}

fn sessions(workspace: &str, count: usize) -> HistoryPage {
    HistoryPage {
        workspace_id: workspace.into(),
        revision: "r".into(),
        items: (0..count)
            .map(|i| HistoryItem {
                key: format!("{workspace}-{i}"),
                provider: ["codex", "cc101", "pi"][i % 3].into(),
                title: format!("{workspace} 示例会话 {i} 用来检查标题先占满宽度"),
                updated_ms: 0,
            })
            .collect(),
        next: None,
        sources: vec![HistorySource {
            provider: "pi".into(),
            status: "ready".into(),
            reason: None,
        }],
    }
}

fn answer(s: &mut ClientShellState, id: &str, page: HistoryPage) {
    s.handle_endpoint_result("boot-1", id, Ok(ResponseResult::HistoryPage(page)));
    paint(s);
}

/// Unfold a project through its folder icon and serve its sessions.
fn unfold(s: &mut ClientShellState, id: &str, count: usize) {
    assert!(click_folder(s, id).actions.is_empty());
    let (request, workspace) = list(s, 1);
    assert_eq!(workspace, id);
    answer(s, &request, sessions(id, count));
}

fn column_of(row: &str, needle: &str) -> usize {
    let byte = row
        .find(needle)
        .unwrap_or_else(|| panic!("{needle:?} in {row:?}"));
    unicode_width::UnicodeWidthStr::width(&row[..byte])
}

/// Sidebar text without the filler cell behind double-width symbols.
fn sidebar_lines(s: &mut ClientShellState) -> Vec<String> {
    let frame = s.compose(130, 60).unwrap();
    let width = s.hits.sidebar_divider.x;
    (0..frame.height)
        .map(|y| {
            let mut line = String::new();
            let mut x = 0;
            while x < width {
                let index = usize::from(y) * usize::from(frame.width) + usize::from(x);
                let symbol = frame.cells[index].symbol.as_str();
                line.push_str(symbol);
                x += unicode_width::UnicodeWidthStr::width(symbol).max(1) as u16;
            }
            line
        })
        .collect()
}

#[test]
fn tree_lists_tags_projects_and_sessions_at_both_widths() {
    for width in [48, 34] {
        let mut s = setup();
        s.sidebar_width = width;
        s.collapsed_color_groups.extend([Blue, Green]);
        paint(&mut s);
        unfold(&mut s, "p1", 3);
        unfold(&mut s, "p5", 2);
        let lines = sidebar_lines(&mut s);
        // Collected as evidence with `--nocapture`.
        println!("== {width} columns ==\n{}", lines.join("\n"));
        let line = |rect: Rect| lines[usize::from(rect.y)].as_str();

        let header = line(s.hits.color_headers[0].rect);
        assert_eq!(column_of(header, "▾"), 2);
        assert_eq!(column_of(header, "●"), 4);
        assert_eq!(column_of(header, "Red"), 6);
        assert_eq!(column_of(header, "2"), usize::from(width) - 3);
        assert!(line(s.hits.color_headers[1].rect).contains('▸'));

        // Tagged projects are one step in, open and closed folders differ, and the
        // path is gone.
        let open = line(hit(&s, "p1").rect);
        assert_eq!((column_of(open, "📂"), column_of(open, "herdr")), (5, 8));
        let busy = line(hit(&s, "p2").rect);
        assert_eq!(
            (column_of(busy, "📁"), column_of(busy, "paper-draft")),
            (5, 8)
        );
        assert!(busy.contains('●') && busy.contains("working") == (width == 48));
        assert!(!lines
            .iter()
            .any(|l| l.contains("/sample") || l.contains('╭')));

        // Untagged projects come last and are not nested below the tag above.
        let loose = line(hit(&s, "p5").rect);
        assert_eq!((column_of(loose, "📂"), column_of(loose, "notes")), (2, 5));
        assert!(s
            .hits
            .color_headers
            .iter()
            .all(|h| h.rect.y < hit(&s, "p5").rect.y));

        // A session lines up with its project's name; source and age end the line.
        let rows = s.hits.history.iter().map(|h| h.rect).collect::<Vec<_>>();
        assert_eq!(rows.len(), 5);
        assert_eq!(column_of(line(rows[0]), "p1 示例"), 8);
        assert_eq!(column_of(line(rows[3]), "p5 示例"), 5);
        for (rect, source) in rows.iter().zip(["Codex", "cc101", "Pi"]) {
            let text = line(*rect).trim_end();
            assert!(text.contains(source) && text.ends_with('年'), "{text}");
        }

        // Tags and projects are a text line and a blank line. Sessions are packed, and
        // one blank line separates the last one from whatever follows.
        assert!(rows.iter().all(|r| r.height == 1));
        assert!(rows[..3].windows(2).all(|r| r[1].y == r[0].bottom()));
        for (last, next) in [(rows[2], "p2"), (rows[4], "p6")] {
            assert_eq!(hit(&s, next).rect.y, last.bottom() + 1);
            // It can hold the upper half of the band below, but no text.
            assert!(!lines[usize::from(last.bottom())].contains(char::is_alphanumeric));
        }
        assert!(s
            .hits
            .workspaces
            .iter()
            .map(|h| &h.rect)
            .chain(s.hits.color_headers.iter().map(|h| &h.rect))
            .all(|r| r.height == 2));
    }
}

#[test]
fn a_cramped_session_line_drops_its_age_then_its_source_before_the_title() {
    let mut s = setup();
    unfold(&mut s, "p1", 1);
    let mut seen = Vec::new();
    for width in [48, 30, 22] {
        s.sidebar_width = width;
        let rect = {
            paint(&mut s);
            s.hits.history[0].rect
        };
        let text = sidebar_lines(&mut s)[usize::from(rect.y)].clone();
        assert!(text.contains("p1 示例"), "{text}");
        seen.push((text.contains("Codex"), text.contains('年')));
    }
    assert_eq!(seen, [(true, true), (true, false), (false, false)]);
}

#[test]
fn bands_cover_the_header_and_the_current_project_only() {
    let mut s = setup();
    let buffer = s.compose(130, 60).unwrap().to_ratatui_buffer().unwrap();
    let palette = &s.config.palette;
    let header = s.hits.color_headers[0].rect;
    let focused = hit(&s, "p1").rect;
    let tint = crate::client::shell::workspace_colors::focused_card_background(Some(Red), palette);
    for x in header.x + 1..header.right() {
        assert_eq!(buffer[(x, header.y)].bg, palette.surface0);
        // The cell behind a double-width icon is never drawn.
        if x != focused.x + 6 {
            assert_eq!(buffer[(x, focused.y)].bg, tint);
        }
        // Half blocks extend each band into the blank lines around it.
        assert_eq!(buffer[(x, header.y - 1)].symbol(), "▄");
        assert_eq!(buffer[(x, focused.y - 1)].fg, palette.surface0);
        assert_eq!(buffer[(x, focused.y - 1)].bg, tint);
        assert_eq!(buffer[(x, focused.y + 1)].symbol(), "▀");
        assert_eq!(buffer[(x, focused.y + 1)].bg, palette.sidebar_bg);
    }
    assert_eq!(buffer[(header.x, header.y)].bg, palette.sidebar_bg);
    let other = hit(&s, "p2").rect;
    assert_eq!(buffer[(other.x + 4, other.y)].bg, palette.sidebar_bg);
}

#[test]
fn both_lines_of_tags_and_projects_and_every_session_line_are_clickable() {
    let mut s = setup();
    let header = s.hits.color_headers[1].rect;
    click_at(&mut s, header.right() - 1, header.bottom() - 1);
    assert_eq!(s.collapsed_color_groups.len(), 1);

    let project = hit(&s, "p1").rect;
    assert!(click_at(&mut s, project.x + 12, project.bottom() - 1)
        .actions
        .is_empty());
    assert_eq!(expanded(&s), ["p1"]);
    let (id, _) = list(&mut s, 1);
    answer(&mut s, &id, sessions("p1", 2));

    let session = s.hits.history[1].rect;
    let open = request(click_at(&mut s, session.x, session.bottom() - 1));
    assert!(matches!(open.method, Method::HistoryOpen(p)
        if p.workspace_id == "p1" && p.key == "p1-1"));
}

#[test]
fn names_switch_and_unfold_while_folder_icons_only_unfold() {
    let mut s = setup();
    // The icon neither switches nor needs the project to be current.
    unfold(&mut s, "p2", 1);
    assert_eq!(expanded(&s), ["p2"]);
    // The current project's name folds and unfolds.
    assert!(click_name(&mut s, "p1").actions.is_empty());
    assert_eq!(expanded(&s), ["p2", "p1"]);
    assert!(click_name(&mut s, "p1").actions.is_empty());
    assert_eq!(expanded(&s), ["p2"]);
    // Another project's name switches; it unfolds once the switch is confirmed.
    let req = request(click_name(&mut s, "p3"));
    assert!(matches!(&req.method, Method::WorkspaceFocus(p) if p.workspace_id == "p3"));
    assert_eq!(expanded(&s), ["p2"]);
    s.handle_endpoint_result("boot-1", &req.id, Ok(ResponseResult::Ok {}));
    focus(&mut s, "p3");
    tick(&mut s, 1);
    paint(&mut s);
    assert_eq!(expanded(&s), ["p2", "p3"]);
    // Switching to a project that is already open leaves it open.
    let req = request(click_name(&mut s, "p2"));
    s.handle_endpoint_result("boot-1", &req.id, Ok(ResponseResult::Ok {}));
    focus(&mut s, "p2");
    paint(&mut s);
    assert_eq!(expanded(&s), ["p2", "p3"]);
    assert!(click_folder(&mut s, "p2").actions.is_empty());
    assert_eq!(expanded(&s), ["p3"]);
}

#[test]
fn answers_only_reach_the_project_that_asked_one_request_at_a_time() {
    let mut s = setup();
    click_folder(&mut s, "p1");
    click_folder(&mut s, "p2");
    click_folder(&mut s, "p3");
    let (first, workspace) = list(&mut s, 1);
    assert_eq!(workspace, "p1");
    assert!(tick(&mut s, 5).actions.is_empty(), "one request in flight");
    // Fold and unfold p1 while its request is out: that answer is obsolete.
    click_folder(&mut s, "p1");
    click_folder(&mut s, "p1");
    answer(&mut s, &first, sessions("p1", 3));
    assert!(!paint(&mut s).join("").contains("p1 示"));
    // An answer naming another project is not shown either.
    let (second, workspace) = list(&mut s, 1);
    assert_eq!(workspace, "p2");
    answer(&mut s, &second, sessions("p3", 2));
    assert!(!paint(&mut s).join("").contains("p3 示"));
    let mut served = Vec::new();
    for _ in 0..2 {
        let (id, workspace) = list(&mut s, 1);
        answer(&mut s, &id, sessions(&workspace, 2));
        served.push(workspace);
    }
    assert_eq!(served, ["p3", "p1"]);
    let text = sidebar_lines(&mut s);
    let row = |needle: &str| text.iter().position(|l| l.contains(needle)).unwrap() as u16;
    assert!(row("p1 示例会话 1") < hit(&s, "p2").rect.y);
    assert!(row("p3 示例会话 0") > hit(&s, "p3").rect.y);
}

#[test]
fn only_projects_on_screen_are_read() {
    let mut s = setup();
    click_folder(&mut s, "p2");
    s.collapsed_color_groups.insert(Red);
    paint(&mut s);
    assert!(tick(&mut s, 60_000).actions.is_empty());
    s.collapsed_color_groups.clear();
    paint(&mut s);
    assert_eq!(list(&mut s, 1).1, "p2");
}

#[test]
fn sessions_arriving_above_the_view_do_not_move_it() {
    let mut s = setup();
    click_folder(&mut s, "p1");
    let (id, _) = list(&mut s, 1);
    // Header, p1 and its loading row are scrolled away.
    s.workspace_scroll = 3;
    let small = |s: &mut ClientShellState| {
        s.compose(130, 20).unwrap();
        s.hits.workspaces[0].workspace_id.clone()
    };
    assert_eq!(small(&mut s), "p2");
    s.handle_endpoint_result(
        "boot-1",
        &id,
        Ok(ResponseResult::HistoryPage(sessions("p1", 5))),
    );
    assert_eq!(small(&mut s), "p2");
    assert_eq!(s.workspace_scroll, 7);
}

#[test]
fn closed_projects_and_a_restarted_server_drop_their_sessions() {
    let mut s = setup();
    unfold(&mut s, "p2", 1);
    unfold(&mut s, "p5", 1);
    let mut snap = tree_snapshot("p1");
    snap.workspaces.retain(|w| w.workspace_id != "p2");
    s.set_snapshot(Box::new(snap));
    paint(&mut s);
    assert_eq!(expanded(&s), ["p5"]);
    s.mark_endpoint_disconnected(&ClientEndpointId::Local);
    assert!(expanded(&s).is_empty());
}

#[test]
fn a_drop_marker_sits_on_the_blank_line_after_the_listed_sessions() {
    let mut s = setup();
    s.workspace_colors.clear();
    paint(&mut s);
    unfold(&mut s, "p2", 2);
    let rect = hit(&s, "p3").rect;
    let last = s.hits.history.last().unwrap().rect;
    assert_eq!(last.bottom() + 1, rect.y);
    // Drag p1 onto the upper line of p3: it lands between p2's sessions and p3.
    let source = hit(&s, "p1").rect;
    mouse_at(&mut s, source.x + 10, source.y, Down(Left));
    mouse_at(&mut s, rect.x + 10, rect.y, Drag(Left));
    let lines = frame_rows(&s.compose(130, 60).unwrap());
    assert!(lines[usize::from(last.bottom())].contains("──"));
    let drop = request(mouse_at(&mut s, rect.x + 10, rect.y, Up(Left)));
    assert!(matches!(drop.method, Method::WorkspaceMove(p)
        if p.workspace_id == "p1" && p.insert_index == 2));
}

#[test]
fn the_current_projects_band_leaves_its_first_session_readable() {
    let mut s = setup();
    unfold(&mut s, "p1", 2);
    let frame = s.compose(130, 60).unwrap();
    let buffer = frame.to_ratatui_buffer().unwrap();
    let project = hit(&s, "p1").rect;
    let session = s.hits.history[0].rect;
    assert_eq!(session.y, project.bottom());
    for x in project.x + 1..project.right() {
        assert_eq!(buffer[(x, session.y - 1)].symbol(), "▀");
        assert_eq!(buffer[(x, session.y)].bg, s.config.palette.sidebar_bg);
    }
    assert!(sidebar_lines(&mut s)[usize::from(session.y)].contains("p1 示例会话 0"));
}

/// Two agents in p1 and p2, with a long project name on the second.
fn with_agents(s: &mut ClientShellState) {
    let mut snap = tree_snapshot("p1");
    snap.workspaces[1].label = "a-project-with-a-rather-long-folder-name".into();
    for (index, (kind, workspace)) in [("claude", "p1"), ("codex", "p2")].into_iter().enumerate() {
        let mut agent = endpoints::agent("sample", AgentStatus::Idle, 1 + index as u64);
        agent.pane_id = format!("pane_{}", index + 1);
        agent.workspace_id = workspace.into();
        agent.agent = Some(kind.into());
        snap.agents.push(agent);
    }
    s.set_snapshot(Box::new(snap));
    paint(s);
}

#[test]
fn agents_take_two_lines_with_the_agent_type_at_the_right_edge() {
    for width in [48, 34, 18] {
        let mut s = setup();
        s.sidebar_width = width;
        with_agents(&mut s);
        let lines = sidebar_lines(&mut s);
        println!(
            "== agents, {width} columns ==\n{}",
            lines[42..52].join("\n")
        );
        let [(first, _), (second, _)] = s.hits.agents.as_slice() else {
            panic!("two agents");
        };
        let (first, second) = (*first, *second);
        assert_eq!((first.height, second.height), (2, 2));
        assert_eq!(
            second.y,
            first.bottom() + 1,
            "one blank line between agents"
        );
        let top = &lines[usize::from(first.y)];
        assert!(top.contains("herdr"), "{top}");
        for (rect, kind) in [(first, "claude"), (second, "codex")] {
            let line = &lines[usize::from(rect.y)];
            assert_eq!(
                column_of(line, kind) + kind.len(),
                usize::from(rect.right()) - 1,
                "{line}"
            );
            assert!(lines[usize::from(rect.y) + 1].contains("未命名"));
        }
        // Only the project name is cut.
        let cut = &lines[usize::from(second.y)];
        assert!(cut.contains("a-") && cut.contains('…'), "{cut}");

        let frame = s.compose(130, 60).unwrap();
        let buffer = frame.to_ratatui_buffer().unwrap();
        let x = column_of(&lines[usize::from(second.y)], "codex") as u16;
        assert_eq!(buffer[(x, second.y)].fg, s.config.palette.overlay0);
    }
}

#[test]
fn both_agent_lines_focus_the_agent_from_edge_to_edge() {
    for (line, right) in [(0, false), (0, true), (1, false), (1, true)] {
        let mut s = setup();
        s.set_endpoint_methods(Some(vec!["pane.focus".into()]));
        with_agents(&mut s);
        let rect = s.hits.agents[1].0;
        let x = if right { rect.right() - 1 } else { rect.x };
        let out = mouse_at(&mut s, x, rect.y + line, Down(Left));
        assert!(matches!(request(out).method, Method::PaneFocus(p) if p.pane_id == "pane_2"));
    }
}

#[test]
fn custom_agent_rows_are_drawn_as_written() {
    let mut s = setup();
    s.config.agents = toml::from_str(
        r#"rows = [["state_icon", "project_folder"], ["session_title"], ["agent_type"]]"#,
    )
    .unwrap();
    with_agents(&mut s);
    let rect = s.hits.agents[0].0;
    assert_eq!(rect.height, 3);
    let lines = sidebar_lines(&mut s);
    assert!(!lines[usize::from(rect.y)].contains("claude"));
    assert_eq!(column_of(&lines[usize::from(rect.y) + 2], "claude"), 3);
}

#[test]
fn narrow_terminals_shrink_the_sidebar_without_changing_the_preference() {
    let mut s = setup();
    for (cols, width) in [(130, 48), (98, 48), (90, 40), (80, 30), (70, 20)] {
        s.compose(cols, 40).unwrap();
        assert_eq!(s.hits.sidebar_divider.x + 1, width, "{cols} columns");
        assert_eq!(
            s.config.initial_surface_size(cols, 40).cols,
            cols - width,
            "{cols} columns"
        );
    }
    // Pressing the divider of a shrunken sidebar is not a resize.
    s.compose(80, 40).unwrap();
    let x = s.hits.sidebar_divider.x;
    mouse_at(&mut s, x, 3, Down(Left));
    mouse_at(&mut s, x, 3, Up(Left));
    assert_eq!((s.sidebar_width, s.sidebar_width_manual), (48, false));
    // A wide terminal allows dragging up to 80 columns.
    let mut s = setup();
    s.compose(200, 40).unwrap();
    let x = s.hits.sidebar_divider.x;
    mouse_at(&mut s, x, 3, Down(Left));
    mouse_at(&mut s, 120, 3, Drag(Left));
    assert_eq!((s.sidebar_width, s.sidebar_width_manual), (80, true));
}

#[test]
fn sizes_saved_for_the_old_layout_are_ignored_once() {
    let path = std::env::temp_dir().join(format!("herdr-tree-layout-{}.json", std::process::id()));
    std::fs::write(
        &path,
        r#"{"sidebar_width":33,"sidebar_section_split":0.547,"collapsed_color_groups":["red"]}"#,
    )
    .unwrap();
    let open = || {
        let config =
            ClientShellConfig::from_config(&Config::default()).with_preferences_path(path.clone());
        let mut s = ClientShellState::new(config);
        s.set_snapshot(Box::new(tree_snapshot("p1")));
        s.set_pane_surface(surface());
        paint(&mut s);
        s
    };
    let mut s = open();
    assert_eq!((s.sidebar_width, s.sidebar_section_split), (48, 0.7));
    assert!(!s.sidebar_width_manual && !s.sidebar_section_split_manual);
    assert!(
        s.collapsed_color_groups.contains(&Red),
        "other choices stay"
    );
    // Dragged after the update, the very same width is kept.
    mouse_at(&mut s, 47, 3, Down(Left));
    mouse_at(&mut s, 32, 3, Drag(Left));
    mouse_at(&mut s, 32, 3, Up(Left));
    let s = open();
    assert_eq!((s.sidebar_width, s.sidebar_width_manual), (33, true));
    assert_eq!(s.sidebar_section_split, 0.7);
    std::fs::remove_file(path).unwrap();
}
