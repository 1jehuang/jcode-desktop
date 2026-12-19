//! Failed bootstrap reads must not leave a connected panel without history forever.
//! This budget belongs to one attachment and retries reads only, never prompts.
use jcode_sdk::{ApiEvent, EventStream, HistoryMessage, HistorySnapshot};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

const MAX_RETRIES: u32 = 4;
#[cfg(not(test))]
const RETRY_INTERVAL: Duration = Duration::from_secs(5);
#[cfg(test)]
const RETRY_INTERVAL: Duration = Duration::from_millis(20);

#[derive(Default)]
pub(super) struct HistoryRecovery {
    next: Option<Instant>,
    retries: u32,
    // The flag suppresses *rendering* only. A covered prompt still starts a
    // turn and supersedes an automatic retry on this connection.
    buffered: VecDeque<(ApiEvent, bool)>,
}

impl HistoryRecovery {
    pub(super) fn load(
        &mut self,
        client: &jcode_sdk::JcodeClient,
        events: &EventStream,
        real_id: &str,
        session_id: &str,
        updates: &super::UpdateSender,
    ) {
        match events.history_snapshot(client, real_id) {
            Ok(HistorySnapshot {
                messages,
                images,
                preceding,
            }) => {
                self.loaded();
                self.buffered = reconcile(real_id, &messages, preceding);
                let _ = updates.send(super::Update::History {
                    session_id: session_id.to_owned(),
                    messages,
                    images,
                });
            }
            Err(error) => {
                eprintln!("jcode desktop: session {session_id} history read failed: {error}");
                if self.failed(Instant::now()) {
                    let _ = updates.send(super::Update::CommandFailed {
                        session_id: session_id.to_owned(),
                        reason: format!(
                            "Could not load conversation history after repeated attempts. Close and reopen this panel to retry. Live updates remain connected. {error}"
                        ),
                    });
                }
            }
        }
    }

    pub(super) fn has_buffered(&self) -> bool {
        !self.buffered.is_empty()
    }

    pub(super) fn next_event(
        &mut self,
        events: &EventStream,
        timeout: Duration,
    ) -> Option<(ApiEvent, bool)> {
        self.buffered
            .pop_front()
            .or_else(|| events.next_timeout(timeout).map(|event| (event, false)))
    }

    pub(super) fn due(&mut self, now: Instant) -> bool {
        if self.next.is_some_and(|next| now >= next) {
            self.next = None;
            self.retries += 1;
            true
        } else {
            false
        }
    }

    /// Return true once, when the initial read plus all retries have failed.
    pub(super) fn failed(&mut self, now: Instant) -> bool {
        if self.retries >= MAX_RETRIES {
            self.next = None;
            true
        } else {
            self.next = Some(now + RETRY_INTERVAL);
            false
        }
    }

    pub(super) fn loaded(&mut self) {
        self.next = None;
    }
}

// Only compare the unread prefix that preceded this exact reply. A busy
// daemon can serve an older persisted snapshot, so never discard the whole
// buffer or suppress a later equal prompt by comparing with the last row.
fn reconcile(
    real_id: &str,
    messages: &[HistoryMessage],
    preceding: Vec<ApiEvent>,
) -> VecDeque<(ApiEvent, bool)> {
    let mut events: Vec<_> = preceding
        .into_iter()
        .filter(|event| super::event_session_id(event).is_none_or(|id| id == real_id))
        .map(|event| (event, false))
        .collect();
    let prompts: Vec<_> = events
        .iter()
        .enumerate()
        .filter_map(|(i, (event, _))| {
            let text = match event {
                ApiEvent::PeerUserMessage { content, .. } => content,
                ApiEvent::SoftInterruptInjected {
                    content: Some(content),
                    display_role,
                    ..
                } if jcode_sdk::api::transcript::confirms_input(display_role.as_deref()) => content,
                _ => return None,
            };
            Some((i, text.as_str()))
        })
        .collect();
    if prompts.is_empty() {
        return events.into();
    }
    let mut tail: Vec<_> = messages
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, m)| m.role == "user")
        .take(prompts.len())
        .collect();
    tail.reverse();
    let overlap = (1..=tail.len())
        .rev()
        .find(|&n| {
            tail[tail.len() - n..]
                .iter()
                .zip(&prompts)
                .all(|((_, m), (_, text))| m.content == *text)
        })
        .unwrap_or(0);
    let boundaries: Vec<_> = prompts.into_iter().map(|(i, _)| i).collect();
    for (n, &(message, _)) in tail[tail.len() - overlap..].iter().enumerate() {
        let start = boundaries[n];
        let end = boundaries.get(n + 1).copied().unwrap_or(events.len());
        events[start].1 = true;
        // A completed reply can arrive in many chunks during the read.
        // Keep partial output and control/tool events in stream order.
        let deltas: String = events[start + 1..end]
            .iter()
            .filter_map(|(event, _)| match event {
                ApiEvent::TextDelta { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        if !deltas.is_empty()
            && messages[message + 1..]
                .iter()
                .take_while(|m| m.role != "user")
                .any(|m| m.role == "assistant" && m.content == deltas)
        {
            for (event, covered) in &mut events[start + 1..end] {
                *covered = matches!(event, ApiEvent::TextDelta { .. });
            }
        }
    }
    events.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_busy_history_covers_only_the_matching_prefix() {
        let peer = |text: &str| ApiEvent::PeerUserMessage {
            session_id: "s".into(),
            content: text.into(),
        };
        let steer = ApiEvent::SoftInterruptInjected {
            session_id: "s".into(),
            point: "B".into(),
            content: Some("one".into()),
            client_ids: vec![],
            display_role: None,
            tools_skipped: None,
        };
        let prompt = HistoryMessage {
            role: "user".into(),
            content: "one".into(),
            tool: None,
            response_stats: None,
        };
        let mut buf = reconcile("s", &[prompt], vec![steer, peer("two"), peer("one")]);
        assert!(buf.pop_front().unwrap().1);
        assert!(buf.into_iter().all(|(_, covered)| !covered));
        let buf = reconcile("s", &[], vec![peer("one"), peer("one")]);
        assert_eq!(buf.len(), 2);
        assert!(buf.into_iter().all(|(_, covered)| !covered));
    }

    #[test]
    fn failed_history_reads_retry_at_a_bounded_rate_then_stop() {
        let mut recovery = HistoryRecovery::default();
        let mut now = Instant::now();
        assert!(!recovery.due(now));
        assert!(!recovery.failed(now));
        for attempt in 1..=MAX_RETRIES {
            assert!(!recovery.due(now));
            assert!(!recovery.due(now + RETRY_INTERVAL / 2));
            now += RETRY_INTERVAL;
            assert!(recovery.due(now));
            assert!(!recovery.due(now));
            assert_eq!(recovery.failed(now), attempt == MAX_RETRIES);
        }
        assert!(!recovery.due(now + Duration::from_secs(3600)));
    }

    #[test]
    fn loaded_cancels_the_watchdog_and_new_attachment_gets_a_fresh_budget() {
        let now = Instant::now();
        let mut recovery = HistoryRecovery::default();
        assert!(!recovery.failed(now));
        recovery.loaded();
        assert!(!recovery.due(now + Duration::from_secs(3600)));
        let mut reattached = HistoryRecovery::default();
        assert!(!reattached.failed(now));
        assert!(reattached.due(now + RETRY_INTERVAL));
    }
}
