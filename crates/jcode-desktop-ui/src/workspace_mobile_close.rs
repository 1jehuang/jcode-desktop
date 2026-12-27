//! A linked phone can dismiss an idle local attachment, never the focused
//! panel by default. It cannot archive a session or interrupt its work.
use super::*;
use crate::harness::MobileSessionClose;

#[cfg(test)]
#[path = "workspace_mobile_close_tests.rs"]
mod tests;

impl Workspace {
    fn mobile_close_target(&self, request: &MobileSessionClose, cx: &App) -> Option<usize> {
        let id = request.target(&self.bridge)?;
        let mut matches = self
            .slots
            .iter()
            .enumerate()
            .filter(|(_, slot)| !slot.closing && slot.panel.read(cx).session_id == id);
        let (index, slot) = matches.next()?;
        let entity = slot.panel.entity_id();
        if matches.next().is_some()
            || self.daemon_running.contains_key(id)
            || self.folder_picker_source == Some(entity)
            || self
                .rename_editor
                .as_ref()
                .is_some_and(|editor| editor.target == slot.panel)
            || self.global_voice.pending_for(entity)
            || !slot.panel.read(cx).can_close_from_mobile(cx)
        {
            return None;
        }
        // A standalone chat has no empty workspace. Do not also dismiss a
        // utility, settings editor or another chat from a restored layout.
        if self.single_panel
            && (index != 0
                || self.active != index
                || self.slots.iter().skip(1).any(|slot| !slot.closing)
                || self.sidebar_view == SidebarView::Settings
                || self.account_sign_in.visible
                || self.resume.is_some())
        {
            return None;
        }
        Some(index)
    }

    pub(super) fn request_mobile_close(&self, request: MobileSessionClose, cx: &mut Context<Self>) {
        let Some(handle) = self.bridge_window else {
            return;
        };
        let Some(index) = self.mobile_close_target(&request, cx) else {
            return;
        };
        let target = self.slots[index].panel.entity_id();
        let workspace = cx.entity_id();
        // Finish draining this batch first. New input or activity, a move,
        // a reconnect, or even a same-ID reopen may intervene before commit.
        cx.defer(move |cx| {
            let _ = handle.update(cx, |root, window, cx| {
                let Ok(root) = root.downcast::<Workspace>() else {
                    return;
                };
                if root.entity_id() != workspace {
                    return;
                }
                root.update(cx, |this, cx| {
                    let Some(index) = this.mobile_close_target(&request, cx) else {
                        return;
                    };
                    if this.slots[index].panel.entity_id() != target {
                        return;
                    }
                    let panel = this.slots[index].panel.read(cx);
                    let refocus = panel.owns_keyboard_focus(window, cx);
                    this.sidebar_selection.ids.remove(&panel.session_id);
                    this.begin_panel_close(index, cx);
                    if this.single_panel {
                        window.remove_window();
                    } else if refocus {
                        this.focus_active(window, cx);
                    }
                });
            });
        });
    }
}
