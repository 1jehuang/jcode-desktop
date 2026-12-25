use super::*;

#[cfg(has_session_deletion)]
pub(super) use jcode_base::session::deletion::local_id;
#[cfg(not(has_session_deletion))]
pub(super) fn local_id(_: &str) -> bool {
    false
}

pub(super) fn eligible(session: &jcode_sdk::SessionInfo) -> bool {
    local_id(&session.session_id)
        && !session.user_connected
        && session.status.eq_ignore_ascii_case("closed")
        && !deleting(&session.session_id)
}

static DELETING: std::sync::LazyLock<std::sync::Mutex<HashSet<String>>> =
    std::sync::LazyLock::new(Default::default);

pub(super) fn deleting(id: &str) -> bool {
    DELETING.lock().unwrap().contains(id)
}

#[cfg(has_session_deletion)]
struct PendingDelete(Vec<String>);

#[cfg(has_session_deletion)]
impl Drop for PendingDelete {
    fn drop(&mut self) {
        let mut pending = DELETING.lock().unwrap();
        for id in &self.0 {
            pending.remove(id);
        }
    }
}

#[derive(Default)]
pub(super) struct Selection {
    pub ids: HashSet<String>,
    anchor: Option<String>,
    pub past: bool,
}

impl Selection {
    pub fn contains(&self, id: &str) -> bool {
        self.ids.contains(id)
    }

    pub fn retain(&mut self, order: &[String]) {
        // Single selections are common and need no index. Large shift ranges
        // otherwise rescan the entire order once per selected session.
        if self.ids.len() > 8 && order.len() > 8 {
            let visible: HashSet<&str> = order.iter().map(String::as_str).collect();
            self.ids.retain(|id| visible.contains(id.as_str()));
            if self
                .anchor
                .as_deref()
                .is_some_and(|id| !visible.contains(id))
            {
                self.anchor = None;
            }
            return;
        }
        self.ids.retain(|id| order.contains(id));
        if self.anchor.as_ref().is_some_and(|id| !order.contains(id)) {
            self.anchor = None;
        }
    }

    pub fn click(&mut self, id: &str, order: &[String], shift: bool, toggle: bool) {
        if shift {
            let anchor = self
                .anchor
                .as_ref()
                .and_then(|id| order.iter().position(|s| s == id));
            let target = order.iter().position(|s| s == id);
            if let (Some(a), Some(b)) = (anchor, target) {
                if !toggle {
                    self.ids.clear();
                }
                self.ids.extend(order[a.min(b)..=a.max(b)].iter().cloned());
                return;
            }
        }
        if !toggle {
            self.ids.clear();
        }
        if !toggle || !self.ids.remove(id) {
            self.ids.insert(id.to_owned());
        }
        self.anchor = Some(id.to_owned());
    }
}

impl Workspace {
    #[cfg(has_session_deletion)]
    fn can_delete_past(&self, ids: &[String], cx: &Context<Self>) -> bool {
        ids.iter().all(|id| {
            self.sidebar_closed_sessions.contains(id)
                && !self.slots.iter().any(|slot| {
                    let panel = slot.panel.read(cx);
                    panel.session_id == *id || panel.side_document_owner() == Some(id.as_str())
                })
                && self
                    .sessions
                    .iter()
                    .any(|s| s.session_id == *id && eligible(s))
                && !self
                    .sessions
                    .iter()
                    .any(|s| s.session_id == *id && !eligible(s))
        })
    }

    pub(super) fn confirm_delete_past(
        &mut self,
        ids: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(has_session_deletion)]
        if let Some(home) = crate::harness::jcode_home() {
            match std::path::absolute(home) {
                Ok(home) => self.confirm_delete_at(ids, home, window, cx),
                Err(error) => {
                    let _response = window.prompt(
                        gpui::PromptLevel::Warning,
                        "Cannot locate local history",
                        Some(&error.to_string()),
                        &["OK"],
                        cx,
                    );
                }
            }
        }
        #[cfg(not(has_session_deletion))]
        let _ = (ids, window, cx);
    }

    #[cfg(has_session_deletion)]
    fn confirm_delete_at(
        &mut self,
        ids: Vec<String>,
        home: std::path::PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar_gesture = None;
        let mut ids = ids;
        ids.sort_unstable();
        ids.dedup();
        if ids.is_empty() || !self.can_delete_past(&ids, cx) {
            return;
        }
        let message = if ids.len() == 1 {
            let session = self
                .sessions
                .iter()
                .find(|s| s.session_id == ids[0])
                .unwrap();
            format!(
                "Delete “{}” from this device?",
                sidebar_session_title(session).1
            )
        } else {
            format!("Delete {} past sessions from this device?", ids.len())
        };
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            &message,
            Some("This permanently deletes local transcripts, journals and backups. It cannot be undone. Project files and remote copies are untouched."),
            &["Cancel", "Delete"],
            cx,
        );
        let executor = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            if !matches!(answer.await, Ok(1)) {
                return;
            }
            let eligible = this.update_in(cx, |this, window, cx| {
                if this.can_delete_past(&ids, cx) {
                    let Some(guard) = this
                        .history_reader
                        .as_ref()
                        .and_then(|reader| reader.exclusive().ok())
                    else {
                        let _response = window.prompt(
                            gpui::PromptLevel::Warning,
                            "Cannot get exclusive access to history.",
                            Some("Close other Desktop windows using this home and try again."),
                            &["OK"],
                            cx,
                        );
                        return None;
                    };
                    this.resume = None;
                    DELETING.lock().unwrap().extend(ids.iter().cloned());
                    cx.notify();
                    return Some(guard);
                }
                let _response = window.prompt(
                    gpui::PromptLevel::Warning,
                    "The selection changed. Nothing was deleted.",
                    None,
                    &["OK"],
                    cx,
                );
                None
            });
            let Ok(Some(guard)) = eligible else {
                return;
            };
            let pending = PendingDelete(ids);
            let (_guard, _pending, deleted, failed) = executor
                .spawn(async move {
                    let mut deleted = Vec::new();
                    let mut failed = Vec::new();
                    for id in &pending.0 {
                        match jcode_base::session::deletion::delete_closed(&home, id) {
                            Ok(()) => deleted.push(id.clone()),
                            Err(error) => failed.push(format!("{id}: {error}")),
                        }
                    }
                    (guard, pending, deleted, failed)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                for id in &deleted {
                    this.sidebar_closed_sessions.remove(id);
                    this.sidebar_selection.ids.remove(id);
                    this.sidebar_todo_progress.remove(id);
                }
                if !deleted.is_empty() {
                    this.resume = None;
                    this.deleted_sessions.extend(deleted);
                    crate::example_prompts::set(Vec::new(), cx);
                    this.apply(
                        Update::Sessions {
                            sessions: this.sessions.clone(),
                        },
                        cx,
                    );
                }
                if !failed.is_empty() {
                    let _response = window.prompt(
                        gpui::PromptLevel::Warning,
                        &format!("Could not finish deleting {} session(s)", failed.len()),
                        Some(&failed.join("\n")),
                        &["OK"],
                        cx,
                    );
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn close_sidebar_sessions(
        &mut self,
        ids: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let original = self.slots.get(self.active).map(|s| s.panel.entity_id());
        // Resolve IDs on each iteration: the default-directory close path can
        // remove a slot immediately, while ordinary panels animate out.
        for id in ids {
            if let Some(index) = self
                .slots
                .iter()
                .position(|s| !s.closing && s.panel.read(cx).session_id == id)
            {
                self.set_active(index, cx);
                self.close_panel(&ClosePanel, window, cx);
            }
            self.sidebar_selection.ids.remove(&id);
        }
        if let Some(index) = self
            .slots
            .iter()
            .position(|s| !s.closing && Some(s.panel.entity_id()) == original)
        {
            self.set_active(index, cx);
        } else if self.slots.get(self.active).is_none_or(|s| s.closing) {
            if let Some(index) = self.slots.iter().position(|s| !s.closing) {
                self.set_active(index, cx);
            }
        }
        self.focus_active(window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[gpui::test]
    fn sidebar_only_keeps_this_windows_past_sessions(cx: &mut gpui::TestAppContext) {
        use super::super::tests::session_info;
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut workspace = Workspace::for_test(learning::Coach::new(), cx);
            workspace.push_test_panel("open", cx);
            let mut external = session_info("external", Some("External user"));
            external.user_connected = true;
            workspace.sessions = vec![
                session_info("open", None),
                session_info("old", None),
                session_info("closed-here", None),
                external,
            ];
            workspace
                .sidebar_closed_sessions
                .insert("closed-here".into());
            workspace
        });
        vcx.run_until_parked();
        workspace.read_with(vcx, |w, _| {
            let ids = w
                .sidebar_session_layout
                .iter()
                .map(|row| row.session_id.as_str())
                .collect::<Vec<_>>();
            for id in ["open", "external", "closed-here"] {
                assert!(ids.contains(&id), "{id} must stay in the sidebar");
            }
            assert!(
                !ids.contains(&"old"),
                "older history stays out of this window"
            );
            assert_eq!(w.sessions.len(), 4, "durable history must stay available");
        });
        assert!(vcx.debug_bounds("sidebar-history-toggle").is_none());
    }

    #[cfg(has_session_deletion)]
    #[gpui::test]
    fn past_deletion_requires_confirmation_and_rejects_live_sessions(
        cx: &mut gpui::TestAppContext,
    ) {
        use super::super::tests::session_info;
        let (workspace, vcx) =
            cx.add_window_view(|_, cx| Workspace::for_test(learning::Coach::new(), cx));
        workspace.update_in(vcx, |w, window, cx| {
            let ids = vec!["session_old".to_owned(), "session_other".to_owned()];
            w.sessions = ids.iter().map(|id| session_info(id, None)).collect();
            for session in &mut w.sessions {
                session.status = "closed".into();
            }
            w.sidebar_closed_sessions.extend(ids.iter().cloned());
            assert!(w.can_delete_past(&ids, cx));
            for status in ["crashed", "reloaded"] {
                w.sessions[1].status = status.into();
                assert!(!w.can_delete_past(&ids, cx));
            }
            w.sessions[1].status = "closed".into();
            w.sessions[1].user_connected = true;
            assert!(!w.can_delete_past(&ids, cx));
            w.sessions[1].user_connected = false;
            w.confirm_delete_past(ids, window, cx);
        });
        assert!(vcx.has_pending_prompt());
        vcx.simulate_prompt_answer("Cancel");
        vcx.run_until_parked();
        workspace.read_with(vcx, |w, _| {
            assert_eq!(w.sessions.len(), 2);
            assert_eq!(w.sidebar_closed_sessions.len(), 2);
        });
    }

    #[cfg(has_session_deletion)]
    #[gpui::test]
    fn rendered_past_selection_rechecks_connection_before_delete(cx: &mut gpui::TestAppContext) {
        use super::super::tests::session_info;
        use jcode_base::session::{Session, SessionStatus};
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("sessions");
        std::fs::create_dir(&dir).unwrap();
        let id = "session_rendered";
        let path = dir.join(format!("{id}.json"));
        let mut saved = Session::create_with_id(id.into(), None, None);
        saved.status = SessionStatus::Closed;
        std::fs::write(&path, serde_json::to_vec(&saved).unwrap()).unwrap();
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut w = Workspace::for_test(learning::Coach::new(), cx);
            w.push_test_panel("open", cx);
            w.sessions = vec![session_info("open", None), session_info(id, None)];
            w.history_reader = Some(desktop_history_lock::Reader::open(tmp.path()).unwrap());
            w.sessions[1].status = "closed".into();
            w.sidebar_closed_sessions.insert(id.into());
            w
        });
        vcx.run_until_parked();
        for (target, past) in [(id, true), ("open", false), (id, true)] {
            let index = workspace.read_with(vcx, |w, _| {
                w.sidebar_session_layout
                    .iter()
                    .position(|row| row.session_id == target)
                    .unwrap()
            });
            let point = vcx
                .debug_bounds(format!("sidebar-session-{index}").leak())
                .unwrap()
                .center();
            let mods = gpui::Modifiers {
                platform: true,
                ..Default::default()
            };
            vcx.simulate_mouse_down(point, gpui::MouseButton::Left, mods);
            vcx.simulate_mouse_up(point, gpui::MouseButton::Left, mods);
            vcx.run_until_parked();
            workspace.read_with(vcx, |w, _| {
                assert_eq!(w.sidebar_selection.past, past);
                assert_eq!(w.sidebar_selection.ids.len(), 1);
                assert!(w.sidebar_selection.contains(target));
            });
        }
        for connected in [true, false] {
            workspace.update_in(vcx, |w, window, cx| {
                w.sessions[1].user_connected = false;
                w.confirm_delete_at(
                    vec![id.into(), id.into()],
                    tmp.path().to_owned(),
                    window,
                    cx,
                );
                w.sessions[1].user_connected = connected;
            });
            vcx.simulate_prompt_answer("Delete");
            vcx.run_until_parked();
            assert_eq!(path.exists(), connected);
            if connected {
                vcx.simulate_prompt_answer("OK");
                vcx.run_until_parked();
            }
        }
        assert!(!vcx.has_pending_prompt());
        workspace.update_in(vcx, |w, window, cx| {
            let mut stale = session_info(id, None);
            stale.status = "closed".into();
            w.apply(
                Update::Sessions {
                    sessions: vec![stale],
                },
                cx,
            );
            assert!(!w.sessions.iter().any(|s| s.session_id == id));
            let snapshot = w.snapshot(window, cx).unwrap();
            w.apply_snapshot(snapshot, cx);
            assert!(!w.seed_sidebar_past);
        });
    }

    #[test]
    fn large_range_prunes_hidden_rows_and_preserves_unselected_anchor() {
        let order: Vec<_> = (0..64).map(|i| format!("session-{i}")).collect();
        let mut selection = Selection::default();
        selection.click(&order[0], &order, false, false);
        selection.click(&order[63], &order, true, false);
        selection.click(&order[20], &order, false, true);
        selection.retain(&order[16..48]);
        assert_eq!(selection.ids.len(), 31);
        assert!(!selection.contains(&order[20]));
        assert_eq!(selection.anchor.as_ref(), Some(&order[20]));
        selection.retain(&order[32..]);
        assert_eq!(selection.ids.len(), 16);
        assert!(selection.anchor.is_none());
    }

    #[test]
    fn range_selection_keeps_anchor_and_prunes_removed_sessions() {
        let order = ["a", "b", "c", "d"].map(String::from);
        let mut s = Selection::default();
        s.click("b", &order, false, false);
        s.click("d", &order, true, false);
        assert_eq!(s.ids, ["b", "c", "d"].map(String::from).into());
        s.click("a", &order, true, false);
        assert_eq!(s.ids, ["a", "b"].map(String::from).into());
        s.click("d", &order, false, true);
        s.click("b", &order, false, true);
        assert_eq!(s.ids, ["a", "d"].map(String::from).into());
        s.retain(&order[2..]);
        assert_eq!(s.ids, ["d"].map(String::from).into());
        s.click("c", &order[2..], true, false);
        assert_eq!(s.ids, ["c"].map(String::from).into());
    }

    #[gpui::test]
    fn empty_upgrade_snapshot_waits_for_real_history_and_seeds_only_once(
        cx: &mut gpui::TestAppContext,
    ) {
        use super::super::tests::session_info;
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut w = Workspace::for_test(learning::Coach::new(), cx);
            w.push_test_panel("session_open", cx);
            w
        });
        workspace.update_in(vcx, |w, window, cx| {
            let mut old = w.snapshot(window, cx).unwrap();
            old.sidebar_empty_past_valid = false;
            assert!(old.sidebar_past_persisted && old.sidebar_closed_sessions.is_empty());
            w.apply_snapshot(old, cx);
            w.apply(Update::Sessions { sessions: vec![] }, cx);
            let mut connected = session_info("external", None);
            connected.user_connected = true;
            let mut child = session_info("worker", None);
            child.parent_session_id = Some("session_open".into());
            let mut archived = session_info("archived", None);
            archived.archived = true;
            w.apply(
                Update::Sessions {
                    sessions: vec![
                        connected,
                        child,
                        archived,
                        session_info(Panel::STARTUP_SESSION_ID, None),
                    ],
                },
                cx,
            );
            assert!(w.seed_sidebar_past);
            assert!(w.sidebar_closed_sessions.is_empty());
            let early = w.snapshot_for_reload(window, cx).unwrap();
            assert!(!early.sidebar_past_persisted);
            w.apply_snapshot(early, cx);
            let history = session_info("prior", Some("Previous chat"));
            w.apply(
                Update::Sessions {
                    sessions: vec![history.clone()],
                },
                cx,
            );
            assert!(!w.seed_sidebar_past);
            w.apply(
                Update::Sessions {
                    sessions: vec![history, session_info("later", None)],
                },
                cx,
            );
            assert_eq!(w.sidebar_closed_sessions, HashSet::from(["prior".into()]));
            assert!(w.snapshot(window, cx).unwrap().sidebar_past_persisted);
            cx.notify();
        });
        vcx.run_until_parked();
        workspace.read_with(vcx, |w, _| {
            let ids = w
                .sidebar_session_layout
                .iter()
                .map(|row| row.session_id.as_str())
                .collect::<Vec<_>>();
            assert!(
                ids.contains(&"prior"),
                "recovered chat must be clickable: {ids:?}"
            );
            assert!(!ids.contains(&"later"));
        });
    }

    #[gpui::test]
    fn auxiliary_windows_never_reseed_primary_history(cx: &mut gpui::TestAppContext) {
        let (workspace, vcx) =
            cx.add_window_view(|_, cx| Workspace::for_test(learning::Coach::new(), cx));
        workspace.update_in(vcx, |w, window, cx| {
            for arg in ["--single-panel", "--resume", "--no-sidebar", "--workspace"] {
                w.launch.args = vec![arg.into()];
                let mut snapshot = w.snapshot(window, cx).unwrap();
                snapshot.sidebar_past_persisted = false;
                w.apply_snapshot(snapshot, cx);
                assert!(!w.seed_sidebar_past, "{arg}");
            }
        });
    }

    #[test]
    fn startup_history_prioritizes_pins_then_recent_closed_threads() {
        use super::super::tests::session_info;
        let sessions = (0..50)
            .map(|i| {
                let mut s = session_info(&format!("chat-{i}"), None);
                s.saved = i == 0;
                s.updated_at_ms = Some(i);
                s
            })
            .collect::<Vec<_>>();
        let ids = sidebar_past_seed(&sessions, &HashSet::from(["chat-49"]));
        assert_eq!(ids.len(), SIDEBAR_PAST_SEED);
        assert_eq!(&ids[..3], ["chat-0", "chat-48", "chat-47"]);
        assert!(!ids.contains(&"chat-1".into()));
    }

    #[gpui::test]
    fn past_sessions_survive_reload_and_window_recovery(cx: &mut gpui::TestAppContext) {
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut workspace = Workspace::for_test(learning::Coach::new(), cx);
            workspace
                .sidebar_closed_sessions
                .insert("closed-here".into());
            workspace
        });
        workspace.update_in(vcx, |workspace, window, cx| {
            let reload = workspace.snapshot_for_reload(window, cx).unwrap();
            let reload = WorkspaceSnapshot::decode(&reload.encode().unwrap()).unwrap();
            assert_eq!(
                reload.sidebar_closed_sessions,
                workspace.sidebar_closed_sessions
            );
            let recovered = workspace.snapshot(window, cx).unwrap();
            let recovered = WorkspaceSnapshot::decode(&recovered.encode().unwrap()).unwrap();
            assert!(recovered.sidebar_closed_sessions.contains("closed-here"));
            workspace.apply_snapshot(reload, cx);
            assert!(workspace.sidebar_closed_sessions.contains("closed-here"));
            assert!(!workspace.seed_sidebar_past);
            // Snapshots from older releases dropped Past on restart. Reseed it.
            let mut legacy = recovered;
            legacy.sidebar_closed_sessions.clear();
            legacy.sidebar_past_persisted = false;
            workspace.apply_snapshot(legacy, cx);
            assert!(workspace.seed_sidebar_past);
        });
    }
}

#[cfg(test)]
mod interaction_tests {
    use super::*;

    fn exercise_sidebar(cx: &mut gpui::TestAppContext, mode: crate::config::LayoutMode) {
        cx.update(crate::bind_workspace_keys);
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut w = Workspace::for_test(learning::Coach::new(), cx);
            w.layout_mode = mode;
            for id in ["first", "second", "third", "fourth"] {
                w.push_test_panel(id, cx);
                w.sessions.push(jcode_sdk::SessionInfo {
                    user_connected: false,
                    session_id: id.into(),
                    working_dir: None,
                    title: Some(id.into()),
                    status: "idle".into(),
                    transcript_bytes: None,
                    saved: false,
                    updated_at_ms: None,
                    last_active_at_ms: None,
                    archived: false,
                    archived_at_ms: None,
                    save_label: None,
                    parent_session_id: None,
                    agent_label: None,
                    swarm_status: None,
                    edit_stats: None,
                });
            }
            w
        });
        vcx.run_until_parked();
        let first = vcx.debug_bounds("sidebar-session-0").unwrap();
        vcx.simulate_click(first.center(), gpui::Modifiers::default());
        vcx.run_until_parked();
        let third = vcx.debug_bounds("sidebar-session-2").unwrap();
        vcx.simulate_click(
            third.center(),
            gpui::Modifiers {
                shift: true,
                ..Default::default()
            },
        );
        vcx.run_until_parked();
        workspace.read_with(vcx, |w, cx| {
            assert_eq!(w.sidebar_selection.ids.len(), 3);
            assert_eq!(
                w.slots[w.active].panel.read(cx).session_id,
                "first",
                "range selection must not navigate"
            );
        });
        let close = vcx.debug_bounds("sidebar-close-selected").unwrap();
        vcx.simulate_click(close.center(), gpui::Modifiers::default());
        vcx.run_until_parked();
        workspace.read_with(vcx, |w, cx| {
            let live = w
                .slots
                .iter()
                .filter(|s| !s.closing)
                .map(|s| s.panel.read(cx).session_id.clone())
                .collect::<Vec<_>>();
            assert_eq!(live, ["fourth"]);
            assert!(w.sidebar_selection.ids.is_empty());
            assert_eq!(w.sessions.len(), 4, "closing must preserve session history");
            assert_eq!(
                w.sidebar_closed_sessions,
                ["first", "second", "third"].map(String::from).into()
            );
        });
        // Past rows appear after the closing panels finish fading out.
        workspace.update_in(vcx, |w, window, cx| {
            w.remove_finished_closing_panels(Instant::now() + Duration::from_secs(1), window, cx);
            cx.notify();
        });
        vcx.run_until_parked();
        workspace.read_with(vcx, |w, _| {
            for id in ["first", "second", "third"] {
                let row = w
                    .sidebar_session_layout
                    .iter()
                    .find(|row| row.session_id == id);
                assert!(
                    row.is_some_and(|row| !row.open),
                    "closed session must remain as Past"
                );
            }
        });
        // The inline close must not bubble into the row and reopen the panel.
        let row = vcx.debug_bounds("sidebar-session-0").unwrap();
        vcx.simulate_mouse_move(row.center(), None, gpui::Modifiers::default());
        vcx.run_until_parked();
        let close = vcx.debug_bounds("sidebar-close-0").unwrap();
        vcx.simulate_click(close.center(), gpui::Modifiers::default());
        vcx.run_until_parked();
        workspace.read_with(vcx, |w, _| assert!(w.slots.iter().all(|s| s.closing)));
    }

    #[gpui::test]
    fn shift_click_and_bulk_close_folder_sidebar(cx: &mut gpui::TestAppContext) {
        exercise_sidebar(cx, crate::config::LayoutMode::FolderTabs);
    }

    #[gpui::test]
    fn shift_click_and_bulk_close_normal_sidebar(cx: &mut gpui::TestAppContext) {
        exercise_sidebar(cx, crate::config::LayoutMode::Normal);
    }

    #[gpui::test]
    fn closing_selection_across_rows_preserves_unselected_focus(cx: &mut gpui::TestAppContext) {
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut w = Workspace::for_test(learning::Coach::new(), cx);
            for id in ["keep", "close-a", "close-b"] {
                w.push_test_panel(id, cx);
            }
            w.slots[2].row = 1;
            w
        });
        vcx.update(|window, cx| {
            workspace.update(cx, |w, cx| {
                w.set_active(0, cx);
                w.close_sidebar_sessions(vec!["close-a".into(), "close-b".into()], window, cx);
                assert_eq!(w.active, 0);
                assert_eq!(w.active_row, 0);
                assert!(!w.slots[0].closing);
                assert!(w.slots[1].closing && w.slots[2].closing);
            })
        });
    }
}
