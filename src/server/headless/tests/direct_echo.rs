use super::*;

#[test]
fn direct_echo_only_arms_on_bounded_unambiguous_input() {
    for bytes in [
        b"x".as_slice(),
        "输入".as_bytes(),
        b"\r",
        b"\x1b[A",
        &[b'x'; 32],
    ] {
        assert!(render::short_attach_input(bytes));
    }
    for bytes in [
        b"".as_slice(),
        &[b'x'; 33],
        b"\xff",
        b"\x1b[",
        b"\x1b[200~text",
        b"text\x1b[201~",
        b"a\x1b[<0;1;1Mb",
        b"\x1b[M !!",
        b"\x1b[32;4;5M",
        b"\x9b<0;1;1M",
        "\u{009b}<0;1;1m".as_bytes(),
    ] {
        assert!(!render::short_attach_input(bytes));
    }
}

#[test]
fn direct_echo_requires_writable_delivery_and_matching_visible_output() {
    with_terminal_session_test_server(|server, id, terminal_id, _| {
        let (runtime, mut rx) = crate::terminal::TerminalRuntime::test_with_channel(80, 24);
        let source = runtime.render_source();
        server.app.terminal_runtimes.insert(id, runtime);
        let other = crate::layout::PaneId::from_raw(source.raw() + 1);
        let mut client = ClientConnection::new(
            (80, 24),
            crate::kitty_graphics::HostCellSize::default(),
            1,
            RenderEncoding::SemanticFrame,
            None,
        );
        client.mode = ClientConnectionMode::TerminalObserve {
            terminal_id: terminal_id.clone(),
        };
        server.clients.insert(1, client);
        let send = |s: &mut HeadlessServer, data: &[u8]| {
            s.handle_server_event(ServerEvent::ClientInput {
                client_id: 1,
                data: data.to_vec(),
            })
        };
        assert!(!send(server, b"x"));
        assert!(server.interactive_input_deadlines.is_empty());
        server.clients.get_mut(&1).unwrap().mode =
            ClientConnectionMode::TerminalAttach { terminal_id };
        assert!(send(server, b"x"));
        assert_eq!(rx.try_recv().unwrap(), Bytes::from("x"));
        let now = Instant::now();
        server
            .app
            .render_dirty
            .set_immediate_pty_sources(HashSet::from([other]));
        server.app.render_dirty.request_pty(other);
        server.app.render_dirty.request_pty(source);
        assert!(!server.can_render_interactive(now));
        server
            .app
            .render_dirty
            .set_immediate_pty_sources(HashSet::from([source, other]));
        assert!(server.can_render_interactive(now));
        assert!(send(server, &[b'a'; 64]));
        assert!(!server.can_render_interactive(now));
        drop(rx);
        send(server, b"x");
        assert!(server.interactive_input_deadlines.is_empty());
    });
}

#[tokio::test]
async fn direct_echo_repeated_input_does_not_unbound_render_cadence() {
    let mut server = test_headless_server();
    let source = crate::layout::PaneId::from_raw(42);
    let second = crate::layout::PaneId::from_raw(43);
    server
        .app
        .render_dirty
        .set_immediate_pty_sources(HashSet::from([source, second]));
    let start = Instant::now();
    server.app.record_render_attempt(start, true);
    let mut early = 0;
    let mut total = 0;
    let mut last = None;
    // One short input and real render-signal damage every millisecond, using
    // deterministic time rather than relying on CI timer precision.
    for ms in 1..=2000 {
        let now = start + Duration::from_millis(ms);
        server.note_direct_input(source, now, true);
        server.app.render_dirty.request_pty(source);
        let regular = server.app.can_render_now(now);
        if !regular && !server.can_render_interactive(now) {
            continue;
        }
        let request = server.app.render_dirty.take();
        server.consume_direct_echoes(now, &request.pty_sources, !regular);
        server.app.record_render_attempt(now, true);
        total += 1;
        if !regular {
            if let Some(previous) = last {
                assert!(now.duration_since(previous) >= crate::app::MIN_RENDER_INTERVAL);
            }
            last = Some(now);
            server.record_interactive_render(now);
            early += 1;
            if ms == 1 {
                server.note_direct_input(source, now, true);
                server.app.render_dirty.request_pty(source);
                assert!(!server.can_render_interactive(now));
                server.note_direct_input(second, now, true);
                server.app.render_dirty.request_pty(second);
                assert!(
                    server.can_render_interactive(now),
                    "independent second terminal"
                );
                server.app.render_dirty.take();
            }
        }
    }
    let normal = Duration::from_secs(2)
        .as_millis()
        .div_ceil(crate::app::MIN_RENDER_INTERVAL.as_millis());
    eprintln!("2000 direct inputs: {total} renders ({early} early); regular cadence {normal}");
    assert!(early > 0 && total <= 2 * normal);
}
