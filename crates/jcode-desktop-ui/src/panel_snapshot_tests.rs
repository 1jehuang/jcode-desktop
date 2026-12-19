use super::*;

fn setup(cx: &mut gpui::TestAppContext) -> (Entity<Panel>, &mut gpui::VisualTestContext) {
    let (workspace, vcx) = cx.add_window_view(|_, cx| {
        let mut workspace =
            crate::workspace::Workspace::for_test(crate::learning::Coach::new(), cx);
        workspace.push_test_panel("reload-test", cx);
        workspace
    });
    let panel = workspace.update(vcx, |workspace, _| workspace.test_panel(0).unwrap());
    (panel, vcx)
}

fn history(rows: &[(&str, &str)]) -> Vec<jcode_sdk::HistoryMessage> {
    rows.iter()
        .map(|(role, content)| jcode_sdk::HistoryMessage {
            role: (*role).into(),
            content: (*content).into(),
            response_stats: None,
            tool: None,
        })
        .collect()
}

fn idle(panel: &mut Panel, cx: &mut Context<Panel>) {
    panel.apply(
        &ApiEvent::SessionStatus {
            session_id: "reload-test".into(),
            status: "idle".into(),
            pending_soft_interrupts: None,
        },
        cx,
    );
}

#[gpui::test]
fn reload_snapshot_roundtrips_rich_transcript_without_checkpoint_payload(
    cx: &mut gpui::TestAppContext,
) {
    let (panel, vcx) = setup(cx);
    panel.update(vcx, |panel, cx| {
        panel.history_loaded = true;
        *panel.items = vec![
            Item::User("question".into()),
            Item::Image(image_preview::fixture_image()),
            Item::Reasoning("earlier reasoning".into()),
            Item::Tool {
                call_id: "call".into(),
                name: "bash".into(),
                input: "pwd".into(),
                output: "".into(),
                done: false,
                error: None,
            },
            Item::Stopped(stop_reason::StopNotice::cancel_requested()),
        ];
        panel.streaming_text = "partial answer".into();
        panel.streaming_reasoning = "partial reasoning".into();
        panel.status = "streaming".into();
        panel.connection_phase = "streaming".into();
        assert!(
            panel.snapshot(cx).transcript.is_none(),
            "periodic checkpoints stay lightweight"
        );
        let expected = panel.items.to_vec();
        let encoded = serde_json::to_vec(&panel.snapshot_for_reload(cx)).unwrap();
        let saved: PanelSnapshot = serde_json::from_slice(&encoded).unwrap();
        panel.items.clear();
        panel.streaming_text.clear();
        panel.streaming_reasoning.clear();
        panel.restore_snapshot(saved, cx);
        assert_eq!(panel.items, expected);
        assert_eq!(panel.streaming_text, "partial answer");
        assert_eq!(panel.streaming_reasoning, "partial reasoning");
        assert!(panel.history_loaded);
        assert!(matches!(&panel.items[1], Item::Image(image) if image.preview.is_some()));
        assert_eq!(panel.status, "streaming");
        let legacy = serde_json::to_value(panel.snapshot(cx)).unwrap();
        assert!(legacy.get("transcript").is_none());
        assert!(
            serde_json::from_value::<PanelSnapshot>(legacy)
                .unwrap()
                .transcript
                .is_none()
        );
    });
}

#[gpui::test]
fn restored_stream_survives_empty_and_behind_history_then_idle_clears_responding(
    cx: &mut gpui::TestAppContext,
) {
    let (panel, vcx) = setup(cx);
    panel.update(vcx, |panel, cx| {
        panel.history_loaded = true;
        *panel.items = vec![
            Item::User("old".into()),
            Item::Assistant("old answer".into()),
            Item::User("current".into()),
        ];
        panel.streaming_text = "live".into();
        panel.status = "streaming".into();
        panel.connection_phase = "streaming".into();
        let saved =
            serde_json::from_slice(&serde_json::to_vec(&panel.snapshot_for_reload(cx)).unwrap())
                .unwrap();
        panel.restore_snapshot(saved, cx);
        for messages in [
            vec![],
            history(&[("user", "old"), ("assistant", "old answer")]),
        ] {
            panel.load_history(messages, vec![], cx);
            assert_eq!(panel.items.len(), 3);
            assert_eq!(panel.streaming_text, "live");
            assert_eq!(panel.status_line(), "Responding");
        }
        idle(panel, cx);
        assert_eq!(panel.status_line(), "Ready");
        assert!(panel.streaming_text.is_empty());
        assert_eq!(panel.items.last(), Some(&Item::Assistant("live".into())));
    });
}

#[gpui::test]
fn reconnect_history_waits_for_idle_and_never_duplicates_buffered_delta(
    cx: &mut gpui::TestAppContext,
) {
    let (panel, vcx) = setup(cx);
    panel.update(vcx, |panel, cx| {
        panel.history_loaded = true;
        *panel.items = vec![Item::User("question".into())];
        panel.streaming_text = "part".into();
        panel.load_history(
            history(&[("user", "question"), ("assistant", "partial")]),
            vec![],
            cx,
        );
        assert_eq!(panel.streaming_text, "part");
        panel.apply(
            &ApiEvent::TextDelta {
                session_id: "reload-test".into(),
                message_id: Some("answer".into()),
                text: "ial".into(),
            },
            cx,
        );
        idle(panel, cx);
        assert_eq!(
            panel.items,
            vec![
                Item::User("question".into()),
                Item::Assistant("partial".into())
            ]
        );
        panel.load_history(
            history(&[("user", "question"), ("assistant", "partial")]),
            vec![],
            cx,
        );
        idle(panel, cx);
        assert_eq!(panel.items.len(), 2);
    });
}

#[gpui::test]
fn initial_history_overlap_keeps_repeated_local_echo_indices(cx: &mut gpui::TestAppContext) {
    let (panel, vcx) = setup(cx);
    panel.update(vcx, |panel, cx| {
        *panel.items = vec![Item::User("repeat".into()), Item::User("repeat".into())];
        panel.accepted_users.insert(0, Instant::now());
        panel.pending_users.push_back(1);
        let messages = history(&[("user", "old"), ("assistant", "answer"), ("user", "repeat")]);
        for _ in 0..2 {
            panel.load_history(messages.clone(), vec![], cx);
            assert_eq!(
                panel.items,
                vec![
                    Item::User("old".into()),
                    Item::Assistant("answer".into()),
                    Item::User("repeat".into()),
                    Item::User("repeat".into()),
                ]
            );
            assert!(panel.accepted_users.contains_key(&2));
            assert_eq!(panel.pending_users, [3]);
        }
    });
}

#[gpui::test]
fn same_text_history_never_consumes_pending_input_or_new_peer_turns(cx: &mut gpui::TestAppContext) {
    for already_sent in [false, true] {
        let (panel, vcx) = setup(cx);
        panel.update(vcx, |panel, cx| {
            if already_sent {
                panel.items.push(Item::User("repeat".into()));
                panel.pending_users.push_back(0);
            } else {
                panel.submit_or_queue("repeat".into(), vec![], false, cx);
            }
            for _ in 0..2 {
                panel.load_history(history(&[("user", "repeat")]), vec![], cx);
                assert_eq!(panel.items, vec![Item::User("repeat".into()); 2]);
                assert_eq!(panel.pending_users, [1]);
            }
            for _ in 0..2 {
                panel.apply(
                    &ApiEvent::PeerUserMessage {
                        session_id: panel.session_id.clone(),
                        content: "repeat".into(),
                    },
                    cx,
                );
            }
            assert_eq!(panel.items, vec![Item::User("repeat".into()); 4]);
            assert_eq!(panel.pending_users, [1]);
            assert!(panel.accepted_users.is_empty());
        });
    }
}

#[gpui::test]
fn matching_settled_history_releases_a_reload_queue_without_an_idle_event(
    cx: &mut gpui::TestAppContext,
) {
    let (panel, vcx) = setup(cx);
    panel.update(vcx, |panel, cx| {
        let messages = history(&[("user", "prior"), ("assistant", "settled")]);
        panel.load_history(messages.clone(), vec![], cx);
        let saved = panel.snapshot_for_reload(cx);
        panel.restore_snapshot(saved, cx);
        panel.status = "connected".into();
        panel.submit_or_queue("follow-up".into(), vec![], false, cx);
        assert!(panel.has_queued_prompts());
        panel.load_history(messages, vec![], cx);
        assert!(!panel.has_queued_prompts());
        assert_eq!(panel.pending_users, [2]);
        assert_eq!(panel.items.last(), Some(&Item::User("follow-up".into())));
    });
}

#[gpui::test]
fn reload_with_a_queued_prompt_finishes_the_missed_peer_turn_first(cx: &mut gpui::TestAppContext) {
    let (panel, vcx) = setup(cx);
    panel.update(vcx, |panel, cx| {
        panel.test_load_empty_history(cx);
        let saved = panel.snapshot_for_reload(cx);
        panel.restore_snapshot(saved, cx);
        panel.submit_or_queue("my follow-up".into(), vec![], false, cx);
        panel.status = "connected".into();
        panel.load_history(
            history(&[("user", "peer"), ("assistant", "answer")]),
            vec![],
            cx,
        );
        assert_eq!(panel.items, vec![Item::User("peer".into())]);
        assert!(panel.has_queued_prompts());
        idle(panel, cx);
    });
    vcx.run_until_parked();
    panel.read_with(vcx, |panel, _| {
        assert_eq!(
            panel.items,
            vec![
                Item::User("peer".into()),
                Item::Assistant("answer".into()),
                Item::User("my follow-up".into()),
            ]
        );
        assert_eq!(panel.pending_users, [2]);
        assert!(!panel.has_queued_prompts());
    });
}

#[gpui::test]
fn reconnect_with_no_local_turns_hydrates_missed_peer_turns_once(cx: &mut gpui::TestAppContext) {
    let (panel, vcx) = setup(cx);
    panel.update(vcx, |panel, cx| {
        panel.load_history(vec![], vec![], cx);
        let peer = history(&[
            ("user", "repeat"),
            ("assistant", "first answer"),
            ("user", "repeat"),
            ("assistant", "second answer"),
        ]);
        for _ in 0..2 {
            panel.load_history(peer.clone(), vec![], cx);
            assert_eq!(
                panel.items,
                vec![
                    Item::User("repeat".into()),
                    Item::Assistant("first answer".into()),
                    Item::User("repeat".into()),
                ]
            );
        }
        idle(panel, cx);
        assert_eq!(
            panel.items.last(),
            Some(&Item::Assistant("second answer".into()))
        );
        panel.load_history(peer, vec![], cx);
        idle(panel, cx);
        assert_eq!(panel.items.len(), 4);
        assert!(panel.pending_users.is_empty());
    });
}

#[gpui::test]
fn first_missed_peer_turn_defers_to_live_output_and_preserves_pending_local_rows(
    cx: &mut gpui::TestAppContext,
) {
    let (panel, vcx) = setup(cx);
    panel.update(vcx, |panel, cx| {
        panel.load_history(vec![], vec![], cx);
        panel.load_history(history(&[("assistant", "unanchored")]), vec![], cx);
        idle(panel, cx);
        assert!(panel.items.is_empty());
        let peer = history(&[("user", "peer"), ("assistant", "answer")]);
        panel.load_history(peer.clone(), vec![], cx);
        assert_eq!(panel.items, vec![Item::User("peer".into())]);
        panel.apply(
            &ApiEvent::TextDelta {
                session_id: "reload-test".into(),
                message_id: None,
                text: "answer".into(),
            },
            cx,
        );
        idle(panel, cx);
        panel.submit_or_queue("local".into(), vec![], false, cx);
        panel.load_history(peer, vec![], cx);
        idle(panel, cx);
        assert_eq!(
            panel.items,
            vec![
                Item::User("peer".into()),
                Item::Assistant("answer".into()),
                Item::User("local".into()),
            ]
        );
        assert_eq!(panel.pending_users, [2]);
        assert!(panel.accepted_users.is_empty());
    });
}

#[gpui::test]
fn reconnect_recovery_respects_user_boundary_and_hydrates_newer_turns(
    cx: &mut gpui::TestAppContext,
) {
    let (panel, vcx) = setup(cx);
    panel.update(vcx, |panel, cx| {
        panel.history_loaded = true;
        *panel.items = vec![
            Item::User("old".into()),
            Item::Assistant("same prefix".into()),
            Item::User("new".into()),
        ];
        panel.load_history(
            history(&[
                ("user", "old"),
                ("assistant", "same prefix"),
                ("user", "new"),
                ("assistant", "same prefix extended"),
            ]),
            vec![],
            cx,
        );
        idle(panel, cx);
        assert_eq!(panel.items[1], Item::Assistant("same prefix".into()));
        assert_eq!(
            panel.items[3],
            Item::Assistant("same prefix extended".into())
        );
        panel.load_history(
            history(&[
                ("user", "old"),
                ("assistant", "same prefix"),
                ("user", "new"),
                ("assistant", "same prefix extended"),
                ("user", "while suspended"),
                ("assistant", "latest answer"),
            ]),
            vec![],
            cx,
        );
        assert_eq!(
            panel.items.last(),
            Some(&Item::User("while suspended".into()))
        );
        idle(panel, cx);
        assert_eq!(panel.items.len(), 6);
        assert_eq!(
            panel.items.last(),
            Some(&Item::Assistant("latest answer".into()))
        );
    });
}

#[gpui::test]
fn reload_before_first_history_preserves_echo_and_stream_without_duplicates(
    cx: &mut gpui::TestAppContext,
) {
    let (panel, vcx) = setup(cx);
    panel.update(vcx, |panel, cx| {
        panel.history_loaded = false;
        *panel.items = vec![Item::User("new".into())];
        panel.streaming_text = "part".into();
        panel.expanded_tools.insert("tool-1".into());
        let saved =
            serde_json::from_slice(&serde_json::to_vec(&panel.snapshot_for_reload(cx)).unwrap())
                .unwrap();
        panel.restore_snapshot(saved, cx);
        assert!(panel.expanded_tools.contains("tool-1"));
        panel.load_history(vec![], vec![], cx);
        assert_eq!(panel.items.len(), 1);
        assert!(
            panel.history_loaded,
            "empty history completes attachment readiness"
        );
        panel.load_history(
            history(&[
                ("user", "old"),
                ("assistant", "old answer"),
                ("user", "new"),
                ("assistant", "partial"),
            ]),
            vec![],
            cx,
        );
        assert!(panel.history_loaded);
        assert_eq!(
            panel.items,
            vec![
                Item::User("old".into()),
                Item::Assistant("old answer".into()),
                Item::User("new".into())
            ]
        );
        assert_eq!(panel.streaming_text, "part");
        idle(panel, cx);
        assert_eq!(panel.items.len(), 4);
        assert_eq!(panel.items.last(), Some(&Item::Assistant("partial".into())));
    });
}
