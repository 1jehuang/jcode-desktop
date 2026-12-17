use super::*;

#[gpui::test]
fn navigation_todo_progress_invalidates_on_edits_and_replacement(cx: &mut gpui::TestAppContext) {
    let panel = cx.update(|cx| {
        cx.new(|cx| {
            Panel::new(
                "progress".into(),
                None,
                None,
                crate::harness::spawn_inert(),
                cx,
            )
        })
    });
    panel.update(cx, |panel, _| {
        panel.items.clear();
        assert_eq!(panel.latest_todo_progress(), None);
        panel.items.push(Item::Todos(payload()));
        assert_eq!(panel.latest_todo_progress(), Some((0, 1)));
        let Item::Todos(todo) = &mut panel.items[0] else {
            unreachable!()
        };
        todo.todos[0].status = "completed".into();
        assert_eq!(panel.latest_todo_progress(), Some((1, 1)));
        panel.items = vec![Item::Assistant("replacement".into())].into();
        assert_eq!(panel.latest_todo_progress(), None);
        assert_eq!(panel.todo_progress.get(), (panel.items.revision(), None));
    });
}

#[gpui::test]
#[ignore = "paired navigation metadata microbenchmark"]
fn navigation_todo_progress_profile(cx: &mut gpui::TestAppContext) {
    use std::hint::black_box;
    let panel = cx.update(|cx| {
        cx.new(|cx| {
            Panel::new(
                "profile".into(),
                None,
                None,
                crate::harness::spawn_inert(),
                cx,
            )
        })
    });
    panel.update(cx, |panel, _| {
        for has_todos in [false, true] {
            panel.items.clear();
            if has_todos {
                panel.items.push(Item::Todos(payload()));
            }
            panel
                .items
                .extend((0..4096).map(|_| Item::Assistant("message".into())));
            let mut samples = [Vec::new(), Vec::new()];
            for round in 0..11 {
                for k in 0..2 {
                    let implementation = (round + k) % 2;
                    let start = Instant::now();
                    for _ in 0..512 {
                        let panel = black_box(&*panel);
                        let progress = if implementation == 0 {
                            panel.compute_todo_progress()
                        } else {
                            panel.latest_todo_progress()
                        };
                        assert_eq!(black_box(progress), has_todos.then_some((0, 1)));
                    }
                    samples[implementation].push(start.elapsed());
                }
            }
            for sample in &mut samples {
                sample.sort_unstable();
            }
            eprintln!(
                "4096 messages, 512 reads, todo={has_todos}: median old {:?}, cached {:?}",
                samples[0][5], samples[1][5]
            );
        }
    });
}

fn payload() -> TodoCardPayload {
    TodoCardPayload {
        todos: vec![TodoCardItem {
            content: "Keep chrome allocations bounded".into(),
            status: "pending".into(),
            group: None,
            blocked_by: vec![],
            confidence: None,
            completion_confidence: None,
            ..Default::default()
        }],
        plan: TodoCardPlan::default(),
        goals: vec![],
    }
}

#[gpui::test]
fn derived_chrome_shares_snapshots_and_releases_replaced_payload(cx: &mut gpui::TestAppContext) {
    let panel = cx.update(|cx| {
        cx.new(|cx| {
            Panel::new(
                "derived-chrome".into(),
                None,
                None,
                crate::harness::spawn_inert(),
                cx,
            )
        })
    });
    panel.update(cx, |panel, cx| {
        panel
            .items
            .extend([Item::User("Prompt".into()), Item::Todos(payload())]);
        let derived = panel.transcript_derived(cx);
        let prompts = derived.prompt_rows.clone();
        let todo = derived.latest_todo.clone().unwrap();
        let headers = derived.tail_headers;
        for _ in 0..20 {
            let derived = panel.transcript_derived(cx);
            assert!(Arc::ptr_eq(&prompts, &derived.prompt_rows));
            assert!(Arc::ptr_eq(&todo, derived.latest_todo.as_ref().unwrap()));
            assert_eq!(headers, derived.tail_headers);
        }
        // Row derivation invalidates, but settled todo state must not be
        // cloned/scanned/formatted again while text is streaming.
        panel.streaming_text.push_str("A live response");
        let derived = panel.transcript_derived(cx);
        assert!(Arc::ptr_eq(&prompts, &derived.prompt_rows));
        assert!(Arc::ptr_eq(&todo, derived.latest_todo.as_ref().unwrap()));
        assert_eq!(headers, derived.tail_headers);
        panel.expanded_tools.insert("disclosure".into());
        let derived = panel.transcript_derived(cx);
        assert!(Arc::ptr_eq(&prompts, &derived.prompt_rows));
        assert!(Arc::ptr_eq(&todo, derived.latest_todo.as_ref().unwrap()));

        panel.applet_rows.push((0, "fixture-applet".into()));
        panel.applet_rows_version += 1;
        let derived = panel.transcript_derived(cx);
        assert!(!Arc::ptr_eq(&prompts, &derived.prompt_rows));
        assert_eq!(derived.prompt_rows.as_slice(), &[(1, 0)]);
        assert!(Arc::ptr_eq(&todo, derived.latest_todo.as_ref().unwrap()));

        let weak = Arc::downgrade(&todo);
        let mut replacement = payload();
        replacement.todos[0].status = "completed".into();
        panel.items.push(Item::Todos(replacement));
        let derived = panel.transcript_derived(cx);
        assert!(!Arc::ptr_eq(&todo, derived.latest_todo.as_ref().unwrap()));
        assert_ne!(headers[0], derived.tail_headers[0]);
        assert_eq!(headers[1], derived.tail_headers[1]);
        drop(todo);
        assert!(
            weak.upgrade().is_none(),
            "cache must not retain past snapshots"
        );
    });
}

#[gpui::test]
fn lowercase_activity_status_borrows_normal_snapshots(cx: &mut gpui::TestAppContext) {
    let panel = cx.update(|cx| {
        cx.new(|cx| {
            Panel::new(
                "status-normalization".into(),
                None,
                None,
                crate::harness::spawn_inert(),
                cx,
            )
        })
    });
    panel.update(cx, |panel, _| {
        panel.connection_phase.clear();
        for (status, active) in [
            ("idle", false),
            ("streaming", true),
            ("RUNNING_TOOLS", true),
            ("Error: disconnected", false),
            ("CRASHED", false),
            ("Lost: session", false),
            ("café idle", false),
        ] {
            panel.status = status.into();
            let normalized = panel.lowercase_status();
            assert_eq!(normalized, status.to_ascii_lowercase());
            assert_eq!(
                matches!(normalized, std::borrow::Cow::Borrowed(_)),
                !status.bytes().any(|byte| byte.is_ascii_uppercase())
            );
            assert_eq!(panel.activity_active(), active, "{status}");
        }
        panel.status = "idle".into();
        panel.streaming_text = "new live response".into();
        assert!(panel.activity_active());
        panel.status = "ERROR".into();
        assert!(!panel.activity_active());
    });
}

#[test]
fn cached_tail_headers_match_existing_chrome_fingerprints() {
    use std::hash::{Hash, Hasher};
    let filled = payload();
    let empty = TodoCardPayload::default();
    for payload in [None, Some(&empty), Some(&filled)] {
        let headers = transcript_tail_headers(payload);
        for publish_tracker in [false, true] {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            publish_tracker.hash(&mut hasher);
            if let Some(payload) = payload.filter(|p| !p.todos.is_empty() && !publish_tracker) {
                format!("{payload:?}").hash(&mut hasher);
            }
            assert_eq!(headers[usize::from(publish_tracker)], hasher.finish());
        }
    }
}
