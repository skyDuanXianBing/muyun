use super::*;
use crate::api::schema::Method;
use crate::client::shell::workspace_colors::WorkspaceColorTag::{self as Tag, Blue, Green, Red};
use crate::input::KeybindAction;

#[test]
fn alternating_clients_merge_fields_and_refresh_empty_headers() {
    use super::super::preferences;
    let path = std::env::temp_dir().join(format!("herdr-sync-test-{}.json", std::process::id()));
    std::fs::write(&path, r#"{"future":42,"workspace_colors":{"root":"red"}}"#).unwrap();
    let mut state = ClientShellState::new(
        ClientShellConfig::from_config(&Config::default()).with_preferences_path(path.clone()),
    );
    state.set_snapshot(Box::new(tree_snapshot()));
    state.set_pane_surface(surface());
    state.sidebar_section_split = 0.85;
    let mut now = std::time::Instant::now();
    for n in 0..10 {
        let name = format!("组{n}");
        preferences::update(&path, |p| {
            p.sidebar_width = Some(30 + n);
            p.color_group_order = vec!["blue".into(), "red".into()];
            p.workspace_color_names.insert("blue".into(), name.clone());
            Ok(())
        })
        .unwrap();
        let mut input = ClientShellInput::default();
        if n % 2 == 0 {
            state.set_workspace_color_name(Red, &format!("R{n}"), &mut input);
            assert!(input.repaint);
        } else {
            now += std::time::Duration::from_secs(2);
            assert!(state.tick_color_preferences(now));
        }
        paint(&mut state);
        assert!(header(&state, Blue).y < header(&state, Red).y);
        assert_eq!(state.workspace_color_name(Blue), name);
        click(&mut state, Blue);
        let saved = preferences::load(&path).unwrap();
        assert_eq!(saved.sidebar_width, Some(30 + n));
        assert_eq!(saved.workspace_color_names["blue"], name);
        assert_eq!(
            saved.workspace_color_names["red"],
            format!("R{}", n / 2 * 2)
        );
        assert_eq!(saved.extra["future"], 42);
    }
    std::fs::write(&path, b"{").unwrap();
    assert!(preferences::update(&path, |_| Ok(())).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"{");
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_file(path.with_extension("json.lock")).unwrap();
}

fn tree_snapshot() -> ClientShellSnapshot {
    let mut s = snapshot();
    let template = s.workspaces[0].clone();
    s.workspaces = ["child", "plain", "root", "dup", "r2", "r3", "blue"]
        .into_iter()
        .enumerate()
        .map(|(i, id)| {
            let mut w = template.clone();
            w.workspace_id = id.into();
            w.label = id.into();
            w.number = i + 1;
            w.focused = id == "child";
            w.worktree = ["child", "root", "dup"]
                .contains(&id)
                .then(|| ClientShellWorktree {
                    key: "family".into(),
                    label: "repo".into(),
                    is_linked_worktree: id == "child",
                });
            w
        })
        .collect();
    s.focused_workspace_id = Some("child".into());
    s
}
fn setup(config: ClientShellConfig) -> ClientShellState {
    let mut state = ClientShellState::new(config);
    state.sidebar_section_split = 0.85;
    state.set_snapshot(Box::new(tree_snapshot()));
    state.set_pane_surface(surface());
    state.workspace_colors.extend(
        [
            ("root", Red),
            ("child", Blue),
            ("dup", Green),
            ("r2", Red),
            ("r3", Red),
            ("blue", Blue),
        ]
        .map(|(id, c)| (id.to_owned(), c)),
    );
    state
}
fn paint(s: &mut ClientShellState) -> crate::client::frame_output::ComposedFrame {
    s.compose(120, 56).expect("sidebar")
}
fn header(s: &ClientShellState, t: Tag) -> Rect {
    s.hits
        .color_headers
        .iter()
        .find(|h| h.tag == t)
        .expect("header")
        .rect
}
fn card(s: &ClientShellState, id: &str) -> Rect {
    s.hits
        .workspaces
        .iter()
        .find(|h| h.endpoint_id.is_local() && h.workspace_id == id)
        .expect("card")
        .rect
}
fn mouse(s: &mut ClientShellState, k: MouseEventKind, r: Rect) -> ClientShellInput {
    s.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
        kind: k,
        // Past the folder icon, on the name.
        column: r.x + 10,
        row: r.y,
        modifiers: KeyModifiers::empty(),
    })])
}
fn click(s: &mut ClientShellState, t: Tag) {
    let r = header(s, t);
    mouse(s, MouseEventKind::Down(MouseButton::Left), r);
    let out = mouse(s, MouseEventKind::Up(MouseButton::Left), r);
    assert!(out.repaint && out.requests.is_empty() && out.actions.is_empty());
}
fn ids(s: &ClientShellState) -> Vec<&str> {
    s.hits
        .workspaces
        .iter()
        .filter(|h| h.endpoint_id.is_local())
        .map(|h| h.workspace_id.as_str())
        .collect()
}
fn action_id(s: &mut ClientShellState, action: KeybindAction) -> Option<String> {
    match s.endpoint_method_for_action(action) {
        Some(Method::WorkspaceFocus(p)) => Some(p.workspace_id),
        None => None,
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn collapsed_tree_uses_first_parent_tag_counts_hidden_members_and_survives_restart() {
    let path = std::env::temp_dir().join(format!(
        "herdr-collapse-test-{}-{}.json",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let config =
        || ClientShellConfig::from_config(&Config::default()).with_preferences_path(path.clone());
    let mut s = setup(config());
    s.collapsed_groups.insert("family".into());
    s.workspace_color_names.insert(Red, "紧急".into());
    let f = paint(&mut s);
    assert_eq!(
        ids(&s),
        ["root", "dup", "child", "r2", "r3", "blue", "plain"]
    );
    let h = header(&s, Red);
    let buffer = f.to_ratatui_buffer().unwrap();
    assert_eq!(buffer[(h.x + 6, h.y)].symbol(), "紧");
    assert_eq!(buffer[(h.x + 8, h.y)].symbol(), "急");
    assert_eq!(buffer[(h.right() - 2, h.y)].symbol(), "5");
    assert_eq!(s.hits.color_headers.len(), 2); // no green bucket for the second parent
    click(&mut s, Red);
    let f = paint(&mut s);
    assert_eq!(ids(&s), ["blue", "plain"]);
    cell_symbol_position(&f, header(&s, Red), "◀");
    assert_eq!(
        s.snapshot
            .as_deref()
            .unwrap()
            .focused_workspace_id
            .as_deref(),
        Some("child")
    );
    assert_eq!(
        action_id(&mut s, KeybindAction::NextWorkspace).as_deref(),
        Some("blue")
    );
    assert_eq!(
        action_id(&mut s, KeybindAction::PreviousWorkspace).as_deref(),
        Some("plain")
    );
    assert_eq!(
        action_id(&mut s, KeybindAction::SwitchWorkspace(0)).as_deref(),
        Some("root")
    );
    s.move_navigate_workspace(1);
    assert_eq!(
        s.navigate_workspace_id.as_ref().unwrap().workspace_id,
        "blue"
    );
    let mut saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["collapsed_color_groups"], serde_json::json!(["red"]));
    saved["collapsed_color_groups"]
        .as_array_mut()
        .unwrap()
        .push("future".into());
    std::fs::write(&path, saved.to_string()).unwrap();
    let mut restored = ClientShellState::new(config());
    restored.sidebar_section_split = 0.85;
    restored.set_snapshot(Box::new(tree_snapshot()));
    restored.set_pane_surface(surface());
    paint(&mut restored);
    assert_eq!(ids(&restored), ["blue", "plain"]);
    click(&mut restored, Red);
    paint(&mut restored);
    assert_eq!(ids(&restored).len(), 7);
    let mut old: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    old.as_object_mut()
        .unwrap()
        .remove("collapsed_color_groups");
    std::fs::write(&path, old.to_string()).unwrap();
    assert!(ClientShellState::new(config())
        .collapsed_color_groups
        .is_empty());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn color_header_release_rejects_reordered_stale_dragged_or_different_targets() {
    let mut s = setup(ClientShellConfig::from_config(&Config::default()));
    paint(&mut s);
    for invalid in 0..4 {
        let r = header(&s, Red);
        let b = header(&s, Blue);
        mouse(&mut s, MouseEventKind::Down(MouseButton::Left), r);
        match invalid {
            0 => {
                mouse(&mut s, MouseEventKind::Drag(MouseButton::Left), r);
            }
            1 => {
                mouse(&mut s, MouseEventKind::ScrollDown, r);
            }
            2 => {
                let mut snap = tree_snapshot();
                snap.revision = 2;
                s.set_snapshot(Box::new(snap));
                let mut next = surface();
                next.projection_revision = 2;
                s.set_pane_surface(next);
                paint(&mut s);
            }
            _ => {}
        }
        mouse(
            &mut s,
            MouseEventKind::Up(MouseButton::Left),
            if invalid == 3 { b } else { r },
        );
        assert!(s.collapsed_color_groups.is_empty());
        paint(&mut s);
    }
    s.workspace_colors.insert("plain".into(), Blue);
    paint(&mut s);
    click(&mut s, Red);
    paint(&mut s);
    click(&mut s, Blue);
    paint(&mut s);
    assert!(ids(&s).is_empty());
    assert!(action_id(&mut s, KeybindAction::PreviousWorkspace).is_none());
    assert!(action_id(&mut s, KeybindAction::NextWorkspace).is_none());
}

#[test]
fn focus_snapshot_reveals_offscreen_color_header_without_unfolding_it() {
    let mut s = setup(ClientShellConfig::from_config(&Config::default()));
    s.collapsed_color_groups.insert(Blue);
    s.compose(100, 14).expect("small sidebar");
    assert!(s.hits.color_headers.iter().all(|hit| hit.tag != Blue));
    let mut snap = tree_snapshot();
    snap.revision = 2;
    snap.focused_workspace_id = Some("blue".into());
    for w in &mut snap.workspaces {
        w.focused = w.workspace_id == "blue";
    }
    s.set_snapshot(Box::new(snap));
    let mut sf = surface();
    sf.projection_revision = 2;
    s.set_pane_surface(sf);
    let f = s.compose(100, 14).expect("hidden focus");
    cell_symbol_position(&f, header(&s, Blue), "◀");
    assert!(s.collapsed_color_groups.contains(&Blue));
    assert!(!ids(&s).contains(&"blue"));
}

#[test]
#[ignore = "manual release profile for the colored workspace projection"]
fn color_groups_render_profile() {
    for count in [1usize, 15] {
        let mut snap = snapshot();
        let w = snap.workspaces[0].clone();
        let p = snap.panes[0].clone();
        let t = snap.tabs[0].clone();
        for i in 1..count {
            let mut w = w.clone();
            w.workspace_id = format!("w{i}");
            w.active_tab_id = format!("t{i}");
            w.number = i + 1;
            w.focused = false;
            let mut p = p.clone();
            p.workspace_id = w.workspace_id.clone();
            p.pane_id = format!("p{i}");
            p.tab_id = w.active_tab_id.clone();
            p.focused = false;
            let mut t = t.clone();
            t.tab_id = w.active_tab_id.clone();
            t.workspace_id = w.workspace_id.clone();
            t.focused = false;
            snap.workspaces.push(w);
            snap.tabs.push(t);
            snap.panes.push(p);
        }
        for tagged in [false, true] {
            let mut s = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
            if tagged {
                for (i, w) in snap.workspaces.iter().enumerate() {
                    s.workspace_colors
                        .insert(w.workspace_id.clone(), [Red, Blue][i % 2]);
                }
                s.collapsed_color_groups.insert(Blue);
            }
            s.set_snapshot(Box::new(snap.clone()));
            s.set_pane_surface(surface());
            let mut samples = Vec::new();
            for i in 0..220 {
                let start = std::time::Instant::now();
                std::hint::black_box(s.compose(120, 40).unwrap());
                if i >= 20 {
                    samples.push(start.elapsed().as_nanos());
                }
            }
            samples.sort_unstable();
            eprintln!(
                "color_groups workspaces={count} tagged={tagged} median_ns={} p95_ns={}",
                samples[100], samples[190]
            );
        }
    }
}

#[test]
fn colored_drag_resolves_underlying_block_edges_and_rechecks_release() {
    let mut s = setup(ClientShellConfig::from_config(&Config::default()));
    paint(&mut s);
    let target = |s: &ClientShellState, source: &str, rect: Rect| {
        render::space_list::grouped_drop(
            s,
            source,
            (rect.x + 3, rect.y),
            s.colors_for_navigation(&ClientEndpointId::Local).unwrap(),
        )
        .map(|slot| slot.method())
    };
    assert!(
        matches!(target(&s,"r3",card(&s,"root")),Some(Method::WorkspaceMove(p)) if p.insert_index==0)
    ); // first member is the child
    let mut tail = card(&s, "r3");
    tail.y = tail.bottom() - 1;
    assert!(
        matches!(target(&s,"root",tail),Some(Method::WorkspaceMoveBlock(p)) if p.workspace_ids==["root","child","dup"] && p.before_workspace_id.as_deref()==Some("blue"))
    );
    assert!(target(&s, "r3", tail).is_none());
    assert!(target(&s, "r2", card(&s, "blue")).is_none());
    assert!(target(&s, "r2", header(&s, Blue)).is_none());
    assert!(target(&s, "child", tail).is_none());
    assert!(target(&s, "dup", tail).is_none());
    let from = card(&s, "r3");
    let to = card(&s, "root");
    let wrong = header(&s, Blue);
    mouse(&mut s, MouseEventKind::Down(MouseButton::Left), from);
    mouse(&mut s, MouseEventKind::Drag(MouseButton::Left), to);
    let out = mouse(&mut s, MouseEventKind::Up(MouseButton::Left), wrong);
    assert!(out.actions.is_empty() && out.requests.is_empty());
}
