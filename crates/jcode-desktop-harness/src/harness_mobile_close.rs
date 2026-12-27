//! A phone addresses the current local view, not every future use of its ID.
use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug)]
pub struct MobileSessionClose {
    session_id: String,
    expires_at_ms: u64,
    // A sidebar reopen can revive the same GPUI entity before its fade ends.
    // Unwatch revokes that view. A reconnect also replaces its SDK attachment.
    watch: Weak<()>,
    attachment: Weak<()>,
}

impl MobileSessionClose {
    /// Recheck at delivery, not just when the worker read the SDK event.
    pub fn target(&self, bridge: &Bridge) -> Option<&str> {
        let id = self.current_target()?;
        let queue = bridge
            .updates
            .queue
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let watch = queue.watches.get(id)?;
        (Arc::as_ptr(watch) == self.watch.as_ptr()).then_some(id)
    }

    fn current_target(&self) -> Option<&str> {
        let elapsed = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
        self.target_at(elapsed.as_millis().try_into().ok()?)
    }

    fn target_at(&self, now: u64) -> Option<&str> {
        (!self.session_id.trim().is_empty()
            && !self.session_id.contains("://")
            && (1..=15_000).contains(&self.expires_at_ms.saturating_sub(now))
            && self.watch.strong_count() > 0
            && self.attachment.strong_count() > 0)
            .then_some(self.session_id.as_str())
    }
}

fn watch(queue: &std::sync::Mutex<UpdateQueue>, session_id: &str) -> Weak<()> {
    let mut queue = queue.lock().unwrap_or_else(|e| e.into_inner());
    let view = Arc::new(());
    let ticket = Arc::downgrade(&view);
    queue.watches.insert(session_id.to_owned(), view);
    ticket
}

pub(super) fn unwatch(queue: &std::sync::Mutex<UpdateQueue>, session_id: &str) {
    let mut queue = queue.lock().unwrap_or_else(|e| e.into_inner());
    queue.watches.remove(session_id);
}

impl UpdateSender {
    pub(super) fn for_panel(&self, session_id: &str) -> Self {
        let mut sender = self.clone();
        if !remote::is_remote(session_id) {
            sender.watch = watch(&self.queue, session_id);
        }
        sender
    }

    pub(super) fn mobile_close(&self, id: &str, expires_at_ms: u64, attachment: &Arc<()>) {
        let request = MobileSessionClose {
            session_id: id.to_owned(),
            expires_at_ms,
            watch: self.watch.clone(),
            attachment: Arc::downgrade(attachment),
        };
        if request.current_target().is_some() {
            let _ = self.send(Update::MobileSessionClose(request));
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Bridge {
    /// Stand in for a local SDK attachment in runtime-free UI tests.
    pub fn test_mobile_close(&self, id: &str, expires_at_ms: u64) -> Update {
        let mut queue = self.updates.queue.lock().unwrap();
        let watch = Arc::downgrade(queue.watches.entry(id.to_owned()).or_default());
        Update::MobileSessionClose(MobileSessionClose {
            session_id: id.to_owned(),
            expires_at_ms,
            attachment: watch.clone(),
            watch,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_panel_hellos_opt_in() {
        let version = crate::client_version();
        let panel = local_options("panel");
        assert_eq!(
            panel.client_name,
            format!("jcode-desktop-panel/{version}/mobile_session_close_v1")
        );
        assert_eq!(panel.supports_inline_html, crate::supports_inline_html());
        assert!(!panel.supports_user_response && !panel.ensure_runtime);
        for role in ["global-events", "pin", "sessions", "create", "remote"] {
            let other = local_options(role);
            assert_eq!(other.client_name, format!("jcode-desktop-{role}/{version}"));
            assert!(!other.supports_inline_html);
        }
    }

    #[test]
    fn mobile_close_uses_a_short_strict_deadline() {
        let (bridge, _) = spawn_recording();
        for (remaining, valid) in [(0, false), (1, true), (15_000, true), (15_001, false)] {
            let Update::MobileSessionClose(request) =
                bridge.test_mobile_close("same-id", 10 + remaining)
            else {
                unreachable!()
            };
            assert_eq!(request.target_at(10).is_some(), valid);
            assert!(request.target_at(u64::MAX).is_none());
        }
    }

    #[test]
    fn a_close_cannot_cross_a_window_or_a_same_id_reopen() {
        let (bridge, _) = spawn_recording();
        let (other, _) = spawn_recording();
        let expiry = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
            + 10_000;
        let Update::MobileSessionClose(request) = bridge.test_mobile_close("same-id", expiry)
        else {
            unreachable!()
        };
        let _ = other.test_mobile_close("same-id", expiry);
        assert_eq!(request.target(&bridge), Some("same-id"));
        assert!(request.target(&other).is_none());
        bridge.send(Command::Unwatch {
            session_id: "same-id".into(),
        });
        let _ = bridge.test_mobile_close("same-id", expiry);
        assert!(request.target(&bridge).is_none());
    }
}
