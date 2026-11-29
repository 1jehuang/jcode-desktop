//! Compact chrome is a presentation of the same workspace, not a saved layout.
use super::*;

const COMPACT_BREAKPOINT: f32 = 1100.0;
pub(super) const SINGLE_PANEL_BREAKPOINT: f32 = 1100.0;
pub(super) const SIDEBAR_HOVER_TRIGGER_WIDTH: f32 = 18.0;
pub(super) const SIDEBAR_HOVER_EXIT_GRACE: f32 = 16.0;

pub(super) fn is_compact(width: f32) -> bool {
    width < COMPACT_BREAKPOINT
}

/// Compact windows reserve no sidebar column at all. Sessions get the full
/// width, and the sidebar opens as an overlay from the tab row's menu button.
pub(super) fn sidebar_width(visible: bool, compact: bool) -> f32 {
    if visible && !compact {
        SIDEBAR_WIDTH
    } else {
        0.0
    }
}

/// Drawer dismissal is immediate: retaining sidebar controls would intercept
/// input, while dropping only the children would flash an empty closing shell.
/// GPUI has no inert subtree API, so this live navigation surface deliberately
/// uses entrance-only motion. Every reopen starts a fresh bounded entrance.
pub(super) type VisibilityMotion = jcode_desktop_motion::MenuEntrance;

impl Workspace {
    pub(super) fn render_sidebar_resize_handle(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        div()
            .id("sidebar-resize-handle")
            .debug_selector(|| "sidebar-resize-handle".into())
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(self.sidebar_custom_width - 4.0))
            .w(px(8.0))
            .cursor(gpui::CursorStyle::ResizeLeftRight)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    if event.click_count == 2 {
                        this.sidebar_custom_width = SIDEBAR_WIDTH;
                    } else {
                        this.sidebar_resizing = true;
                    }
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    pub(super) fn render_sidebar_resize_overlay(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        div()
            .id("sidebar-resize-overlay")
            .absolute()
            .top_0()
            .bottom_0()
            .left_0()
            .right_0()
            .occlude()
            .cursor(gpui::CursorStyle::ResizeLeftRight)
            .on_mouse_move(
                cx.listener(|this, event: &gpui::MouseMoveEvent, window, cx| {
                    if event.dragging() {
                        this.sidebar_custom_width = f32::from(event.position.x).clamp(
                            180.0,
                            (f32::from(window.viewport_size().width) * 0.4)
                                .min(480.0)
                                .max(180.0),
                        );
                    } else {
                        this.sidebar_resizing = false;
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.sidebar_resizing = false;
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_up_out(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.sidebar_resizing = false;
                    cx.notify();
                }),
            )
            .into_any_element()
    }
    /// Toggle the visible sidebar surface, not the hidden column preference.
    /// Narrow windows use a drawer and keep sessions at full width. Wide
    /// windows toggle the persistent column without changing panel slots.
    pub(super) fn toggle_sidebar(
        &mut self,
        _: &ToggleSidebar,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if is_compact(f32::from(window.viewport_size().width)) {
            self.compact_sidebar_open = !self.compact_sidebar_open;
            if self.compact_sidebar_open {
                self.show_sidebar = true;
            }
        } else {
            self.compact_sidebar_open = false;
            self.sidebar_hover_open = false;
            self.show_sidebar = !self.show_sidebar;
        }
        cx.notify();
    }

    /// The only compact sidebar affordance: a pill in the tab row where the
    /// FPS readout normally sits. Workspaces stay reachable through the
    /// numbered tab groups, so no extra column is spent on them.
    pub(super) fn render_compact_menu_button(
        &self,
        left: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        div()
            .id("compact-sidebar-toggle")
            .debug_selector(|| "compact-sidebar-toggle".into())
            .absolute()
            .left(px(left + 4.0))
            .top_0()
            .size(px(28.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .text_size(px(15.0))
            .text_color(Theme::global().TEXT_DIM)
            .occlude()
            .tooltip(|_, cx| {
                cx.new(|_| super::remotes::HeaderTooltip("Show sidebar (Ctrl+B)".into()))
                    .into()
            })
            .hover(|el| {
                el.bg(Theme::global().PANEL_BG)
                    .text_color(Theme::global().TEXT)
            })
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    if this.show_sidebar {
                        this.compact_sidebar_open = !this.compact_sidebar_open;
                    } else {
                        // Restores a sidebar hidden with Ctrl+B or its hide
                        // button. Wide windows reset the drawer flag on render.
                        this.show_sidebar = true;
                        this.compact_sidebar_open = true;
                    }
                    // The drawer owns Escape while open. A persistent sidebar
                    // toggle must leave keyboard focus in the chat composer.
                    if is_compact(f32::from(window.viewport_size().width)) {
                        window.focus(&this.focus_handle, cx);
                    }
                    cx.notify();
                }),
            )
            .child("☰")
            .into_any_element()
    }

    pub(super) fn handle_sidebar_hover_mouse_move(
        &mut self,
        event: &gpui::MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.show_sidebar
            || self.single_panel
            || is_compact(f32::from(window.viewport_size().width))
        {
            return;
        }
        let x = f32::from(event.position.x);
        if !self.sidebar_hover_open {
            if !event.dragging() && x <= SIDEBAR_HOVER_TRIGGER_WIDTH {
                self.sidebar_hover_open = true;
                cx.notify();
            }
        } else if !self.sidebar_resizing && x > self.sidebar_custom_width + SIDEBAR_HOVER_EXIT_GRACE
        {
            self.sidebar_hover_open = false;
            cx.notify();
        }
    }

    pub(super) fn render_hover_sidebar_overlay(
        &mut self,
        fullscreen: bool,
        progress: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let width = self.sidebar_custom_width;
        let offset = -width * (1.0 - progress);
        div()
            .id("hover-sidebar-overlay")
            .debug_selector(|| "hover-sidebar-overlay".into())
            .opacity(progress)
            .absolute()
            .left(px(offset))
            .top_0()
            .bottom_0()
            .w(px(width))
            .bg(Theme::global().HEADER_BG)
            .border_r_1()
            .border_color(Theme::global().PANEL_BORDER)
            .shadow_lg()
            .occlude()
            .child(self.render_sidebar(fullscreen, cx))
            .into_any_element()
    }

    pub(super) fn render_compact_sidebar_overlay(
        &mut self,
        fullscreen: bool,
        progress: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let offset = -SIDEBAR_WIDTH * (1.0 - progress);
        div()
            .opacity(progress)
            .absolute()
            .top_0()
            .bottom_0()
            .left_0()
            .right_0()
            .debug_selector(|| "compact-sidebar-overlay".into())
            .child(
                div()
                    .id("compact-sidebar-backdrop")
                    .debug_selector(|| "compact-sidebar-backdrop".into())
                    .absolute()
                    .size_full()
                    .bg(gpui::rgba(0x00000066))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.compact_sidebar_open = false;
                            this.focus_active(window, cx);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left(px(offset))
                    .top_0()
                    .bottom_0()
                    .w(px(SIDEBAR_WIDTH))
                    .bg(Theme::global().HEADER_BG)
                    .border_r_1()
                    .border_color(Theme::global().PANEL_BORDER)
                    .occlude()
                    .child(self.render_sidebar(fullscreen, cx)),
            )
            .child(
                div()
                    .id("compact-sidebar-close")
                    .debug_selector(|| "compact-sidebar-close".into())
                    .absolute()
                    .left(px(SIDEBAR_WIDTH + 8.0 + offset))
                    .top(px(10.0))
                    .size(px(36.0))
                    .rounded_md()
                    .bg(Theme::global().PANEL_BG)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child("×")
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.compact_sidebar_open = false;
                            this.focus_active(window, cx);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn sidebar_edge_drag_resizes_and_clamps_without_changing_compact_drawer(
        cx: &mut gpui::TestAppContext,
    ) {
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut w = Workspace::for_test(learning::Coach::new(), cx);
            w.push_test_panel("Resize", cx);
            w
        });
        let handle = vcx.update(|window, _| window.window_handle());
        vcx.simulate_window_resize(handle, gpui::size(px(1600.), px(900.)));
        vcx.run_until_parked();
        for (target, expected) in [(320., 320.), (900., 480.), (100., 180.)] {
            let edge = vcx.debug_bounds("sidebar-resize-handle").unwrap();
            let start = gpui::point(edge.left() + px(1.), edge.center().y);
            let end = gpui::point(px(target), start.y);
            vcx.simulate_mouse_down(start, gpui::MouseButton::Left, Default::default());
            vcx.run_until_parked();
            vcx.simulate_mouse_move(end, gpui::MouseButton::Left, Default::default());
            vcx.run_until_parked();
            vcx.simulate_mouse_up(end, gpui::MouseButton::Left, Default::default());
            vcx.run_until_parked();
            assert_eq!(
                vcx.debug_bounds("sidebar").unwrap().size.width,
                px(expected)
            );
            workspace.read_with(vcx, |w, _| assert!(!w.sidebar_resizing));
        }
        vcx.simulate_window_resize(handle, gpui::size(px(800.), px(600.)));
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("sidebar-resize-handle").is_none());
        workspace.update(vcx, |w, cx| {
            w.compact_sidebar_open = true;
            cx.notify();
        });
        vcx.run_until_parked();
        assert_eq!(
            vcx.debug_bounds("sidebar").unwrap().size.width,
            px(SIDEBAR_WIDTH)
        );
    }

    #[gpui::test]
    fn super_b_opens_and_closes_compact_sidebar(cx: &mut gpui::TestAppContext) {
        cx.update(crate::bind_workspace_keys);
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut w = Workspace::for_test(learning::Coach::new(), cx);
            w.push_test_panel("Draft", cx);
            w
        });
        vcx.update(|_, cx| cx.set_reduce_motion(true));
        let handle = vcx.update(|window, _| window.window_handle());
        vcx.simulate_window_resize(handle, gpui::size(px(800.), px(600.)));
        vcx.run_until_parked();

        // Reveal both a responsive-hidden sidebar and an explicitly hidden one.
        for preference in [true, false] {
            workspace.update(vcx, |w, cx| {
                w.show_sidebar = preference;
                w.compact_sidebar_open = false;
                cx.notify();
            });
            vcx.run_until_parked();
            assert!(vcx.debug_bounds("sidebar").is_none());
            vcx.update(|window, cx| {
                let w = workspace.read(cx);
                let focus = if preference {
                    w.focus_handle.clone()
                } else {
                    w.slots[0].panel.read(cx).input_focus_handle(cx)
                };
                window.focus(&focus, cx);
                assert!(focus.is_focused(window));
            });
            vcx.simulate_keystrokes("super-b");
            vcx.run_until_parked();
            assert!(vcx.debug_bounds("compact-sidebar-overlay").is_some());
            assert!(vcx.debug_bounds("sidebar").is_some());
            workspace.read_with(vcx, |w, _| {
                assert!(w.show_sidebar);
                assert!(w.compact_sidebar_open);
            });
            let canvas = vcx.debug_bounds("workspace-canvas").unwrap();
            assert_eq!(canvas.left(), px(0.0));
            assert_eq!(canvas.right(), px(800.0));

            vcx.simulate_keystrokes("super-b");
            vcx.run_until_parked();
            assert!(vcx.debug_bounds("compact-sidebar-overlay").is_none());
            assert!(vcx.debug_bounds("sidebar").is_none());
            workspace.read_with(vcx, |w, _| {
                assert!(
                    w.show_sidebar,
                    "closing the drawer keeps the column preference"
                );
                assert!(!w.compact_sidebar_open);
            });
        }

        // Growing while the drawer is open restores the column and clears
        // overlay state before the next shrink.
        vcx.simulate_keystrokes("super-b");
        vcx.run_until_parked();
        vcx.simulate_window_resize(handle, gpui::size(px(1600.), px(900.)));
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("compact-sidebar-overlay").is_none());
        assert!(vcx.debug_bounds("sidebar").is_some());
        workspace.read_with(vcx, |w, _| assert!(!w.compact_sidebar_open));
        vcx.simulate_window_resize(handle, gpui::size(px(800.), px(600.)));
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("sidebar").is_none());
    }

    #[gpui::test]
    fn super_b_toggles_wide_sidebar_column(cx: &mut gpui::TestAppContext) {
        cx.update(crate::bind_workspace_keys);
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut w = Workspace::for_test(learning::Coach::new(), cx);
            w.push_test_panel("Draft", cx);
            w
        });
        let handle = vcx.update(|window, _| window.window_handle());
        vcx.simulate_window_resize(handle, gpui::size(px(1600.), px(900.)));
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            let focus = workspace.read(cx).focus_handle.clone();
            window.focus(&focus, cx);
        });
        assert!(vcx.debug_bounds("sidebar").is_some());
        vcx.simulate_keystrokes("super-b");
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("sidebar").is_none());
        workspace.read_with(vcx, |w, _| {
            assert!(!w.show_sidebar);
            assert!(!w.compact_sidebar_open);
        });
        assert_eq!(
            vcx.debug_bounds("workspace-canvas").unwrap().left(),
            px(0.0)
        );
        vcx.simulate_keystrokes("super-b");
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("sidebar").is_some());
        workspace.read_with(vcx, |w, _| assert!(w.show_sidebar));
    }

    #[test]
    fn drawer_entrance_has_intermediate_frames_and_bounded_idle() {
        let mut motion = VisibilityMotion::default();
        let now = Instant::now();
        let duration = std::time::Duration::from_millis(180);
        assert_eq!(motion.update(false, now, duration), 0.0);
        assert!(!motion.is_animating());
        assert_eq!(motion.update(true, now, duration), 0.0);
        let midway = motion.update(true, now + duration / 2, duration);
        assert!(midway > 0.0 && midway < 1.0);
        assert_eq!(motion.update(true, now + duration, duration), 1.0);
        assert!(!motion.is_animating());
        assert_eq!(motion.update(true, now + duration * 5, duration), 1.0);
        assert!(!motion.is_animating());
    }

    #[test]
    fn drawer_dismissal_is_immediate_and_reopen_starts_fresh() {
        let mut motion = VisibilityMotion::default();
        let now = Instant::now();
        let duration = std::time::Duration::from_millis(180);
        motion.update(true, now, duration);
        assert!(motion.update(true, now + duration / 2, duration) > 0.0);
        assert_eq!(motion.update(false, now + duration / 2, duration), 0.0);
        assert!(!motion.is_animating());
        assert_eq!(motion.update(true, now + duration / 2, duration), 0.0);
        assert!(motion.is_animating());
        assert_eq!(
            motion.update(true, now + duration / 2, std::time::Duration::ZERO),
            1.0
        );
        assert!(!motion.is_animating());
        assert_eq!(motion.update(false, now, std::time::Duration::ZERO), 0.0);
        assert!(!motion.is_animating());
    }

    #[gpui::test]
    fn resize_prioritizes_one_chat_and_restores_width_presets(cx: &mut gpui::TestAppContext) {
        cx.update(crate::bind_workspace_keys);
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut w = Workspace::for_test(learning::Coach::new(), cx);
            for name in ["First", "Second"] {
                w.push_test_panel(name, cx);
            }
            for slot in &mut w.slots {
                slot.width_fraction = 0.5;
                slot.animated_width =
                    AnimatedValue::new(0.5, transition::policy(Transition::PanelWidth).duration);
            }
            w.active = 1;
            w
        });
        let handle = vcx.update(|window, _| window.window_handle());
        for (width, height) in [
            (1600., 900.),
            (960., 700.),
            (800., 600.),
            (640., 480.),
            (480., 640.),
            (1600., 600.),
        ] {
            vcx.simulate_window_resize(handle, gpui::size(px(width), px(height)));
            vcx.run_until_parked();
            vcx.update(|window, _| window.refresh());
            vcx.run_until_parked();
            let canvas = vcx.debug_bounds("workspace-canvas").unwrap();
            let panel = vcx.debug_bounds("panel-1").unwrap();
            assert!(
                panel.left() >= canvas.left() - px(1.0),
                "{width}: {panel:?} vs {canvas:?}"
            );
            assert!(
                panel.right() <= canvas.right() + px(1.0),
                "{width}: {panel:?} vs {canvas:?}"
            );
            assert!(panel.bottom() <= px(height));
            if is_compact(width) {
                assert!(vcx.debug_bounds("sidebar").is_none());
                assert!(vcx.debug_bounds("compact-sidebar-toggle").is_some());
                assert_eq!(canvas.left(), px(0.0));
                assert_eq!(canvas.right(), px(width));
                assert!((panel.size.width - canvas.size.width).abs() < px(2.0));
                if let Some(other) = vcx.debug_bounds("panel-0") {
                    assert!(other.right() <= canvas.left() + px(1.0));
                }
            } else {
                assert!(vcx.debug_bounds("compact-sidebar-toggle").is_none());
                assert_eq!(
                    vcx.debug_bounds("sidebar").unwrap().size.width,
                    px(SIDEBAR_WIDTH)
                );
                assert!((panel.size.width - canvas.size.width / 2.0).abs() < px(2.0));
            }
            workspace.read_with(vcx, |w, _| {
                assert!(w.show_sidebar);
                assert_eq!(w.active, 1);
                assert!(w.slots.iter().all(|s| s.width_fraction == 0.5));
            });
        }
    }

    #[gpui::test]
    fn reduced_motion_drawer_snaps_and_dismissal_restores_input(cx: &mut gpui::TestAppContext) {
        cx.update(crate::bind_workspace_keys);
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut w = Workspace::for_test(learning::Coach::new(), cx);
            w.push_test_panel("Draft", cx);
            w
        });
        vcx.update(|_, cx| cx.set_reduce_motion(true));
        let handle = vcx.update(|window, _| window.window_handle());
        vcx.simulate_window_resize(handle, gpui::size(px(800.), px(600.)));
        vcx.run_until_parked();
        let toggle = vcx.debug_bounds("compact-sidebar-toggle").unwrap();
        vcx.simulate_click(toggle.center(), gpui::Modifiers::default());
        vcx.run_until_parked();
        assert_eq!(vcx.debug_bounds("sidebar").unwrap().left(), px(0.0));
        workspace.read_with(vcx, |w, _| {
            assert!(w.compact_sidebar_open);
            assert!(!w.compact_sidebar_motion.is_animating());
        });
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("compact-sidebar-overlay").is_none());
        vcx.simulate_input("Input restored");
        workspace.read_with(vcx, |w, cx| {
            assert!(!w.compact_sidebar_open);
            assert!(!w.compact_sidebar_motion.is_animating());
            assert_eq!(
                w.slots[0].panel.read(cx).input.read(cx).content.as_ref(),
                "Input restored"
            );
        });
    }

    #[gpui::test]
    fn sidebar_hide_and_show_buttons_round_trip(cx: &mut gpui::TestAppContext) {
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut w = Workspace::for_test(learning::Coach::new(), cx);
            w.push_test_panel("Hide", cx);
            w
        });
        let handle = vcx.update(|window, _| window.window_handle());
        let click = |vcx: &mut gpui::VisualTestContext, selector: &'static str| {
            let bounds = vcx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("missing {selector}"));
            vcx.simulate_click(bounds.center(), gpui::Modifiers::default());
            vcx.run_until_parked();
        };
        // Wide window: the sidebar button hides it, the tab-row pill restores it.
        vcx.simulate_window_resize(handle, gpui::size(px(1440.), px(800.)));
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("sidebar").is_some());
        click(vcx, "sidebar-hide");
        assert!(vcx.debug_bounds("sidebar").is_none());
        assert!(!workspace.read_with(vcx, |w, _| w.show_sidebar));
        click(vcx, "compact-sidebar-toggle");
        assert!(vcx.debug_bounds("sidebar").is_some());
        assert!(vcx.debug_bounds("compact-sidebar-toggle").is_none());
        // Compact window: the same button only dismisses the drawer. Snap the
        // drawer so the click lands on its settled position.
        vcx.update(|_, cx| cx.set_reduce_motion(true));
        vcx.simulate_window_resize(handle, gpui::size(px(640.), px(600.)));
        vcx.run_until_parked();
        click(vcx, "compact-sidebar-toggle");
        assert!(workspace.read_with(vcx, |w, _| w.compact_sidebar_open));
        click(vcx, "sidebar-hide");
        workspace.read_with(vcx, |w, _| {
            assert!(!w.compact_sidebar_open);
            assert!(w.show_sidebar);
        });
    }

    #[gpui::test]
    fn compact_sidebar_opens_without_reflow_and_escape_preserves_draft(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(crate::bind_workspace_keys);
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut w = Workspace::for_test(learning::Coach::new(), cx);
            w.push_test_panel("Draft", cx);
            w
        });
        let handle = vcx.update(|window, _| window.window_handle());
        vcx.simulate_window_resize(handle, gpui::size(px(800.), px(600.)));
        vcx.run_until_parked();
        workspace.update(vcx, |w, cx| {
            w.focus_pending = true;
            cx.notify();
        });
        vcx.run_until_parked();
        vcx.simulate_input("Keep this draft");
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        let before = vcx.debug_bounds("workspace-canvas").unwrap();
        for dismiss in ["escape", "close", "backdrop"] {
            vcx.update(|window, _| window.refresh());
            vcx.run_until_parked();
            let toggle = vcx.debug_bounds("compact-sidebar-toggle").unwrap();
            vcx.simulate_click(toggle.center(), gpui::Modifiers::default());
            vcx.run_until_parked();
            // Settle deterministically without a wall-clock sleep. The first
            // frame still exercises the real entrance geometry.
            workspace.update(vcx, |w, cx| {
                w.compact_sidebar_motion
                    .update(true, Instant::now(), std::time::Duration::ZERO);
                cx.notify();
            });
            vcx.run_until_parked();
            assert!(vcx.debug_bounds("sidebar").is_some());
            assert_eq!(vcx.debug_bounds("workspace-canvas").unwrap(), before);
            match dismiss {
                "escape" => vcx.simulate_keystrokes("escape"),
                "close" => {
                    let close = vcx.debug_bounds("compact-sidebar-close").unwrap();
                    vcx.simulate_click(close.center(), gpui::Modifiers::default());
                }
                _ => {
                    vcx.simulate_click(gpui::point(px(750.), px(300.)), gpui::Modifiers::default())
                }
            }
            vcx.run_until_parked();
            assert!(
                vcx.debug_bounds("compact-sidebar-overlay").is_none(),
                "{dismiss}"
            );
            workspace.read_with(vcx, |w, cx| {
                assert!(!w.compact_sidebar_open);
                assert!(!w.compact_sidebar_motion.is_animating());
                assert_eq!(
                    w.slots[0].panel.read(cx).input.read(cx).content.as_ref(),
                    "Keep this draft"
                );
            });
        }
        // Explicitly hiding the sidebar remains respected across resizing,
        // with the menu pill left as the mouse path to bring it back.
        workspace.update(vcx, |w, cx| {
            w.show_sidebar = false;
            cx.notify();
        });
        for width in [800., 1600., 640.] {
            vcx.simulate_window_resize(handle, gpui::size(px(width), px(600.)));
            vcx.run_until_parked();
            assert!(vcx.debug_bounds("sidebar").is_none());
            assert!(vcx.debug_bounds("compact-sidebar-overlay").is_none());
            assert!(vcx.debug_bounds("compact-sidebar-toggle").is_some());
        }
    }

    #[gpui::test]
    fn hover_edge_reveals_and_hides_unpinned_sidebar_without_reflow(cx: &mut gpui::TestAppContext) {
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut w = Workspace::for_test(learning::Coach::new(), cx);
            w.show_sidebar = false;
            w.push_test_panel("Draft", cx);
            w
        });
        vcx.update(|_, cx| cx.set_reduce_motion(true));
        let handle = vcx.update(|window, _| window.window_handle());
        vcx.simulate_window_resize(handle, gpui::size(px(1400.), px(800.)));
        vcx.run_until_parked();
        let canvas_before = vcx.debug_bounds("workspace-canvas").unwrap();
        assert!(vcx.debug_bounds("hover-sidebar-overlay").is_none());

        // Moving into the left hover trigger zone reveals the sidebar as an overlay.
        vcx.simulate_mouse_move(
            gpui::point(px(6.0), px(300.0)),
            None,
            gpui::Modifiers::default(),
        );
        vcx.run_until_parked();
        workspace.read_with(vcx, |w, _| {
            assert!(w.sidebar_hover_open);
            assert!(!w.show_sidebar);
        });
        assert!(vcx.debug_bounds("hover-sidebar-overlay").is_some());
        assert_eq!(
            vcx.debug_bounds("workspace-canvas").unwrap(),
            canvas_before
        );

        // Moving within the revealed sidebar keeps it open.
        vcx.simulate_mouse_move(
            gpui::point(px(120.0), px(300.0)),
            None,
            gpui::Modifiers::default(),
        );
        vcx.run_until_parked();
        workspace.read_with(vcx, |w, _| assert!(w.sidebar_hover_open));

        // Moving past the sidebar edge hides it again.
        vcx.simulate_mouse_move(
            gpui::point(px(SIDEBAR_WIDTH + 40.0), px(300.0)),
            None,
            gpui::Modifiers::default(),
        );
        vcx.run_until_parked();
        workspace.read_with(vcx, |w, _| assert!(!w.sidebar_hover_open));
        assert!(vcx.debug_bounds("hover-sidebar-overlay").is_none());
    }
}
