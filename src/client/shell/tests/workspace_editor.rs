use super::*;

fn available_targets() -> impl Iterator<Item = WorkspaceDirectoryTarget> {
    [
        WorkspaceDirectoryTarget::VsCode,
        WorkspaceDirectoryTarget::Finder,
    ]
    .into_iter()
    .filter(|target| target.is_available())
}

fn directory_item(state: &ClientShellState, target: WorkspaceDirectoryTarget) -> Option<usize> {
    let Some(ClientShellOverlay::ContextMenu(menu)) = state.overlay.as_ref() else {
        panic!("workspace context menu");
    };
    let action = match target {
        WorkspaceDirectoryTarget::VsCode => ClientContextMenuAction::OpenInVsCode,
        WorkspaceDirectoryTarget::Finder => ClientContextMenuAction::OpenInFinder,
    };
    menu.items().iter().position(|item| item.action == action)
}

fn checkout_result(id: Option<&str>, checkout: &str) -> crate::api::schema::ResponseResult {
    crate::api::schema::ResponseResult::WorktreeList {
        source: crate::api::schema::WorktreeSourceInfo {
            repo_key: "repo".into(),
            repo_name: "repo".into(),
            repo_root: "/original".into(),
            source_checkout_path: checkout.into(),
            source_workspace_id: id.map(str::to_owned),
        },
        worktrees: Vec::new(),
    }
}

fn with_real_capabilities(state: &mut ClientShellState) {
    state.set_endpoint_methods(Some(
        crate::server::client_commands::supported_client_shell_method_names()
            .iter()
            .map(|method| (*method).to_owned())
            .collect(),
    ));
}

fn assert_directory_action(
    actions: &[ClientShellAction],
    expected_target: WorkspaceDirectoryTarget,
    expected_directory: &str,
) {
    assert!(
        matches!(actions, [ClientShellAction::OpenWorkspaceDirectory { directory, target }]
            if *target == expected_target && directory == std::path::Path::new(expected_directory))
    );
}

#[test]
fn directory_menu_is_available_for_all_local_workspace_kinds() {
    for (git, linked, grouped) in [
        (false, false, false),
        (true, false, false),
        (true, true, false),
        (true, false, true),
    ] {
        let mut projected = snapshot();
        projected.workspaces[0].branch = git.then(|| "main".into());
        if git {
            projected.workspaces[0].worktree = Some(ClientShellWorktree {
                key: "repo".into(),
                label: "repo".into(),
                is_linked_worktree: linked,
            });
        }
        if grouped {
            let mut child = projected.workspaces[0].clone();
            child.workspace_id = "ws_2".into();
            child
                .worktree
                .as_mut()
                .expect("worktree")
                .is_linked_worktree = true;
            projected.workspaces.push(child);
        }
        let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
        state.set_snapshot(Box::new(projected));
        state.open_workspace_context_menu("ws_1".into(), 0, 0);
        assert_eq!(
            directory_item(&state, WorkspaceDirectoryTarget::VsCode),
            Some(2)
        );
        assert_eq!(
            directory_item(&state, WorkspaceDirectoryTarget::Finder),
            WorkspaceDirectoryTarget::Finder.is_available().then_some(3)
        );
        state.set_pane_surface(surface());
        let frame = state.compose(106, 24).expect("menu render");
        for target in available_targets() {
            let label = format!("Open in {}", target.name());
            assert!(frame_rows(&frame).iter().any(|row| row.contains(&label)));
        }
    }
}

#[test]
fn directory_menu_is_hidden_for_ssh_and_remote_attach_clients() {
    for source in [
        ClientShellKeybindingSource::Local,
        ClientShellKeybindingSource::RemoteLocal,
        ClientShellKeybindingSource::Endpoint,
    ] {
        let mut state = ClientShellState::new(
            ClientShellConfig::from_config(&Config::default()).with_keybinding_source(source),
        );
        state.set_snapshot(Box::new(snapshot()));
        if source == ClientShellKeybindingSource::Local {
            state.active_endpoint_id =
                ClientEndpointId::Ssh(crate::client::endpoint::ProfileId::generate());
        }
        state.open_workspace_context_menu("ws_1".into(), 0, 0);
        for target in [
            WorkspaceDirectoryTarget::VsCode,
            WorkspaceDirectoryTarget::Finder,
        ] {
            assert_eq!(directory_item(&state, target), None);
            let mut outcome = ClientShellInput::default();
            state.begin_open_workspace_directory("ws_1".into(), target, &mut outcome);
            assert!(outcome.actions.is_empty());
        }
    }
}

#[test]
fn directory_open_uses_clicked_workspace_checkout_without_changing_focus() {
    for target in available_targets() {
        let mut projected = snapshot();
        let mut clicked = projected.workspaces[0].clone();
        clicked.workspace_id = "ws_2".into();
        clicked.new_workspace_cwd = "/temporary/subdirectory".into();
        clicked.focused = false;
        projected.workspaces.push(clicked);
        let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
        state.set_snapshot(Box::new(projected));
        with_real_capabilities(&mut state);
        state.open_workspace_context_menu("ws_2".into(), 0, 0);
        let index = directory_item(&state, target).expect("directory menu item");
        let mut outcome = ClientShellInput::default();
        state.activate_context_menu_item(index, &mut outcome);
        assert!(state.overlay.is_none());
        let [ClientShellAction::Endpoint {
            endpoint_id,
            request,
            ..
        }] = &outcome.actions[..]
        else {
            panic!("worktree.list request");
        };
        assert_eq!(endpoint_id, &ClientEndpointId::Local);
        assert!(
            matches!(&request.method, crate::api::schema::Method::WorktreeList(params)
                if params.workspace_id.as_deref() == Some("ws_2") && !params.trust_repository)
        );
        let (_, actions) = state.handle_endpoint_result(
            "boot-1",
            &request.id,
            Ok(checkout_result(Some("ws_2"), "/worktrees/中文 project")),
        );
        assert_directory_action(&actions, target, "/worktrees/中文 project");
        assert_eq!(
            state
                .snapshot
                .as_deref()
                .expect("snapshot")
                .focused_workspace_id
                .as_deref(),
            Some("ws_1")
        );
    }
}

#[test]
fn directory_open_regular_directory_uses_selected_workspace_directory() {
    for target in available_targets() {
        let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
        let mut projected = snapshot();
        projected.workspaces[0].branch = None;
        projected.workspaces[0].new_workspace_cwd = "/ordinary project".into();
        state.set_snapshot(Box::new(projected));
        state.set_endpoint_methods(Some(Vec::new()));
        state.open_workspace_context_menu("ws_1".into(), 0, 0);
        let index = directory_item(&state, target).expect("directory menu item");
        let mut outcome = ClientShellInput::default();
        state.activate_context_menu_item(index, &mut outcome);
        assert!(state.pending_requests.is_empty());
        assert!(state.visible_endpoint_notice.is_none());
        assert_directory_action(&outcome.actions, target, "/ordinary project");
    }
}

#[test]
fn directory_open_does_not_launch_after_invalid_result_or_disconnect() {
    for target in available_targets() {
        let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
        state.set_snapshot(Box::new(snapshot()));
        with_real_capabilities(&mut state);
        let (repaint, actions) = state.complete_open_workspace_directory(
            "ws_1".into(),
            target,
            Ok(checkout_result(Some("ws_other"), "/repo")),
        );
        assert!(repaint);
        assert!(actions.is_empty());
        assert_eq!(
            state
                .visible_endpoint_notice
                .as_ref()
                .expect("notice")
                .title,
            format!("Could not open {}", target.name())
        );

        let mut outcome = ClientShellInput::default();
        state.begin_open_workspace_directory("ws_1".into(), target, &mut outcome);
        let [ClientShellAction::Endpoint { request, .. }] = &outcome.actions[..] else {
            panic!("worktree.list request");
        };
        assert!(state.cancel_endpoint_request(&request.id));
        assert!(state.pending_requests.is_empty());
        let (_, late_actions) = state.handle_endpoint_result(
            "boot-1",
            &request.id,
            Ok(checkout_result(Some("ws_1"), "/repo")),
        );
        assert!(late_actions.is_empty());
    }
}

#[test]
fn directory_git_open_uses_the_linked_checkout_and_optional_source_identity() {
    for target in available_targets() {
        let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
        state.set_snapshot(Box::new(snapshot()));
        with_real_capabilities(&mut state);
        assert!(
            !state.supports_endpoint_method(&crate::api::schema::Method::WorkspaceGet(
                crate::api::schema::WorkspaceTarget {
                    workspace_id: "ws_1".into()
                },
            ))
        );
        for id in [Some("ws_1"), None] {
            let (_, actions) = state.complete_open_workspace_directory(
                "ws_1".into(),
                target,
                Ok(checkout_result(id, "/linked-checkout")),
            );
            assert_directory_action(&actions, target, "/linked-checkout");
        }
    }
}

#[test]
fn directory_git_open_missing_capability_reports_each_retry() {
    for target in available_targets() {
        let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
        state.set_snapshot(Box::new(snapshot()));
        state.set_endpoint_methods(Some(Vec::new()));
        for _ in 0..2 {
            let mut outcome = ClientShellInput::default();
            state.begin_open_workspace_directory("ws_1".into(), target, &mut outcome);
            assert!(outcome.repaint);
            assert!(outcome.actions.is_empty());
            assert!(state.pending_requests.is_empty());
            let notice = state.visible_endpoint_notice.take().expect("retry notice");
            assert!(notice.body.contains("worktree.list"));
            assert_eq!(notice.title, format!("Could not open {}", target.name()));
        }
    }
}

#[test]
fn directory_open_empty_directory_or_changed_endpoint_never_launches() {
    for target in available_targets() {
        let mut projected = snapshot();
        projected.workspaces[0].branch = None;
        projected.workspaces[0].new_workspace_cwd.clear();
        let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
        state.set_snapshot(Box::new(projected));
        let mut outcome = ClientShellInput::default();
        state.begin_open_workspace_directory("ws_1".into(), target, &mut outcome);
        assert!(outcome.actions.is_empty());
        assert!(outcome.repaint);
        state.active_endpoint_id =
            ClientEndpointId::Ssh(crate::client::endpoint::ProfileId::generate());
        let (_, actions) = state.complete_open_workspace_directory(
            "ws_1".into(),
            target,
            Ok(checkout_result(Some("ws_1"), "/repo")),
        );
        assert!(actions.is_empty());
    }
}

#[test]
fn directory_launch_errors_are_visible_and_repaint_the_client() {
    for target in available_targets() {
        let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
        state.set_snapshot(Box::new(snapshot()));
        assert!(state.receive_workspace_directory_launch_error(target, "Launcher failed.".into()));
        let notice = state.visible_endpoint_notice.as_ref().expect("notice");
        assert_eq!(notice.title, format!("Could not open {}", target.name()));
        assert!(notice.body.contains("Launcher failed"));
    }
}

#[test]
fn directory_dispatch_rejects_missing_paths_with_target_specific_notices() {
    struct NoopTransport;
    impl crate::client::endpoint::EndpointTransport for NoopTransport {
        fn send(&mut self, _message: &crate::protocol::ClientMessage) -> std::io::Result<()> {
            Ok(())
        }
    }
    for target in available_targets() {
        let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
        let mut endpoints = crate::client::endpoint::EndpointRegistry::new(
            NoopTransport,
            1,
            crate::client::endpoint::EndpointNegotiation::new(Vec::new(), Vec::new()),
        );
        let mut commands = crate::client::endpoint_commands::EndpointCommands::default();
        let mut children = Vec::new();
        let mut scheduled_activation = None;
        let (_, repaint) = crate::client::shell_runtime::dispatch_client_shell_actions(
            vec![ClientShellAction::OpenWorkspaceDirectory {
                directory: "relative-directory".into(),
                target,
            }],
            &mut commands,
            &mut endpoints,
            Some(&mut state),
            &mut children,
            &mut scheduled_activation,
        )
        .expect("dispatch launch failure");
        assert!(repaint);
        assert!(children.is_empty());
        let notice = state
            .visible_endpoint_notice
            .as_ref()
            .expect("launch notice");
        assert_eq!(notice.title, format!("Could not open {}", target.name()));
        assert!(notice.body.contains("not available"));
    }
}

#[test]
fn finder_action_never_launches_on_unsupported_platforms() {
    if WorkspaceDirectoryTarget::Finder.is_available() {
        return;
    }
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot()));
    let mut outcome = ClientShellInput::default();
    state.begin_open_workspace_directory(
        "ws_1".into(),
        WorkspaceDirectoryTarget::Finder,
        &mut outcome,
    );
    assert!(outcome.actions.is_empty());
    let (_, actions) = state.complete_open_workspace_directory(
        "ws_1".into(),
        WorkspaceDirectoryTarget::Finder,
        Ok(checkout_result(Some("ws_1"), "/repo")),
    );
    assert!(actions.is_empty());
}

fn copy_path_item(state: &ClientShellState) -> Option<usize> {
    let Some(ClientShellOverlay::ContextMenu(menu)) = state.overlay.as_ref() else {
        panic!("workspace context menu");
    };
    menu.items()
        .iter()
        .position(|item| item.action == ClientContextMenuAction::CopyPath)
}

fn assert_clipboard_path(actions: &[ClientShellAction], expected: &str) {
    assert!(
        matches!(actions, [ClientShellAction::ClipboardWrite(bytes)] if bytes == expected.as_bytes())
    );
}

#[test]
fn copy_path_menu_follows_directory_items_and_is_local_only() {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot()));
    state.open_workspace_context_menu("ws_1".into(), 0, 0);
    let expected = if WorkspaceDirectoryTarget::Finder.is_available() {
        4
    } else {
        3
    };
    assert_eq!(copy_path_item(&state), Some(expected));

    let mut remote = ClientShellState::new(
        ClientShellConfig::from_config(&Config::default())
            .with_keybinding_source(ClientShellKeybindingSource::RemoteLocal),
    );
    remote.set_snapshot(Box::new(snapshot()));
    remote.open_workspace_context_menu("ws_1".into(), 0, 0);
    assert_eq!(copy_path_item(&remote), None);
    let mut outcome = ClientShellInput::default();
    remote.begin_open_workspace_directory(
        "ws_1".into(),
        WorkspaceDirectoryRequest::CopyPath,
        &mut outcome,
    );
    assert!(outcome.actions.is_empty());
}

#[test]
fn copy_path_writes_regular_directory_and_clicked_checkout() {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    let mut projected = snapshot();
    projected.workspaces[0].branch = None;
    projected.workspaces[0].new_workspace_cwd = "/ordinary 中文 project".into();
    state.set_snapshot(Box::new(projected));
    state.set_endpoint_methods(Some(Vec::new()));
    state.open_workspace_context_menu("ws_1".into(), 0, 0);
    let index = copy_path_item(&state).expect("copy path item");
    let mut outcome = ClientShellInput::default();
    state.activate_context_menu_item(index, &mut outcome);
    assert!(state.pending_requests.is_empty());
    assert_clipboard_path(&outcome.actions, "/ordinary 中文 project");

    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot()));
    with_real_capabilities(&mut state);
    let (_, actions) = state.complete_open_workspace_directory(
        "ws_1".into(),
        WorkspaceDirectoryRequest::CopyPath,
        Ok(checkout_result(Some("ws_1"), "/worktrees/linked")),
    );
    assert_clipboard_path(&actions, "/worktrees/linked");
    let (repaint, actions) = state.complete_open_workspace_directory(
        "ws_1".into(),
        WorkspaceDirectoryRequest::CopyPath,
        Ok(checkout_result(Some("ws_other"), "/repo")),
    );
    assert!(repaint && actions.is_empty());
    assert_eq!(
        state
            .visible_endpoint_notice
            .as_ref()
            .expect("notice")
            .title,
        "Could not copy path"
    );
}
