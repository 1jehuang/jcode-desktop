//! Automatic self-healing when the runtime reports `unknown_session`.
//!
//! Empty unpersisted sessions disappear across non-graceful daemon restarts or
//! expired reload handoffs, and session files can be removed externally.
//! Instead of wedging the panel in an infinite "Connection lost. Reconnecting…"
//! loop, replace the missing session in place with a fresh session while
//! preserving focus, working directory, composer draft, collection membership,
//! and any unaccepted user prompts.
use super::*;

impl Workspace {
    pub(super) fn heal_missing_session(&mut self, session_id: &str, cx: &mut Context<Self>) {
        self.set_cloud_transport_connected(session_id, false);
        self.sessions.retain(|s| s.session_id != session_id);
        let collection_id = self
            .collections
            .store
            .collection_of(session_id)
            .map(|collection| collection.id.clone());

        let matching: Vec<Entity<Panel>> = self
            .slots
            .iter()
            .filter(|slot| {
                !slot.closing && {
                    let panel = slot.panel.read(cx);
                    panel.session_id == session_id
                        && !panel.is_pending_session()
                        && !panel.is_side_document()
                }
            })
            .map(|slot| slot.panel.clone())
            .collect();

        if !Panel::is_pending_session_id(session_id) {
            self.bridge.send(Command::Unwatch {
                session_id: session_id.to_owned(),
            });
        }

        for panel in matching {
            let remote_host = harness::remote_host(session_id);
            let (request_id, working_dir) = if let Some(host) = remote_host.as_deref() {
                let host = remotes::new_session_host(host);
                (
                    pending::next_remote_draft_id(host),
                    panel.read(cx).working_dir.clone(),
                )
            } else {
                (
                    pending::next_draft_id(),
                    panel
                        .read(cx)
                        .working_dir
                        .clone()
                        .or_else(|| self.default_working_dir()),
                )
            };

            let previous = panel.update(cx, |panel, cx| {
                panel.heal_missing_session(request_id.clone(), working_dir.clone(), cx)
            });

            let mut updated_pending_collection = false;
            for (draft, _) in &mut self.pending_collection_drafts {
                if *draft == previous {
                    draft.clone_from(&request_id);
                    updated_pending_collection = true;
                }
            }
            if !updated_pending_collection && let Some(collection_id) = collection_id.clone() {
                self.pending_collection_drafts
                    .push((request_id.clone(), collection_id));
            }

            if let Some(host) = remote_host {
                let host = remotes::new_session_host(&host).to_owned();
                if remotes::managed_destination(&host) {
                    self.create_remote_draft_session(host, request_id, cx);
                } else {
                    self.bridge.send(Command::CreateRemoteSession {
                        host,
                        working_dir,
                        request_id: Some(request_id),
                    });
                }
            } else {
                self.bridge.send(Command::CreateSession {
                    working_dir,
                    request_id: Some(request_id),
                });
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::Receiver;

    fn setup<'a>(
        cx: &'a mut gpui::TestAppContext,
        session_id: &str,
        working_dir: Option<&str>,
    ) -> (
        Entity<Workspace>,
        &'a mut gpui::VisualTestContext,
        Receiver<Command>,
    ) {
        cx.update(crate::bind_workspace_keys);
        let (bridge, commands) = harness::spawn_recording();
        let session_id = session_id.to_owned();
        let working_dir = working_dir.map(str::to_owned);
        let (workspace, vcx) = cx.add_window_view(|window, cx| {
            let mut workspace = Workspace::for_test(learning::Coach::new(), cx);
            workspace.set_test_bridge(bridge);
            workspace.remotes.default_host = None;
            workspace.push_test_panel(&session_id, cx);
            workspace.slots[0].panel.update(cx, |panel, cx| {
                panel.working_dir = working_dir;
                panel.load_history(Vec::new(), Vec::new(), cx);
            });
            workspace.restore_focus(window, cx);
            workspace
        });
        vcx.run_until_parked();
        while commands.try_recv().is_ok() {}
        (workspace, vcx, commands)
    }

    fn created_session(session_id: &str, working_dir: Option<&str>) -> jcode_sdk::SessionInfo {
        jcode_sdk::SessionInfo {
            user_connected: false,
            session_id: session_id.into(),
            title: None,
            working_dir: working_dir.map(str::to_owned),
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
        }
    }

    #[gpui::test]
    fn missing_local_session_heals_in_place_and_resends_unaccepted_prompt(
        cx: &mut gpui::TestAppContext,
    ) {
        let (workspace, vcx, commands) = setup(
            cx,
            "session_mosquito_dead",
            Some("/home/jeremy/jcode-desktop"),
        );

        // User submits a prompt with an image while the session is dead and sees
        // a provisional disconnect banner before the runtime confirms unknown_session.
        workspace.update(vcx, |w, cx| {
            w.slots[0].panel.update(cx, |panel, cx| {
                panel.submit_or_queue(
                    "hi".into(),
                    vec![("image/png".into(), "iVBORw0KGgo=".into())],
                    false,
                    cx,
                );
                panel.connection_lost("runtime connection closed; reconnecting", cx);
            });
        });
        vcx.run_until_parked();
        while commands.try_recv().is_ok() {}

        // Runtime reports unknown_session -> panel heals into a fresh session.
        workspace.update(vcx, |w, cx| {
            w.apply(
                Update::SessionMissing {
                    session_id: "session_mosquito_dead".into(),
                    reason: "Unknown session 'session_mosquito_dead' or session could not be loaded for attachment: No such file or directory (os error 2)".into(),
                },
                cx,
            );
        });
        vcx.run_until_parked();

        let mut unwatched = false;
        let mut request_id = None;
        let mut created_dir = None;
        while let Ok(command) = commands.try_recv() {
            match command {
                Command::Unwatch { session_id } if session_id == "session_mosquito_dead" => {
                    unwatched = true;
                }
                Command::CreateSession {
                    working_dir,
                    request_id: req,
                } => {
                    created_dir = working_dir;
                    request_id = req;
                }
                _ => {}
            }
        }
        assert!(unwatched, "dead session must be unwatched");
        let request_id = request_id.expect("healing must request a replacement local session");
        assert!(Panel::is_pending_session_id(&request_id));
        assert_eq!(created_dir.as_deref(), Some("/home/jeremy/jcode-desktop"));

        // Provisional disconnect banner and unaccepted local echo were cleaned up.
        workspace.read_with(vcx, |w, cx| {
            let panel = w.slots[0].panel.read(cx);
            assert_eq!(panel.session_id, request_id);
            assert!(
                panel.items.is_empty(),
                "provisional stop notice and unaccepted prompt must be cleared: {:?}",
                *panel.items
            );
            assert!(panel.has_queued_prompts(), "unaccepted prompt must be queued");
        });

        // Replacement session attaches and reports empty history -> rescued prompt auto-sends.
        workspace.update(vcx, |w, cx| {
            w.apply(
                Update::SessionCreated {
                    session: created_session(
                        "session_fresh_healed",
                        Some("/home/jeremy/jcode-desktop"),
                    ),
                    request_id: Some(request_id.clone()),
                },
                cx,
            );
            w.apply(
                Update::SessionConnected {
                    session_id: "session_fresh_healed".into(),
                },
                cx,
            );
            w.apply(
                Update::History {
                    session_id: "session_fresh_healed".into(),
                    messages: Vec::new(),
                    images: Vec::new(),
                },
                cx,
            );
        });
        vcx.run_until_parked();

        let mut resent = None;
        while let Ok(command) = commands.try_recv() {
            if let Command::Send {
                session_id,
                content,
                images,
            } = command
            {
                resent = Some((session_id, content, images));
            }
        }
        let (sent_session, sent_content, sent_images) =
            resent.expect("rescued prompt must auto-send to replacement session");
        assert_eq!(sent_session, "session_fresh_healed");
        assert_eq!(sent_content, "hi");
        assert_eq!(
            sent_images,
            vec![("image/png".to_owned(), "iVBORw0KGgo=".to_owned())]
        );

        workspace.read_with(vcx, |w, cx| {
            let panel = w.slots[0].panel.read(cx);
            assert_eq!(panel.session_id, "session_fresh_healed");
            assert_eq!(panel.status, "connected");
            assert!(
                !panel
                    .items
                    .iter()
                    .any(|item| matches!(item, crate::panel::Item::Stopped(_))),
                "no stale connection-lost notice should remain"
            );
        });
    }

    #[gpui::test]
    fn missing_remote_session_heals_on_same_remote_host(cx: &mut gpui::TestAppContext) {
        let remote_id = "ssh://devbox/session_remote_dead".to_owned();
        let (workspace, vcx, commands) = setup(cx, &remote_id, Some("/srv/app"));

        workspace.update(vcx, |w, cx| {
            w.apply(
                Update::SessionMissing {
                    session_id: remote_id.clone(),
                    reason: "Unknown session 'session_remote_dead'".into(),
                },
                cx,
            );
        });
        vcx.run_until_parked();

        let mut remote_create = None;
        while let Ok(command) = commands.try_recv() {
            if let Command::CreateRemoteSession {
                host,
                working_dir,
                request_id,
            } = command
            {
                remote_create = Some((host, working_dir, request_id));
            }
        }
        let (host, working_dir, request_id) =
            remote_create.expect("remote missing session must create a replacement on same host");
        assert_eq!(host, "devbox");
        assert_eq!(working_dir.as_deref(), Some("/srv/app"));
        let request_id = request_id.expect("remote replacement needs correlated request_id");
        assert_eq!(pending::remote_draft_host(&request_id), Some("devbox"));
    }

    #[gpui::test]
    fn missing_session_with_existing_history_preserves_transcript_and_title(
        cx: &mut gpui::TestAppContext,
    ) {
        let (workspace, vcx, commands) = setup(cx, "session_deleted_disk", Some("/tmp/repo"));

        workspace.update(vcx, |w, cx| {
            w.slots[0].panel.update(cx, |panel, cx| {
                panel.title = "Important debugging thread".into();
                panel.items.push(crate::panel::Item::User("what broke?".into()));
                panel
                    .items
                    .push(crate::panel::Item::Assistant("Here is the root cause.".into()));
                cx.notify();
            });
        });

        workspace.update(vcx, |w, cx| {
            w.apply(
                Update::SessionMissing {
                    session_id: "session_deleted_disk".into(),
                    reason: "Unknown session 'session_deleted_disk'".into(),
                },
                cx,
            );
        });
        vcx.run_until_parked();

        let mut request_id = None;
        while let Ok(command) = commands.try_recv() {
            if let Command::CreateSession {
                request_id: req, ..
            } = command
            {
                request_id = req;
            }
        }
        let request_id = request_id.expect("replacement session requested");

        workspace.update(vcx, |w, cx| {
            w.apply(
                Update::SessionCreated {
                    session: created_session("session_replacement", Some("/tmp/repo")),
                    request_id: Some(request_id),
                },
                cx,
            );
            w.apply(
                Update::History {
                    session_id: "session_replacement".into(),
                    messages: Vec::new(),
                    images: Vec::new(),
                },
                cx,
            );
        });
        vcx.run_until_parked();

        workspace.read_with(vcx, |w, cx| {
            let panel = w.slots[0].panel.read(cx);
            assert_eq!(panel.session_id, "session_replacement");
            assert_eq!(panel.title.as_ref(), "Important debugging thread");
            assert_eq!(panel.items.len(), 2, "visible transcript must not be wiped");
        });
    }
}
