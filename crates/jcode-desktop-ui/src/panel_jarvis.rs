//! Jarvis mode: hands-free conversation with a chat panel's agent.
//!
//! While enabled, the microphone listens continuously. Speech is segmented
//! locally, and only utterances the Jev gate judges to be directed at the
//! assistant are transcribed into requests. When the agent's turn ends, its
//! reply is read aloud, and the microphone is suppressed during playback so
//! the reply cannot become a new request.
use super::*;
use jcode_voice::continuous::{
    ContinuousConfig, ContinuousEvent, ContinuousRecording, VoiceState as Heard,
};
use jcode_voice::speech::SpeechPlayer;
use std::sync::atomic::AtomicBool;

gpui::actions!(panel_jarvis, [ToggleJarvis]);

pub(crate) fn bind_keys(cx: &mut gpui::App) {
    cx.bind_keys([gpui::KeyBinding::new(
        "ctrl-shift-j",
        ToggleJarvis,
        Some("ChatPanel"),
    )]);
}

/// Spoken replies are a short summary, not a full read-out of code or logs.
const MAX_SPOKEN_CHARS: usize = 600;
/// Give up waiting for a turn that never visibly started.
const START_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Default)]
pub(super) struct JarvisState {
    session: Option<Session>,
}

struct Session {
    recording: ContinuousRecording,
    speech: Option<SpeechPlayer>,
    heard: Option<Heard>,
    caption: String,
    error: Option<String>,
    /// Early trigger waiting for the finished utterance.
    provisional: Option<u64>,
    reply: Option<Reply>,
    level: f32,
    _timer: Task<()>,
}

/// A sent request whose assistant answer will be spoken.
struct Reply {
    items_before: usize,
    sent: Instant,
    seen_busy: bool,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.recording.stop();
        if let Some(speech) = &self.speech {
            speech.cancel();
        }
    }
}

/// Accepted payloads are a JSON envelope. Returns the trigger and whether the
/// user is still speaking (early trigger awaiting a Continuation).
pub(crate) fn envelope(text: &str) -> Option<(String, bool)> {
    #[derive(serde::Deserialize)]
    struct Envelope {
        trigger: String,
        #[serde(default)]
        still_speaking: bool,
    }
    let parsed: Envelope = serde_json::from_str(text).ok()?;
    let trigger = parsed.trigger.trim();
    (!trigger.is_empty()).then(|| (trigger.to_owned(), parsed.still_speaking))
}

/// Plain speakable text: fenced code, inline markup and links are dropped,
/// then the result is cut at a sentence boundary near `MAX_SPOKEN_CHARS`.
pub(crate) fn speakable(markdown: &str) -> String {
    let mut out = String::new();
    let mut fenced = false;
    let mut skipped_code = false;
    for line in markdown.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            skipped_code = true;
            continue;
        }
        if fenced || trimmed.starts_with('|') {
            continue;
        }
        let line = trimmed
            .trim_start_matches('#')
            .trim_start_matches("> ")
            .trim_start_matches("- ")
            .trim_start_matches("* ");
        let mut clean = String::with_capacity(line.len());
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '`' | '*' | '_' | '~' => {}
                '[' => {
                    // Keep link text, drop the target.
                    let label: String = chars.by_ref().take_while(|c| *c != ']').collect();
                    clean.push_str(&label);
                    if chars.peek() == Some(&'(') {
                        for c in chars.by_ref() {
                            if c == ')' {
                                break;
                            }
                        }
                    }
                }
                _ => clean.push(c),
            }
        }
        let clean = clean.trim();
        if !clean.is_empty() {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(clean);
        }
    }
    if out.trim().is_empty() && skipped_code {
        return "Done. The details are on screen.".into();
    }
    if out.chars().count() <= MAX_SPOKEN_CHARS {
        return out;
    }
    let cut: String = out.chars().take(MAX_SPOKEN_CHARS).collect();
    match cut.rfind(['.', '!', '?']) {
        Some(end) if end > MAX_SPOKEN_CHARS / 3 => {
            format!("{} The rest is on screen.", &cut[..=end])
        }
        _ => format!("{cut}… The rest is on screen."),
    }
}

fn speech_player() -> Option<SpeechPlayer> {
    let config = &jcode_base::config::config().jarvis.speech;
    let player = match config.endpoint.as_deref() {
        Some(endpoint) => {
            let key = config
                .api_key_env
                .as_ref()
                .and_then(|name| std::env::var(name).ok());
            SpeechPlayer::with_http(endpoint, &config.model, &config.voice, key)
        }
        None => SpeechPlayer::new(),
    };
    player
        .map_err(|error| eprintln!("jarvis: speech unavailable: {error}"))
        .ok()
}

impl Panel {
    pub(crate) fn jarvis_active(&self) -> bool {
        self.jarvis.session.is_some()
    }

    pub(crate) fn toggle_jarvis(&mut self, cx: &mut Context<Self>) {
        if self.jarvis.session.take().is_some() {
            cx.notify();
            return;
        }
        self.start_jarvis(cx);
    }

    fn start_jarvis(&mut self, cx: &mut Context<Self>) {
        if !self.supports_voice() {
            self.items
                .push(Item::Error("Jarvis mode needs a chat session.".into()));
            cx.notify();
            return;
        }
        if self.preview_state.is_some() || crate::harness::screenshot_mode() {
            self.items.push(Item::Error(
                "Microphone access is disabled in offline previews.".into(),
            ));
            cx.notify();
            return;
        }
        if self.voice_active() {
            return;
        }
        let Some(key) = jcode_voice::nari_api_key() else {
            self.items.push(Item::Error(
                "Jarvis mode needs Nari speech recognition. Sign in to Nari in Accounts first."
                    .into(),
            ));
            cx.notify();
            return;
        };
        let listening = &jcode_base::config::config().jarvis.listening;
        let config = ContinuousConfig {
            require_jev: false,
            action_probability: listening.action_probability.clamp(0.5, 1.0),
            live_action_probability: None,
            warm_nari: listening.warm_nari,
        };
        let recording = match ContinuousRecording::start_auto(
            Arc::new(AtomicBool::new(false)),
            &key,
            &jcode_base::config::config().dictation.recorder,
            config,
        ) {
            Ok(recording) => recording,
            Err(error) => {
                self.items
                    .push(Item::Error(format!("Jarvis could not start: {error}")));
                cx.notify();
                return;
            }
        };
        let timer = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                let alive = this
                    .update(cx, |panel, cx| panel.tick_jarvis(cx))
                    .unwrap_or(false);
                if !alive {
                    break;
                }
            }
        });
        self.jarvis.session = Some(Session {
            recording,
            speech: speech_player(),
            heard: None,
            caption: String::new(),
            error: None,
            provisional: None,
            reply: None,
            level: 0.,
            _timer: timer,
        });
        eprintln!("jarvis: started");
        cx.notify();
    }

    /// Returns false once Jarvis is off, ending the timer.
    fn tick_jarvis(&mut self, cx: &mut Context<Self>) -> bool {
        let busy = self.is_busy();
        let items_len = self.items.len();
        let Some(session) = self.jarvis.session.as_mut() else {
            return false;
        };
        let speaking = session.speech.as_ref().is_some_and(|s| !s.is_idle());
        // Never hear our own reply, and do not stack requests on a busy turn.
        session.recording.set_suppressed(speaking);
        session.level = session.recording.audio_level();
        let mut send = None;
        let mut stopped = false;
        for _ in 0..32 {
            let Some(event) = session.recording.try_event() else {
                break;
            };
            match event {
                ContinuousEvent::State(state) => session.heard = Some(state),
                ContinuousEvent::Level(level) => session.level = level,
                ContinuousEvent::Caption { text, .. } => session.caption = text,
                ContinuousEvent::CaptionScore { .. } | ContinuousEvent::Rejected(_) => {}
                ContinuousEvent::Transcript { id, text } => match envelope(&text) {
                    Some((_, true)) => session.provisional = Some(id),
                    Some((trigger, false)) => send = Some(trigger),
                    None => {}
                },
                ContinuousEvent::Continuation { id, text } => {
                    if session.provisional.take() == Some(id) && !text.trim().is_empty() {
                        send = Some(text);
                    }
                }
                ContinuousEvent::Recovering { error, delay } => {
                    session.error = Some(format!(
                        "{error}. Retrying in {}s.",
                        delay.as_secs().max(1)
                    ));
                }
                ContinuousEvent::Error(error) => session.error = Some(error.to_string()),
                ContinuousEvent::Stopped => stopped = true,
            }
        }
        if let Some(reply) = session.reply.as_mut() {
            reply.seen_busy |= busy;
            let finished = reply.seen_busy && !busy;
            let abandoned = !reply.seen_busy && reply.sent.elapsed() > START_TIMEOUT;
            if finished || abandoned {
                let from = reply.items_before.min(items_len);
                session.reply = None;
                let answer = self.items[from..]
                    .iter()
                    .filter_map(|item| match item {
                        Item::Assistant(text) => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n");
                let spoken = speakable(&answer);
                let session = self.jarvis.session.as_mut().expect("session checked");
                if let (Some(player), false) = (&session.speech, spoken.trim().is_empty()) {
                    session.recording.set_suppressed(true);
                    if let Err(error) = player.enqueue(&spoken) {
                        session.error = Some(error.to_string());
                    }
                }
            }
        }
        if let Some(text) = send {
            let session = self.jarvis.session.as_mut().expect("session checked");
            // Barge-in: a new request interrupts any reply being read.
            if let Some(player) = &session.speech {
                player.cancel();
            }
            session.caption.clear();
            session.error = None;
            session.reply = Some(Reply {
                items_before: items_len,
                sent: Instant::now(),
                seen_busy: false,
            });
            eprintln!("jarvis: sending {} chars", text.chars().count());
            self.stick_to_bottom = true;
            self.submit_or_queue(voice::tag::wrap(text.trim()), Vec::new(), false, cx);
        }
        if stopped {
            let error = self
                .jarvis
                .session
                .take()
                .and_then(|session| session.error.clone());
            self.items.push(Item::Error(format!(
                "Jarvis stopped listening{}",
                error.map_or(".".into(), |e| format!(": {e}"))
            )));
            cx.notify();
            return false;
        }
        cx.notify();
        true
    }

    /// Pill above the composer while Jarvis is on. Clicking it turns Jarvis off.
    pub(super) fn render_jarvis_pill(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let session = self.jarvis.session.as_ref()?;
        let theme = Theme::global();
        let speaking = session.speech.as_ref().is_some_and(|s| !s.is_idle());
        let (status, color) = if let Some(error) = &session.error {
            (error.clone(), theme.ERROR)
        } else if speaking {
            ("Jarvis speaking".into(), theme.ACCENT)
        } else if session.reply.is_some() {
            ("Jarvis working".into(), theme.ACCENT)
        } else {
            match session.heard {
                None | Some(Heard::Starting) => ("Jarvis starting…".into(), theme.TEXT_DIM),
                Some(Heard::Speaking) => ("Jarvis hearing you".into(), theme.ACCENT),
                Some(Heard::Transcribing) => ("Jarvis transcribing".into(), theme.ACCENT),
                Some(Heard::Suppressed) => ("Jarvis paused".into(), theme.TEXT_DIM),
                Some(Heard::Listening) => ("Jarvis listening".into(), theme.OK),
            }
        };
        let level = session.level.clamp(0., 1.);
        Some(
            div()
                .id("jarvis-pill")
                .debug_selector(|| "jarvis-pill".into())
                .flex_none()
                .flex()
                .items_center()
                .gap_2()
                .min_w_0()
                .mx_2()
                .px_3()
                .py_1()
                .rounded_full()
                .bg(theme.prompt_background(0))
                .text_size(px(12.))
                .cursor_pointer()
                .on_click(cx.listener(|panel, _, _, cx| panel.toggle_jarvis(cx)))
                .child(div().flex_none().text_color(color).child(status))
                .child(
                    div()
                        .flex_none()
                        .w(px(36.))
                        .h(px(4.))
                        .rounded_full()
                        .bg(theme.ACCENT_DIM)
                        .child(
                            div()
                                .h_full()
                                .rounded_full()
                                .bg(theme.ACCENT)
                                .w(px(36. * level)),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(theme.TEXT_DIM)
                        .child(session.caption.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .text_color(theme.TEXT_FAINT)
                        .child("Ctrl+Shift+J to stop"),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_extracts_trigger_and_provisional_flag() {
        assert_eq!(
            envelope(r#"{"background_transcript":[],"trigger":" open the logs "}"#),
            Some(("open the logs".into(), false))
        );
        assert_eq!(
            envelope(r#"{"background_transcript":["x"],"trigger":"run","still_speaking":true}"#),
            Some(("run".into(), true))
        );
        assert_eq!(envelope("plain text"), None);
        assert_eq!(envelope(r#"{"trigger":"  "}"#), None);
    }

    #[test]
    fn speakable_drops_code_and_markup() {
        let text = "## Result\nThe **build** passed. See [docs](https://x.y).\n```rust\nfn main() {}\n```\n- `cargo` ok";
        assert_eq!(speakable(text), "Result The build passed. See docs. cargo ok");
        assert_eq!(speakable("```\ncode\n```"), "Done. The details are on screen.");
    }

    #[test]
    fn speakable_truncates_long_replies_at_a_sentence() {
        let long = "This is a sentence. ".repeat(80);
        let spoken = speakable(&long);
        assert!(spoken.ends_with("The rest is on screen."));
        assert!(spoken.chars().count() < MAX_SPOKEN_CHARS + 40);
    }
}
