//! Mobile-style session ink with Desktop workspace shortcuts and hover actions.
use super::*;
use crate::panel::folder_session_title;

#[path = "ink_tabs.rs"]
mod ink;

/// Keep the window controls aligned with the center of the marks.
const TAB_FLOAT_GAP: f32 = 4.0;
const TAB_HEIGHT: f32 = FOLDER_CONTENT_INSET - TAB_FLOAT_GAP;
pub(super) const TAB_STATUS_WIDTH: f32 = 88.0;
/// Compact windows swap the FPS readout for a sidebar menu button.
const TAB_MENU_WIDTH: f32 = 36.0;
const TAB_NEW_WIDTH: f32 = 40.0;
/// Pointer route to the next workspace, beside the new-session plus.
const TAB_NEXT_WORKSPACE_WIDTH: f32 = 40.0;
/// Right edge reserved past the new-session button: Jcode's own close-window
/// pill, or on Windows the native minimize, maximize and close buttons, which
/// make a second close button redundant.
const TAB_CLOSE_WIDTH: f32 = if crate::window_caption::enabled() {
    crate::window_caption::BUTTONS_WIDTH
} else {
    40.0
};
/// Secondary minimap chrome must leave a usable navigation track. This is
/// presentation-only: resizing wider restores the user's minimap preference.
pub(super) fn minimap_fits_header(canvas_width: f32) -> bool {
    canvas_width
        >= MINIMAP_WIDTH
            + MINIMAP_RIGHT
            + 8.0
            + TAB_STATUS_WIDTH
            + TAB_NEW_WIDTH
            + TAB_NEXT_WORKSPACE_WIDTH
            + TAB_CLOSE_WIDTH
            + 64.0
}

/// Show the build version pill beside the FPS readout when the tab row has room.
pub(super) fn version_header_width(tab_budget: f32) -> f32 {
    let width = version::pill_width() + 4.0;
    if tab_budget >= width + 160.0 {
        width
    } else {
        0.0
    }
}

/// The coaching prompt can only use the space beyond both the painted and
/// incoming marks. It must not shift the center of the tab strip.
fn coach_chip_left(available: f32, right: f32) -> Option<f32> {
    let left = available - notifications::COACH_CHIP_WIDTH - 8.;
    (left >= right + 16.).then_some(left)
}

#[derive(Default)]
pub(super) struct TabMotion {
    strip: ink::Motion,
    pub(super) hit_targets: Vec<(usize, f32)>,
    pub(super) header_offset: f32,
    pub(super) version_width: f32,
    hovered: Option<u64>,
    actions: Option<u64>,
}

impl TabMotion {
    pub(super) fn is_animating(&self) -> bool {
        self.strip.is_animating()
    }

    #[cfg(test)]
    fn settle(&mut self) {
        self.strip.settle();
    }
}

pub(super) struct TabTooltip(pub(super) gpui::SharedString);

impl Render for TabTooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let _render_scope = crate::render_stats::scope("TabTooltip");
        div()
            .debug_selector(|| "live-session-tab-tooltip".into())
            .max_w(px(360.0))
            .px_2()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(Theme::global().PANEL_BORDER)
            .bg(Theme::global().PANEL_BG)
            .text_color(Theme::global().TEXT)
            .text_size(px(12.0))
            .child(self.0.clone())
    }
}
impl Workspace {
    /// Workspace a pointer "next" click lands on: the next occupied workspace
    /// below (wrapping), or a fresh adjacent one when nothing else is open.
    pub(super) fn next_workspace_row(&self) -> usize {
        let occupied = |row: usize| {
            self.row_indices(row)
                .any(|index| !self.slots[index].closing)
        };
        (1..STRIP_COUNT)
            .map(|step| (self.active_row + step) % STRIP_COUNT)
            .find(|&row| occupied(row))
            .unwrap_or((self.active_row + 1) % STRIP_COUNT)
    }

    /// The marks stay fixed when the pointer moves down to these controls.
    fn render_tab_actions(
        &self,
        index: usize,
        can_rename: bool,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let pill = |el: gpui::Stateful<gpui::Div>| {
            el.flex_none()
                .size(px(20.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .text_color(Theme::global().TEXT_DIM)
                .cursor_pointer()
                .on_mouse_down(gpui::MouseButton::Left, |_, window, cx| {
                    cx.stop_propagation();
                    window.prevent_default();
                })
        };
        let mut actions = Vec::new();
        if can_rename {
            actions.push(
                pill(div().id("rename-session-button"))
                    .role(gpui::Role::Button)
                    .aria_label("Rename session")
                    .debug_selector(|| "rename-session-button".into())
                    .hover(|style| {
                        style
                            .bg(Theme::global().PANEL_BG)
                            .text_color(Theme::global().TEXT)
                    })
                    .tooltip(|_, cx| cx.new(|_| TabTooltip("Rename session (F2)".into())).into())
                    .on_click(cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.live_tabs.actions = None;
                        this.rename_session(&RenameSession, window, cx);
                    }))
                    .child(
                        gpui::svg()
                            .data(include_bytes!("../../../assets/icons/pencil.svg"))
                            .size(px(12.0))
                            .text_color(Theme::global().TEXT_DIM),
                    )
                    .into_any_element(),
            );
        }
        actions.push(
            pill(div().id(("close-session-button", index)))
                .role(gpui::Role::Button)
                .aria_label("Close tab")
                .debug_selector(move || format!("close-session-button-{index}"))
                .text_size(px(16.0))
                .hover(|style| {
                    style
                        .bg(Theme::global().ERROR_BG)
                        .text_color(Theme::global().ERROR)
                })
                .tooltip(|_, cx| {
                    cx.new(|_| {
                        TabTooltip(if cfg!(target_os = "macos") {
                            "Close tab (⌘Q)".into()
                        } else {
                            "Close tab (Super+Q)".into()
                        })
                    })
                    .into()
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.live_tabs.actions = None;
                    this.set_active(index, cx);
                    this.close_panel(&ClosePanel, window, cx);
                }))
                .child("×")
                .into_any_element(),
        );
        actions
    }

    fn render_next_workspace_button(&self, cx: &mut Context<Self>) -> gpui::Div {
        let target = self.next_workspace_row();
        let accent = Theme::global().workspace_accent(target);
        let shortcut = if cfg!(target_os = "macos") {
            "⌘J / ⌘K"
        } else {
            "Super+J / Super+K"
        };
        let tooltip: gpui::SharedString =
            format!("Go to workspace {} ({shortcut})", target + 1).into();
        div()
            .debug_selector(|| "tab-next-workspace-slot".into())
            .absolute()
            .right(px(TAB_CLOSE_WIDTH + TAB_NEW_WIDTH))
            .top_0()
            .w(px(TAB_NEXT_WORKSPACE_WIDTH))
            .h(px(TAB_HEIGHT))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("tab-next-workspace")
                    .debug_selector(|| "tab-next-workspace".into())
                    .h(px(22.0))
                    .px(px(7.0))
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .rounded_full()
                    .bg(accent.opacity(0.12))
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(accent)
                    .cursor_pointer()
                    .occlude()
                    .hover(move |el| el.bg(accent.opacity(0.26)))
                    .tooltip(move |_, cx| cx.new(|_| TabTooltip(tooltip.clone())).into())
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            window.prevent_default();
                            // Pointer route: coach the Super+J/K shortcut.
                            this.missed("focus_up_down", cx);
                            let row = this.next_workspace_row();
                            this.overview = false;
                            this.overview_progress.set(0.0, Instant::now());
                            this.switch_row_animated(row, window, cx);
                            cx.notify();
                        }),
                    )
                    .child(div().text_size(px(10.0)).child("↓"))
                    .child((target + 1).to_string()),
            )
    }
}

impl Workspace {
    pub(super) fn render_workspace_bar(
        &mut self,
        canvas_width: f32,
        menu_button: bool,
        coach_progress: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let right = if self.show_minimap
            && minimap_fits_header(canvas_width)
            && !self.slots.is_empty()
            && !self.overview
        {
            MINIMAP_WIDTH + MINIMAP_RIGHT + 8.0
        } else {
            0.0
        };
        // Session navigation takes priority over secondary build metadata.
        // Keep enough room for a useful selected tab before showing the chip.
        let status_width = if menu_button {
            TAB_MENU_WIDTH
        } else {
            TAB_STATUS_WIDTH
        };
        let tab_budget = canvas_width
            - right
            - status_width
            - TAB_NEW_WIDTH
            - TAB_NEXT_WORKSPACE_WIDTH
            - TAB_CLOSE_WIDTH;
        let version_width = version_header_width(tab_budget);
        let can_rename = self.rename_target(cx).is_some();
        let mut entries = Vec::new();
        for row in 0..STRIP_COUNT {
            // Closing surfaces stay mounted for their fade, but their tabs
            // must leave now. Otherwise selection first animates right in the
            // old group, then reverses when the dismissed slot is retired.
            let indices: Vec<_> = self
                .row_indices(row)
                .filter(|&index| !self.slots[index].closing)
                .collect();
            if indices.is_empty() && row == self.active_row {
                entries.push((None, row, 0));
            }
            for (row_position, index) in indices.into_iter().enumerate() {
                entries.push((Some(index), row, row_position));
            }
        }
        let selected = entries
            .iter()
            .position(|(index, row, _)| {
                *row == self.active_row && index.is_none_or(|index| index == self.active)
            })
            .unwrap_or(0);
        let available = (canvas_width
            - right
            - status_width
            - TAB_NEW_WIDTH
            - TAB_NEXT_WORKSPACE_WIDTH
            - TAB_CLOSE_WIDTH
            - version_width)
            .max(0.0);
        let keys: Vec<_> = entries
            .iter()
            .map(|&(index, row, _)| {
                let key = index
                    .map(|i| self.slots[i].panel.entity_id().as_u64())
                    .unwrap_or(u64::MAX - row as u64);
                (key, row)
            })
            .collect();
        let duration = if cx.reduce_motion() {
            Duration::ZERO
        } else {
            transition::policy(Transition::Focus).duration
        };
        self.live_tabs.strip.update(
            available,
            &keys,
            Some(selected),
            true,
            Instant::now(),
            duration,
        );
        if self.live_tabs.is_animating() {
            window.request_animation_frame();
        }
        let coach_left = coach_chip_left(available, self.live_tabs.strip.right_edge());
        if coach_left.is_none() {
            self.coach.hover_hint(false, learning::now());
        }
        let coach_chip = coach_left.and_then(|left| {
            self.coach_display_hint
                .as_ref()
                .filter(|_| coach_progress > 0.0)
                .map(|hint| {
                    self.render_coach_chip(
                        hint,
                        coach_progress,
                        version_width + status_width + left,
                        cx,
                    )
                })
        });
        let mut tabs = div()
            .id("live-session-tabs")
            .role(gpui::Role::TabList)
            .aria_label("Session tabs")
            .debug_selector(|| "live-session-tabs".into())
            .absolute()
            .top_0()
            .left(px(version_width + status_width))
            .right(px(TAB_NEW_WIDTH
                + TAB_NEXT_WORKSPACE_WIDTH
                + TAB_CLOSE_WIDTH))
            .h(px(FOLDER_CONTENT_INSET));
        self.live_tabs.header_offset = version_width + status_width;
        self.live_tabs.version_width = version_width;
        self.live_tabs.hit_targets.clear();
        // Unmounting the popover (for example, via F2) does not generate
        // a pointer-leave event. Do not resurrect it after the dialog closes.
        if self.rename_editor.is_some()
            || self
                .live_tabs
                .actions
                .is_some_and(|key| !keys.iter().any(|&(k, _)| k == key))
        {
            self.live_tabs.actions = None;
        }
        let theme = Theme::global();
        let scale = window.scale_factor();
        let hovered = self.live_tabs.hovered.or(self.live_tabs.actions);
        let mut popup = None;
        for (position, &(index, row, in_row)) in entries.iter().enumerate() {
            let slot = self.live_tabs.strip.slots[position];
            let (left, right) = slot.bounds(scale);
            let key = keys[position].0;
            let focused = position == selected;
            let panel = index.map(|i| self.slots[i].panel.read(cx));
            let title = panel.map_or_else(
                || "Empty workspace".into(),
                |panel| folder_session_title(&panel.session_id, panel.title.as_ref()),
            );
            let mut label = format!("Workspace {}, {title}", row + 1);
            if let Some(panel) = panel {
                if let Some((done, total)) = panel.latest_todo_progress().filter(|&(_, n)| n > 0) {
                    label.push_str(&format!(", {done} of {total} tasks complete"));
                }
                if let Some(ring) = panel.tab_ring() {
                    label.push_str(", ");
                    label.push_str(ring.description());
                }
            }
            // Mobile only needs the expanded number. Keep the other numbers
            // as quiet, clickable workspace shortcuts for a desktop pointer.
            if in_row == 0 {
                let number_left = ((slot.left - slot.number) * scale).round() / scale;
                let number_width = left - number_left;
                tabs = tabs.child(
                    div()
                        .id(("workspace-tab-group-label", row))
                        .debug_selector(move || format!("workspace-tab-group-label-{row}"))
                        .role(gpui::Role::Button)
                        .aria_label(format!("Workspace {}", row + 1))
                        .absolute()
                        .left(px(number_left))
                        .w(px(number_width))
                        .h(px(TAB_HEIGHT))
                        .flex()
                        .items_center()
                        .justify_center()
                        .overflow_hidden()
                        .cursor_pointer()
                        .occlude()
                        .rounded_full()
                        .text_size(px(12.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme.TEXT.opacity(0.40 + 0.60 * slot.expansion))
                        .hover(|el| el.bg(theme.TEXT.opacity(0.1)).text_color(theme.TEXT))
                        .when(number_width >= 7., |el| el.child((row + 1).to_string()))
                        .tooltip(move |_, cx| {
                            cx.new(|_| TabTooltip(format!("Workspace {}", row + 1).into()))
                                .into()
                        })
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                window.prevent_default();
                                this.select_row(row, this.active_position_in_row());
                                this.overview = false;
                                this.overview_progress.set(0., Instant::now());
                                this.focus_active(window, cx);
                                cx.notify();
                            }),
                        ),
                );
            }
            tabs = tabs.child(
                ink::mark(slot, panel, 2.)
                    .debug_selector(move || match index {
                        Some(i) => format!("live-session-tab-{i}"),
                        None => "live-session-empty-tab".into(),
                    })
                    .when(focused && index.is_some(), |el| {
                        el.child(div().absolute().inset_0().debug_selector(move || {
                            format!("live-session-tab-{}-focused", index.unwrap())
                        }))
                    }),
            );
            if let Some(index) = index {
                self.live_tabs.hit_targets.push((index, slot.center));
                tabs = tabs.child(
                    div()
                        .id(("workspace-session", key))
                        .debug_selector(move || format!("live-session-tab-{index}-slot"))
                        .role(gpui::Role::Tab)
                        .aria_selected(focused)
                        .aria_label(label)
                        .absolute()
                        .left(px(left))
                        .w(px(right - left))
                        .h_full()
                        .occlude()
                        .cursor_pointer()
                        .rounded_full()
                        .hover(|el| el.bg(theme.TEXT.opacity(0.08)))
                        .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                            let old = this.live_tabs.hovered;
                            if *over {
                                this.live_tabs.hovered = Some(key);
                            } else if old == Some(key) {
                                this.live_tabs.hovered = None;
                            }
                            if this.live_tabs.hovered != old {
                                cx.notify();
                            }
                        }))
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                window.prevent_default();
                                this.set_active(index, cx);
                                this.overview = false;
                                this.overview_progress.set(0., Instant::now());
                                this.focus_active(window, cx);
                                cx.notify();
                            }),
                        ),
                );
                if hovered == Some(key) && self.rename_editor.is_none() {
                    let panel = panel.unwrap();
                    let emoji = jcode_core::id::extract_session_name(&panel.session_id)
                        .map(jcode_core::id::session_icon)
                        .unwrap_or("💫");
                    let rename = focused && can_rename;
                    let width = available.min(260.);
                    // Put the actions immediately below the mark. The two hit
                    // regions touch, so moving to them never crosses a neighbor.
                    let x = (slot.center + if rename { 26. } else { 16. } - width)
                        .clamp(0., available - width);
                    popup = Some(
                        div()
                            .id(("tab-actions", key))
                            .debug_selector(|| "tab-actions".into())
                            .absolute()
                            .left(px(x))
                            .top(px(FOLDER_CONTENT_INSET))
                            .w(px(width))
                            .h(px(32.))
                            .occlude()
                            .flex()
                            .items_center()
                            .gap_1()
                            .pl_2()
                            .pr_1()
                            .rounded_full()
                            .border_1()
                            .border_color(theme.PANEL_BORDER)
                            .bg(gpui::Rgba {
                                a: 1.,
                                ..theme.PANEL_BG
                            })
                            .shadow_md()
                            .text_color(theme.TEXT)
                            .text_size(px(12.))
                            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                                let old = this.live_tabs.actions;
                                if *over {
                                    this.live_tabs.actions = Some(key);
                                } else if old == Some(key) {
                                    this.live_tabs.actions = None;
                                }
                                if this.live_tabs.actions != old {
                                    cx.notify();
                                }
                            }))
                            .when(width >= 110., |el| el.child(emoji))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .debug_selector(move || {
                                        format!("live-session-tab-{index}-title")
                                    })
                                    .child(title),
                            )
                            .children(self.render_tab_actions(index, rename, cx)),
                    );
                }
            } else {
                // There is no panel to rename or close in an empty workspace.
                tabs = tabs.child(
                    div()
                        .id("empty-tab")
                        .role(gpui::Role::Tab)
                        .aria_selected(true)
                        .aria_label(label)
                        .absolute()
                        .left(px(left))
                        .w(px(right - left))
                        .h_full()
                        .tooltip(|_, cx| cx.new(|_| TabTooltip("Empty workspace".into())).into()),
                );
                if entries.len() == 1 && slot.right + 108. <= available {
                    tabs = tabs.child(
                        div()
                            .debug_selector(|| "live-session-empty-tab-title".into())
                            .absolute()
                            .left(px(slot.center + 14.))
                            .h(px(TAB_HEIGHT))
                            .flex()
                            .items_center()
                            .text_size(px(12.))
                            .text_color(theme.TEXT_DIM)
                            .child(title),
                    );
                }
            }
        }
        tabs = tabs
            .children(self.live_tabs.strip.underline())
            .children(popup);
        // Sample only on existing redraws, never wake an idle window for FPS.
        let fps = self
            .fps_counter
            .label(Instant::now(), || window.frame_duration_snapshot());
        div()
            .debug_selector(|| "workspace-tab-row".into())
            .absolute()
            .top(px(STRIP_PADDING_TOP))
            .left_0()
            .right(px(right))
            .h(px(FOLDER_CONTENT_INSET))
            .map(|el| {
                if menu_button {
                    el.child(self.render_compact_menu_button(0.0, cx))
                } else {
                    el.child(
                        div()
                            .debug_selector(|| "fps-counter-slot".into())
                            .absolute()
                            .left_0()
                            .top_0()
                            .w(px(TAB_STATUS_WIDTH))
                            .h(px(TAB_HEIGHT))
                            .flex()
                            .items_center()
                            .pl_2()
                            .child(
                                div()
                                    .debug_selector(|| "fps-counter".into())
                                    .font_family(Theme::global().FONT_MONO)
                                    .text_size(px(10.0))
                                    .text_color(Theme::global().TEXT_DIM)
                                    .child(fps),
                            ),
                    )
                }
            })
            .when(version_width > 0.0, |el| {
                el.child(self.render_version_header(status_width, version_width, TAB_HEIGHT, cx))
            })
            .child(tabs)
            .children(coach_chip)
            .child(self.render_next_workspace_button(cx))
            .child(
                div()
                    .id("tab-new-session")
                    .role(gpui::Role::Button)
                    .aria_label("New session")
                    .debug_selector(|| "tab-new-session".into())
                    .absolute()
                    .right(px(TAB_CLOSE_WIDTH))
                    .top_0()
                    .size(px(TAB_HEIGHT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .text_size(px(22.0))
                    .text_color(Theme::global().TEXT_DIM)
                    .cursor_pointer()
                    .occlude()
                    .hover(|el| {
                        el.bg(Theme::global().PANEL_BG)
                            .text_color(Theme::global().TEXT)
                    })
                    .tooltip(|_, cx| {
                        cx.new(|_| {
                            TabTooltip(if cfg!(target_os = "macos") {
                                "New session (⌘N)".into()
                            } else {
                                "New session (Super+N)".into()
                            })
                        })
                        .into()
                    })
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            window.prevent_default();
                            this.missed("new_panel", cx);
                            this.open_new_session(cx);
                        }),
                    )
                    .child("+"),
            )
            .when(!crate::window_caption::enabled(), |el| {
                el.child(
                    div()
                        .id("tab-close-window")
                        .debug_selector(|| "tab-close-window".into())
                        .absolute()
                        .right_0()
                        .top_0()
                        .size(px(TAB_HEIGHT))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_md()
                        .text_size(px(20.0))
                        .text_color(Theme::global().TEXT_DIM)
                        .cursor_pointer()
                        .occlude()
                        .hover(|el| {
                            el.bg(Theme::global().ERROR_BG)
                                .text_color(Theme::global().ERROR)
                        })
                        .tooltip(|_, cx| cx.new(|_| TabTooltip("Close window".into())).into())
                        .on_mouse_down(gpui::MouseButton::Left, |_, window, cx| {
                            cx.stop_propagation();
                            window.prevent_default();
                        })
                        .on_click(|_, window, cx| {
                            cx.stop_propagation();
                            // Build the host's action rather than passing a UI-generation
                            // Rust type across the hot-reload boundary. The host snapshots
                            // the workspace before removing its native window.
                            if let Ok(action) =
                                cx.build_action("jcode_desktop_host::CloseWindow", None)
                            {
                                window.dispatch_action(action, cx);
                            }
                        })
                        .child("×"),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
#[path = "live_tab_actions_tests.rs"]
mod action_tests;

#[cfg(test)]
mod tests {
    use super::*;

    gpui::actions!(jcode_desktop_host, [CloseWindow]);

    #[gpui::test]
    fn next_workspace_pill_reaches_the_next_occupied_workspace_by_mouse(
        cx: &mut gpui::TestAppContext,
    ) {
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut w = Workspace::for_test(learning::Coach::new(), cx);
            w.push_test_panel("first", cx);
            w.active_row = 2;
            w.push_test_panel("third", cx);
            w.active_row = 0;
            w.active = 0;
            w
        });
        let handle = vcx.update(|window, _| window.window_handle());
        for width in [1440., 800., 480.] {
            vcx.simulate_window_resize(handle, gpui::size(px(width), px(600.)));
            vcx.run_until_parked();
            let next = vcx.debug_bounds("tab-next-workspace").unwrap();
            let plus = vcx.debug_bounds("tab-new-session").unwrap();
            let tabs = vcx.debug_bounds("live-session-tabs").unwrap();
            assert!(tabs.right() <= next.left(), "width={width}");
            assert!(next.right() <= plus.left(), "width={width}");
        }
        // Skips empty workspace 2 and lands on workspace 3, then wraps back.
        for expected in [2, 0] {
            let next = vcx.debug_bounds("tab-next-workspace").unwrap();
            vcx.simulate_click(next.center(), gpui::Modifiers::default());
            vcx.run_until_parked();
            assert_eq!(workspace.read_with(vcx, |w, _| w.active_row), expected);
        }
    }

    #[gpui::test]
    #[cfg(not(target_os = "windows"))]
    fn tab_close_window_is_separate_from_new_session_and_dispatches_host_action(
        cx: &mut gpui::TestAppContext,
    ) {
        let requests = std::rc::Rc::new(std::cell::Cell::new(0));
        cx.update({
            let requests = requests.clone();
            move |cx| {
                cx.on_action(move |_: &CloseWindow, _| requests.set(requests.get() + 1));
            }
        });
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut w = Workspace::for_test(learning::Coach::new(), cx);
            w.push_test_panel("Keep this session", cx);
            w
        });
        let handle = vcx.update(|window, _| window.window_handle());
        for width in [1440., 800., 480.] {
            vcx.simulate_window_resize(handle, gpui::size(px(width), px(600.)));
            vcx.run_until_parked();
            let close = vcx.debug_bounds("tab-close-window").unwrap();
            let plus = vcx.debug_bounds("tab-new-session").unwrap();
            let tabs = vcx.debug_bounds("live-session-tabs").unwrap();
            assert!(tabs.right() <= plus.left());
            assert!(plus.right() < close.left());
            assert!(close.right() <= px(width));
            assert_eq!(close.size, gpui::size(px(TAB_HEIGHT), px(TAB_HEIGHT)));
            vcx.simulate_click(close.center(), gpui::Modifiers::default());
            vcx.run_until_parked();
            assert_eq!(workspace.read_with(vcx, |w, _| w.slots.len()), 1);
        }
        assert_eq!(requests.get(), 3);
    }

    #[test]
    fn coaching_chip_never_claims_current_or_incoming_tab_space() {
        assert_eq!(coach_chip_left(1000., 300.), Some(692.));
        assert_eq!(coach_chip_left(1000., 800.), None);
        for width in [0., 240., 400., 600.] {
            assert_eq!(coach_chip_left(width, 300.), None);
        }
    }

    #[gpui::test]
    fn workspace_tab_groups_preserve_click_keyboard_and_empty_row_navigation(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(crate::bind_workspace_keys);
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut w = Workspace::for_test(learning::Coach::new(), cx);
            w.show_sidebar = false;
            for i in 0..9 {
                w.push_test_panel(&format!("group-session-{i}"), cx);
                w.slots[i].row = i / 3;
            }
            w
        });
        let handle = vcx.update(|window, cx| {
            window.focus(&workspace.read(cx).focus_handle.clone(), cx);
            window.window_handle()
        });
        for width in [1400.0, 640.0, 360.0, 1000.0] {
            vcx.simulate_window_resize(handle, gpui::size(px(width), px(700.0)));
            vcx.run_until_parked();
            for selected in [4, 8, 0, 7, 3, 2, 6, 5, 1] {
                workspace.update(vcx, |w, cx| {
                    // The panel camera moves independently of the marks.
                    assert!(!w.sidebar_hover_open);
                    w.live_tabs.settle();
                    cx.notify();
                });
                vcx.run_until_parked();
                let track = vcx.debug_bounds("live-session-tabs").unwrap();
                for row in 0..3 {
                    let label = vcx
                        .debug_bounds(format!("workspace-tab-group-label-{row}").leak())
                        .unwrap();
                    let first = vcx
                        .debug_bounds(format!("live-session-tab-{}", row * 3).leak())
                        .unwrap();
                    assert!(label.left() >= track.left() - px(0.01));
                    assert!(label.right() <= first.left() + px(0.01));
                    if row > 0 {
                        let previous = vcx
                            .debug_bounds(format!("live-session-tab-{}", row * 3 - 1).leak())
                            .unwrap();
                        assert!(label.left() > previous.right());
                    }
                    for position in row * 3..row * 3 + 3 {
                        assert!(
                            vcx.debug_bounds(
                                format!("workspace-tab-badge-{position}-row-{row}").leak()
                            )
                            .is_none(),
                            "workspace numbers belong beside the group, never inside a session tab"
                        );
                    }
                }
                let targets = workspace.read_with(vcx, |w, _| w.live_tabs.hit_targets.clone());
                assert_eq!(targets.len(), 9);
                for &(index, _) in &targets {
                    let tab = vcx
                        .debug_bounds(format!("live-session-tab-{index}").leak())
                        .unwrap();
                    assert!(tab.left() >= track.left() - px(0.01));
                    assert!(tab.right() <= track.right() + px(0.01));
                }
                let x = targets
                    .iter()
                    .find(|(index, _)| *index == selected)
                    .unwrap()
                    .1;
                vcx.simulate_click(
                    gpui::point(track.left() + px(x), track.bottom() - px(12.0)),
                    gpui::Modifiers::default(),
                );
                vcx.run_until_parked();
                // Leave the tab row without opening the hover sidebar, which
                // would slide the canvas between measurement and mouse-down.
                vcx.simulate_mouse_move(
                    gpui::point(px(width / 2.), px(600.0)),
                    None,
                    gpui::Modifiers::default(),
                );
                vcx.run_until_parked();
                workspace.update_in(vcx, |w, window, cx| {
                    assert_eq!(w.active, selected, "width={width}");
                    assert_eq!(w.active_row, selected / 3);
                    assert_eq!(w.navigation_state(window, cx)["keyboard_panel"], selected);
                    assert!(!w.overview);
                });
            }
        }
        for row in [2, 1, 0] {
            workspace.update(vcx, |w, cx| {
                w.live_tabs.settle();
                cx.notify();
            });
            vcx.run_until_parked();
            let label = vcx
                .debug_bounds(format!("workspace-tab-group-label-{row}").leak())
                .unwrap();
            vcx.simulate_click(label.center(), gpui::Modifiers::default());
            vcx.run_until_parked();
            assert_eq!(workspace.read_with(vcx, |w, _| w.active_row), row);
        }
        // Workspace keys still select remembered sessions and the empty row
        // receives its own full-size placeholder rather than false focus.
        vcx.simulate_keystrokes("super-j super-j super-j");
        vcx.run_until_parked();
        assert_eq!(workspace.read_with(vcx, |w, _| w.active_row), 3);
        assert!(vcx.debug_bounds("live-session-empty-tab").is_some());
        vcx.simulate_keystrokes("super-k");
        vcx.run_until_parked();
        assert_eq!(workspace.read_with(vcx, |w, _| w.active_row), 2);
        assert!(vcx.debug_bounds("live-session-empty-tab").is_none());
        vcx.simulate_keystrokes("super-p");
        vcx.run_until_parked();
        assert_eq!(workspace.read_with(vcx, |w, _| w.active), 8);
    }

    #[gpui::test]
    fn workspace_identity_follows_rows_and_number_badges_navigate(cx: &mut gpui::TestAppContext) {
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut workspace = Workspace::for_test(learning::Coach::new(), cx);
            workspace.show_sidebar = false;
            workspace.enable_test_minimap();
            for row in 0..STRIP_COUNT {
                workspace.push_test_panel(&format!("identity-{row}"), cx);
                workspace.slots[row].row = row;
            }
            workspace
        });
        vcx.run_until_parked();
        for row in 0..STRIP_COUNT {
            assert!(
                vcx.debug_bounds(format!("workspace-tab-group-label-{row}").leak())
                    .is_some()
            );
            assert!(
                vcx.debug_bounds(format!("workspace-tab-accent-{row}-row-{row}").leak())
                    .is_none(),
                "workspace identity must not add a heavy stripe over the tab outline"
            );
        }
        for row in [1, 3, 2, 0] {
            let badge = vcx
                .debug_bounds(format!("workspace-map-badge-{row}").leak())
                .unwrap();
            let track = vcx
                .debug_bounds(format!("minimap-row-{row}").leak())
                .unwrap();
            assert!(
                badge.right() < track.left(),
                "numbers must not obscure the map"
            );
            vcx.simulate_click(badge.center(), gpui::Modifiers::default());
            vcx.run_until_parked();
            assert_eq!(
                workspace.read_with(vcx, |workspace, _| workspace.active_row),
                row
            );
            assert!(
                vcx.debug_bounds(format!("workspace-map-badge-{row}-active").leak())
                    .is_some()
            );
        }
        workspace.update(vcx, |workspace, cx| {
            workspace.slots[0].row = 1;
            workspace.set_active(0, cx);
            cx.notify();
        });
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("workspace-tab-group-label-1").is_some());
        assert!(vcx.debug_bounds("workspace-tab-group-label-0").is_none());
        let empty = vcx.debug_bounds("workspace-map-badge-0").unwrap();
        vcx.simulate_click(empty.center(), gpui::Modifiers::default());
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("live-session-empty-tab").is_some());
        assert!(vcx.debug_bounds("workspace-map-badge-0-active").is_some());
        assert!(vcx.debug_bounds("workspace-tab-group-label-0").is_some());
        workspace.update(vcx, |workspace, cx| {
            workspace.show_minimap = false;
            cx.notify();
        });
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("workspace-tab-group-label-0").is_some());
        assert!(vcx.debug_bounds("minimap").is_none());
    }

    #[gpui::test]
    fn live_tabs_change_activity_without_shifting_the_ink(cx: &mut gpui::TestAppContext) {
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut workspace = Workspace::for_test(learning::Coach::new(), cx);
            workspace.show_sidebar = false;
            workspace.push_test_panel("activity-tab", cx);
            workspace.push_test_panel("quiet-tab", cx);
            workspace
        });
        vcx.run_until_parked();
        let idle = vcx.debug_bounds("live-session-tab-0").unwrap();
        for (status, active) in [
            ("running", true),
            ("thinking", true),
            ("generating", true),
            ("streaming", true),
            ("running_tools", true),
            ("busy", true),
            ("idle", false),
            ("attached", false),
            ("connected", false),
            ("lost: disconnected", false),
            ("error", false),
            ("crashed", false),
        ] {
            workspace.update(vcx, |workspace, cx| {
                workspace.apply(
                    Update::Event {
                        session_id: "activity-tab".into(),
                        event: jcode_sdk::ApiEvent::SessionStatus {
                            session_id: "activity-tab".into(),
                            status: status.into(),
                            pending_soft_interrupts: None,
                        },
                    },
                    cx,
                );
                cx.notify();
            });
            vcx.run_until_parked();
            let working = workspace.read_with(vcx, |w, cx| {
                w.slots[0]
                    .panel
                    .read(cx)
                    .tab_ring()
                    .is_some_and(|r| r.working())
            });
            assert_eq!(working, active, "status {status}");
            assert_eq!(
                vcx.debug_bounds("tab-ink-working").is_some(),
                active,
                "painted activity for {status}"
            );
            assert!(vcx.debug_bounds("panel-session-title").is_none());
            // Active sessions also show an inline transcript status.
            assert_eq!(
                vcx.debug_bounds("panel-activity-label").is_some(),
                active,
                "inline status {status}",
            );
            assert_eq!(vcx.debug_bounds("live-session-tab-0").unwrap(), idle);
            assert!(vcx.debug_bounds("live-session-tab-0-title").is_none());
            assert_eq!(
                vcx.debug_bounds("live-session-tab-1").unwrap().size,
                idle.size
            );
        }
    }

    #[gpui::test]
    fn hover_and_click_follow_stable_ink_slots(cx: &mut gpui::TestAppContext) {
        cx.update(crate::bind_workspace_keys);
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut w = Workspace::for_test(learning::Coach::new(), cx);
            w.show_sidebar = false;
            for i in 0..8 {
                w.push_test_panel(&format!("hover-session-{i}"), cx);
            }
            w
        });
        let handle = vcx.update(|window, cx| {
            window.focus(&workspace.read(cx).focus_handle.clone(), cx);
            window.window_handle()
        });
        vcx.simulate_window_resize(handle, gpui::size(px(700.0), px(700.0)));
        workspace.update(vcx, |w, cx| {
            w.set_active(3, cx);
            cx.notify();
        });
        vcx.run_until_parked();
        let slot = |vcx: &mut gpui::VisualTestContext, i: usize| {
            vcx.debug_bounds(format!("live-session-tab-{i}-slot").leak())
                .unwrap()
                .center()
        };
        // Sweep both ways without leaving the row while the preview follows.
        for i in [0, 1, 2, 3, 4, 5, 6, 7, 6, 5, 4, 3, 2, 1, 0] {
            let point = slot(vcx, i);
            vcx.simulate_mouse_move(point, None, gpui::Modifiers::default());
            vcx.run_until_parked();
            workspace.update(vcx, |w, cx| {
                w.live_tabs.settle();
                cx.notify();
            });
            vcx.run_until_parked();
            workspace.read_with(vcx, |w, _| {
                let key = w.slots[i].panel.entity_id().as_u64();
                assert_eq!(w.live_tabs.hovered, Some(key), "pointer over slot {i}");
                assert_eq!(w.active, 3, "hover never changes focus");
            });
            assert_eq!(
                slot(vcx, i),
                point,
                "slot {i} must not move under the pointer"
            );
        }
        // The preview for tab 1 must not steal a click on tab 2.
        let (over, under) = (slot(vcx, 1), slot(vcx, 2));
        vcx.simulate_mouse_move(over, None, gpui::Modifiers::default());
        vcx.run_until_parked();
        vcx.simulate_click(under, gpui::Modifiers::default());
        vcx.run_until_parked();
        workspace.read_with(vcx, |w, _| assert_eq!(w.active, 2));
    }

    #[gpui::test]
    fn workspace_number_stays_visible_during_title_preview(cx: &mut gpui::TestAppContext) {
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut w = Workspace::for_test(learning::Coach::new(), cx);
            w.show_sidebar = false;
            for row in 0..3 {
                w.active_row = row;
                w.push_test_panel(&format!("workspace-{row}"), cx);
            }
            w.active_row = 0;
            w.active = 0;
            w
        });
        let handle = vcx.update(|window, _| window.window_handle());
        vcx.simulate_window_resize(handle, gpui::size(px(480.0), px(600.0)));
        vcx.run_until_parked();
        let before = vcx.debug_bounds("workspace-tab-group-label-2").unwrap();
        workspace.update(vcx, |w, cx| {
            w.live_tabs.hovered = Some(w.slots[2].panel.entity_id().as_u64());
            cx.notify();
        });
        vcx.run_until_parked();
        workspace.update(vcx, |w, cx| {
            w.live_tabs.settle();
            cx.notify();
        });
        vcx.run_until_parked();
        assert_eq!(
            vcx.debug_bounds("workspace-tab-group-label-2").unwrap(),
            before
        );
        let tab = vcx.debug_bounds("live-session-tab-2").unwrap();
        assert!(tab.left() >= before.right());
        assert!(vcx.debug_bounds("tab-actions").unwrap().top() >= tab.bottom());
    }

    #[gpui::test]
    fn live_tabs_two_panel_cluster_keeps_every_offscreen_tab_visible_and_clickable(
        cx: &mut gpui::TestAppContext,
    ) {
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut w = Workspace::for_test(learning::Coach::new(), cx);
            w.show_sidebar = false;
            for i in 0..8 {
                w.push_test_panel(&format!("session-{i}"), cx);
                w.slots[i].width_fraction = 0.5;
                w.slots[i].animated_width = AnimatedValue::new(0.5, Duration::ZERO);
            }
            w
        });
        let handle = vcx.update(|window, _| window.window_handle());
        for width in [1440.0, 1000.0, 640.0] {
            vcx.simulate_window_resize(handle, gpui::size(px(width), px(700.0)));
            vcx.run_until_parked();
            for selected in [3, 4, 0, 7, 1, 6, 2, 5] {
                workspace.update(vcx, |w, cx| {
                    w.camera_x[w.active_row] = w.camera_target[w.active_row];
                    w.camera_started[w.active_row] = None;
                    w.live_tabs.settle();
                    cx.notify();
                });
                vcx.run_until_parked();
                let track = vcx.debug_bounds("live-session-tabs").unwrap();
                let targets = workspace.read_with(vcx, |w, _| w.live_tabs.hit_targets.clone());
                assert_eq!(targets.len(), 8, "off-screen panels must retain their tabs");
                for &(index, x) in &targets {
                    let tab = vcx
                        .debug_bounds(Box::leak(
                            format!("live-session-tab-{index}").into_boxed_str(),
                        ))
                        .unwrap();
                    assert!(tab.left() >= track.left() - px(0.01));
                    assert!(tab.right() <= track.right() + px(0.01));
                    assert!(tab.size.width > px(0.0));
                    assert!(track.left() + px(x) > tab.left());
                    assert!(track.left() + px(x) < tab.right());
                }
                let x = targets
                    .iter()
                    .find(|(index, _)| *index == selected)
                    .unwrap()
                    .1;
                vcx.simulate_click(
                    gpui::point(track.left() + px(x), track.bottom() - px(12.0)),
                    gpui::Modifiers::default(),
                );
                vcx.run_until_parked();
                assert_eq!(
                    workspace.read_with(vcx, |w, _| w.active),
                    selected,
                    "window={width}, selected={selected}, track={track:?}, targets={targets:?}, camera={:?}",
                    workspace.read_with(vcx, |w, _| (w.camera_x, w.camera_target, w.camera_dirty))
                );
            }
        }
    }

    #[gpui::test]
    fn live_tabs_four_panel_group_stays_centered_when_focus_changes(cx: &mut gpui::TestAppContext) {
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut w = Workspace::for_test(learning::Coach::new(), cx);
            w.show_sidebar = false;
            for i in 0..4 {
                w.push_test_panel(&format!("panel-{i}"), cx);
                w.slots[i].width_fraction = 0.25;
                w.slots[i].animated_width = AnimatedValue::new(0.25, Duration::ZERO);
            }
            w
        });
        let handle = vcx.update(|window, _| window.window_handle());
        vcx.simulate_window_resize(handle, gpui::size(px(1600.0), px(700.0)));
        vcx.run_until_parked();
        let selectors = [
            "live-session-tab-0",
            "live-session-tab-1",
            "live-session-tab-2",
            "live-session-tab-3",
        ];
        let initial = selectors.map(|selector| vcx.debug_bounds(selector).unwrap());
        let track = vcx.debug_bounds("live-session-tabs").unwrap();
        assert!(
            ((initial[0].left() - px(8.) + initial[3].right()) / 2.0 - track.center().x).abs()
                < px(0.01)
        );
        for pair in initial.windows(2) {
            assert_eq!(pair[1].center().x - pair[0].center().x, px(28.));
        }
        for selected in [1, 2, 3, 0] {
            vcx.simulate_click(initial[selected].center(), gpui::Modifiers::default());
            vcx.run_until_parked();
            workspace.update(vcx, |w, cx| {
                w.live_tabs.settle();
                cx.notify();
            });
            vcx.run_until_parked();
            assert_eq!(workspace.read_with(vcx, |w, _| w.active), selected);
            for (i, selector) in selectors.iter().enumerate() {
                let tab = vcx.debug_bounds(*selector).unwrap();
                assert_eq!(tab, initial[i]);
                if i == selected {
                    assert_eq!(
                        vcx.debug_bounds("tab-focus").unwrap().center().x,
                        tab.center().x
                    );
                }
                let panel = vcx
                    .debug_bounds(["panel-0", "panel-1", "panel-2", "panel-3"][i])
                    .unwrap();
                assert_eq!(tab.bottom() + px(6.), panel.top());
            }
        }
    }

    /// Tab and camera targets must already be final while the closing surface
    /// is still mounted. Retirement must not trigger a second layout move.
    #[gpui::test]
    fn closing_tabs_target_survivors_before_surface_retirement(cx: &mut gpui::TestAppContext) {
        for initial in [0, 2, 4] {
            let (workspace, vcx) = cx.add_window_view(|_, cx| {
                let mut w = Workspace::for_test(learning::Coach::new(), cx);
                w.show_sidebar = false;
                w.show_minimap = false;
                for i in 0..5 {
                    w.push_test_panel(&format!("panel-{i}"), cx);
                    w.slots[i].width_fraction = 1.0;
                    w.slots[i].close_progress = AnimatedValue::new(1.0, Duration::from_secs(60));
                }
                w.set_active(initial, cx);
                w
            });
            vcx.update(|window, cx| {
                workspace.update(cx, |w, cx| {
                    w.resolve_camera_target(1200.0);
                    w.camera_x[0] = w.camera_target[0];
                    let before_camera = w.camera_target[0];
                    let _ = w.render_workspace_bar(1200.0, false, 0.0, window, cx);
                    w.live_tabs.settle();
                    let closed_id = w.slots[initial].panel.entity_id().as_u64();
                    w.close_panel(&ClosePanel, window, cx);
                    w.resolve_camera_target(1200.0);
                    let _ = w.render_workspace_bar(1200.0, false, 0.0, window, cx);
                    assert_eq!(w.slots.len(), 5, "surface is still fading");
                    assert_eq!(w.live_tabs.strip.keys.len(), 4);
                    assert!(
                        !w.live_tabs
                            .strip
                            .keys
                            .iter()
                            .any(|(id, _)| *id == closed_id)
                    );
                    assert!(w.live_tabs.hit_targets.iter().all(|(i, _)| *i != initial));
                    assert!(
                        w.camera_target[0] <= before_camera + 0.01,
                        "closing must not pan right toward the successor's old position"
                    );
                    let targets = w.live_tabs.strip.slots.clone();
                    let keys = w.live_tabs.strip.keys.clone();
                    let camera = w.camera_target[0];
                    w.remove_finished_closing_panels(
                        Instant::now() + Duration::from_secs(61),
                        window,
                        cx,
                    );
                    w.resolve_camera_target(1200.0);
                    let _ = w.render_workspace_bar(1200.0, false, 0.0, window, cx);
                    assert_eq!(w.slots.len(), 4);
                    assert_eq!(w.camera_target[0], camera, "no second camera move");
                    assert_eq!(w.live_tabs.strip.keys, keys);
                    assert_eq!(w.live_tabs.strip.slots, targets, "no second tab move");
                    assert!(!w.slots[w.active].closing);
                    assert!(
                        w.slots[w.active]
                            .panel
                            .read(cx)
                            .input_focus_handle(cx)
                            .is_focused(window)
                    );
                });
            });
        }
    }

    #[gpui::test]
    fn closing_final_tab_shows_empty_workspace_before_surface_retirement(
        cx: &mut gpui::TestAppContext,
    ) {
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut w = Workspace::for_test(learning::Coach::new(), cx);
            w.push_test_panel("last", cx);
            w.slots[0].close_progress = AnimatedValue::new(1.0, Duration::from_secs(60));
            w
        });
        vcx.update(|window, cx| {
            workspace.update(cx, |w, cx| {
                w.close_panel(&ClosePanel, window, cx);
                let _ = w.render_workspace_bar(1200.0, false, 0.0, window, cx);
                assert_eq!(w.slots.len(), 1);
                assert!(w.live_tabs.hit_targets.is_empty());
                assert_eq!(w.live_tabs.strip.keys.len(), 1);
                assert!(w.live_tabs.strip.keys.contains(&(u64::MAX, 0)));
                assert!(w.focus_handle.is_focused(window));
            });
        });
    }

    #[gpui::test]
    fn live_tabs_stay_still_while_the_panel_camera_moves(cx: &mut gpui::TestAppContext) {
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut w = Workspace::for_test(learning::Coach::new(), cx);
            w.show_sidebar = false;
            for i in 0..4 {
                w.push_test_panel(&format!("panel-{i}"), cx);
            }
            w
        });
        let handle = vcx.update(|window, _| window.window_handle());
        vcx.simulate_window_resize(handle, gpui::size(px(1200.0), px(700.0)));
        vcx.run_until_parked();
        let selectors = [
            "live-session-tab-0",
            "live-session-tab-1",
            "live-session-tab-2",
            "live-session-tab-3",
        ];
        let initial = selectors.map(|selector| vcx.debug_bounds(selector).unwrap());
        let panel_left = vcx.debug_bounds("panel-1").unwrap().left();
        for camera in [4.0, 12.0, 20.0] {
            workspace.update(vcx, |w, cx| {
                w.camera_x[0] = camera;
                w.camera_target[0] = camera;
                w.camera_started[0] = None;
                w.camera_dirty[0] = false;
                cx.notify();
            });
            vcx.run_until_parked();
            for (i, selector) in selectors.iter().enumerate() {
                assert_eq!(vcx.debug_bounds(*selector).unwrap(), initial[i]);
            }
            assert!(
                (panel_left - vcx.debug_bounds("panel-1").unwrap().left() - px(camera)).abs()
                    < px(0.01)
            );
        }
    }

    #[gpui::test]
    fn live_tabs_switch_rows_and_stay_detached_from_panels(cx: &mut gpui::TestAppContext) {
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut workspace = Workspace::for_test(learning::Coach::new(), cx);
            workspace.show_sidebar = false;
            for name in ["First session", "Second session", "Another workspace"] {
                workspace.push_test_panel(name, cx);
            }
            workspace.slots[2].row = 1;
            workspace
        });
        vcx.run_until_parked();
        let first = vcx.debug_bounds("live-session-tab-0").unwrap();
        let other = vcx.debug_bounds("live-session-tab-2").unwrap();
        assert_eq!(first.bottom(), other.bottom());
        assert_eq!(first.size.height, px(24.));
        assert_eq!(first.size.height, other.size.height);
        assert_eq!(first.size.width, 2. * other.size.width);
        assert_eq!(
            first.bottom() + px(6.),
            vcx.debug_bounds("panel-0").unwrap().top()
        );
        assert!(vcx.debug_bounds("workspace-bar").is_none());
        vcx.simulate_click(other.center(), gpui::Modifiers::default());
        vcx.run_until_parked();
        workspace.read_with(vcx, |workspace, _| {
            assert_eq!(workspace.active, 2);
            assert_eq!(workspace.active_row, 1);
            assert!(!workspace.overview);
        });
        assert!(vcx.debug_bounds("live-session-tab-2-focused").is_some());
        assert!(vcx.debug_bounds("live-session-tab-0-focused").is_none());
    }

    #[gpui::test]
    fn live_tabs_all_remain_visible_during_resize_and_keyboard_navigation(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(crate::bind_workspace_keys);
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut workspace = Workspace::for_test(learning::Coach::new(), cx);
            for index in 0..12 {
                workspace.push_test_panel(&format!("A long session title number {index}"), cx);
            }
            workspace
        });
        let handle = vcx.update(|window, cx| {
            window.focus(&workspace.read(cx).focus_handle.clone(), cx);
            window.window_handle()
        });
        vcx.simulate_window_resize(handle, gpui::size(px(800.), px(600.)));
        vcx.run_until_parked();
        vcx.simulate_keystrokes("super-p");
        vcx.run_until_parked();
        assert_eq!(workspace.read_with(vcx, |w, _| w.active), 11);
        let track = vcx.debug_bounds("live-session-tabs").unwrap();
        let selected = vcx.debug_bounds("live-session-tab-11").unwrap();
        assert!(selected.left() >= track.left());
        assert!(
            selected.right() <= track.right() + px(1.),
            "selected={selected:?}, track={track:?}"
        );
        workspace.update(vcx, |w, cx| {
            // Finish both independent animations before checking selection.
            w.camera_x[w.active_row] = w.camera_target[w.active_row];
            w.camera_started[w.active_row] = None;
            w.live_tabs.settle();
            cx.notify();
        });
        vcx.run_until_parked();
        assert_eq!(
            vcx.debug_bounds("live-session-tab-11").unwrap().size.width,
            px(6.)
        );
        vcx.simulate_keystrokes("super-u");
        vcx.run_until_parked();
        workspace.update(vcx, |w, cx| {
            // Finish both independent animations before checking selection.
            w.camera_x[w.active_row] = w.camera_target[w.active_row];
            w.camera_started[w.active_row] = None;
            w.live_tabs.settle();
            cx.notify();
        });
        vcx.run_until_parked();
        let first = vcx.debug_bounds("live-session-tab-0").unwrap();
        assert!(first.left() >= track.left());
        let slot = vcx.debug_bounds("live-session-tab-0-slot").unwrap();
        vcx.simulate_mouse_move(slot.center(), None, gpui::Modifiers::default());
        vcx.run_until_parked();
        workspace.update(vcx, |w, cx| {
            assert_eq!(
                w.live_tabs.hovered,
                Some(w.slots[0].panel.entity_id().as_u64())
            );
            w.live_tabs.settle();
            cx.notify();
        });
        vcx.run_until_parked();
        vcx.executor().advance_clock(Duration::from_secs(1));
        vcx.run_until_parked();
        // Titles appear below the stroke. Only the action buttons have tooltips.
        assert!(vcx.debug_bounds("live-session-tab-tooltip").is_none());
        let close = vcx.debug_bounds("close-session-button-0").unwrap();
        vcx.simulate_mouse_move(close.center(), None, gpui::Modifiers::default());
        vcx.run_until_parked();
        vcx.executor().advance_clock(Duration::from_secs(1));
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("live-session-tab-tooltip").is_some());
        for width in [1440., 800., 640., 480., 1000.] {
            vcx.simulate_window_resize(handle, gpui::size(px(width), px(600.)));
            vcx.run_until_parked();
            // Resize retargets camera/tab motion. Click settled geometry rather
            // than bounds from an animation frame that can move before dispatch.
            workspace.update(vcx, |workspace, cx| {
                workspace.camera_x[workspace.active_row] =
                    workspace.camera_target[workspace.active_row];
                workspace.camera_started[workspace.active_row] = None;
                workspace.live_tabs.settle();
                cx.notify();
            });
            vcx.run_until_parked();
            let track = vcx.debug_bounds("live-session-tabs").unwrap();
            // Every mark is inside its own hit target, including on compact windows.
            for index in 0..12 {
                let tab = vcx
                    .debug_bounds(Box::leak(
                        format!("live-session-tab-{index}").into_boxed_str(),
                    ))
                    .unwrap();
                assert!(tab.left() >= track.left());
                assert!(
                    tab.right() <= track.right() + px(1.),
                    "window={width} index={index} tab={tab:?} track={track:?}"
                );
                assert!(tab.size.width > px(0.) && tab.size.width <= px(6.));
                let hit = vcx
                    .debug_bounds(format!("live-session-tab-{index}-slot").leak())
                    .unwrap();
                assert!(hit.contains(&tab.center()));
            }
            let last = vcx.debug_bounds("live-session-tab-11").unwrap();
            let plus = vcx.debug_bounds("tab-new-session").unwrap();
            assert!(plus.left() >= last.right());
            assert!(vcx.debug_bounds("edge-new-session").is_none());
            let previous = vcx.debug_bounds("live-session-tab-10").unwrap();
            let x = track.left()
                + px(workspace.read_with(vcx, |w, _| {
                    w.live_tabs
                        .hit_targets
                        .iter()
                        .find(|(i, _)| *i == 11)
                        .unwrap()
                        .1
                }));
            vcx.simulate_click(gpui::point(x, last.center().y), gpui::Modifiers::default());
            vcx.run_until_parked();
            assert_eq!(
                workspace.read_with(vcx, |w, _| w.active),
                11,
                "width={width}, last={last:?}, previous={previous:?}, x={x:?}"
            );
            workspace.update_in(vcx, |workspace, window, cx| {
                assert_eq!(workspace.navigation_state(window, cx)["keyboard_panel"], 11);
                assert_eq!(workspace.test_coach().trace("new_panel").slow_paths, 0);
            });
        }
    }

    #[gpui::test]
    fn live_tabs_reserve_space_in_normal_mode_and_beside_minimap(cx: &mut gpui::TestAppContext) {
        let (_, vcx) = cx.add_window_view(|_, cx| {
            let mut workspace = Workspace::for_test(learning::Coach::new(), cx);
            workspace.layout_mode = crate::config::LayoutMode::Normal;
            workspace.enable_test_minimap();
            for index in 0..24 {
                workspace.push_test_panel(&format!("Session {index}"), cx);
            }
            workspace
        });
        vcx.run_until_parked();
        let tabs = vcx.debug_bounds("live-session-tabs").unwrap();
        assert!(tabs.right() < vcx.debug_bounds("minimap").unwrap().left());
        assert!(tabs.bottom() <= vcx.debug_bounds("panel-0").unwrap().top());
        for index in 0..24 {
            let tab = vcx
                .debug_bounds(Box::leak(
                    format!("live-session-tab-{index}").into_boxed_str(),
                ))
                .unwrap();
            assert!(tab.left() >= tabs.left());
            assert!(tab.right() <= tabs.right() + px(1.));
        }
    }

    #[gpui::test]
    fn empty_workspace_does_not_mark_another_rows_session_as_focused(
        cx: &mut gpui::TestAppContext,
    ) {
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut workspace = Workspace::for_test(learning::Coach::new(), cx);
            workspace.push_test_panel("Session", cx);
            workspace.select_row(2, 0);
            workspace
        });
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("live-session-empty-tab").is_some());
        assert!(vcx.debug_bounds("live-session-tab-0-focused").is_none());
        let tab = vcx.debug_bounds("live-session-tab-0").unwrap();
        vcx.simulate_click(tab.center(), gpui::Modifiers::default());
        vcx.run_until_parked();
        assert_eq!(workspace.read_with(vcx, |w, _| w.active_row), 0);
        assert!(vcx.debug_bounds("live-session-empty-tab").is_none());
        assert!(vcx.debug_bounds("live-session-tab-0-focused").is_some());
    }

    #[gpui::test]
    fn changing_panel_width_does_not_reflow_the_strip(cx: &mut gpui::TestAppContext) {
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut w = Workspace::for_test(learning::Coach::new(), cx);
            for i in 0..5 {
                w.push_test_panel(&format!("session-{i}"), cx);
            }
            w
        });
        vcx.run_until_parked();
        let initial = workspace.read_with(vcx, |w, _| w.live_tabs.hit_targets.clone());
        for fraction in [0.25, 0.5, 1.] {
            workspace.update(vcx, |w, cx| {
                for slot in &mut w.slots {
                    slot.width_fraction = fraction;
                }
                w.camera_dirty.fill(true);
                cx.notify();
            });
            vcx.run_until_parked();
            workspace.read_with(vcx, |w, _| assert_eq!(w.live_tabs.hit_targets, initial));
        }
    }
}
