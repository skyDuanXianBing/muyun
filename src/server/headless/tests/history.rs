use super::*;

fn request(workspace_id: &str) -> api::schema::Request {
    api::schema::Request {
        id: "history-test".into(),
        method: api::schema::Method::HistoryList(api::schema::HistoryListParams {
            workspace_id: workspace_id.into(),
            limit: None,
            cursor: None,
        }),
    }
}

#[cfg(unix)]
#[tokio::test]
async fn prediction_reads_do_not_transfer_or_split_control() {
    let mut server = test_headless_server();
    server.app.state.workspaces = vec![crate::workspace::Workspace::test_new("prediction")];
    server.app.state.ensure_test_terminals();
    server.app.state.active = Some(0);
    let _one = connect_test_shell(&mut server, 71, 100, 30);
    let _two = connect_test_shell(&mut server, 72, 100, 30);
    let tab = server.shell_tab_id_for_client(71).unwrap();
    server.foreground_client_id = Some(71);
    server.tab_geometry_controllers.insert(tab.clone(), 71);
    assert!(server.prediction_controller(71).is_some());
    assert!(server.prediction_controller(72).is_none());
    server.tab_geometry_controllers.insert(tab, 72);
    assert!(server.prediction_controller(71).is_none());
    assert!(server.prediction_controller(72).is_none());
    assert_eq!(server.foreground_client_id, Some(71));
    server.foreground_client_id = Some(72);
    assert!(server.prediction_controller(72).is_some());
    server.clients.get_mut(&72).unwrap().outer_terminal_focus = Some(false);
    assert!(server.prediction_controller(72).is_none());
}

#[tokio::test]
async fn history_public_missing_workspace_does_not_create_one() {
    let mut server = test_headless_server();
    server.clients.insert(
        11,
        ClientConnection::new_with_mode(
            ClientConnectionMode::ClientShell,
            (80, 24),
            crate::kitty_graphics::HostCellSize::default(),
            1,
            RenderEncoding::SemanticFrame,
            None,
        ),
    );
    assert!(latest_shell_client(&server.clients).is_some());
    assert!(server.app.state.workspaces.is_empty());
    let (tx, rx) = std::sync::mpsc::channel();
    server.handle_api_request_with_shutdown_check(api::ApiRequestMessage {
        request: request("removed"),
        respond_to: tx,
        response_write_complete: None,
    });
    let e: api::schema::ErrorResponse = serde_json::from_str(&rx.recv().unwrap()).unwrap();
    assert_eq!(e.error.code, "workspace_not_found");
    assert!(server.app.state.workspaces.is_empty());
    assert_eq!(server.default_shell_target(), None);
}
#[cfg(unix)]
#[tokio::test]
async fn desktop_restore_is_nonfocusing_and_idempotent() {
    exercise_desktop(DesktopCase::Send).await
}

#[cfg(unix)]
#[tokio::test]
async fn desktop_switched_session_never_gets_enter() {
    exercise_desktop(DesktopCase::Switch).await
}

#[cfg(unix)]
#[tokio::test]
async fn desktop_blocked_after_paste_never_gets_enter() {
    exercise_desktop(DesktopCase::Blocked).await
}
#[cfg(unix)]
#[tokio::test]
async fn desktop_quota_pauses_every_pending_item_before_pty_write() {
    exercise_desktop(DesktopCase::Quota).await
}
#[cfg(unix)]
#[tokio::test]
async fn desktop_end_checks_confirmation_queue_foreground_and_preserves_last_workspace() {
    exercise_desktop(DesktopCase::End).await
}
#[cfg(unix)]
enum DesktopCase {
    End,
    Quota,
    Send,
    Switch,
    Blocked,
}

#[cfg(unix)]
async fn exercise_desktop(case: DesktopCase) {
    let send = matches!(case, DesktopCase::Send);
    use api::schema::*;
    use std::os::unix::fs::PermissionsExt;
    let mut server = test_headless_server();
    let root = server
        .client_socket_path
        .parent()
        .unwrap()
        .canonicalize()
        .unwrap();
    // A synthetic CLI on a real test PTY. Only this stub is executable;
    // no shell command receives an API prompt or a user's session path.
    let tool = root.join("pi");
    let input = if send { "one\ntwo\t😀" } else { "demo" };
    let stub=r#"#!/bin/sh
stty raw -echo || exit 1
printf '\033[?2004h\033[2J\033[H──────\r\n\033[7m \033[0m\033[38;2;126;136;142mnext\033[0m\r\n──────\033[?25l'
dd bs=1 count=BYTES of=body 2>/dev/null
if [ BYTES -gt 16 ]; then
  printf '\033[2J\033[H──────\r\none\r\n──────'
  sleep 0.45
  printf '\033[2J\033[H──────\r\none\r\ntwo   😀\r\n──────\033[3;9H'
else
  printf '\033[2J\033[H──────\r\ndemo\r\n──────\033[2;5H'
fi
dd bs=1 count=1 of=enter 2>/dev/null
exec /bin/cat
"#.replace("BYTES",&(12+input.len()).to_string());
    std::fs::write(&tool, stub).unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o700)).unwrap();
    let dir = root.join("fixture-sessions");
    std::fs::create_dir_all(dir.join("encoded")).unwrap();
    let file = dir.join("encoded/own.jsonl");
    let h = serde_json::json!({"type":"session","version":3,"id":"own","cwd":root});
    let m = serde_json::json!({"type":"message","id":"entry","message":{"role":"user","content":"synthetic"}});
    let hint = serde_json::json!({"type":"custom","id":"hint","parentId":"entry","customType":"prompt-suggest/v1","data":{"id":"test","afterEntryId":"entry","text":"next"}});
    std::fs::write(&file, format!("{h}\n{m}\n{hint}\n")).unwrap();
    let mut ws = crate::workspace::Workspace::test_new("desktop");
    ws.cached_identity_cwd = root.clone();
    let second = ws.test_add_tab(Some("other"));
    server.app.state.workspaces = vec![ws];
    server.app.state.ensure_test_terminals();
    server.app.state.active = Some(0);
    server.app.use_test_history_directory(dir);
    let (_first, _) = connect_test_shell(&mut server, 71, 100, 30);
    let (_second, _) = connect_test_shell(&mut server, 72, 80, 24);
    let other = server.app.public_tab_id(0, second).unwrap();
    server.focus_shell_client_on_tab(71, &other);
    server.foreground_client_id = Some(72);
    let previous = (
        server.default_shell_target(),
        server.shell_tab_id_for_client(71),
        server.shell_tab_id_for_client(72),
    );
    let workspace_id = server.app.public_workspace_id(0);
    let session_id = crate::history::synthetic_session_id(file.clone());
    let expires_at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
        + 10000;
    let req = Method::HistoryResumeBackground(BackgroundResumeParams {
        workspace_id: workspace_id.clone(),
        session_id: session_id.clone(),
        source: "pi".into(),
        client_id: "click".into(),
        expires_at_ms,
    });
    let submit = |server: &mut HeadlessServer, method| {
        let (tx, rx) = std::sync::mpsc::channel();
        server.handle_api_request_with_shutdown_check(api::ApiRequestMessage {
            request: Request {
                id: "request".into(),
                method,
            },
            respond_to: tx,
            response_write_complete: None,
        });
        rx
    };
    let caps = submit(&mut server, Method::TranscriptCapabilities(EmptyParams {}));
    let json: serde_json::Value =
        serde_json::from_str(&caps.recv_timeout(Duration::from_secs(1)).unwrap()).unwrap();
    assert_eq!(
        json["result"],
        serde_json::json!({"type":"transcript_capabilities","version":1,"submit":true,"resume_background":true,"controls_version":1,"methods":["transcript.submit_v2","transcript.source_controls","transcript.refresh_source_controls","transcript.refresh_controls","transcript.launch_options","transcript.controls","transcript.slash","transcript.control","transcript.suggestion","transcript.prediction","transcript.prediction_settings","transcript.answer","transcript.end","transcript.start","transcript.submit_first","transcript.queue_remove","transcript.queue_edit","transcript.queue_move","transcript.queue_resume"]})
    );
    let Method::HistoryResumeBackground(mut provisional) = req.clone() else {
        unreachable!()
    };
    provisional.session_id = "tmp-example".into();
    let rx = submit(&mut server, Method::HistoryResumeBackground(provisional));
    let err: ErrorResponse =
        serde_json::from_str(&rx.recv_timeout(Duration::from_secs(1)).unwrap()).unwrap();
    assert_eq!(err.error.code, "first_message_requires_terminal");
    // Same route for manual reopen and resume before an ordinary send.
    // A rejected retry must not consume its click or launch another copy.
    let pid = std::process::id();
    let token = crate::platform::process_start_token(pid).unwrap();
    server.app.test_pending_exit(&session_id, (pid, token));
    let tabs = server.app.state.workspaces[0].tabs.len();
    for _ in 0..2 {
        let rx = submit(&mut server, req.clone());
        let err: ErrorResponse =
            serde_json::from_str(&rx.recv_timeout(Duration::from_secs(1)).unwrap()).unwrap();
        assert_eq!(err.error.code, "still_exiting");
        assert_eq!(server.app.state.workspaces[0].tabs.len(), tabs);
    }
    server.app.test_pending_exit(&session_id, (pid, token ^ 1));
    let rx = submit(&mut server, req.clone());
    let mut ev = next_history_completion(&mut server).await;
    if let ServerEvent::HistoryOpenReady { completion } = &mut ev {
        completion.mock_tool(tool.to_str().unwrap());
    }
    server.handle_server_event(ev);
    let json: serde_json::Value =
        serde_json::from_str(&rx.recv_timeout(Duration::from_secs(1)).unwrap()).unwrap();
    assert_eq!(json["result"]["disposition"], "created");
    let again = submit(&mut server, req.clone());
    let err: ErrorResponse =
        serde_json::from_str(&again.recv_timeout(Duration::from_secs(1)).unwrap()).unwrap();
    assert_eq!(err.error.code, "duplicate_request");
    let Method::HistoryResumeBackground(mut other_click) = req else {
        unreachable!()
    };
    other_click.client_id = "another".into();
    let rx = submit(&mut server, Method::HistoryResumeBackground(other_click));
    let event = next_history_completion(&mut server).await;
    server.handle_server_event(event);
    let existing: serde_json::Value =
        serde_json::from_str(&rx.recv_timeout(Duration::from_secs(1)).unwrap()).unwrap();
    assert_eq!(existing["result"]["disposition"], "existing");
    assert_eq!(existing["result"]["pane_id"], json["result"]["pane_id"]);
    assert_eq!(
        previous,
        (
            server.default_shell_target(),
            server.shell_tab_id_for_client(71),
            server.shell_tab_id_for_client(72)
        )
    );
    assert_eq!(server.foreground_client_id, Some(72));
    assert_eq!(server.app.state.workspaces[0].tabs.len(), 3);
    let p = TranscriptSubmitParams {
        workspace_id,
        session_id,
        pane_id: json["result"]["pane_id"].as_str().unwrap().into(),
        terminal_id: "replacement".into(),
        client_id: "click".into(),
        expires_at_ms,
        text: "synthetic secret".into(),
    };
    assert!(!format!("{p:?}").contains("secret"));
    let rx = submit(&mut server, Method::TranscriptSubmit(p.clone()));
    let err: ErrorResponse =
        serde_json::from_str(&rx.recv_timeout(Duration::from_secs(1)).unwrap()).unwrap();
    assert_eq!(err.error.code, "binding_stale");
    let tab = &server.app.state.workspaces[0].tabs[2];
    let tid = tab.panes[&tab.root_pane].attached_terminal_id.clone();
    for _ in 0..100 {
        if server
            .app
            .terminal_runtimes
            .get(&tid)
            .unwrap()
            .bracketed_paste_enabled()
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let bind = |server: &mut HeadlessServer, path: &std::path::Path| {
        let t = server.app.state.terminals.get_mut(&tid).unwrap();
        t.set_detected_state(
            Some(crate::detect::Agent::Pi),
            crate::detect::AgentState::Idle,
        );
        t.set_persisted_agent_session(crate::agent_resume::PersistedAgentSession {
            source: "herdr:pi".into(),
            agent: "pi".into(),
            session_ref: crate::agent_resume::AgentSessionRef::path(path.to_str().unwrap())
                .unwrap(),
        });
    };
    server.drain_all_internal_events_with_forwarding();
    bind(&mut server, &file);
    assert_eq!(
        server.app.state.terminals.get(&tid).unwrap().state,
        crate::detect::AgentState::Idle
    );
    let mut p = p;
    p.terminal_id = tid.to_string();
    p.text = input.into();
    let target = server.app.submit_target(&p).unwrap();
    assert!(
        matches!(target.evidence.session,Some(crate::history::Session::Path(ref path)) if path==&file)
    );
    let mut provisional = p.clone();
    provisional.session_id = "tmp-example".into();
    let rx = submit(&mut server, Method::TranscriptSubmit(provisional));
    let err: ErrorResponse =
        serde_json::from_str(&rx.recv_timeout(Duration::from_secs(1)).unwrap()).unwrap();
    assert_eq!(err.error.code, "first_message_requires_terminal");
    let mut expired = p.clone();
    expired.expires_at_ms = 1;
    let rx = submit(&mut server, Method::TranscriptSubmit(expired));
    let err: ErrorResponse =
        serde_json::from_str(&rx.recv_timeout(Duration::from_secs(1)).unwrap()).unwrap();
    assert_eq!(err.error.code, "timeout");
    if matches!(case, DesktopCase::End) {
        use crate::detect::{Agent, AgentState};
        let original = std::fs::read(&file).unwrap();
        let target = TranscriptTarget {
            session_id: p.session_id.clone(),
            pane_id: p.pane_id.clone(),
            terminal_id: p.terminal_id.clone(),
            workspace_id: p.workspace_id.clone(),
        };
        let end = |client: &str, revision: String, state: &str, confirm: bool| {
            Method::TranscriptEnd(TranscriptEndParams {
                target: target.clone(),
                client_id: client.into(),
                expires_at_ms,
                confirm,
                queue_revision: revision,
                state: state.into(),
            })
        };
        let rx = submit(&mut server, end("no", "unused".into(), "idle", false));
        let err: ErrorResponse =
            serde_json::from_str(&rx.recv_timeout(Duration::from_secs(1)).unwrap()).unwrap();
        assert_eq!(err.error.code, "needs_confirm");
        let panel = |server: &mut HeadlessServer| {
            let t = server.app.bound_target(&p, false).unwrap();
            let proof = crate::history::delivery::Proof::check(t, &p).unwrap();
            let mut result = ResponseResult::TranscriptControls {
                refreshing: false,
                controls: serde_json::json!({"can":{}}),
                composer: "empty".into(),
                prompt_id: None,
                prompt: None,
                queue: vec![],
                state: None,
                queue_revision: None,
            };
            server.queues.show(&server.app, &p, &proof, &mut result);
            serde_json::to_value(result).unwrap()
        };
        let empty = panel(&mut server);
        assert_eq!(empty["state"], "idle");
        let previous = empty["queue_revision"].as_str().unwrap().to_string();
        let snap = server.app.bound_target(&p, false).unwrap();
        server
            .queues
            .enqueue(&p, snap.foreground, snap.revision, None, None)
            .unwrap();
        let rx = submit(&mut server, end("old", previous, "idle", true));
        let ev = next_history_completion(&mut server).await;
        server.handle_server_event(ev);
        let err: ErrorResponse =
            serde_json::from_str(&rx.recv_timeout(Duration::from_secs(1)).unwrap()).unwrap();
        assert_eq!(err.error.code, "conflict");
        assert_eq!(server.queues.save().len(), 1);
        let current = panel(&mut server);
        assert_eq!(current["queue"][0]["sending"], false);
        let revision = current["queue_revision"].as_str().unwrap().to_owned();
        let rx = submit(&mut server, end("state", revision.clone(), "idle", true));
        let ev = next_history_completion(&mut server).await;
        server
            .app
            .state
            .terminals
            .get_mut(&tid)
            .unwrap()
            .set_detected_state(Some(Agent::Pi), AgentState::Blocked);
        server.handle_server_event(ev);
        let err: ErrorResponse =
            serde_json::from_str(&rx.recv_timeout(Duration::from_secs(1)).unwrap()).unwrap();
        assert_eq!(err.error.code, "conflict");
        let rx = submit(&mut server, end("state", revision, "idle", true));
        let err: ErrorResponse =
            serde_json::from_str(&rx.recv_timeout(Duration::from_secs(1)).unwrap()).unwrap();
        assert_eq!(err.error.code, "duplicate_request");
        // Remove just the two fixture tabs so the real PTY is the last one.
        for _ in 0..2 {
            let root = server.app.state.workspaces[0].tabs[0].root_pane;
            let pane_id = server.app.public_pane_id(0, root).unwrap();
            assert_ne!(pane_id, p.pane_id);
            let rx = submit(&mut server, Method::PaneClose(PaneTarget { pane_id }));
            let value: serde_json::Value =
                serde_json::from_str(&rx.recv_timeout(Duration::from_secs(1)).unwrap()).unwrap();
            assert_eq!(value["result"]["type"], "ok");
        }
        assert_eq!(server.app.state.workspaces[0].tabs.len(), 1);
        // Reject after creating the spare: no extra shell, queue loss or
        // process interruption when the commit-time check changes its mind.
        let target = server.app.bound_target(&p, false).unwrap();
        let proof = crate::history::delivery::Proof::check(target, &p).unwrap();
        let checked = std::cell::Cell::new(false);
        assert_eq!(
            server.app.end_verified_session(
                &p,
                &proof,
                &crate::history::delivery::ExitWatch::capture(&proof).unwrap(),
                std::time::Instant::now() + Duration::from_secs(4),
                |_| {
                    if checked.replace(true) {
                        Err("conflict")
                    } else {
                        Ok(())
                    }
                }
            ),
            Err("conflict")
        );
        assert!(checked.get());
        assert_eq!(server.app.state.workspaces[0].tabs.len(), 1);
        assert!(server.app.terminal_runtimes.get(&tid).is_some());
        assert_eq!(server.queues.save().len(), 1);
        server
            .app
            .state
            .terminals
            .get_mut(&tid)
            .unwrap()
            .set_detected_state(Some(Agent::Pi), AgentState::Working);
        let revision = panel(&mut server)["queue_revision"]
            .as_str()
            .unwrap()
            .to_owned();
        let rx = submit(&mut server, end("final", revision, "working", true));
        let ev = next_history_completion(&mut server).await;
        bind(&mut server, &file);
        assert_eq!(panel(&mut server)["state"], "idle");
        server.handle_server_event(ev);
        let reply: serde_json::Value =
            serde_json::from_str(&rx.recv_timeout(Duration::from_secs(1)).unwrap()).unwrap();
        assert_eq!(reply["result"]["type"], "ok", "{reply}");
        assert!(server.queues.save().is_empty());
        assert!(server.app.terminal_runtimes.get(&tid).is_none());
        let ws = &server.app.state.workspaces[0];
        assert_eq!(ws.id, p.workspace_id);
        assert_eq!(ws.tabs.len(), 1);
        let spare = ws.terminal_id(ws.tabs[0].root_pane).unwrap();
        assert_ne!(*spare, tid);
        assert_eq!(server.app.state.terminals.get(spare).unwrap().cwd, root);
        assert_eq!(std::fs::read(&file).unwrap(), original);
        return;
    }
    if matches!(case, DesktopCase::Quota) {
        use crate::detect::{Agent, AgentState};
        for id in ["queued-a", "queued-b"] {
            server
                .app
                .state
                .terminals
                .get_mut(&tid)
                .unwrap()
                .set_detected_state(Some(Agent::Pi), AgentState::Working);
            let mut item = p.clone();
            item.client_id = id.into();
            let rx = submit(
                &mut server,
                Method::TranscriptSubmitV2(TranscriptSubmitV2Params {
                    submit: item,
                    command: None,
                    delivery: Some("queue".into()),
                    clear_draft: false,
                    draft_token: None,
                    attachments: vec![],
                }),
            );
            let ev = next_history_completion(&mut server).await;
            server.handle_server_event(ev);
            let reply: serde_json::Value =
                serde_json::from_str(&rx.recv_timeout(Duration::from_secs(1)).unwrap()).unwrap();
            assert_eq!(reply["result"]["status"], "queued", "{reply}");
        }
        let failed = serde_json::json!({"type":"message","id":"failed","parentId":"hint","message":{"role":"assistant","stopReason":"error","errorMessage":"usage limit"}});
        std::fs::write(&file, format!("{h}\n{m}\n{hint}\n{failed}\n")).unwrap();
        bind(&mut server, &file);
        server.poll_transcript_queues();
        tokio::time::sleep(Duration::from_millis(900)).await;
        server.poll_transcript_queues();
        let ev = next_history_completion(&mut server).await;
        server.handle_server_event(ev);
        server.poll_transcript_queues();
        let value = serde_json::to_value(server.queues.save()).unwrap();
        assert_eq!(value[0]["pause"], "quota");
        assert_eq!(value[0]["items"].as_array().unwrap().len(), 2);
        assert!(!server.queues.due());
        assert!(std::fs::read(root.join("body"))
            .unwrap_or_default()
            .is_empty());
        shutdown_test_runtimes(&mut server);
        return;
    }
    let rx = submit(&mut server, Method::TranscriptSubmit(p.clone()));
    for step in 0..3 {
        if let Ok(res) = rx.try_recv() {
            panic!("unexpected early response {step}: {res}")
        }
        let ev = next_history_completion(&mut server).await;
        if step == 1 {
            match case {
                DesktopCase::Switch => bind(&mut server, &root.join("another.jsonl")),
                DesktopCase::Blocked => {
                    server
                        .app
                        .state
                        .terminals
                        .get_mut(&tid)
                        .unwrap()
                        .set_detected_state(
                            Some(crate::detect::Agent::Pi),
                            crate::detect::AgentState::Blocked,
                        );
                }
                DesktopCase::Send | DesktopCase::Quota | DesktopCase::End => {}
            }
        }
        server.handle_server_event(ev);
        if step == 1 && !send {
            break;
        }
    }
    let response: serde_json::Value =
        serde_json::from_str(&rx.recv_timeout(Duration::from_secs(1)).unwrap()).unwrap();
    assert_eq!(
        response["result"]["status"],
        if send { "written" } else { "uncertain" },
        "{response}"
    );
    assert_eq!(
        std::fs::read(root.join("body")).unwrap(),
        format!("\x1b[200~{input}\x1b[201~").as_bytes()
    );
    if send {
        for _ in 0..100 {
            if std::fs::read(root.join("enter")).is_ok_and(|v| v == b"\r") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
    assert_eq!(
        std::fs::read(root.join("enter")).unwrap_or_default(),
        if send { vec![b'\r'] } else { vec![] }
    );
    if matches!(case, DesktopCase::Switch) {
        bind(&mut server, &file);
        let repeated = submit(&mut server, Method::TranscriptSubmit(p));
        let err: ErrorResponse =
            serde_json::from_str(&repeated.recv_timeout(Duration::from_secs(1)).unwrap()).unwrap();
        assert_eq!(err.error.code, "duplicate_request");
    }
    shutdown_test_runtimes(&mut server);
}
#[tokio::test]
async fn history_background_endpoint_preserves_both_locations_and_geometry() {
    let mut server = test_headless_server();
    let mut ws = crate::workspace::Workspace::test_new("history");
    let root = server.client_socket_path.parent().unwrap();
    let linked = root.join("linked");
    let sessions = root.join("pi-fixtures");
    let encoded = sessions.join("encoded");
    std::fs::create_dir_all(&linked).unwrap();
    std::fs::create_dir_all(&encoded).unwrap();
    std::fs::write(linked.join(".git"), "gitdir: fixture").unwrap();
    ws.cached_identity_cwd = root.to_owned();
    ws.worktree_space = Some(crate::workspace::WorktreeSpaceMembership {
        key: "linked".into(),
        label: "linked".into(),
        repo_root: root.to_owned(),
        checkout_path: linked.clone(),
        is_linked_worktree: true,
    });
    for (id, cwd) in [("own", linked.as_path()), ("parent", root)] {
        let h = serde_json::json!({"type":"session","version":3,"id":id,"cwd":cwd});
        let m = serde_json::json!({"type":"message","message":{"role":"user","content":id}});
        std::fs::write(encoded.join(format!("{id}.jsonl")), format!("{h}\n{m}\n")).unwrap();
    }
    server.app.use_test_history_directory(sessions);
    let second = ws.test_add_tab(Some("second"));
    server.app.state.workspaces = vec![ws];
    server.app.state.ensure_test_terminals();
    server.app.state.active = Some(0);
    let first_id = server.app.public_tab_id(0, 0).unwrap();
    let second_id = server.app.public_tab_id(0, second).unwrap();
    let (_first, _) = connect_test_shell(&mut server, 71, 100, 30);
    let (_second, _) = connect_test_shell(&mut server, 72, 80, 24);
    server.focus_shell_client_on_tab(71, &second_id);
    server.foreground_client_id = Some(72);
    let default = server.default_shell_target();
    let geometry = (server.effective_size, server.app.state.view.terminal_area);
    let workspace_id = server.app.public_workspace_id(0);
    let req = request(&workspace_id);
    server.handle_client_shell_endpoint_request(
        71,
        server.client_shell_boot_id.clone(),
        Box::new(req),
    );
    assert!(server.clients[&71].shell_endpoint_command_in_flight);
    assert_eq!(server.foreground_client_id, Some(72));
    assert_eq!(server.default_shell_target(), default);
    assert_eq!(server.shell_tab_id_for_client(71), Some(second_id));
    assert_eq!(server.shell_tab_id_for_client(72), Some(first_id));
    assert_eq!(
        (server.effective_size, server.app.state.view.terminal_area),
        geometry
    );
    let started = Instant::now();
    let key = loop {
        let (tx, rx) = std::sync::mpsc::channel();
        server.handle_api_request_with_shutdown_check(api::ApiRequestMessage {
            request: request(&workspace_id),
            respond_to: tx,
            response_write_complete: None,
        });
        let r: api::schema::SuccessResponse = serde_json::from_str(&rx.recv().unwrap()).unwrap();
        let api::schema::ResponseResult::HistoryPage(p) = r.result else {
            panic!("wrong result type")
        };
        if p.sources[0].status == "ready" {
            assert_eq!(p.items.len(), 1);
            assert_eq!(p.items[0].title, "own");
            break p.items[0].key.clone();
        }
        assert!(started.elapsed() < Duration::from_secs(3));
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    #[cfg(unix)]
    exercise_history_open(&mut server, workspace_id, key, linked).await;
    #[cfg(not(unix))]
    let _ = key;
}

#[cfg(unix)]
async fn exercise_history_open(
    server: &mut HeadlessServer,
    workspace_id: String,
    key: String,
    cwd: std::path::PathBuf,
) {
    use api::schema::*;
    let new_req = || Request {
        id: "open-fixture".into(),
        method: Method::HistoryOpen(HistoryOpenParams {
            workspace_id: workspace_id.clone(),
            key: key.clone(),
        }),
    };
    // The first endpoint's list response hasn't been pumped by this test yet.
    while server.clients[&71].shell_endpoint_command_in_flight {
        let ev = server.server_event_rx.recv().await.unwrap();
        server.handle_server_event(ev);
    }
    let before = server.app.state.workspaces[0].tabs.len();
    let old71 = server.shell_tab_id_for_client(71);
    let old72 = server.shell_tab_id_for_client(72);
    // Read-only batch validation uses the same public/endpoint handler and never promotes a reader.
    let active = |pane_ids| Request {
        id: "active-fixture".into(),
        method: Method::HistoryActive(HistoryActiveParams { pane_ids }),
    };
    server.handle_client_shell_endpoint_request(
        71,
        server.client_shell_boot_id.clone(),
        Box::new(active(vec![])),
    );
    while server.clients[&71].shell_endpoint_command_in_flight {
        let ev = server.server_event_rx.recv().await.unwrap();
        server.handle_server_event(ev);
    }
    assert_eq!(server.shell_tab_id_for_client(71), old71);
    assert_eq!(server.shell_tab_id_for_client(72), old72);
    assert_eq!(server.foreground_client_id, Some(72));
    let too_many = server
        .app
        .handle_api_request_after_internal_events_drained(active(
            (0..33).map(|n| n.to_string()).collect(),
        ));
    assert_eq!(
        serde_json::from_str::<ErrorResponse>(&too_many)
            .unwrap()
            .error
            .code,
        "invalid_params"
    );
    let (tx, rx) = std::sync::mpsc::channel();
    server.handle_api_request_with_shutdown_check(api::ApiRequestMessage {
        request: new_req(),
        respond_to: tx,
        response_write_complete: None,
    });
    let mut work = next_history_completion(server).await;
    if let ServerEvent::HistoryOpenReady { completion } = &mut work {
        completion.mock_tool("/definitely-not-a-fixture-tool");
    }
    server.handle_server_event(work);
    assert_eq!(
        serde_json::from_str::<ErrorResponse>(&rx.recv().unwrap())
            .unwrap()
            .error
            .code,
        "history_launch_failed"
    );
    assert_eq!(server.app.state.workspaces[0].tabs.len(), before);
    for cid in [71, 72] {
        server.handle_client_shell_endpoint_request(
            cid,
            server.client_shell_boot_id.clone(),
            Box::new(new_req()),
        );
    }
    let mut first = None;
    for _ in 0..2 {
        let work = next_history_completion(server).await;
        server.handle_server_event(work);
        assert_eq!(server.app.state.workspaces[0].tabs.len(), before + 1);
        let tab = server.app.public_tab_id(0, before);
        if first.is_none() {
            first = Some(if server.shell_tab_id_for_client(71) == tab {
                assert_eq!(server.shell_tab_id_for_client(72), old72);
                71
            } else {
                assert_eq!(server.shell_tab_id_for_client(71), old71);
                72
            });
        }
    }
    assert_eq!(
        server.shell_tab_id_for_client(71),
        server.shell_tab_id_for_client(72)
    );
    assert_eq!(server.foreground_client_id, Some(72));
    // Repeat when both clients already view this tab; splitting it does not give the two clients independent pane focus.
    let wp = &mut server.app.state.workspaces[0];
    wp.switch_tab(before);
    let target = wp.tabs[before].root_pane;
    let other = wp.test_split(ratatui::layout::Direction::Horizontal);
    wp.tabs[before].layout.focus_pane(other);
    let p = server.app.public_pane_id(0, target).unwrap();
    // A status can arrive before process detection and before the first hook.
    // Both an explicit Pi report and a status-only report must keep the launch identity.
    for agent in [Some(crate::detect::Agent::Pi), None] {
        server
            .app
            .handle_internal_event(crate::events::AppEvent::ProgramStatusChanged {
                pane_id: target,
                status: Some(crate::detect::ProgramStatus {
                    agent,
                    state: crate::detect::AgentState::Working,
                }),
                observed_at: Instant::now(),
            });
        let out = server
            .app
            .handle_api_request_after_internal_events_drained(active(vec![p.clone()]));
        let ResponseResult::HistoryActive(result) = serde_json::from_str::<SuccessResponse>(&out)
            .unwrap()
            .result
        else {
            panic!("expected active history");
        };
        assert_eq!(result.items[0].provider, "pi");
        assert_eq!(result.items[0].title.as_deref(), Some("own"));
    }
    while server.clients[&71].shell_endpoint_command_in_flight {
        let ev = server.server_event_rx.recv().await.unwrap();
        server.handle_server_event(ev);
    }
    server.handle_client_shell_endpoint_request(
        71,
        server.client_shell_boot_id.clone(),
        Box::new(new_req()),
    );
    let work = next_history_completion(server).await;
    server.handle_server_event(work);
    assert_eq!(
        server.app.state.workspaces[0].tabs[before].layout.focused(),
        target
    );
    assert_eq!(
        server.shell_tab_id_for_client(71),
        server.shell_tab_id_for_client(72)
    );

    // Pin the same safety policy a cc101 history launch would install. Native hooks may report state, but cannot persist host resume data.
    server
        .app
        .restore_history_isolation(std::slice::from_ref(&p));
    server
        .app
        .handle_internal_event(crate::events::AppEvent::ProgramStatusChanged {
            pane_id: target,
            status: Some(crate::detect::ProgramStatus {
                agent: Some(crate::detect::Agent::Claude),
                state: crate::detect::AgentState::Blocked,
            }),
            observed_at: Instant::now(),
        });
    for (method, extra) in [
        ("pane.report_agent", serde_json::json!({"state":"idle"})),
        ("pane.report_agent_session", serde_json::json!({})),
    ] {
        let mut params = serde_json::json!({"pane_id":p,"agent":"claude","source":"herdr:claude","agent_session_id":"synthetic-session","resume_argv":["claude","--resume","synthetic-session"]});
        params
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let req = serde_json::from_value(
            serde_json::json!({"id":"hook","method":method,"params":params}),
        )
        .unwrap();
        let out = server
            .app
            .handle_api_request_after_internal_events_drained(req);
        assert!(serde_json::from_str::<SuccessResponse>(&out).is_ok());
    }
    let out = server
        .app
        .handle_api_request_after_internal_events_drained(active(vec![p.clone()]));
    let ResponseResult::HistoryActive(result) = serde_json::from_str::<SuccessResponse>(&out)
        .unwrap()
        .result
    else {
        panic!("expected active history");
    };
    assert_eq!(result.items[0].provider, "cc101");
    let tid = server.app.state.workspaces[0]
        .pane_state(target)
        .unwrap()
        .attached_terminal_id
        .clone();
    let (manifest, ids) =
        server.capture_handoff_manifest(&[(tid.clone(), target.raw())].into(), None, None);
    assert_eq!(ids, [tid]);
    assert_history_handoff(&manifest, &p);
    let saved = &manifest.snapshot.workspaces[0].tabs[before].panes[&target.raw()];
    assert!(
        saved.launch_argv.is_none()
            && saved.agent_session.is_none()
            && saved.agent_resume.is_none()
    );
    // The old runtime is gone: reopening must create exactly one replacement.
    shutdown_test_runtimes(server);
    let (tx, rx) = std::sync::mpsc::channel();
    server.handle_api_request_with_shutdown_check(api::ApiRequestMessage {
        request: new_req(),
        respond_to: tx,
        response_write_complete: None,
    });
    let work = next_history_completion(server).await;
    server.handle_server_event(work);
    assert!(
        matches!(serde_json::from_str::<SuccessResponse>(&rx.recv().unwrap()).unwrap().result,ResponseResult::HistoryOpened(h) if h.disposition=="created")
    );
    shutdown_test_runtimes(server);
    // Remove the recorded directory after the worker succeeds but before App commits.
    let (tx, rx) = std::sync::mpsc::channel();
    server.handle_api_request_with_shutdown_check(api::ApiRequestMessage {
        request: new_req(),
        respond_to: tx,
        response_write_complete: None,
    });
    let work = next_history_completion(server).await;
    std::fs::remove_file(cwd.join(".git")).unwrap();
    std::fs::remove_dir(&cwd).unwrap();
    server.handle_server_event(work);
    let reply: serde_json::Value = serde_json::from_str(&rx.recv().unwrap()).unwrap();
    assert_eq!(reply["error"]["code"], "history_stale");
    assert_eq!(reply["error"]["reason"], "original_folder_missing");
    assert_eq!(server.app.state.workspaces[0].tabs.len(), before + 2);
}
#[cfg(unix)]
fn assert_history_handoff(manifest: &crate::server::handoff::HandoffManifest, pane: &str) {
    use crate::server::handoff::HandoffManifest;
    let mut value = serde_json::to_value(manifest).unwrap();
    let current: HandoffManifest = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(current.isolated_history_panes, [pane]);
    let status = current.panes[0].program_status.as_ref().unwrap();
    assert_eq!(status.agent.as_deref(), Some("claude"));
    assert_eq!(status.state, crate::detect::AgentState::Blocked);

    // Previous personal builds had isolation but no OSC 7501; older upstream
    // builds had neither. Both must still deserialize without guessing state.
    value["panes"][0]
        .as_object_mut()
        .unwrap()
        .remove("program_status");
    let personal: HandoffManifest = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(personal.isolated_history_panes, [pane]);
    assert!(personal.panes[0].program_status.is_none());
    value
        .as_object_mut()
        .unwrap()
        .remove("isolated_history_panes");
    let upstream: HandoffManifest = serde_json::from_value(value).unwrap();
    assert!(upstream.isolated_history_panes.is_empty());
    assert!(upstream.panes[0].program_status.is_none());
}

#[cfg(unix)]
async fn next_history_completion(server: &mut HeadlessServer) -> ServerEvent {
    loop {
        let event = tokio::time::timeout(Duration::from_secs(5), server.server_event_rx.recv())
            .await
            .unwrap()
            .unwrap();
        if let ServerEvent::HistoryOpenReady { mut completion } = event {
            completion.mock_tool("/bin/cat");
            return ServerEvent::HistoryOpenReady { completion };
        }
        server.handle_server_event(event);
    }
}
