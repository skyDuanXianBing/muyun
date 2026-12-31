use super::*;
use crate::client::shell::workspace_colors::WorkspaceColorTag;

fn two_workspace_snapshot() -> ClientShellSnapshot {
    let mut projected = snapshot();
    let mut second = projected.workspaces[0].clone();
    second.workspace_id = "ws_2".into();
    second.active_tab_id = "tab_2".into();
    second.number = 2;
    second.label = "second".into();
    second.focused = false;
    projected.workspaces.push(second);
    projected
}

fn menu_items(state: &ClientShellState) -> Vec<ClientContextMenuItem> {
    match state.overlay.as_ref() {
        Some(ClientShellOverlay::ContextMenu(menu)) => menu.items(),
        _ => panic!("context menu"),
    }
}

fn choose(state: &mut ClientShellState, action: ClientContextMenuAction) -> ClientShellInput {
    let index = menu_items(state)
        .iter()
        .position(|item| item.action == action)
        .expect("menu item");
    let mut outcome = ClientShellInput::default();
    state.activate_context_menu_item(index, &mut outcome);
    outcome
}

fn set_color(state: &mut ClientShellState, workspace_id: &str, tag: Option<WorkspaceColorTag>) {
    state.open_workspace_context_menu(workspace_id.into(), 0, 0);
    choose(state, ClientContextMenuAction::Color);
    let outcome = choose(state, ClientContextMenuAction::SetColor(tag));
    assert!(outcome.repaint);
    assert!(outcome.actions.is_empty() && outcome.requests.is_empty());
}

#[test]
fn color_submenu_lists_tags_and_marks_current_choice() {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(two_workspace_snapshot()));
    state.open_workspace_context_menu("ws_2".into(), 0, 0);
    let items = menu_items(&state);
    let color = items
        .iter()
        .position(|item| item.action == ClientContextMenuAction::Color)
        .expect("color item");
    let copy = items
        .iter()
        .position(|item| item.action == ClientContextMenuAction::CopyPath)
        .expect("copy path item");
    assert_eq!(color, copy + 1);

    choose(&mut state, ClientContextMenuAction::Color);
    let items = menu_items(&state);
    assert_eq!(items.len(), WorkspaceColorTag::ALL.len() + 2);
    assert!(items[WorkspaceColorTag::ALL.len()].checked);
    choose(
        &mut state,
        ClientContextMenuAction::SetColor(Some(WorkspaceColorTag::Green)),
    );
    assert_eq!(
        state.workspace_color("ws_2"),
        Some(WorkspaceColorTag::Green)
    );
    assert!(state.overlay.is_none());
    // Focus is unchanged by tagging.
    assert_eq!(
        state
            .snapshot
            .as_deref()
            .and_then(|snapshot| snapshot.focused_workspace_id.as_deref()),
        Some("ws_1")
    );

    state.open_workspace_context_menu("ws_2".into(), 0, 0);
    choose(&mut state, ClientContextMenuAction::Color);
    let checked = menu_items(&state)
        .iter()
        .filter(|item| item.checked)
        .map(|item| item.action)
        .collect::<Vec<_>>();
    assert_eq!(
        checked,
        [ClientContextMenuAction::SetColor(Some(
            WorkspaceColorTag::Green
        ))]
    );
    choose(&mut state, ClientContextMenuAction::SetColor(None));
    assert_eq!(state.workspace_color("ws_2"), None);
}

#[test]
fn only_a_tag_the_group_header_does_not_show_gets_its_own_dot() {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    let mut snap = two_workspace_snapshot();
    for (index, workspace) in snap.workspaces.iter_mut().enumerate() {
        workspace.worktree = Some(ClientShellWorktree {
            key: "repo".into(),
            label: "repo".into(),
            is_linked_worktree: index == 1,
        });
    }
    state.set_snapshot(Box::new(snap));
    set_color(&mut state, "ws_1", Some(WorkspaceColorTag::Red));
    for (tag, dotted) in [
        (WorkspaceColorTag::Red, false),
        (WorkspaceColorTag::Blue, true),
    ] {
        set_color(&mut state, "ws_2", Some(tag));
        let frame = state.compose(106, 30).expect("tagged projects");
        let buffer = frame.to_ratatui_buffer().expect("tagged buffer");
        // The linked worktree stays below its parent, inside the red group.
        assert_eq!(state.hits.color_headers.len(), 1);
        let rects = state
            .hits
            .workspaces
            .iter()
            .map(|hit| hit.rect)
            .collect::<Vec<_>>();
        assert_eq!(rects.len(), 2);
        assert!(!frame_rows(&frame)[usize::from(rects[0].y)].contains('●'));
        let dot = &buffer[(rects[1].right() - 2, rects[1].y)];
        assert_eq!(dot.symbol() == "●", dotted);
        if dotted {
            assert_eq!(dot.fg, tag.color());
        }
    }
}

#[test]
fn color_tags_persist_and_prune_closed_workspaces() {
    let path = std::env::temp_dir().join(format!(
        "herdr-workspace-colors-{}.json",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    let config =
        || ClientShellConfig::from_config(&Config::default()).with_preferences_path(path.clone());
    let mut state = ClientShellState::new(config());
    state.set_snapshot(Box::new(two_workspace_snapshot()));
    set_color(&mut state, "ws_2", Some(WorkspaceColorTag::Purple));

    let mut restored = ClientShellState::new(config());
    assert_eq!(
        restored.workspace_color("ws_2"),
        Some(WorkspaceColorTag::Purple)
    );
    // ws_2 has closed; tagging another workspace drops its stale entry.
    restored.set_snapshot(Box::new(snapshot()));
    set_color(&mut restored, "ws_1", Some(WorkspaceColorTag::Orange));
    let reloaded = ClientShellState::new(config());
    assert_eq!(reloaded.workspace_color("ws_2"), None);
    assert_eq!(
        reloaded.workspace_color("ws_1"),
        Some(WorkspaceColorTag::Orange)
    );
    std::fs::remove_file(path).expect("remove workspace color preferences");
}

#[test]
fn ssh_endpoint_workspaces_do_not_offer_color_tags() {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    let profile = SavedSshEndpoint {
        id: crate::client::endpoint::ProfileId::parse("0123456789abcdef0123456789abcdef")
            .expect("profile id"),
        label: "Build".into(),
        target: "dev@build.example".into(),
        session: "agents".into(),
        enabled: true,
    };
    let endpoint_id = ClientEndpointId::Ssh(profile.id.clone());
    state.set_endpoint_catalog(&[profile]);
    state.set_endpoint_status(&endpoint_id, ClientEndpointStatus::Online);
    state.set_snapshot(Box::new(snapshot()));
    state.set_endpoint_snapshot(&endpoint_id, Box::new(snapshot()));
    assert!(state.activate_endpoint_projection(&endpoint_id));
    state.open_workspace_context_menu("ws_1".into(), 0, 0);
    assert!(!menu_items(&state)
        .iter()
        .any(|item| item.action == ClientContextMenuAction::Color));
    let mut outcome = ClientShellInput::default();
    state.set_workspace_color("ws_1".into(), Some(WorkspaceColorTag::Red), &mut outcome);
    assert_eq!(state.workspace_color("ws_1"), None);
}

#[test]
fn focused_card_uses_tag_tinted_background() {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(two_workspace_snapshot()));
    set_color(&mut state, "ws_1", Some(WorkspaceColorTag::Red));
    let frame = state.compose(106, 30).expect("tinted cards");
    let buffer = frame.to_ratatui_buffer().expect("tinted buffer");
    let focused = state.hits.workspaces[0].rect;
    let other = state.hits.workspaces[1].rect;
    let expected = crate::client::shell::workspace_colors::focused_card_background(
        Some(WorkspaceColorTag::Red),
        &state.config.palette,
    );
    assert_eq!(buffer[(focused.x + 2, focused.y)].bg, expected);
    assert_ne!(buffer[(other.x + 2, other.y)].bg, expected);
}

#[test]
fn color_names_rename_from_menu_and_reset_when_empty() {
    let path = std::env::temp_dir().join(format!(
        "herdr-workspace-color-names-{}.json",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    let config =
        || ClientShellConfig::from_config(&Config::default()).with_preferences_path(path.clone());
    let mut state = ClientShellState::new(config());
    state.set_snapshot(Box::new(snapshot()));
    state.open_workspace_context_menu("ws_1".into(), 0, 0);
    choose(&mut state, ClientContextMenuAction::Color);
    assert_eq!(
        menu_items(&state).last().map(|item| item.action),
        Some(ClientContextMenuAction::RenameColors)
    );
    choose(&mut state, ClientContextMenuAction::RenameColors);
    assert_eq!(menu_items(&state).len(), WorkspaceColorTag::ALL.len());
    choose(
        &mut state,
        ClientContextMenuAction::RenameColor(WorkspaceColorTag::Red),
    );
    let Some(ClientShellOverlay::Rename(rename)) = state.overlay.as_mut() else {
        panic!("color rename overlay");
    };
    rename.input = TextEditor::new("紧急", false);
    let mut outcome = ClientShellInput::default();
    state.save_rename_overlay(&mut outcome);
    assert!(outcome.requests.is_empty() && outcome.actions.is_empty());
    assert_eq!(state.workspace_color_name(WorkspaceColorTag::Red), "紧急");

    let mut restored = ClientShellState::new(config());
    restored.set_snapshot(Box::new(snapshot()));
    assert_eq!(
        restored.workspace_color_name(WorkspaceColorTag::Red),
        "紧急"
    );
    restored.open_workspace_context_menu("ws_1".into(), 0, 0);
    choose(&mut restored, ClientContextMenuAction::Color);
    assert_eq!(menu_items(&restored)[0].label, "紧急");

    restored.open_workspace_color_rename(WorkspaceColorTag::Red);
    let Some(ClientShellOverlay::Rename(rename)) = restored.overlay.as_mut() else {
        panic!("color rename overlay");
    };
    rename.input.clear();
    restored.save_rename_overlay(&mut ClientShellInput::default());
    assert_eq!(restored.workspace_color_name(WorkspaceColorTag::Red), "Red");
    std::fs::remove_file(path).expect("remove color name preferences");
}
