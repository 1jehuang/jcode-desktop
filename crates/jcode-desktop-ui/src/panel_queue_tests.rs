use super::*;
use serde_json::json;

fn event(mut value: serde_json::Value) -> ApiEvent {
    if value.get("session_id").is_none() {
        value["session_id"] = json!("queue-test");
    }
    serde_json::from_value(value).unwrap()
}

#[gpui::test]
fn hidden_retry_output_resumes_queue_without_acceptance_but_cancelled_retry_does_not(
    cx: &mut gpui::TestAppContext,
) {
    for cancelled in [false, true] {
        for output in [
            json!({"ev":"text_delta", "text":"Recovered"}),
            json!({"ev":"reasoning_delta", "text":"Checking again"}),
            json!({"ev":"tool_start", "call_id":"retry-tool", "name":"read"}),
        ] {
            let (bridge, commands) = crate::harness::spawn_recording();
            let panel = cx.new(|cx| {
                let mut panel = Panel::new("queue-test".into(), None, None, bridge, cx);
                panel.history_loaded = true;
                panel.status = "running".into();
                panel
            });
            panel.update(cx, |panel, cx| {
                panel.submit_or_queue("follow up".into(), vec![], true, cx);
                panel.apply(
                    &event(json!({"ev":"error", "code":"internal", "message":"connection reset"})),
                    cx,
                );
                panel.apply(
                    &event(json!({"ev":"connection_phase", "phase":"retrying in 1s (1/3)"})),
                    cx,
                );
                if cancelled {
                    panel.apply(&event(json!({"ev":"connection_phase", "phase":""})), cx);
                }
                panel.apply(&event(output), cx);
            });
            cx.run_until_parked();
            assert!(
                commands.try_recv().is_err(),
                "retry output is not turn completion"
            );
            panel.update(cx, |panel, cx| {
                panel.apply(
                    &event(json!({"ev":"turn_done", "session_id":"queue-test"})),
                    cx,
                );
                panel.apply(&event(json!({"ev":"session_status", "status":"idle"})), cx);
            });
            cx.run_until_parked();
            if cancelled {
                assert!(commands.try_recv().is_err());
                panel.read_with(cx, |panel, _| assert!(panel.prompt_queue.paused));
            } else {
                assert!(
                    matches!(commands.try_recv(), Ok(Command::Send { content, .. }) if content == "follow up")
                );
                assert!(commands.try_recv().is_err(), "queue sends only once");
            }
        }
    }
}

#[gpui::test]
fn queued_follow_up_resumes_after_retry_but_not_after_user_stop(cx: &mut gpui::TestAppContext) {
    for cancel in [false, true] {
        let (bridge, commands) = crate::harness::spawn_recording();
        let panel = cx.new(|cx| {
            let mut p = Panel::new("queue-test".into(), None, None, bridge, cx);
            p.history_loaded = true;
            p.status = "running".into();
            p
        });
        panel.update(cx, |p, cx| {
            p.submit_or_queue("follow up".into(), vec![], true, cx);
            p.apply(&event(json!({"ev":"error", "code":"internal", "message":"connection reset"})), cx);
            p.apply(&event(json!({"ev":"turn_done", "session_id":"queue-test"})), cx);
            p.apply(&event(json!({"ev":"connection_phase", "session_id":"queue-test", "phase":"retrying in 1s (1/3)"})), cx);
        });
        cx.run_until_parked();
        assert!(
            commands.try_recv().is_err(),
            "failed attempt must not drain queue"
        );
        panel.update(cx, |p, cx| {
            if cancel {
                p.pause_queue_for_stop();
            }
            p.apply(&event(json!({"ev":"message_accepted", "session_id":"queue-test"})), cx);
            p.apply(&event(json!({"ev":"text_delta", "session_id":"queue-test", "text":"Recovered answer"})), cx);
        });
        cx.run_until_parked();
        assert!(commands.try_recv().is_err(), "retry is still responding");
        panel.update(cx, |p, cx| {
            p.apply(
                &event(json!({"ev":"turn_done", "session_id":"queue-test"})),
                cx,
            );
            p.apply(
                &event(json!({"ev":"session_status", "session_id":"queue-test", "status":"idle"})),
                cx,
            );
        });
        cx.run_until_parked();
        if cancel {
            assert!(
                commands.try_recv().is_err(),
                "user stop must keep queue paused"
            );
            panel.read_with(cx, |p, _| assert_eq!(p.prompt_queue.prompts.len(), 1));
        } else {
            assert!(
                matches!(commands.try_recv(), Ok(Command::Send { content, .. }) if content == "follow up")
            );
            assert!(
                commands.try_recv().is_err(),
                "completion must send only once"
            );
        }
    }
}

#[gpui::test]
fn ctrl_enter_queues_until_completion_and_enter_still_sends(cx: &mut gpui::TestAppContext) {
    cx.update(crate::input::bind_keys);
    let (bridge, commands) = crate::harness::spawn_recording();
    let (panel, vcx) = cx.add_window_view(|_, cx| {
        let mut panel = Panel::new("queue-test".into(), None, None, bridge, cx);
        panel.history_loaded = true;
        panel.status = "running".into();
        panel
    });
    vcx.update(|window, cx| {
        Panel::connect_input(&panel, cx);
        let handle = panel.read(cx).input.read(cx).focus_handle.clone();
        window.focus(&handle, cx);
    });
    vcx.simulate_input("first queued prompt");
    vcx.simulate_keystrokes("ctrl-enter");
    vcx.simulate_input("second queued prompt");
    vcx.simulate_keystrokes("ctrl-enter");
    vcx.run_until_parked();
    assert!(
        commands.try_recv().is_err(),
        "queue must not steer the active turn"
    );
    let queue = vcx.debug_bounds("prompt-queue").unwrap();
    let input = vcx.debug_bounds("prompt-input").unwrap();
    assert!(
        queue.bottom() <= input.top(),
        "queue must be above the input"
    );
    panel.read_with(vcx, |p, cx| {
        assert_eq!(p.prompt_queue.prompts.len(), 2);
        assert!(p.input.read(cx).content.is_empty());
        assert!(
            p.items.is_empty(),
            "waiting prompts are not transcript messages yet"
        );
    });
    panel.update(vcx, |p, cx| {
        p.apply(
            &event(json!({"ev":"turn_done", "session_id":"queue-test"})),
            cx,
        );
        p.apply(
            &event(json!({"ev":"session_status", "session_id":"queue-test", "status":"idle"})),
            cx,
        );
    });
    vcx.run_until_parked();
    assert!(
        matches!(commands.try_recv(), Ok(Command::Send { content, images, .. })
        if content == "first queued prompt\n\nsecond queued prompt" && images.is_empty())
    );
    assert!(
        commands.try_recv().is_err(),
        "duplicate completion must not replay the queue"
    );
    assert!(vcx.debug_bounds("prompt-queue").is_none());

    vcx.simulate_input("send immediately");
    vcx.simulate_keystrokes("enter");
    assert!(
        matches!(commands.try_recv(), Ok(Command::Send { content, .. }) if content == "send immediately")
    );
}

#[gpui::test]
fn queue_survives_reload_with_images_and_pauses_on_cancel(cx: &mut gpui::TestAppContext) {
    let (bridge, commands) = crate::harness::spawn_recording();
    let panel = cx.new(|cx| {
        let mut p = Panel::new("queue-test".into(), None, None, bridge, cx);
        p.history_loaded = true;
        p.status = "running".into();
        p
    });
    let images = vec![("image/png".into(), "image bytes".into())];
    panel.update(cx, |p, cx| {
        p.submit_or_queue("look at this".into(), images.clone(), true, cx);
        let snapshot = serde_json::to_vec(&p.snapshot(cx)).unwrap();
        p.prompt_queue = Default::default();
        p.restore_snapshot(serde_json::from_slice(&snapshot).unwrap(), cx);
        assert_eq!(p.prompt_queue.prompts[0].images, images);
        p.apply(
            &event(json!({"ev":"session_status", "session_id":"queue-test", "status":"cancelled"})),
            cx,
        );
        p.apply(
            &event(json!({"ev":"turn_done", "session_id":"queue-test"})),
            cx,
        );
    });
    cx.run_until_parked();
    assert!(commands.try_recv().is_err());
    panel.update(cx, |p, cx| {
        assert!(p.prompt_queue.paused);
        p.prompt_queue.paused = false;
        p.send_queued_prompts(cx);
    });
    assert!(
        matches!(commands.try_recv(), Ok(Command::Send { content, images: actual, .. })
        if content == "look at this" && actual == images)
    );
}

#[gpui::test]
fn idle_queue_shortcut_sends_and_unaccepted_prompt_gates_next_queue(cx: &mut gpui::TestAppContext) {
    let (bridge, commands) = crate::harness::spawn_recording();
    let panel = cx.new(|cx| {
        let mut p = Panel::new("queue-test".into(), None, None, bridge, cx);
        p.history_loaded = true;
        p.status = "idle".into();
        p
    });
    panel.update(cx, |p, cx| {
        p.submit_or_queue("idle prompt".into(), vec![], true, cx);
        p.submit_or_queue("waiting for acceptance".into(), vec![], true, cx);
        p.apply(
            &event(json!({"ev":"session_status", "session_id":"queue-test", "status":"idle"})),
            cx,
        );
    });
    cx.run_until_parked();
    assert!(
        matches!(commands.try_recv(), Ok(Command::Send { content, .. }) if content == "idle prompt")
    );
    assert!(commands.try_recv().is_err());
    panel.update(cx, |p, cx| {
        p.apply(
            &event(json!({"ev":"message_accepted", "session_id":"queue-test"})),
            cx,
        );
        p.apply(
            &event(json!({"ev":"turn_done", "session_id":"queue-test"})),
            cx,
        );
    });
    cx.run_until_parked();
    assert!(
        matches!(commands.try_recv(), Ok(Command::Send { content, .. }) if content == "waiting for acceptance")
    );
}

fn attached_session(id: &str) -> jcode_sdk::SessionInfo {
    serde_json::from_value(json!({
        "session_id": id, "title": "Connected session", "status": "idle"
    }))
    .unwrap()
}

#[gpui::test]
fn assigned_session_queues_until_history_even_after_restore(cx: &mut gpui::TestAppContext) {
    for hot_reload in [false, true] {
        let (bridge, commands) = crate::harness::spawn_recording();
        let images = vec![("image/png".to_owned(), "encoded image".to_owned())];
        let panel = cx.new(|cx| Panel::new("queue-test".into(), None, None, bridge.clone(), cx));
        let saved = panel.update(cx, |p, cx| {
            p.status = "connected".into();
            p.submit_or_queue("first".into(), images.clone(), false, cx);
            p.submit_or_queue("second".into(), vec![], true, cx);
            p.send_queued_prompt_now(0, cx);
            assert!(commands.try_recv().is_err(), "identity alone is not ready");
            assert!(p.items.is_empty() && p.pending_users.is_empty());
            assert_eq!(p.prompt_queue.prompts.len(), 2);
            let snapshot = if hot_reload {
                p.snapshot_for_reload(cx)
            } else {
                p.snapshot(cx)
            };
            serde_json::to_vec(&snapshot).unwrap()
        });
        drop(panel);
        let restored = cx.new(|cx| Panel::new("queue-test".into(), None, None, bridge, cx));
        restored.update(cx, |p, cx| {
            p.restore_snapshot(serde_json::from_slice(&saved).unwrap(), cx);
            p.status = "connected".into();
            p.send_queued_prompts(cx);
            p.send_queued_prompt_now(1, cx);
            assert!(
                commands.try_recv().is_err(),
                "the queue stays in the snapshot"
            );
            assert_eq!(p.prompt_queue.prompts[0].images, images);
            p.load_history(vec![], vec![], cx);
            p.load_history(vec![], vec![], cx);
            assert_eq!(p.pending_users, [0]);
            assert!(!p.has_queued_prompts());
        });
        assert!(
            matches!(commands.try_recv(), Ok(Command::Send { session_id, content, images: actual, .. })
            if session_id == "queue-test" && content == "first\n\nsecond" && actual == images)
        );
        assert!(
            commands.try_recv().is_err(),
            "only the first history drains"
        );
    }
}

#[gpui::test]
fn known_disconnect_queues_new_input_in_the_reload_snapshot(cx: &mut gpui::TestAppContext) {
    let (bridge, commands) = crate::harness::spawn_recording();
    let panel = cx.new(|cx| Panel::new("queue-test".into(), None, None, bridge.clone(), cx));
    let saved = panel.update(cx, |p, cx| {
        p.test_load_empty_history(cx);
        p.connection_lost("socket closed", cx);
        p.submit_or_queue("new input".into(), vec![], false, cx);
        assert!(p.has_queued_prompts());
        assert!(commands.try_recv().is_err());
        p.snapshot_for_reload(cx)
    });
    let restored = cx.new(|cx| Panel::new("queue-test".into(), None, None, bridge, cx));
    restored.update(cx, |p, cx| {
        p.restore_snapshot(saved, cx);
        p.status = "connected".into();
        p.test_load_empty_history(cx);
        p.test_load_empty_history(cx);
    });
    assert!(
        matches!(commands.try_recv(), Ok(Command::Send { content, .. }) if content == "new input")
    );
    assert!(commands.try_recv().is_err());
}

#[gpui::test]
fn cached_history_is_not_send_readiness_or_a_reason_to_replay(cx: &mut gpui::TestAppContext) {
    let (bridge, commands) = crate::harness::spawn_recording();
    let panel = cx.new(|cx| Panel::new("queue-test".into(), None, None, bridge.clone(), cx));
    let saved = panel.update(cx, |p, cx| {
        p.load_history(vec![], vec![], cx);
        p.submit_or_queue("possibly delivered".into(), vec![], false, cx);
        assert!(matches!(commands.try_recv(), Ok(Command::Send { content, .. }) if content == "possibly delivered"));
        assert_eq!(p.pending_users, [0]);
        serde_json::to_vec(&p.snapshot_for_reload(cx)).unwrap()
    });
    drop(panel);
    let restored = cx.new(|cx| Panel::new("queue-test".into(), None, None, bridge, cx));
    restored.update(cx, |p, cx| {
        p.restore_snapshot(serde_json::from_slice(&saved).unwrap(), cx);
        p.submit_or_queue("new prompt".into(), vec![], false, cx);
        p.apply(&event(json!({"ev":"session_status", "status":"idle"})), cx);
    });
    cx.run_until_parked();
    assert!(
        commands.try_recv().is_err(),
        "cached history is not a handshake"
    );
    restored.update(cx, |p, cx| {
        assert_eq!(p.items, vec![Item::User("possibly delivered".into())]);
        assert_eq!(p.prompt_queue.prompts.len(), 1);
        p.load_history(vec![], vec![], cx);
        p.load_history(vec![], vec![], cx);
    });
    assert!(
        matches!(commands.try_recv(), Ok(Command::Send { content, .. }) if content == "new prompt")
    );
    assert!(
        commands.try_recv().is_err(),
        "ambiguous local echo was not replayed"
    );
}

#[gpui::test]
fn startup_enter_and_ctrl_enter_queue_until_attached_history_ready(cx: &mut gpui::TestAppContext) {
    cx.update(crate::input::bind_keys);
    let (bridge, commands) = crate::harness::spawn_recording();
    let (panel, vcx) = cx.add_window_view(|_, cx| {
        Panel::new(Panel::STARTUP_SESSION_ID.into(), None, None, bridge, cx)
    });
    vcx.update(|window, cx| {
        Panel::connect_input(&panel, cx);
        let handle = panel.read(cx).input.read(cx).focus_handle.clone();
        window.focus(&handle, cx);
    });
    vcx.simulate_input("first startup prompt");
    vcx.simulate_keystrokes("enter");
    vcx.simulate_input("second startup prompt");
    vcx.simulate_keystrokes("ctrl-enter");
    vcx.run_until_parked();
    assert!(commands.try_recv().is_err());
    assert!(vcx.debug_bounds("prompt-queue").is_some());
    panel.read_with(vcx, |p, cx| {
        assert!(p.input.read(cx).content.is_empty());
        assert_eq!(p.prompt_queue.prompts.len(), 2);
        assert!(p.prompt_queue.waiting_for_connection);
        assert!(p.items.is_empty());
    });
    panel.update(vcx, |p, cx| {
        p.attach_startup_session(attached_session("session-ready"), cx);
        assert!(!p.history_loaded);
    });
    assert!(
        commands.try_recv().is_err(),
        "attachment alone must not drain"
    );
    panel.update(vcx, |p, cx| {
        // The real bridge sends SessionConnected before History, without
        // necessarily producing an idle event for a newly created session.
        p.status = "connected".into();
        p.load_history(vec![], vec![], cx);
        p.load_history(vec![], vec![], cx);
        p.send_queued_prompts(cx);
    });
    assert!(
        matches!(commands.try_recv(), Ok(Command::Send { session_id, content, images, .. })
        if session_id == "session-ready" && content == "first startup prompt\n\nsecond startup prompt" && images.is_empty())
    );
    assert!(commands.try_recv().is_err(), "readiness cannot send twice");
}

#[gpui::test]
fn startup_queue_preserves_images_through_snapshot_and_waits_for_identity(
    cx: &mut gpui::TestAppContext,
) {
    let (bridge, commands) = crate::harness::spawn_recording();
    let panel = cx.new(|cx| Panel::new(Panel::STARTUP_SESSION_ID.into(), None, None, bridge, cx));
    let images = vec![("image/png".into(), "encoded image".into())];
    panel.update(cx, |p, cx| {
        p.submit_or_queue("with attachment".into(), images.clone(), false, cx);
        let saved = serde_json::to_vec(&p.snapshot(cx)).unwrap();
        p.prompt_queue = Default::default();
        p.restore_snapshot(serde_json::from_slice(&saved).unwrap(), cx);
        assert!(p.prompt_queue.waiting_for_connection);
        assert_eq!(p.prompt_queue.prompts[0].images, images);
        p.status = "idle".into();
        p.load_history(vec![], vec![], cx);
    });
    assert!(
        commands.try_recv().is_err(),
        "history cannot send to a draft ID"
    );
    panel.update(cx, |p, cx| {
        p.attach_startup_session(attached_session("local-recovery"), cx);
        p.send_queued_prompts(cx);
    });
    assert!(
        matches!(commands.try_recv(), Ok(Command::Send { session_id, content, images: actual, .. })
        if session_id == "local-recovery" && content == "with attachment" && actual == images)
    );
    assert!(commands.try_recv().is_err());
}

#[gpui::test]
fn startup_slash_command_stays_in_editor_until_explicit_ready_submission(
    cx: &mut gpui::TestAppContext,
) {
    cx.update(crate::input::bind_keys);
    let (bridge, commands) = crate::harness::spawn_recording();
    let (panel, vcx) = cx.add_window_view(|_, cx| {
        Panel::new(Panel::STARTUP_SESSION_ID.into(), None, None, bridge, cx)
    });
    vcx.update(|window, cx| {
        Panel::connect_input(&panel, cx);
        let handle = panel.read(cx).input.read(cx).focus_handle.clone();
        window.focus(&handle, cx);
    });
    vcx.simulate_input("/clear");
    vcx.simulate_keystrokes("enter");
    assert!(commands.try_recv().is_err());
    panel.read_with(vcx, |p, cx| {
        assert!(p.prompt_queue.prompts.is_empty());
        assert_eq!(p.input.read(cx).content.as_ref(), "/clear");
    });
    vcx.simulate_keystrokes("ctrl-enter");
    assert!(commands.try_recv().is_err());
    panel.update(vcx, |p, cx| {
        p.attach_startup_session(attached_session("session-ready"), cx);
    });
    vcx.simulate_keystrokes("enter");
    assert!(
        commands.try_recv().is_err(),
        "commands also wait for history"
    );
    panel.read_with(vcx, |p, cx| {
        assert_eq!(p.input.read(cx).content.as_ref(), "/clear");
        assert!(p.prompt_queue.prompts.is_empty());
    });
    panel.update(vcx, |p, cx| {
        p.load_history(vec![], vec![], cx);
        p.send_queued_prompts(cx);
    });
    assert!(
        commands.try_recv().is_err(),
        "connecting does not execute editor commands"
    );
    vcx.simulate_keystrokes("enter");
    assert!(matches!(commands.try_recv(), Ok(Command::SessionOperation {
        session_id, operation: SessionOperation::Clear,
    }) if session_id == "session-ready"));
    assert!(
        commands.try_recv().is_err(),
        "slash command is not a chat prompt"
    );
}

#[gpui::test]
fn removing_all_startup_prompts_clears_waiting_state_when_ready(cx: &mut gpui::TestAppContext) {
    let (bridge, commands) = crate::harness::spawn_recording();
    let panel = cx.new(|cx| Panel::new(Panel::STARTUP_SESSION_ID.into(), None, None, bridge, cx));
    panel.update(cx, |p, cx| {
        p.submit_or_queue("remove this".into(), vec![], false, cx);
        p.prompt_queue.prompts.clear();
        p.prompt_queue.paused = true;
        p.attach_startup_session(attached_session("session-ready"), cx);
        assert!(p.prompt_queue.waiting_for_connection);
        p.load_history(vec![], vec![], cx);
        assert!(!p.prompt_queue.waiting_for_connection);
        p.status = "connected".into();
        p.submit_or_queue("send normally".into(), vec![], false, cx);
    });
    assert!(
        matches!(commands.try_recv(), Ok(Command::Send { session_id, content, .. })
        if session_id == "session-ready" && content == "send normally")
    );
    assert!(commands.try_recv().is_err());
}

#[gpui::test]
fn queue_stays_above_input_in_startup_and_resumed_layouts(cx: &mut gpui::TestAppContext) {
    let (panel, vcx) = cx.add_window_view(|_, cx| {
        Panel::new(
            "queue-layout".into(),
            None,
            None,
            crate::harness::spawn_inert(),
            cx,
        )
    });
    vcx.run_until_parked();
    panel.update(vcx, |p, cx| {
        assert!(p.startup_layout.is_some());
        p.history_loaded = true;
        p.status = "running".into();
        p.items.push(Item::User("First request".into()));
        p.submit_or_queue("Queued follow-up".into(), vec![], true, cx);
    });
    for startup in [true, false] {
        if !startup {
            panel.update(vcx, |p, cx| {
                p.startup_layout = None;
                cx.notify();
            });
        }
        vcx.run_until_parked();
        let queue = vcx.debug_bounds("prompt-queue").unwrap();
        let input = vcx.debug_bounds("prompt-input").unwrap();
        assert!(
            queue.bottom() <= input.top(),
            "queue below input in startup={startup}: {queue:?}, {input:?}"
        );
        assert!(queue.left() >= input.left() && queue.right() <= input.right());
        let footer = vcx.debug_bounds("panel-status").unwrap();
        if startup {
            assert!(
                input.bottom() <= footer.top(),
                "composer must fit above footer"
            );
        }
    }
}

#[gpui::test]
fn multiple_queued_prompts_stack_without_squeezing_input(cx: &mut gpui::TestAppContext) {
    let (panel, vcx) = cx.add_window_view(|_, cx| {
        let mut p = Panel::new(
            "queue-stack".into(),
            None,
            None,
            crate::harness::spawn_inert(),
            cx,
        );
        p.history_loaded = true;
        p.status = "running".into();
        p.items.push(Item::User("First request".into()));
        for index in 0..12 {
            p.submit_or_queue(
                format!("Follow-up {index}: {}", "long prompt ".repeat(20)),
                vec![],
                true,
                cx,
            );
        }
        p
    });
    vcx.run_until_parked();
    let queue = vcx.debug_bounds("prompt-queue").unwrap();
    let items = vcx.debug_bounds("prompt-queue-items").unwrap();
    let input = vcx.debug_bounds("prompt-input").unwrap();
    assert!(items.size.height <= px(144.));
    assert!(queue.bottom() <= input.top());
    let first = vcx.debug_bounds("queued-prompt-0").unwrap();
    let second = vcx.debug_bounds("queued-prompt-1").unwrap();
    assert!(vcx.debug_bounds("queued-prompt-number-0-2").is_some());
    assert!(vcx.debug_bounds("queued-prompt-number-1-3").is_some());
    assert!(first.bottom() < second.top(), "rows need breathing room");
    assert!(
        first.size.height >= px(24.),
        "rows must not shrink to fit the stack"
    );
    let send = vcx.debug_bounds("send-queued-prompt-0").unwrap();
    let recall = vcx.debug_bounds("recall-queued-prompt-0").unwrap();
    assert!(
        recall.right() <= items.right() && send.right() <= recall.left(),
        "long text must not push the arrows out"
    );
    assert!(vcx.debug_bounds("remove-queued-prompt-0").is_none());
    vcx.simulate_click(recall.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    panel.read_with(vcx, |p, cx| {
        assert_eq!(p.prompt_queue.prompts.len(), 11);
        assert!(
            p.prompt_queue.prompts[0]
                .content
                .starts_with("Follow-up 1:")
        );
        assert!(
            p.input.read(cx).content.starts_with("Follow-up 0:"),
            "recall puts the prompt back in the composer"
        );
    });
    // The recalled prompt may grow the composer. Scrolling must not move it.
    let input = vcx.debug_bounds("prompt-input").unwrap();
    vcx.simulate_event(gpui::ScrollWheelEvent {
        position: items.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-1000.))),
        modifiers: gpui::Modifiers::default(),
        touch_phase: gpui::TouchPhase::Started,
    });
    vcx.run_until_parked();
    let last = vcx.debug_bounds("queued-prompt-10").unwrap();
    assert!(
        last.top() >= items.top() && last.bottom() <= items.bottom() + px(1.),
        "last row must be reachable: {last:?}, {items:?}"
    );
    assert_eq!(
        vcx.debug_bounds("prompt-input"),
        Some(input),
        "queue scrolling must not move the input"
    );
}

#[gpui::test]
fn send_now_arrow_sends_one_queued_prompt_immediately(cx: &mut gpui::TestAppContext) {
    let (bridge, commands) = crate::harness::spawn_recording();
    let panel = cx.new(|cx| {
        let mut p = Panel::new("send-now".into(), None, None, bridge, cx);
        p.history_loaded = true;
        p.status = "running".into();
        p.items.push(Item::User("First".into()));
        p.pending_users.push_back(0);
        p.submit_or_queue("first queued".into(), vec![], true, cx);
        p.submit_or_queue("second queued".into(), vec![], true, cx);
        p
    });
    assert!(commands.try_recv().is_err(), "queued while busy");
    panel.update(cx, |p, cx| p.send_queued_prompt_now(1, cx));
    assert!(
        matches!(commands.try_recv(), Ok(Command::Send { content, .. }) if content == "second queued")
    );
    panel.read_with(cx, |p, _| {
        assert_eq!(p.prompt_queue.prompts.len(), 1);
        assert_eq!(p.prompt_queue.prompts[0].content, "first queued");
    });
}
