use super::*;

#[test]
fn program_wheel_waits_for_complete_output_then_only_boosts_its_owner() {
    with_terminal_session_test_server(|server, tid, target, _| {
        let (runtime, mut input) = crate::terminal::TerminalRuntime::test_with_channel(80, 24);
        runtime.test_process_pty_bytes(b"\x1b[?1000h\x1b[?1006h");
        let source = runtime.render_source();
        server.app.terminal_runtimes.insert(tid.clone(), runtime);
        let (writer, _control, render) = test_client_writer();
        server.handle_server_event(ServerEvent::ClientConnected {
            client_id: 7,
            cols: 80,
            rows: 24,
            cell_width_px: 0,
            cell_height_px: 0,
            pixel_mouse: false,
            writer,
        });
        assert!(
            server.handle_server_event(ServerEvent::ClientControlTerminal {
                client_id: 7,
                target,
                takeover: false
            })
        );
        server.render_and_stream();
        render.try_recv().unwrap();
        let signal = server.app.render_dirty.clone();
        signal.set_immediate_pty_sources([source].into());
        signal.take();
        let now = Instant::now();
        let wheel = |server: &mut HeadlessServer| {
            server.handle_terminal_attach_scroll(
                7,
                AttachScrollSource::Wheel,
                AttachScrollDirection::Up,
                1,
                Some(3),
                Some(4),
                0,
            )
        };
        assert!(!wheel(server));
        assert!(input.try_recv().unwrap().starts_with(b"\x1b[<64;"));
        assert!(input.try_recv().is_err());
        signal.request_pty(source);
        server.collect_wheel_reply(now);
        assert_eq!(server.wheel_frame.take(now, false), None, "old damage");
        server
            .app
            .terminal_runtimes
            .get(&tid)
            .unwrap()
            .test_process_pty_bytes(b"\x1b[?2026hpartial");
        server.collect_wheel_reply(now);
        assert_eq!(
            server.wheel_frame.take(now, false),
            None,
            "partial synchronized frame"
        );
        assert!(!wheel(server));
        input.try_recv().unwrap();
        server
            .app
            .terminal_runtimes
            .get(&tid)
            .unwrap()
            .test_process_pty_bytes(b"\rcomplete\x1b[?2026l");
        assert!(
            signal.request_pty(source),
            "coalesced output must wake the attached client"
        );
        server.collect_wheel_reply(now);
        assert_eq!(server.wheel_frame.take(now, false), Some(7));
        assert!(
            signal.pending_visible_output(source),
            "observer damage retained"
        );
        server.present_scroll_target(7);
        let ServerMessage::Terminal(frame) = read_server_message(render.try_recv().unwrap()) else {
            panic!("expected frame")
        };
        assert!(String::from_utf8_lossy(&frame.bytes).contains("complete"));
        server.collect_wheel_reply(now);
        assert_eq!(server.wheel_frame.take(now, false), None);
        assert!(!wheel(server));
        server
            .app
            .terminal_runtimes
            .get(&tid)
            .unwrap()
            .test_process_pty_bytes(b"late");
        server.collect_wheel_reply(Instant::now() + Duration::from_secs(1));
        assert_eq!(
            server
                .wheel_frame
                .take(Instant::now() + Duration::from_secs(1), false),
            None
        );
    });
}

#[test]
fn wheel_boost_coalesces_and_stops_without_consuming_regular_cadence() {
    let mut frame = render::WheelFrame::default();
    let start = Instant::now();
    frame.request(1);
    frame.request(2);
    assert_eq!(frame.take(start, false), Some(2));
    frame.request(1);
    assert_eq!(frame.take(start + Duration::from_millis(1), false), None);
    // The ordinary fanout owns recovery; no timer-driven trailing boost.
    assert_eq!(frame.take(start + Duration::from_millis(7), false), None);
    frame.request(2);
    assert_eq!(frame.take(start + Duration::from_millis(8), true), None);
    assert_eq!(frame.take(start + Duration::from_millis(9), false), None);
    frame.request(1);
    assert_eq!(
        frame.take(start + Duration::from_millis(10), false),
        Some(1)
    );
}

#[test]
fn direct_wheel_only_presents_moved_controller_and_keeps_observer_damage() {
    with_terminal_session_test_server(|server, tid, target, _| {
        let history = (0..120).map(|i| format!("row {i}\r\n")).collect::<String>();
        server.app.terminal_runtimes.insert(
            tid.clone(),
            crate::terminal::TerminalRuntime::test_with_scrollback_bytes(
                80,
                24,
                65536,
                history.as_bytes(),
            ),
        );
        let mut connect = |id, control| {
            let (writer, control_rx, render) = test_client_writer();
            server.handle_server_event(ServerEvent::ClientConnected {
                client_id: id,
                cols: 80,
                rows: 24,
                cell_width_px: 0,
                cell_height_px: 0,
                pixel_mouse: false,
                writer,
            });
            let event = if control {
                ServerEvent::ClientControlTerminal {
                    client_id: id,
                    target: target.clone(),
                    takeover: false,
                }
            } else {
                ServerEvent::ClientObserveTerminal {
                    client_id: id,
                    target: target.clone(),
                }
            };
            assert!(server.handle_server_event(event));
            (control_rx, render)
        };
        let (_c, controller) = connect(7, true);
        let (_o, observer) = connect(8, false);
        server.render_and_stream();
        controller.try_recv().unwrap();
        observer.try_recv().unwrap();
        let wheel = |server: &mut HeadlessServer, dir| {
            server.handle_terminal_attach_scroll(
                7,
                AttachScrollSource::Wheel,
                dir,
                1,
                None,
                None,
                0,
            )
        };
        let now = Instant::now();
        assert!(wheel(server, AttachScrollDirection::Down));
        assert_eq!(server.wheel_frame.take(now, false), None);
        assert!(wheel(server, AttachScrollDirection::Up));
        assert_eq!(server.wheel_frame.take(now, false), Some(7));
        server.app.full_redraw_pending = true;
        server.present_scroll_target(8);
        server.present_scroll_target(7);
        assert!(controller.try_recv().is_ok());
        assert!(observer.try_recv().is_err());
        assert!(server.app.full_redraw_pending);
        server.render_and_stream();
        assert!(observer.try_recv().is_ok());
        assert!(controller.try_recv().is_err());
        assert_eq!(
            server.wheel_frame.take(now + Duration::from_secs(1), false),
            None
        );
    });
}
