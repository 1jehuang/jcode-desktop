//! Keep unsent prompts in the panel snapshot until attachment is ready. Prompts
//! explicitly queued by Ctrl+Enter also wait for the current turn to finish.
use super::*;

#[path = "panel_auto_poke.rs"]
mod auto_poke;
pub(in crate::panel) use auto_poke::{PokeCommand, auto_poke_notice_text, parse_poke_command};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PromptQueue {
    // Never resume automatic work merely by restoring a window.
    #[serde(skip)]
    auto_poke: auto_poke::AutoPoke,
    prompts: Vec<QueuedPrompt>,
    #[serde(default)]
    pub(super) paused: bool,
    // Retry state must not survive a window restore or a user stop.
    #[serde(skip)]
    resume_after_retry: bool,
    #[serde(default)]
    pub(super) waiting_for_connection: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct QueuedPrompt {
    content: String,
    images: Vec<(String, String)>,
}

impl Panel {
    pub(crate) fn has_queued_prompts(&self) -> bool {
        !self.prompt_queue.prompts.is_empty()
    }

    fn prompt_session_ready(&self) -> bool {
        !self.is_pending_session() && self.history_loaded()
    }

    pub(super) fn pause_queue_for_stop(&mut self) {
        self.prompt_queue.paused = true;
        self.prompt_queue.resume_after_retry = false;
        // Keep the session's /poke on|off choice; only end this cycle.
        self.prompt_queue.auto_poke.stop();
    }

    /// Replace a missing/evicted runtime session in place with a pending draft
    /// while preserving focus, composer text, attachments, and unaccepted sends.
    pub(crate) fn heal_missing_session(
        &mut self,
        request_id: String,
        working_dir: Option<String>,
        cx: &mut Context<Self>,
    ) -> String {
        let mut pending_indices: Vec<usize> = self.pending_users.drain(..).collect();
        self.local_echoes.clear();
        pending_indices.sort_unstable();
        pending_indices.dedup();
        let pending_set: HashSet<usize> = pending_indices.iter().copied().collect();

        let mut remove = HashSet::new();
        let mut rescued = Vec::new();
        for user_index in pending_indices {
            let Some(Item::User(content)) = self.items.get(user_index) else {
                continue;
            };
            remove.insert(user_index);
            let mut images = Vec::new();
            let mut next = user_index + 1;
            while !pending_set.contains(&next) {
                match self.items.get(next) {
                    Some(Item::Image(image))
                        if image.source == jcode_sdk::RenderedImageSource::UserInput =>
                    {
                        images.push((image.media_type.clone(), image.data.clone()));
                        remove.insert(next);
                        next += 1;
                    }
                    _ => break,
                }
            }
            rescued.push(QueuedPrompt {
                content: content.clone(),
                images,
            });
        }
        for (index, item) in self.items.iter().enumerate() {
            if matches!(item, Item::Stopped(notice) if notice.provisional) {
                remove.insert(index);
            }
        }
        if !remove.is_empty() {
            let old_items = std::mem::take(&mut *self.items);
            let mut new_items = Vec::with_capacity(old_items.len().saturating_sub(remove.len()));
            let mut remap = HashMap::new();
            for (old_index, item) in old_items.into_iter().enumerate() {
                if !remove.contains(&old_index) {
                    let new_index = new_items.len();
                    remap.insert(old_index, new_index);
                    new_items.push(item);
                }
            }
            *self.items = new_items;
            self.accepted_users = std::mem::take(&mut self.accepted_users)
                .into_iter()
                .filter_map(|(old_index, at)| remap.get(&old_index).map(|&idx| (idx, at)))
                .collect();
            self.transcript_measurements.dirty = true;
        }
        if !rescued.is_empty() {
            rescued.append(&mut self.prompt_queue.prompts);
            self.prompt_queue.prompts = rescued;
        }
        if !self.prompt_queue.prompts.is_empty() {
            self.prompt_queue.waiting_for_connection = true;
            self.prompt_queue.paused = false;
            self.prompt_queue.resume_after_retry = false;
        }
        let previous = std::mem::replace(&mut self.session_id, request_id);
        if let Some(dir) = working_dir {
            self.working_dir = Some(dir);
        }
        self.finish_response();
        self.status = "Starting fresh session…".into();
        self.history_loaded = false;
        self.reconnect_response = None;
        self.restored_transcript = false;
        self.provisional_items = 0;
        self.provisional_task = None;
        self.awaiting_persisted = false;
        // Never carry an old runtime's generated ID into a replacement tab.
        if custom_session_title(&previous, self.title.as_ref()).is_none() {
            self.title = "New session".into();
        }
        self.input
            .update(cx, |input, cx| input.set_pending_session(true, cx));
        cx.notify();
        previous
    }

    pub(crate) fn submit_or_queue(
        &mut self,
        content: String,
        images: Vec<(String, String)>,
        queued: bool,
        cx: &mut Context<Self>,
    ) {
        let waiting_for_history = !self.prompt_session_ready();
        if waiting_for_history
            || self.prompt_queue.waiting_for_connection
            || (queued && (self.activity_active() || !self.pending_users.is_empty()))
        {
            self.prompt_queue.waiting_for_connection |= waiting_for_history;
            self.prompt_queue
                .prompts
                .push(QueuedPrompt { content, images });
            self.prompt_queue.paused = false;
            self.send_queued_prompts(cx);
        } else {
            self.send_composer_prompt(content, images, cx);
        }
        cx.notify();
    }

    fn send_composer_prompt(
        &mut self,
        content: String,
        images: Vec<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        self.prompt_queue.paused = false;
        self.prompt_queue.auto_poke.start(self.items.len());
        self.send_prompt(content, images, cx);
    }

    fn send_prompt(
        &mut self,
        content: String,
        images: Vec<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        // An explicit new user boundary supersedes any unconfirmed answer
        // from the previous attachment. It must not land under the new echo.
        self.reconnect_response = None;
        let client_id = jcode_base::id::new_id("desktop");
        self.bridge.send(Command::Send {
            session_id: self.session_id.clone(),
            client_id: Some(client_id.clone()),
            content: content.clone(),
            images: images.clone(),
        });
        if !self.items.iter().any(|item| matches!(item, Item::User(_)))
            && custom_session_title(&self.session_id, self.title.as_ref()).is_none()
            && let Some(title) = first_prompt_title(&super::voice::tag::strip(&content).0)
        {
            self.title = title.into();
        }
        if let Some(layout) = &mut self.startup_layout {
            layout.committed = true;
        }
        let index = self.items.len();
        self.items.push(Item::User(content));
        self.items.extend(
            images.into_iter().map(|(media_type, data)| {
                Item::Image(TranscriptImage::new(media_type, data, None))
            }),
        );
        self.pending_users.push_back(index);
        self.local_echoes.insert(client_id, index);
        crate::sounds::play(crate::sounds::Cue::Sent, cx);
        self.stick_to_bottom = true;
        self.transcript_list.scroll_to_end();
    }

    pub(super) fn observe_prompt_queue(&mut self, event: &ApiEvent, cx: &mut Context<Self>) {
        self.prompt_queue.auto_poke.observe(event);
        match event {
            ApiEvent::Error { .. } | ApiEvent::TurnStopped { .. } => {
                self.prompt_queue.paused = true;
                self.prompt_queue.resume_after_retry = false;
            }
            ApiEvent::ConnectionPhase { phase, .. }
                if activity_state::is_retry_phase(phase) && self.prompt_queue.paused =>
            {
                self.prompt_queue.resume_after_retry = true;
            }
            ApiEvent::MessageAccepted { .. }
            | ApiEvent::TextDelta { .. }
            | ApiEvent::ReasoningDelta { .. }
            | ApiEvent::ToolStart { .. }
                if self.prompt_queue.resume_after_retry =>
            {
                // Resume only once the retry starts, not on the countdown or
                // TurnDone, which also terminates failed attempts. Hidden
                // continuation reminders may stream without MessageAccepted.
                self.prompt_queue.resume_after_retry = false;
                self.prompt_queue.paused = false;
            }
            ApiEvent::ConnectionPhase { phase, .. } if phase.is_empty() => {
                // An abandoned retry must not re-arm the queue on unrelated
                // output arriving later (or after a user's Stop).
                self.prompt_queue.resume_after_retry = false;
            }
            ApiEvent::SessionStatus { status, .. }
                if matches!(status.as_str(), "cancelled" | "canceled") =>
            {
                self.prompt_queue.paused = true;
                self.prompt_queue.resume_after_retry = false;
            }
            ApiEvent::TurnDone { .. } => {
                let panel = cx.weak_entity();
                cx.defer(move |cx| {
                    let _ = panel.update(cx, |this, cx| {
                        this.send_queued_prompts(cx);
                        this.send_auto_poke(cx);
                    });
                });
            }
            ApiEvent::SessionStatus { status, .. } if status == "idle" => {
                let panel = cx.weak_entity();
                cx.defer(move |cx| {
                    let _ = panel.update(cx, |this, cx| this.send_queued_prompts(cx));
                });
            }
            _ => {}
        }
    }

    pub(super) fn send_queued_prompts(&mut self, cx: &mut Context<Self>) {
        if !self.prompt_session_ready() {
            return;
        }
        if self.prompt_queue.prompts.is_empty() {
            self.prompt_queue.waiting_for_connection = false;
            return;
        }
        if self.prompt_queue.paused
            || !(self.status == "idle"
                || (self.prompt_queue.waiting_for_connection && self.status == "connected"))
            || self.activity_active()
            || !self.pending_users.is_empty()
        {
            return;
        }
        if let Some(response) = &self.reconnect_response {
            // Wait for idle to settle a missed answer before the new echo.
            // Identical, already settled history needs no extra idle event.
            let last = self
                .items
                .iter()
                .rev()
                .find(|item| matches!(item, Item::User(_) | Item::Assistant(_)));
            if !matches!(last, Some(Item::Assistant(text)) if *text == response.content) {
                return;
            }
            self.reconcile_reconnect_response();
        }
        // Match the TUI: combine waiting prompts into one follow-up turn, in
        // order, retaining every attachment. Draining atomically also makes a
        // TurnDone followed by idle incapable of sending the same queue twice.
        let prompts = std::mem::take(&mut self.prompt_queue.prompts);
        self.prompt_queue.waiting_for_connection = false;
        let content = prompts
            .iter()
            .map(|p| p.content.as_str())
            .collect::<Vec<_>>()
            .join("\n\n");
        let images = prompts.into_iter().flat_map(|p| p.images).collect();
        self.send_composer_prompt(content, images, cx);
        cx.notify();
    }

    /// Send one queued prompt immediately. During an active turn the harness
    /// delivers it as an urgent steer rather than waiting for the turn to end.
    pub(super) fn send_queued_prompt_now(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.prompt_queue.prompts.len() || !self.prompt_session_ready() {
            return;
        }
        let prompt = self.prompt_queue.prompts.remove(index);
        self.send_prompt(prompt.content, prompt.images, cx);
        cx.notify();
    }

    /// Move one queued prompt back into the composer for editing.
    pub(super) fn recall_queued_prompt(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if index >= self.prompt_queue.prompts.len() {
            return;
        }
        let prompt = self.prompt_queue.prompts.remove(index);
        self.input.update(cx, |input, cx| {
            input.recall_prompt(&prompt.content, prompt.images, cx)
        });
        let focus = self.input.read(cx).focus_handle.clone();
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(super) fn render_prompt_queue(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if self.prompt_queue.prompts.is_empty() {
            return None;
        }
        let theme = Theme::global();
        let background = theme
            .prompt_background(0)
            .blend(theme.TEXT_USER.opacity(0.09));
        let sent = self
            .transcript_derived
            .as_ref()
            .map_or(0, |derived| derived.prompt_rows.len());
        let connecting = !self.prompt_session_ready() || self.prompt_queue.waiting_for_connection;
        Some(
            div()
                .id("prompt-queue")
                .debug_selector(|| "prompt-queue".into())
                .flex_none()
                .flex()
                .flex_col()
                .gap_2()
                .min_w_0()
                .when(connecting && !self.prompt_queue.paused, |el| {
                    el.child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme.TEXT_DIM)
                            .child("Queued · sends when connected"),
                    )
                })
                .child(
                    div()
                        .id("prompt-queue-items")
                        .debug_selector(|| "prompt-queue-items".into())
                        .flex()
                        .flex_col()
                        .gap_1()
                        .max_h(px(144.))
                        .overflow_y_scroll()
                        .children(self.prompt_queue.prompts.iter().enumerate().map(
                            |(index, prompt)| {
                                let number = sent + index + 1;
                                let (visible, _) = super::voice::tag::strip(&prompt.content);
                                let label =
                                    match jcode_desktop_model::prompt_media::attachment_count(
                                        prompt.images.iter().map(|(mime, _)| mime.as_str()),
                                    ) {
                                        None => visible.into_owned(),
                                        Some(count) => format!("{visible} · {count}"),
                                    };
                                let text = gpui::StyledText::new(label);
                                let layout = text.layout().clone();
                                div()
                                    .debug_selector(move || format!("queued-prompt-{index}").into())
                                    .flex()
                                    .flex_none()
                                    .min_w_0()
                                    .items_start()
                                    .gap(px(6.))
                                    .child(
                                        super::prompt::number_badge(number, background)
                                            .debug_selector(move || {
                                                format!("queued-prompt-number-{index}-{number}")
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .px_2()
                                            .py_1()
                                            .line_height(gpui::relative(1.55))
                                            .line_clamp(3)
                                            .text_ellipsis()
                                            .overflow_hidden()
                                            .text_color(theme.TEXT_USER)
                                            .child(crate::prompt_background::wrap(
                                                text.into_any_element(),
                                                layout,
                                                background,
                                            )),
                                    )
                                    .child(queue_action(
                                        "send-queued-prompt",
                                        index,
                                        include_bytes!("../../../assets/icons/arrow-up.svg"),
                                        cx.listener(move |this, _, _, cx| {
                                            this.send_queued_prompt_now(index, cx)
                                        }),
                                    ))
                                    .child(queue_action(
                                        "recall-queued-prompt",
                                        index,
                                        include_bytes!("../../../assets/icons/arrow-down.svg"),
                                        cx.listener(move |this, _, window, cx| {
                                            this.recall_queued_prompt(index, window, cx)
                                        }),
                                    ))
                            },
                        )),
                )
                .when(self.prompt_queue.paused, |el| {
                    el.child(
                        div()
                            .id("resume-prompt-queue")
                            .cursor_pointer()
                            .self_start()
                            .rounded_full()
                            .bg(theme.QUOTE_BG)
                            .px_2()
                            .py_1()
                            .text_size(px(12.))
                            .child("Queue paused · Resume queue")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.prompt_queue.paused = false;
                                this.send_queued_prompts(cx);
                                cx.notify();
                            })),
                    )
                })
                .into_any_element(),
        )
    }
}

fn queue_action(
    id: &'static str,
    index: usize,
    icon: &'static [u8],
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let theme = Theme::global();
    div()
        .id((id, index))
        .debug_selector(move || format!("{id}-{index}").into())
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(22.))
        .mt(px(3.))
        .rounded_full()
        .cursor_pointer()
        .hover(|el| el.bg(theme.QUOTE_BG))
        .child(
            gpui::svg()
                .data(icon)
                .size(px(13.))
                .text_color(theme.TEXT_DIM),
        )
        .on_click(on_click)
}

#[cfg(test)]
#[path = "panel_queue_tests.rs"]
mod tests;
