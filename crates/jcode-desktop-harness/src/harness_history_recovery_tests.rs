#[test]
fn history_fence_reconciles_only_the_buffered_overlap() {
    let peer = |text: &str| ApiEvent::PeerUserMessage {
        session_id: "same-id".into(),
        content: text.into(),
    };
    let delta = |text: &str| ApiEvent::TextDelta {
        session_id: "same-id".into(),
        message_id: None,
        text: text.into(),
    };
    let msg = |role: &str, text: &str| jcode_sdk::HistoryMessage {
        role: role.into(),
        content: text.into(),
        tool: None,
        response_stats: None,
    };
    let (client, server) = Server::with_bootstrap(
        0,
        vec![
            peer("repeat"),
            delta("an"),
            delta("swer"),
            crate::synthetic_turn_done("same-id"),
            peer("second"),
            delta("live"),
        ],
        vec![
            msg("user", "repeat"),
            msg("assistant", "answer"),
            msg("user", "second"),
        ],
    );
    let (commands, rx) = channel();
    let (tx, updates) = update_channel();
    let worker = std::thread::spawn(move || session_worker("same-id".into(), rx, tx, Some(client)));
    wait_update(
        &updates,
        |u| matches!(u, Update::History { messages, .. } if messages.len() == 3),
    );
    // Both are new input, even if the last persisted prompt has identical text.
    server.event(peer("second"));
    server.event(peer("second"));
    server.event(delta("fence"));
    let mut rows = vec![];
    loop {
        let event = wait_update(&updates, |u| {
            matches!(
                u,
                Update::Event {
                    event: ApiEvent::TextDelta { .. } | ApiEvent::PeerUserMessage { .. },
                    ..
                }
            )
        });
        match event {
            Update::Event {
                event: ApiEvent::TextDelta { text, .. },
                ..
            } if text == "fence" => break,
            Update::Event {
                event:
                    ApiEvent::TextDelta { text, .. } | ApiEvent::PeerUserMessage { content: text, .. },
                ..
            } => rows.push(text),
            _ => unreachable!(),
        }
    }
    commands.send(SessionCommand::Stop).unwrap();
    worker.join().unwrap();
    assert_eq!(rows, ["live", "second", "second"]);
}

#[test]
fn failed_bootstrap_history_recovers_without_reconnecting_or_replaying_input() {
    let (client, server) = Server::with_history_failures(2);
    let (commands, rx) = channel();
    let (tx, updates) = update_channel();
    let worker = std::thread::spawn(move || {
        session_worker_with_connector("same-id".into(), rx, tx, Some(client), |_| {
            panic!("history errors must not reconnect a healthy transport")
        });
    });
    assert!(matches!(server.next(), ApiRequest::GetHistory { .. }));
    assert!(matches!(server.next(), ApiRequest::GetRuntimeInfo { .. }));
    assert!(matches!(server.next(), ApiRequest::GetHistory { .. }));
    assert!(matches!(server.next(), ApiRequest::GetHistory { .. }));
    wait_update(
        &updates,
        |update| matches!(update, Update::History { session_id, .. } if session_id == "same-id"),
    );
    commands.send(SessionCommand::Stop).unwrap();
    worker.join().unwrap();
    server.disconnect();
}

#[test]
fn history_failure_budget_reports_actionable_error_and_keeps_commands_working() {
    let (client, server) = Server::with_history_failures(100);
    let (commands, rx) = channel();
    let (tx, updates) = update_channel();
    let worker = std::thread::spawn(move || {
        session_worker_with_connector("same-id".into(), rx, tx, Some(client), |_| {
            panic!("history errors must not reconnect a healthy transport")
        });
    });
    assert!(matches!(server.next(), ApiRequest::GetHistory { .. }));
    assert!(matches!(server.next(), ApiRequest::GetRuntimeInfo { .. }));
    for _ in 0..4 {
        assert!(matches!(server.next(), ApiRequest::GetHistory { .. }));
    }
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        assert!(Instant::now() < deadline, "history failure notice missing");
        if let Ok(Update::CommandFailed { reason, .. }) = updates.try_recv() {
            assert!(reason.contains("history") && reason.contains("reopen"));
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    commands.send(SessionCommand::Cancel).unwrap();
    assert!(matches!(server.next(), ApiRequest::Cancel { .. }));
    commands.send(SessionCommand::Stop).unwrap();
    worker.join().unwrap();
    server.disconnect();
}

#[test]
fn remote_eof_reconnect_wait_is_interruptible_by_stop() {
    let ui_id = remote::namespace("desktop", "same-id");
    let (commands, rx) = channel();
    let (tx, updates) = update_channel();
    let (client, server) = Server::new();
    let (done_tx, done) = channel();
    let worker = std::thread::spawn(move || {
        session_worker_with_connector(ui_id, rx, tx, Some(client), |_| {
            panic!("Stop must interrupt the remote reconnect delay")
        });
        done_tx.send(()).unwrap();
    });
    assert!(matches!(server.next(), ApiRequest::GetHistory { .. }));
    assert!(matches!(server.next(), ApiRequest::GetRuntimeInfo { .. }));
    server.disconnect();
    wait_update(&updates, |update| {
        matches!(update, Update::SessionLost { .. })
    });
    commands.send(SessionCommand::Stop).unwrap();
    done.recv_timeout(Duration::from_millis(500))
        .expect("remote Stop must not wait for the two-second reconnect timer");
    worker.join().unwrap();
}
