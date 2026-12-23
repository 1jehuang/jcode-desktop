use super::*;
use jcode_sdk::todo::{ConfidenceState, TodoItem, TodoSnapshot, is_auto_poke_message};

fn item(content: &str, status: &str) -> TodoItem {
    TodoItem {
        content: content.into(),
        status: status.into(),
        priority: "high".into(),
        id: content.into(),
        ..Default::default()
    }
}

fn snapshot(todos: Vec<TodoItem>) -> Option<TodoSnapshot> {
    Some(TodoSnapshot {
        todos,
        ..Default::default()
    })
}

fn card(status: &str) -> TodoCardItem {
    serde_json::from_value(serde_json::json!({"content": "verify work", "status": status})).unwrap()
}

fn panel(cx: &mut gpui::TestAppContext) -> (Entity<Panel>, std::sync::mpsc::Receiver<Command>) {
    let (bridge, commands) = crate::harness::spawn_recording();
    let panel = cx.new(|cx| {
        let mut p = Panel::new("poke-test".into(), None, None, bridge, cx);
        p.history_loaded = true;
        // Tests must not depend on the developer's config file.
        p.prompt_queue.auto_poke.policy = Some(FollowUpPolicy::new(true));
        p
    });
    (panel, commands)
}

fn turn_done(p: &mut Panel, cx: &mut Context<Panel>) {
    p.pending_users.clear();
    p.apply(
        &jcode_desktop_harness::synthetic_turn_done(&p.session_id),
        cx,
    );
}

fn drain(commands: &std::sync::mpsc::Receiver<Command>) -> Vec<Command> {
    std::iter::from_fn(|| commands.try_recv().ok()).collect()
}

fn sent(commands: &[Command]) -> Vec<String> {
    commands
        .iter()
        .filter_map(|command| match command {
            Command::Send { content, .. } => Some(content.clone()),
            _ => None,
        })
        .collect()
}

fn asked_for_state(commands: &[Command]) -> bool {
    commands
        .iter()
        .any(|command| matches!(command, Command::TodoState { .. }))
}

fn waiting_snapshot() -> TodoSnapshot {
    TodoSnapshot {
        todos: vec![TodoItem {
            waiting_on: vec!["build-1".into()],
            ..item("Check build results", "in_progress")
        }],
        running_background_tasks: vec!["build-1".into()],
        ..Default::default()
    }
}

#[gpui::test]
fn running_task_waits_are_silent_and_completion_rechecks_the_same_todo(
    cx: &mut gpui::TestAppContext,
) {
    let (panel, commands) = panel(cx);
    panel.update(cx, |p, cx| {
        p.submit_or_queue("build".into(), vec![], false, cx)
    });
    drain(&commands);
    let mut state = waiting_snapshot();
    for _ in 0..2 {
        panel.update(cx, turn_done);
        cx.run_until_parked();
        assert!(asked_for_state(&drain(&commands)));
        panel.update(cx, |p, cx| {
            let before = p.items.to_vec();
            p.todo_state_received(Some(state.clone()), cx);
            assert_eq!(p.items.as_slice(), before, "a normal wait is not an alert");
            assert!(p.input.read(cx).transient_notice().is_none());
        });
        assert!(drain(&commands).is_empty(), "do not poke a running task");
    }

    // The daemon owns the wake. The todo can still name the finished task
    // when the next turn ends, but the live task list no longer includes it.
    state.running_background_tasks.clear();
    panel.update(cx, turn_done);
    cx.run_until_parked();
    assert!(asked_for_state(&drain(&commands)));
    panel.update(cx, |p, cx| p.todo_state_received(Some(state), cx));
    let prompts = sent(&drain(&commands));
    assert_eq!(prompts.len(), 1);
    assert!(is_auto_poke_message(&prompts[0]));
    assert!(prompts[0].contains("Check build results"));
}

#[gpui::test]
fn waiting_does_not_hide_independent_work_or_requests_for_sign_in(cx: &mut gpui::TestAppContext) {
    let (panel, commands) = panel(cx);
    panel.update(cx, |p, cx| {
        p.submit_or_queue("build".into(), vec![], false, cx);
        turn_done(p, cx);
    });
    cx.run_until_parked();
    drain(&commands);
    let mut state = waiting_snapshot();
    state.todos.push(item("Publish docs", "pending"));
    panel.update(cx, |p, cx| p.todo_state_received(Some(state.clone()), cx));
    let prompts = sent(&drain(&commands));
    assert_eq!(prompts.len(), 1);
    assert!(prompts[0].contains("Publish docs"));
    assert!(!prompts[0].contains("Check build results"));

    state.todos[1].requires_user_auth = Some(jcode_sdk::todo::TodoUserAuth {
        reason: "Sign in to publish".into(),
    });
    panel.update(cx, turn_done);
    cx.run_until_parked();
    assert!(asked_for_state(&drain(&commands)));
    panel.update(cx, |p, cx| {
        p.todo_state_received(Some(state), cx);
        assert!(
            matches!(p.items.last(), Some(Item::Error(text)) if text.contains("Sign in to publish"))
        );
    });
    assert!(sent(&drain(&commands)).is_empty());
}

#[gpui::test]
fn manual_poke_reports_a_live_wait_without_an_error_card(cx: &mut gpui::TestAppContext) {
    let (panel, commands) = panel(cx);
    panel.update(cx, |p, cx| {
        assert!(p.handle_slash_command("/poke", cx));
        assert!(asked_for_state(&drain(&commands)));
        p.todo_state_received(Some(waiting_snapshot()), cx);
        assert!(!p.items.iter().any(|item| matches!(item, Item::Error(_))));
        assert_eq!(
            p.input.read(cx).transient_notice(),
            Some("Waiting for background work to finish.")
        );
    });
    assert!(drain(&commands).is_empty());
    cx.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(3));
    panel.update(cx, turn_done);
    cx.run_until_parked();
    assert!(asked_for_state(&drain(&commands)));
    panel.update(cx, |p, cx| {
        p.todo_state_received(Some(waiting_snapshot()), cx);
        assert!(p.input.read(cx).transient_notice().is_none());
    });
}

#[gpui::test]
fn turn_end_fetches_sdk_todo_state_and_sends_the_policy_follow_up(cx: &mut gpui::TestAppContext) {
    let (panel, commands) = panel(cx);
    panel.update(cx, |p, cx| {
        p.submit_or_queue("do work".into(), vec![], false, cx);
        turn_done(p, cx);
    });
    cx.run_until_parked();
    let first = drain(&commands);
    assert_eq!(sent(&first), ["do work"]);
    assert!(
        asked_for_state(&first),
        "turn end must query the SDK todo state"
    );

    panel.update(cx, |p, cx| {
        p.todo_state_received(snapshot(vec![item("a", "pending")]), cx)
    });
    let poke = sent(&drain(&commands));
    assert_eq!(poke.len(), 1);
    assert!(is_auto_poke_message(&poke[0]));
    // A reply nobody asked for is ignored.
    panel.update(cx, |p, cx| {
        p.todo_state_received(snapshot(vec![item("a", "pending")]), cx)
    });
    assert!(drain(&commands).is_empty());
}

#[gpui::test]
fn completed_work_runs_quality_gates_then_final_response_once(cx: &mut gpui::TestAppContext) {
    let (panel, commands) = panel(cx);
    let weak = TodoItem {
        completion_confidence: Some(ConfidenceState::Speculative),
        ..item("ship", "completed")
    };
    let strong = TodoItem {
        completion_confidence: Some(ConfidenceState::Verified),
        ..item("ship", "completed")
    };
    panel.update(cx, |p, cx| {
        // Quality reviews are opt-in in the shared policy. This test exercises
        // that mode, not the default incomplete-work-only poke behavior.
        p.prompt_queue
            .auto_poke
            .policy
            .as_mut()
            .unwrap()
            .set_gate_digest_enabled(true);
        p.submit_or_queue("ship it".into(), vec![], false, cx)
    });
    let mut followups = Vec::new();
    for state in [weak, strong.clone(), strong] {
        panel.update(cx, |p, cx| turn_done(p, cx));
        cx.run_until_parked();
        drain(&commands);
        panel.update(cx, |p, cx| p.todo_state_received(snapshot(vec![state]), cx));
        followups.extend(sent(&drain(&commands)));
    }
    assert_eq!(followups.len(), 2, "{followups:?}");
    assert!(followups[0].starts_with(jcode_sdk::todo::TODO_COMPLETION_CONTINUATION_MESSAGE));
    assert_eq!(
        followups[1],
        jcode_sdk::todo::TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE
    );
}

#[gpui::test]
fn gate_digest_effects_are_acknowledged_to_the_runtime(cx: &mut gpui::TestAppContext) {
    let (panel, commands) = panel(cx);
    panel.update(cx, |p, cx| {
        // The SDK treats observations as diagnostic unless explicitly enabled.
        p.prompt_queue
            .auto_poke
            .policy
            .as_mut()
            .unwrap()
            .set_gate_digest_enabled(true);
        p.submit_or_queue("work".into(), vec![], false, cx);
        turn_done(p, cx);
    });
    cx.run_until_parked();
    drain(&commands);
    let state = TodoSnapshot {
        todos: vec![TodoItem {
            completion_confidence: Some(ConfidenceState::Verified),
            ..item("ship", "completed")
        }],
        gate_observations: vec![jcode_sdk::todo::GateObservation {
            kind: jcode_sdk::todo::GateObservationKind::ClosedFeedbackLoop,
            group: None,
            state: None,
        }],
        ..Default::default()
    };
    panel.update(cx, |p, cx| p.todo_state_received(Some(state), cx));
    let commands = drain(&commands);
    assert!(commands.iter().any(|command| matches!(
        command,
        Command::AckTodoFollowUp { effects, .. } if effects.clear_gate_observations
    )));
    let sent = sent(&commands);
    assert!(sent[0].starts_with(jcode_sdk::todo::TODO_GATE_DIGEST_PREFIX));
}

#[gpui::test]
fn user_input_wins_over_an_in_flight_decision(cx: &mut gpui::TestAppContext) {
    let (panel, commands) = panel(cx);
    panel.update(cx, |p, cx| {
        p.submit_or_queue("work".into(), vec![], false, cx);
        turn_done(p, cx);
    });
    cx.run_until_parked();
    drain(&commands);
    panel.update(cx, |p, cx| {
        p.status = "running".into();
        p.submit_or_queue("user priority".into(), vec![], true, cx);
        p.todo_state_received(snapshot(vec![item("a", "pending")]), cx);
    });
    assert!(
        sent(&drain(&commands))
            .iter()
            .all(|text| !is_auto_poke_message(text))
    );
}

#[gpui::test]
fn stop_and_poke_off_suppress_follow_ups(cx: &mut gpui::TestAppContext) {
    let (panel, commands) = panel(cx);
    panel.update(cx, |p, cx| {
        p.submit_or_queue("work".into(), vec![], false, cx);
        turn_done(p, cx);
        // A local stop lands after the turn ended but before the reply.
        p.pause_queue_for_stop();
        p.todo_state_received(snapshot(vec![item("a", "pending")]), cx);
    });
    cx.run_until_parked();
    assert!(
        sent(&drain(&commands))
            .iter()
            .all(|text| !is_auto_poke_message(text))
    );

    panel.update(cx, |p, cx| {
        assert!(p.handle_slash_command("/poke off", cx));
        p.submit_or_queue("more".into(), vec![], false, cx);
        turn_done(p, cx);
    });
    cx.run_until_parked();
    let after_off = drain(&commands);
    assert!(
        !asked_for_state(&after_off),
        "disabled poke must not query state"
    );

    panel.update(cx, |p, cx| {
        assert!(p.handle_slash_command("/poke status", cx));
        assert!(matches!(p.items.last(), Some(Item::Assistant(text)) if text.contains("off")));
        assert!(p.handle_slash_command("/poke on", cx));
        assert!(p.handle_slash_command("/poke maybe", cx));
        assert!(matches!(p.items.last(), Some(Item::Error(text)) if text.contains("Usage")));
    });
}

#[gpui::test]
fn older_runtimes_fall_back_to_the_latest_todo_card(cx: &mut gpui::TestAppContext) {
    let (panel, commands) = panel(cx);
    panel.update(cx, |p, cx| {
        // A card from an earlier request must not drive this one.
        p.items.push(Item::Todos(TodoCardPayload {
            todos: vec![card("pending")],
            ..Default::default()
        }));
        p.submit_or_queue("new request".into(), vec![], false, cx);
        turn_done(p, cx);
    });
    cx.run_until_parked();
    drain(&commands);
    panel.update(cx, |p, cx| p.todo_state_received(None, cx));
    assert!(sent(&drain(&commands)).is_empty());

    panel.update(cx, |p, cx| {
        p.items.push(Item::Todos(TodoCardPayload {
            todos: vec![card("in_progress")],
            ..Default::default()
        }));
        turn_done(p, cx);
    });
    cx.run_until_parked();
    drain(&commands);
    panel.update(cx, |p, cx| p.todo_state_received(None, cx));
    let poke = sent(&drain(&commands));
    assert_eq!(poke.len(), 1);
    assert!(is_auto_poke_message(&poke[0]));
}

#[test]
fn poke_messages_render_as_short_notices_not_prompts() {
    let poke = jcode_sdk::todo::build_auto_poke_message(2);
    assert_eq!(auto_poke_notice_text(&poke), format!("👉 {poke}"));
    assert_eq!(
        auto_poke_notice_text(jcode_sdk::todo::TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE),
        "✅ Preparing the final response..."
    );
    assert!(!super::super::prompt::is_pinnable_prompt(&Item::User(poke)));
    assert!(super::super::prompt::is_pinnable_prompt(&Item::User(
        "real prompt".into()
    )));
}

#[test]
fn auto_poke_is_not_restored_from_window_snapshot() {
    let mut queue = PromptQueue::default();
    queue.auto_poke.start(0);
    let restored: PromptQueue =
        serde_json::from_value(serde_json::to_value(queue).unwrap()).unwrap();
    assert_eq!(restored.auto_poke, AutoPoke::default());
}
