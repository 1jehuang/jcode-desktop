use super::*;

fn pickup(text: &str, ids: &[&str]) -> ApiEvent {
    ApiEvent::SoftInterruptInjected {
        session_id: "live".into(),
        content: Some(text.into()),
        client_ids: ids.iter().map(|id| id.to_string()).collect(),
        point: "B".into(),
        tools_skipped: None,
        display_role: None,
    }
}

fn delta(text: &str) -> ApiEvent {
    ApiEvent::TextDelta {
        session_id: "live".into(),
        message_id: None,
        text: text.into(),
    }
}

fn next_id(commands: &std::sync::mpsc::Receiver<Command>) -> String {
    let Command::Send {
        client_id: Some(id),
        ..
    } = commands.try_recv().unwrap()
    else {
        panic!("expected tagged send")
    };
    id
}

#[gpui::test]
fn steer_ack_does_not_consume_earlier_send_or_strand_queued_followup(
    cx: &mut gpui::TestAppContext,
) {
    let (bridge, commands) = crate::harness::spawn_recording();
    let panel = cx.new(|cx| Panel::new("live".into(), None, None, bridge, cx));
    panel.update(cx, |p, cx| {
        p.test_load_empty_history(cx);
        p.submit_or_queue("first".into(), vec![], false, cx);
        let first = next_id(&commands);
        p.submit_or_queue("again".into(), vec![], false, cx);
        let second = next_id(&commands);
        assert_ne!(first, second);
        p.steer_submitted(&second, cx);
        assert_eq!(p.pending_users, [0]);
        assert!(p.accepted_users.contains_key(&1));
        p.apply(
            &ApiEvent::MessageAccepted {
                session_id: "live".into(),
            },
            cx,
        );
        assert!(p.pending_users.is_empty());
        p.submit_or_queue("follow up".into(), vec![], true, cx);
        assert!(commands.try_recv().is_err());
        p.apply(&delta("answer one"), cx);
        p.apply(&pickup("again", &[&second]), cx);
        p.apply(&delta("answer two"), cx);
        p.apply(
            &serde_json::from_value(serde_json::json!({"ev":"turn_done","session_id":"live"}))
                .unwrap(),
            cx,
        );
        assert!(matches!(p.items.last(), Some(Item::ResponseStats(_))));
        assert_eq!(
            &p.items[..p.items.len() - 1],
            &[
                Item::User("first".into()),
                Item::Assistant("answer one".into()),
                Item::User("again".into()),
                Item::Assistant("answer two".into())
            ]
        );
        assert!(p.local_echoes.is_empty());
    });
    cx.run_until_parked();
    assert!(
        matches!(commands.try_recv(), Ok(Command::Send { content, .. }) if content == "follow up")
    );
    assert!(commands.try_recv().is_err());
}

#[gpui::test]
fn equal_peer_input_never_settles_local_preview_or_exposes_system_text(
    cx: &mut gpui::TestAppContext,
) {
    let (bridge, commands) = crate::harness::spawn_recording();
    let panel = cx.new(|cx| Panel::new("live".into(), None, None, bridge, cx));
    panel.update(cx, |p, cx| {
        p.test_load_empty_history(cx);
        p.submit_or_queue("again".into(), vec![], false, cx);
        let id = next_id(&commands);
        p.apply(&delta("answer"), cx);
        let mut machine = pickup("hidden", &[&id]);
        if let ApiEvent::SoftInterruptInjected { display_role, .. } = &mut machine {
            *display_role = Some("system".into());
        }
        p.apply(&machine, cx);
        p.apply(&pickup("again", &["peer"]), cx);
        assert_eq!(p.pending_users, [0]);
        assert!(p.accepted_users.is_empty());
        assert_eq!(
            p.items,
            vec![
                Item::User("again".into()),
                Item::Assistant("answer".into()),
                Item::User("again".into())
            ]
        );
        p.steer_submitted(&id, cx);
        p.apply(&delta("answer two"), cx);
        p.apply(&pickup("again", &[&id]), cx);
        assert_eq!(
            p.items,
            vec![
                Item::Assistant("answer".into()),
                Item::User("again".into()),
                Item::Assistant("answer two".into()),
                Item::User("again".into())
            ]
        );
    });
    assert!(commands.try_recv().is_err());
}

#[gpui::test]
fn joined_pickup_after_reload_preserves_attachments_and_other_pending_rows(
    cx: &mut gpui::TestAppContext,
) {
    let (bridge, commands) = crate::harness::spawn_recording();
    let panel = cx.new(|cx| Panel::new("live".into(), None, None, bridge.clone(), cx));
    let (cache, ids) = panel.update(cx, |p, cx| {
        p.test_load_empty_history(cx);
        let mut ids = Vec::new();
        for text in ["one", "two"] {
            p.submit_or_queue(
                text.into(),
                vec![("image/png".into(), text.into())],
                false,
                cx,
            );
            let id = next_id(&commands);
            p.steer_submitted(&id, cx);
            ids.push(id);
        }
        (serde_json::to_vec(&p.transcript_snapshot()).unwrap(), ids)
    });
    let restored = cx.new(|cx| Panel::new("live".into(), None, None, bridge, cx));
    restored.update(cx, |p, cx| {
        p.restore_transcript(serde_json::from_slice(&cache).unwrap());
        p.test_load_empty_history(cx);
        p.submit_or_queue("pending".into(), vec![], false, cx);
        let pending = next_id(&commands);
        p.apply(&delta("prior"), cx);
        p.apply(&pickup("one peer two", &[&ids[0], "another", &ids[1]]), cx);
        assert_eq!(p.pending_users, [0]);
        assert_eq!(p.local_echoes[&pending], 0);
        assert!(matches!(&p.items[..], [Item::User(new), Item::Assistant(prior), Item::User(joined), Item::Image(a), Item::Image(b)]
            if new == "pending" && prior == "prior" && joined == "one peer two" && a.data == "one" && b.data == "two"));
        p.reject_submission(&pending);
        assert!(p.pending_users.is_empty());
    });
    assert!(commands.try_recv().is_err());
}
