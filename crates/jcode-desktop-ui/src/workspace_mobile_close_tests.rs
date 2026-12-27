//! Drive the real workspace and its deferred window callback on GPUI's test platform.
use super::*;
use crate::workspace::tests::session_info;
use std::sync::mpsc::Receiver;

fn setup<'a>(
    cx: &'a mut gpui::TestAppContext,
    panels: &[(&str, usize)],
    active: usize,
) -> (
    Entity<Workspace>,
    &'a mut gpui::VisualTestContext,
    Receiver<Command>,
) {
    cx.update(crate::bind_workspace_keys);
    let (bridge, commands) = harness::spawn_recording();
    let (workspace, vcx) = cx.add_window_view(|window, cx| {
        let mut w = Workspace::for_test(learning::Coach::new(), cx);
        w.set_test_bridge(bridge);
        w.bridge_window = Some(window.window_handle());
        for &(id, row) in panels {
            w.push_test_panel(id, cx);
            let slot = w.slots.last_mut().unwrap();
            slot.row = row;
            slot.close_progress = AnimatedValue::new(1.0, Duration::from_secs(60));
            slot.panel
                .update(cx, |p, cx| p.load_history(vec![], vec![], cx));
            w.sessions.push(session_info(id, None));
        }
        w.set_active(active, cx);
        w.focus_active(window, cx);
        w
    });
    vcx.run_until_parked();
    (workspace, vcx, commands)
}

fn request(w: &mut Workspace, id: &str, cx: &mut Context<Workspace>) {
    let update = w
        .bridge
        .test_mobile_close(id, unix_now_ms() as u64 + 10_000);
    w.apply(update, cx);
}

fn only_unwatch(commands: &Receiver<Command>, expected: &str) {
    assert!(
        matches!(commands.try_recv(), Ok(Command::Unwatch { session_id }) if session_id == expected)
    );
    assert!(
        commands.try_recv().is_err(),
        "never cancel, archive or create a replacement"
    );
}

#[gpui::test]
fn inactive_strip_closes_by_identity_without_navigating(cx: &mut gpui::TestAppContext) {
    let (w, vcx, commands) = setup(
        cx,
        &[("first", 0), ("target", 1), ("neighbor", 1), ("focus", 0)],
        3,
    );
    vcx.simulate_input("unsent in the focused panel");
    let (focus, previous, catalog) = w.update(vcx, |w, cx| {
        w.row_focus[1] = Some(w.slots[1].panel.entity_id());
        w.previous = Some(w.slots[0].panel.entity_id());
        let before = (w.slots[3].panel.clone(), w.previous, w.sessions.clone());
        request(w, "target", cx);
        before
    });
    w.update_in(vcx, |w, window, cx| {
        assert!(w.slots[1].closing);
        assert_eq!(w.row_focus[1], Some(w.slots[2].panel.entity_id()));
        assert_eq!(w.slots[2].width_fraction, 1.0);
        assert_eq!(w.slots[0].width_fraction, DEFAULT_WIDTH);
        assert_eq!(w.sessions, catalog, "no archive or recency update");
        assert!(w.sidebar_closed_sessions.contains("target"));
        w.remove_finished_closing_panels(Instant::now() + Duration::from_secs(90), window, cx);
        assert_eq!(w.slots.len(), 3);
        assert_eq!(w.active_row, 0);
        assert_eq!(w.slots[w.active].panel, focus);
        assert_eq!(w.row_focus[0], Some(focus.entity_id()));
        assert_eq!(w.previous, previous);
        assert!(focus.read(cx).input_focus_handle(cx).is_focused(window));
        assert_eq!(
            focus.read(cx).input.read(cx).content.as_ref(),
            "unsent in the focused panel"
        );
    });
    only_unwatch(&commands, "target");
}

#[gpui::test]
fn inactive_neighbor_does_not_take_focus_and_active_close_skips_fading_panels(
    cx: &mut gpui::TestAppContext,
) {
    let (w, vcx, commands) = setup(cx, &[("left", 0), ("middle", 0), ("right", 0)], 1);
    w.update(vcx, |w, cx| request(w, "right", cx));
    only_unwatch(&commands, "right");
    w.update_in(vcx, |w, window, cx| {
        assert_eq!(w.active, 1);
        assert!(
            w.slots[1]
                .panel
                .read(cx)
                .input_focus_handle(cx)
                .is_focused(window)
        );
        request(w, "middle", cx);
        request(w, "middle", cx);
    });
    only_unwatch(&commands, "middle");
    w.update_in(vcx, |w, window, cx| {
        assert_eq!(w.active, 0);
        assert_eq!(w.slots[0].width_fraction, 1.0);
        assert!(
            w.slots[0]
                .panel
                .read(cx)
                .input_focus_handle(cx)
                .is_focused(window)
        );
        request(w, "left", cx);
    });
    only_unwatch(&commands, "left");
    w.update_in(vcx, |w, window, cx| {
        assert_eq!(w.row_focus[0], None);
        assert!(w.focus_handle.is_focused(window));
        w.remove_finished_closing_panels(Instant::now() + Duration::from_secs(90), window, cx);
        assert!(w.slots.is_empty());
        assert_eq!(cx.windows().len(), 1, "ordinary workspace stays open");
    });
}

#[gpui::test]
fn stale_wrong_viewer_remote_and_ambiguous_requests_are_inert(cx: &mut gpui::TestAppContext) {
    let (w, vcx, commands) = setup(
        cx,
        &[
            ("local", 0),
            ("ssh://example.test/local", 0),
            (Panel::STARTUP_SESSION_ID, 0),
            ("duplicate", 1),
            ("duplicate", 2),
        ],
        0,
    );
    let (other, _) = harness::spawn_recording();
    let catalog = w.update(vcx, |w, cx| {
        let before = w.sessions.clone();
        for id in [
            "",
            "missing",
            "ssh://example.test/local",
            Panel::STARTUP_SESSION_ID,
            "duplicate",
        ] {
            request(w, id, cx);
        }
        for deadline in [0, unix_now_ms() as u64, u64::MAX] {
            w.apply(w.bridge.test_mobile_close("local", deadline), cx);
        }
        w.apply(
            other.test_mobile_close("local", unix_now_ms() as u64 + 10_000),
            cx,
        );
        w.apply(
            Update::Event {
                session_id: "local".into(),
                event: jcode_sdk::ApiEvent::MobileSessionCloseRequested {
                    session_id: "different".into(),
                    expires_at_ms: unix_now_ms() as u64 + 10_000,
                },
            },
            cx,
        );
        before
    });
    w.read_with(vcx, |w, _| {
        assert!(w.slots.iter().all(|s| !s.closing));
        assert_eq!(w.sessions, catalog);
        assert!(w.sidebar_closed_sessions.is_empty());
    });
    assert!(commands.try_recv().is_err());
}

#[gpui::test]
fn a_reopened_same_entity_ignores_both_deferred_and_queued_old_requests(
    cx: &mut gpui::TestAppContext,
) {
    let (w, vcx, commands) = setup(cx, &[("chat", 0)], 0);
    let before = w.update_in(vcx, |w, window, cx| {
        let old = w
            .bridge
            .test_mobile_close("chat", unix_now_ms() as u64 + 10_000);
        request(w, "chat", cx);
        let panel = w.slots[0].panel.clone();
        w.close_panel(&ClosePanel, window, cx);
        w.activate_session(session_info("chat", None), window, cx);
        w.apply(old, cx);
        panel
    });
    w.read_with(vcx, |w, _| {
        assert_eq!(w.slots[0].panel, before);
        assert!(!w.slots[0].closing);
    });
    assert!(matches!(commands.try_recv(), Ok(Command::Unwatch { .. })));
    assert!(matches!(commands.try_recv(), Ok(Command::Watch { .. })));
    assert!(commands.try_recv().is_err());
    w.update(vcx, |w, cx| request(w, "chat", cx));
    only_unwatch(&commands, "chat");
}

#[gpui::test]
fn a_deferred_request_rechecks_identity_input_and_activity(cx: &mut gpui::TestAppContext) {
    let (w, vcx, commands) = setup(cx, &[("chat", 0), ("other", 0)], 1);
    w.update(vcx, |w, cx| {
        request(w, "chat", cx);
        w.slots[0]
            .panel
            .read(cx)
            .input
            .clone()
            .update(cx, |input, cx| input.set_content("  ".into(), cx));
    });
    w.update(vcx, |w, cx| {
        assert!(!w.slots[0].closing);
        w.slots[0]
            .panel
            .read(cx)
            .input
            .clone()
            .update(cx, |input, cx| input.set_content(String::new(), cx));
        request(w, "chat", cx);
        w.slots[0]
            .panel
            .update(cx, |panel, _| panel.status = "running".into());
    });
    w.update(vcx, |w, cx| {
        assert!(!w.slots[0].closing);
        w.slots[0]
            .panel
            .update(cx, |panel, _| panel.status = "idle".into());
        request(w, "chat", cx);
        w.slots[0]
            .panel
            .update(cx, |panel, _| panel.session_id = "changed".into());
        w.push_test_panel("chat", cx);
        w.slots[2]
            .panel
            .update(cx, |p, cx| p.load_history(vec![], vec![], cx));
    });
    w.read_with(vcx, |w, _| {
        assert!(w.slots.iter().all(|slot| !slot.closing))
    });
    assert!(commands.try_recv().is_err());
}

#[gpui::test]
fn never_discards_visible_or_hidden_composer_input(cx: &mut gpui::TestAppContext) {
    let (w, vcx, commands) = setup(cx, &[("draft", 0)], 0);
    let input = w.read_with(vcx, |w, cx| w.slots[0].panel.read(cx).input.clone());
    let blank = input.read_with(vcx, |i, _| i.snapshot());
    for kind in [
        "text",
        "whitespace",
        "history",
        "image/png",
        "video/mp4",
        "model picker",
    ] {
        let before = input.update(vcx, |input, cx| {
            let mut draft = blank.clone();
            match kind {
                "text" | "model picker" => draft.content = "keep this text".into(),
                "whitespace" => draft.content = " \n".into(),
                "history" => draft.live_draft = "hidden while browsing history".into(),
                _ => draft.attachments.push(crate::input::AttachmentSnapshot {
                    media_type: kind.into(),
                    encoded: "Y2xpcA==".into(),
                    label: "unsent".into(),
                }),
            }
            input.restore(draft, cx);
            if kind == "model picker" {
                input.open_model_menu(Vec::new(), cx);
            }
            input.snapshot()
        });
        w.update(vcx, |w, cx| request(w, "draft", cx));
        w.read_with(vcx, |w, cx| {
            assert!(!w.slots[0].closing, "{kind}");
            assert_eq!(input.read(cx).snapshot(), before);
        });
    }
    assert!(commands.try_recv().is_err());
}

#[gpui::test]
fn retains_queued_prompts_pending_sends_and_steer_previews(cx: &mut gpui::TestAppContext) {
    let (w, vcx, commands) = setup(cx, &[("queued", 0), ("pending", 0)], 0);
    w.update(vcx, |w, cx| {
        w.slots[0].panel.update(cx, |p, cx| {
            p.status = "running".into();
            p.submit_or_queue(
                "later".into(),
                vec![("video/mp4".into(), "Y2xpcA==".into())],
                true,
                cx,
            );
            p.status = "idle".into();
            assert!(p.has_queued_prompts());
        });
        w.slots[1].panel.update(cx, |p, cx| {
            p.submit_or_queue("sending".into(), Vec::new(), false, cx)
        });
        request(w, "queued", cx);
        request(w, "pending", cx);
    });
    let Command::Send {
        client_id: Some(id),
        ..
    } = commands.try_recv().unwrap()
    else {
        panic!("expected prompt")
    };
    w.update(vcx, |w, cx| {
        assert!(w.slots.iter().all(|slot| !slot.closing));
        assert!(w.slots[0].panel.read(cx).has_queued_prompts());
        w.slots[1].panel.update(cx, |p, cx| {
            p.steer_submitted(&id, cx);
            p.status = "idle".into();
        });
        request(w, "pending", cx);
    });
    assert!(w.read_with(vcx, |w, _| w.slots.iter().all(|slot| !slot.closing)));
    assert!(commands.try_recv().is_err());
}

#[gpui::test]
fn protects_voice_rename_and_live_activity_even_with_idle_status(cx: &mut gpui::TestAppContext) {
    let (w, vcx, commands) = setup(
        cx,
        &[
            ("rename", 0),
            ("voice", 0),
            ("phase", 1),
            ("task", 1),
            ("daemon", 2),
        ],
        0,
    );
    w.update_in(vcx, |w, window, cx| {
        w.rename_session(&RenameSession, window, cx);
        assert!(w.rename_editor.is_some());
        w.slots[1]
            .panel
            .update(cx, |p, _| p.set_voice_checking_for_test());
        w.slots[2]
            .panel
            .update(cx, |p, _| p.connection_phase = "streaming".into());
        w.slots[3].panel.update(cx, |p, _| {
            p.items.push(crate::panel::Item::BackgroundTask {
                task_id: "bg".into(),
                label: "Checking".into(),
                summary: String::new(),
                percent: None,
                done: false,
            })
        });
        w.set_daemon_running(HashSet::from(["daemon".into()]), cx);
        for id in ["rename", "voice", "phase", "task", "daemon"] {
            request(w, id, cx);
        }
    });
    w.read_with(vcx, |w, cx| {
        assert!(w.slots.iter().all(|slot| !slot.closing));
        assert!(w.rename_editor.is_some());
        assert!(w.slots[1].panel.read(cx).voice_active());
    });
    assert!(commands.try_recv().is_err());
}

#[gpui::test]
fn reload_needs_fresh_history_but_not_a_second_idle_event(cx: &mut gpui::TestAppContext) {
    let (w, vcx, commands) = setup(cx, &[("chat", 0), ("other", 0)], 1);
    w.update(vcx, |w, cx| {
        w.slots[0].panel.update(cx, |p, cx| {
            let snapshot = p.snapshot_for_reload(cx);
            p.restore_snapshot(snapshot, cx);
        });
        w.apply(
            Update::SessionConnected {
                session_id: "chat".into(),
            },
            cx,
        );
        assert!(!w.slots[0].panel.read(cx).history_loaded());
        request(w, "chat", cx);
    });
    assert!(commands.try_recv().is_err(), "cached history is not enough");
    w.update(vcx, |w, cx| {
        assert!(!w.slots[0].closing);
        w.apply(
            Update::History {
                session_id: "chat".into(),
                messages: vec![],
                images: vec![],
            },
            cx,
        );
        assert_eq!(w.slots[0].panel.read(cx).status, "connected");
        request(w, "chat", cx);
    });
    only_unwatch(&commands, "chat");
    w.read_with(vcx, |w, _| {
        assert!(w.slots[0].closing);
        assert!(!w.slots[1].closing);
    });
}

#[gpui::test]
fn reattached_panels_still_protect_work_and_drafts(cx: &mut gpui::TestAppContext) {
    let (w, vcx, commands) = setup(cx, &[("chat", 0)], 0);
    w.update(vcx, |w, cx| {
        let panel = w.slots[0].panel.clone();
        panel.update(cx, |p, _| p.status = "connected".into());
        for phase in ["streaming", "Retrying request", "connecting"] {
            panel.update(cx, |p, _| p.connection_phase = phase.into());
            assert!(!panel.read(cx).can_close_from_mobile(cx));
        }
        panel.update(cx, |p, _| p.connection_phase.clear());
        w.set_daemon_running(HashSet::from(["chat".into()]), cx);
        request(w, "chat", cx);
    });
    w.update(vcx, |w, cx| {
        assert!(!w.slots[0].closing);
        w.set_daemon_running(HashSet::new(), cx);
        request(w, "chat", cx);
        w.slots[0]
            .panel
            .read(cx)
            .input
            .clone()
            .update(cx, |i, cx| i.set_content("still typing".into(), cx));
    });
    assert!(commands.try_recv().is_err());
    assert!(!w.read_with(vcx, |w, _| w.slots[0].closing));
}

#[gpui::test]
fn a_deferred_close_cannot_remove_a_replaced_window_root(cx: &mut gpui::TestAppContext) {
    let (old, vcx, commands) = setup(cx, &[("chat", 0)], 0);
    let replacement = old.update_in(vcx, |w, window, cx| {
        w.single_panel = true;
        request(w, "chat", cx);
        window.replace_root(cx, |_, cx| {
            let mut new = Workspace::for_test(learning::Coach::new(), cx);
            new.single_panel = true;
            new.push_test_panel("chat", cx);
            new
        })
    });
    assert!(commands.try_recv().is_err());
    vcx.update(|_, cx| {
        assert_eq!(cx.windows().len(), 1);
        assert!(!old.read(cx).slots[0].closing);
        assert!(!replacement.read(cx).slots[0].closing);
    });
}

#[gpui::test]
fn standalone_closes_only_its_own_clean_window(cx: &mut gpui::TestAppContext) {
    let (_, other, _other_commands) = setup(cx, &[("chat", 0)], 0);
    let other_window = other.update(|window, _| window.window_handle());
    let (w, vcx, commands) = setup(cx, &[("chat", 0)], 0);
    w.update(vcx, |w, cx| {
        w.single_panel = true;
        w.slots[0]
            .panel
            .read(cx)
            .input
            .clone()
            .update(cx, |i, cx| i.set_content("keep".into(), cx));
        request(w, "chat", cx);
    });
    vcx.update(|_, cx| assert_eq!(cx.windows().len(), 2));
    assert!(commands.try_recv().is_err());
    w.update(vcx, |w, cx| {
        w.slots[0]
            .panel
            .read(cx)
            .input
            .clone()
            .update(cx, |i, cx| i.set_content(String::new(), cx));
        request(w, "chat", cx);
    });
    cx.update(|cx| assert_eq!(cx.windows(), vec![other_window]));
    only_unwatch(&commands, "chat");
}
