//! Desktop owns panel state, selection, tooltips and the transcript viewport.
//! The actual compact and expanded views are shared with Jcode Mobile.
use super::*;
use jcode_gpui_components::pinned_todo::{Decorations, PinnedTodo, Task as CardTask};
use jcode_sdk::todo::canonical_todo_status;

struct DesktopText<'a> {
    items: &'a [TodoCardItem],
    selection: &'a Entity<TextSelection>,
    window: &'a Window,
    cx: &'a App,
}

impl Decorations for DesktopText<'_> {
    fn text(&self, key: String, text: &str) -> gpui::AnyElement {
        text_selection::plain(
            self.selection.clone(),
            format!("pinned-todo-{key}"),
            text.to_owned(),
            self.window,
            self.cx,
        )
    }

    fn marker(&self, index: usize, mark: gpui::Div) -> gpui::AnyElement {
        let Some(confidence) = todo_confidence_label(&self.items[index]) else {
            return mark.into_any_element();
        };
        mark.id(("pinned-todo-confidence", index))
            .debug_selector(|| "todo-row-confidence".into())
            .tooltip(move |_, cx| {
                cx.new(|_| usage::MeterTooltip(format!("Confidence: {confidence}")))
                    .into()
            })
            .into_any_element()
    }
}

impl Panel {
    pub(super) fn render_pinned_todo(
        &self,
        payload: &TodoCardPayload,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let theme = Theme::global();
        let paper = theme.prompt_background(0);
        let tasks: Vec<_> = payload
            .todos
            .iter()
            .map(|item| CardTask {
                text: &item.content,
                status: canonical_todo_status(&item.status).unwrap_or("pending"),
                phase: item.stage,
                lane: item.group.as_deref(),
                owner: item.assigned_to.as_deref().or(item.lane_owner.as_deref()),
                auth: item
                    .requires_user_auth
                    .as_ref()
                    .map(|auth| auth.reason.as_str()),
                waiting: item.waiting_on.as_ref().is_some_and(|ids| !ids.is_empty()),
                waiting_reason: item.waiting_reason.as_deref(),
                blocked_by: &item.blocked_by,
            })
            .collect();
        let plan = &payload.plan;
        let expanded = self.todos_expanded;
        let mut card = PinnedTodo {
            title: plan.title.as_deref(),
            intention: plan.user_intention.as_deref(),
            understanding: plan.understands_user_intent.map(|state| state.as_str()),
            tasks: &tasks,
            expanded,
            dark: gpui::Hsla::from(paper).l < 0.5,
            font_size: px,
        }
        .render(&DesktopText {
            items: &payload.todos,
            selection: &self.transcript_selection,
            window,
            cx,
        });
        if expanded
            && let Some(goal) = jcode_desktop_harness::todo_summary::aggregate(&payload.goals)
        {
            card = card.child(render_todo_gate_row(&goal));
        }
        let height = (f32::from(window.viewport_size().height) * 0.3).min(300.);
        div()
            .debug_selector(|| "pinned-todo-card".into())
            .w_full()
            .flex_none()
            .px_4()
            .pt_2()
            .mb_2()
            .child(
                div()
                    .id("pinned-todo-scroll")
                    .debug_selector(|| "pinned-todo-details-paper".into())
                    .w_full()
                    .min_w_0()
                    .max_w(px(1120.))
                    .mx_auto()
                    .rounded_xl()
                    .border_1()
                    .border_color(theme.TOOL_BORDER)
                    .bg(paper)
                    .px_3()
                    .py_2()
                    .max_h(px(height))
                    .overflow_y_scroll()
                    .role(gpui::Role::Button)
                    .aria_label(if expanded {
                        "Collapse todo list"
                    } else {
                        "Expand todo list"
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(|panel, event: &gpui::ClickEvent, _, cx| {
                        // A selection drag also emits a GPUI click. It isn't a disclosure.
                        if let gpui::ClickEvent::Mouse(mouse) = event
                            && (mouse.down.click_count > 1
                                || (mouse.up.position - mouse.down.position).magnitude() > 4.)
                        {
                            return;
                        }
                        panel.todos_expanded = !panel.todos_expanded;
                        cx.notify();
                    }))
                    .child(card),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn pinned_todo_shares_mobile_disclosure_and_keeps_intent(cx: &mut gpui::TestAppContext) {
        let (panel, vcx) = cx.add_window_view(|_, cx| {
            let mut panel = Panel::new(
                "pinned-todo-test".into(),
                None,
                None,
                crate::harness::spawn_inert(),
                cx,
            );
            let snapshot = parse_todo_tool_output(r#"[
                {"name":"Read request","status":"completed","stage":1,"group":"Research","waiting_on":null},
                {"name":"Make βeta selectable","status":"in_progress","phase":2,"lane":"Design","assigned_to":"@self"},
                {"name":"Deploy","status":"pending","stage":3,"group":"Review","requires_user_auth":{"reason":"Sign in"}}
            ] Plan: {"user_intention":"Review the change together","understands_user_intent":"partial"}"#).unwrap();
            *panel.items = vec![Item::Todos(snapshot)];
            panel
        });
        let window = vcx.update(|window, _| window.window_handle());
        vcx.simulate_window_resize(window, gpui::size(px(390.), px(844.)));
        vcx.run_until_parked();
        let compact = vcx.debug_bounds("pinned-todo-card").unwrap();
        let intent = vcx.debug_bounds("pinned-todo-intention").unwrap();
        let progress = vcx.debug_bounds("pinned-todo-progress").unwrap();
        assert!(intent.bottom() <= progress.top());
        assert!(vcx.debug_bounds("pinned-todo-blocker").is_some());
        // Sign-in takes priority over the active task in the collapsed summary.
        assert!(
            vcx.debug_bounds("selectable-text-pinned-todo-summary-2")
                .is_some()
        );
        assert!(vcx.debug_bounds("selectable-text-pinned-todo-summary-1").is_none());
        assert!(
            vcx.debug_bounds("selectable-text-pinned-todo-task-0-0")
                .is_none()
        );
        vcx.simulate_click(progress.center(), gpui::Modifiers::default());
        vcx.run_until_parked();
        assert!(panel.read_with(vcx, |panel, _| panel.todos_expanded));
        assert_eq!(vcx.debug_bounds("pinned-todo-intention"), Some(intent));
        assert!(vcx.debug_bounds("selectable-text-pinned-todo-summary-2").is_none());
        assert!(vcx.debug_bounds("selectable-text-pinned-todo-task-1-0").is_some());
        assert_eq!(vcx.debug_bounds("pinned-todo-progress"), Some(progress));
        assert!(vcx.debug_bounds("pinned-todo-phase-1").is_some());
        assert!(vcx.debug_bounds("pinned-todo-phase-2").is_some());
        assert!(vcx.debug_bounds("pinned-todo-phase-3").is_some());
        let expanded = vcx.debug_bounds("pinned-todo-card").unwrap();
        assert!(expanded.size.height > compact.size.height);
        assert!(expanded.bottom() <= vcx.debug_bounds("transcript").unwrap().top());
        vcx.simulate_click(progress.center(), gpui::Modifiers::default());
        vcx.run_until_parked();
        assert_eq!(vcx.debug_bounds("pinned-todo-card"), Some(compact));
        assert!(vcx.debug_bounds("pinned-todo-phase-1").is_none());
    }
}
