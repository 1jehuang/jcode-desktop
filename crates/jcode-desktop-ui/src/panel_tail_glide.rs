//! Smooth tail following for streamed text.
//!
//! Snapping to the end on every frame is correct for structural changes, but a
//! live row that grows by a block would lurch the transcript up in one frame.
//! Instead, while text streams, the scroll position is held for the layout
//! pass that measures the growth, then eased toward the new end.
//!
//! Streamed text is released in whole blocks a few times per second (see
//! `panel_stream_reveal`), so the follower deliberately does not try to scroll
//! continuously at the stream's pace. Each growth step gets one short ease-out
//! to the new end and then the view rests. Reading a still transcript that
//! occasionally steps forward is calmer than one in constant motion. The lag
//! is bounded so the newest line never falls far below the fold, but bounding
//! moves the view by the overflow rather than snapping all the way to the end.
//!
//! Positions are tracked as floats and painted on whole device pixels. Glyphs
//! are rasterised on the vertical pixel grid while quads are not, so a
//! fractional scroll would make text and its backgrounds shimmer against each
//! other and step unevenly between frames.

use super::*;

/// Duration of the ease-out that brings each growth step into view. Shorter
/// than the reveal's release interval, so the view comes to rest between
/// streamed blocks instead of drifting continuously.
const GLIDE: f32 = 0.12;
/// The least the live tail may trail the true end while streaming. The bound
/// scales up with the viewport so one tall card glides instead of jumping.
const MAX_LAG_PX: f32 = 240.0;
/// Smallest snap threshold. Gaps beyond three viewports snap (restores).
const MAX_GLIDE_PX: f32 = 160.0;
/// Ignore pathological frame gaps so a stale timestamp does not leap.
const MAX_STEP: Duration = Duration::from_millis(100);
/// How long after a turn stops producing output its tail still glides.
const LIVE_GRACE: Duration = Duration::from_millis(800);
/// Frame interval assumed for the first step of a glide.
const FIRST_STEP: Duration = Duration::from_millis(16);

/// Persistent state of the tail follower between frames.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct TailGlide {
    /// Time of the previous follow frame. `None` when not gliding.
    at: Option<Instant>,
    /// Unrounded scroll position, px from the top.
    position: f32,
    /// Start, end and progress (seconds) of the current ease-out.
    from: f32,
    to: f32,
    elapsed: f32,
    /// The previous frame held still at the end, possibly for a long time.
    held: bool,
    /// Last frame the turn was producing output. Growth right after a turn
    /// ends (response stats, the final tool result) still glides.
    live_at: Option<Instant>,
    /// Viewport height seen by the previous follow frame.
    viewport: f32,
    /// Fingerprint of the chrome pinned above the transcript (todo card,
    /// publish tracker). A change resizes the viewport in the coming layout.
    header: u64,
}

impl TailGlide {
    pub(super) fn active(&self) -> bool {
        self.at.is_some()
    }

    pub(super) fn reset(&mut self) {
        *self = Self {
            live_at: self.live_at,
            viewport: self.viewport,
            header: self.header,
            ..Self::default()
        };
    }

    /// Advance one frame toward `target` from `current` after `dt` seconds.
    /// Returns the new unrounded position. Never passes the target.
    fn step(&mut self, current: f32, target: f32, dt: f32, max_lag: f32) -> f32 {
        if dt <= 0.0 {
            return current;
        }
        let gap = (target - current).max(0.0);
        if gap <= 0.5 {
            return target;
        }
        // New growth (or something else moved the view) starts a fresh ease
        // from where the view is now.
        if (target - self.to).abs() > 0.5 || (current - self.position).abs() > 1.0 {
            self.from = current;
            self.to = target;
            self.elapsed = 0.0;
        }
        self.elapsed += dt;
        let t = (self.elapsed / GLIDE).min(1.0);
        let eased = 1.0 - (1.0 - t).powi(3);
        let mut next = (self.from + (self.to - self.from) * eased).clamp(current, target);
        if target - next > max_lag {
            next = target - max_lag;
        }
        if target - next <= 0.5 {
            next = target;
        }
        self.position = next;
        next
    }
}

impl Panel {
    /// A turn is producing output: text, reasoning, tool calls or results.
    /// The transcript may grow at any moment, so the tail is held by absolute
    /// position and growth glides in rather than being pinned by layout.
    fn tail_live(&self) -> bool {
        !self.streaming_text.is_empty()
            || !self.streaming_reasoning.is_empty()
            || self.activity_active()
    }

    /// Whether the follow position is eased rather than pinned this frame.
    pub(super) fn tail_gliding(&self) -> bool {
        self.stick_to_bottom && (self.tail_glide.active() || self.tail_live())
    }

    /// Keep a following transcript at its live tail. `snap` forces the
    /// immediate behaviour, for reduced motion.
    ///
    /// Every kind of growth at the tail glides: streamed text wrapping onto a
    /// new line, a tool card appearing, tool input or output filling in, the
    /// activity row, response stats. Only jumps larger than a few screens
    /// (history restores, reconnect recovery) snap. `_structural` is kept for
    /// callers. Row insertions are no longer a reason to jump.
    pub(super) fn follow_transcript_tail(
        &mut self,
        snap: bool,
        _structural: bool,
        header: u64,
        window: &mut Window,
    ) {
        let bounds = self.transcript_list.viewport_bounds();
        let viewport = f32::from(bounds.size.height);
        // The viewport itself changing height (the pinned todo card appearing
        // or growing after a todo call, a window resize) moves the end of the
        // scroll range without adding anything to read. Easing toward it
        // would drop the whole transcript and float it back up, so a resting
        // tail stays pinned to the end through the resize instead.
        let header_changed = std::mem::replace(&mut self.tail_glide.header, header) != header;
        let previous_viewport = std::mem::replace(&mut self.tail_glide.viewport, viewport);
        let resized = previous_viewport > 0.0 && (viewport - previous_viewport).abs() > 0.5;
        if self.stick_to_bottom
            && !snap
            && viewport > 0.0
            && (header_changed || resized)
            && self.tail_glide.held
        {
            // Layout pins the end whatever height the viewport turns out to
            // have. The next frame resumes holding from there.
            self.transcript_list.scroll_to_end();
            if self.tail_live() {
                self.tail_glide.live_at = Some(Instant::now());
            }
            window.request_animation_frame();
            return;
        }
        let max = f32::from(self.transcript_list.max_offset_for_scrollbar().y).max(0.0);
        let listed = -f32::from(self.transcript_list.scroll_px_offset_for_scrollbar().y);
        let now = Instant::now();
        if self.tail_live() {
            self.tail_glide.live_at = Some(now);
        }
        let live = self
            .tail_glide
            .live_at
            .is_some_and(|at| now.saturating_duration_since(at) < LIVE_GRACE);
        // Resume from the unrounded position unless something else moved the list.
        let current =
            if self.tail_glide.active() && (self.tail_glide.position - listed).abs() <= 1.0 {
                self.tail_glide.position
            } else {
                listed
            };
        let gap = max - current;
        let limit = (viewport * 3.0).max(MAX_GLIDE_PX);
        if snap
            || !self.stick_to_bottom
            || viewport <= 0.0
            // Shrinking (a live row settling, the activity row leaving) is
            // held at the new end below, the same as layout would clamp it.
            || gap > limit
        {
            self.tail_glide.reset();
            self.transcript_list.scroll_to_end();
            return;
        }
        if gap <= 0.5 {
            if live {
                // Hold this position so growth measured in the coming layout
                // pass is eased in next frame instead of jumping.
                self.transcript_list
                    .set_offset_from_scrollbar(point(px(0.), px(-max)));
                let glide = &mut self.tail_glide;
                glide.held = true;
                glide.position = max;
                glide.at = Some(now);
                // Streamed text grows every frame. Other growth (tool cards,
                // tool output) is noticed after paint by
                // `tail_growth_observer`, so a long tool run does not redraw
                // the panel every frame while nothing changes.
                if !self.streaming_text.is_empty() || !self.streaming_reasoning.is_empty() {
                    window.request_animation_frame();
                }
            } else {
                // Idle: let layout pin the end without scheduling frames.
                self.tail_glide.reset();
                self.transcript_list.scroll_to_end();
            }
            return;
        }
        // After holding still, the previous timestamp only says when the
        // tail was last checked, not a frame interval.
        let dt = self
            .tail_glide
            .at
            .filter(|_| !self.tail_glide.held)
            .map(|last| now.saturating_duration_since(last).min(MAX_STEP))
            .unwrap_or(FIRST_STEP)
            .as_secs_f32();
        self.tail_glide.held = false;
        self.tail_glide.at = Some(now);
        let max_lag = (viewport * 0.6).max(MAX_LAG_PX);
        let next = self.tail_glide.step(current, max, dt, max_lag);
        self.tail_glide.position = next;
        let scale = window.scale_factor().max(1.0);
        let painted = if next >= max {
            max
        } else {
            ((next * scale).round() / scale).min(max)
        };
        self.transcript_list
            .set_offset_from_scrollbar(point(px(0.), px(-painted)));
        window.request_animation_frame();
    }
}

impl Panel {
    /// Paints after the transcript list. Layout may have grown the content
    /// (a tool card, tool output, an image) without anything scheduling the
    /// next frame, which would leave the new rows below the fold until some
    /// unrelated redraw, then jump. Wake the follower as soon as it happens.
    pub(super) fn tail_growth_observer(&self, cx: &Context<Self>) -> gpui::AnyElement {
        let panel = cx.entity().downgrade();
        let list = self.transcript_list.clone();
        let following = self.stick_to_bottom;
        let held = self.tail_glide.position;
        // Mid-glide the follower already schedules its own frames. Only a
        // tail resting at the end needs waking when layout grows it.
        let resting = self.tail_glide.active() && self.tail_glide.held;
        gpui::canvas(
            |_, _, _| (),
            move |_, _, _, cx| {
                if !following || !resting {
                    return;
                }
                let max = f32::from(list.max_offset_for_scrollbar().y);
                if max <= held + 0.5 {
                    return;
                }
                cx.defer(move |cx| {
                    let _ = panel.update(cx, |_, cx| cx.notify());
                });
            },
        )
        .absolute()
        .size_full()
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Simulate blocks of `lines` 22px lines released every `interval` frames
    /// and return the per-frame scroll steps and the worst lag.
    fn simulate(lines: f32, interval: usize, frames: usize) -> (Vec<f32>, f32) {
        let mut glide = TailGlide::default();
        let dt = 1.0 / 60.0;
        let mut target = 0.0f32;
        let mut position = 0.0f32;
        let mut steps = Vec::new();
        let mut max_lag = 0.0f32;
        for frame in 0..frames {
            if frame % interval == 0 {
                target += lines * 22.0;
            }
            let next = glide.step(position, target, dt, MAX_LAG_PX);
            assert!(next <= target && next >= position, "monotonic, bounded");
            steps.push(next - position);
            position = next;
            max_lag = max_lag.max(target - position);
        }
        (steps, max_lag)
    }

    #[test]
    fn block_releases_step_forward_then_rest() {
        // A block of three lines every 150 ms, a typical chunked stream.
        let (steps, max_lag) = simulate(3.0, 9, 540);
        for (block, frames) in steps.chunks(9).enumerate() {
            assert_eq!(
                frames[8], 0.0,
                "block {block} settled before the next: {frames:?}"
            );
        }
        assert!(max_lag <= 3.0 * 22.0 + 0.5, "lag {max_lag}");
    }

    #[test]
    fn a_single_block_eases_in_and_settles() {
        let mut glide = TailGlide::default();
        let mut position = 0.0;
        let mut steps = Vec::new();
        for _ in 0..30 {
            let next = glide.step(position, 66.0, 1.0 / 60.0, MAX_LAG_PX);
            assert!(next <= 66.0 && next >= position);
            steps.push(next - position);
            position = next;
        }
        assert!(steps[0] < 66.0 * 0.4, "eased, not snapped: {}", steps[0]);
        assert!(
            steps.windows(2).all(|pair| pair[1] <= pair[0] + 0.5),
            "decelerates: {steps:?}"
        );
        assert_eq!(position, 66.0, "settles exactly on the tail");
        let settle = steps.iter().position(|step| *step == 0.0).unwrap();
        assert!(settle <= 9, "settled in {settle} frames");
    }

    #[test]
    fn lag_is_bounded_without_snapping_to_the_end() {
        let mut glide = TailGlide::default();
        let next = glide.step(0.0, 1_000.0, 1.0 / 60.0, MAX_LAG_PX);
        assert_eq!(next, 1_000.0 - MAX_LAG_PX);
    }

    fn gap(panel: &Panel) -> f32 {
        f32::from(
            panel.transcript_list.max_offset_for_scrollbar().y
                + panel.transcript_list.scroll_px_offset_for_scrollbar().y,
        )
    }

    fn frame(vcx: &mut gpui::VisualTestContext) {
        vcx.update(|window, cx| window.simulate_next_frame(cx));
        vcx.run_until_parked();
        std::thread::sleep(Duration::from_millis(8));
    }

    #[gpui::test]
    fn wrapped_streaming_lines_glide_into_view(cx: &mut gpui::TestAppContext) {
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut workspace =
                crate::workspace::Workspace::for_test(crate::learning::Coach::new(), cx);
            workspace.push_test_panel("tail-glide", cx);
            workspace
        });
        let panel = workspace.update(vcx, |workspace, _| workspace.test_panel(0).unwrap());
        panel.update(vcx, |panel, cx| {
            panel.animate_stream_in_tests = true;
            *panel.items = (0..60)
                .map(|n| Item::Assistant(format!("History {n}")))
                .collect();
            panel.apply(
                &ApiEvent::TextDelta {
                    message_id: None,
                    session_id: panel.session_id.clone(),
                    text: "Opening line.".into(),
                },
                cx,
            );
        });
        for _ in 0..60 {
            frame(vcx);
        }
        panel.read_with(vcx, |panel, _| {
            assert!(panel.stick_to_bottom);
            assert!(
                gap(panel).abs() <= 0.5,
                "settled at the tail: {}",
                gap(panel)
            );
        });

        // New paragraphs add whole lines to the live row.
        panel.update(vcx, |panel, cx| {
            panel.apply(
                &ApiEvent::TextDelta {
                    message_id: None,
                    session_id: panel.session_id.clone(),
                    text: "\n\nSecond paragraph.\n\nThird paragraph.".into(),
                },
                cx,
            );
        });
        let mut max_gap = 0.0f32;
        let mut previous = None;
        for _ in 0..60 {
            frame(vcx);
            let now = panel.read_with(vcx, |panel, _| gap(panel));
            max_gap = max_gap.max(now);
            if let Some(previous) = previous {
                assert!(
                    now <= previous + 40.0,
                    "glide reversed: {previous} -> {now}"
                );
            }
            previous = Some(now);
        }
        assert!(max_gap > 1.0, "growth was eased, not snapped: {max_gap}");
        panel.read_with(vcx, |panel, _| {
            assert!(panel.stick_to_bottom);
            assert!(
                gap(panel).abs() <= 0.5,
                "caught up to the tail: {}",
                gap(panel)
            );
        });
    }

    #[gpui::test]
    fn fast_streams_follow_without_snapping(cx: &mut gpui::TestAppContext) {
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut workspace =
                crate::workspace::Workspace::for_test(crate::learning::Coach::new(), cx);
            workspace.push_test_panel("tail-glide-fast", cx);
            workspace
        });
        let panel = workspace.update(vcx, |workspace, _| workspace.test_panel(0).unwrap());
        panel.update(vcx, |panel, cx| {
            panel.animate_stream_in_tests = true;
            *panel.items = (0..60)
                .map(|n| Item::Assistant(format!("History {n}")))
                .collect();
            panel.apply(
                &ApiEvent::TextDelta {
                    message_id: None,
                    session_id: panel.session_id.clone(),
                    text: "Opening line.".into(),
                },
                cx,
            );
        });
        for _ in 0..30 {
            frame(vcx);
        }
        let offset =
            |panel: &Panel| -f32::from(panel.transcript_list.scroll_px_offset_for_scrollbar().y);
        // A very fast model: several paragraphs every frame. The reveal
        // releases them in blocks, so the view steps forward block by block.
        let mut previous = panel.read_with(vcx, |panel, _| offset(panel));
        let mut steps = Vec::new();
        for n in 0..90 {
            panel.update(vcx, |panel, cx| {
                panel.apply(
                    &ApiEvent::TextDelta {
                        message_id: None,
                        session_id: panel.session_id.clone(),
                        text: format!("\n\nParagraph {n} streams in quickly."),
                    },
                    cx,
                );
            });
            frame(vcx);
            let now = panel.read_with(vcx, |panel, _| {
                assert!(panel.stick_to_bottom, "still following");
                // Lag stays within the follower's bound plus the block
                // that was just released below it.
                let bound = MAX_LAG_PX + 400.0;
                assert!(gap(panel) <= bound, "bounded lag {}", gap(panel));
                offset(panel)
            });
            assert!(
                now + 0.5 >= previous,
                "never scrolls backwards: {previous} -> {now}"
            );
            steps.push(now - previous);
            previous = now;
        }
        let moving: Vec<f32> = steps[20..].to_vec();
        let mean = moving.iter().sum::<f32>() / moving.len() as f32;
        assert!(mean > 1.0, "scrolled with the stream: {steps:?}");
    }

    #[gpui::test]
    fn tool_cards_and_text_after_them_glide_instead_of_jumping(cx: &mut gpui::TestAppContext) {
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut workspace =
                crate::workspace::Workspace::for_test(crate::learning::Coach::new(), cx);
            workspace.push_test_panel("tail-glide-tools", cx);
            workspace
        });
        let panel = workspace.update(vcx, |workspace, _| workspace.test_panel(0).unwrap());
        panel.update(vcx, |panel, cx| {
            panel.animate_stream_in_tests = true;
            *panel.items = (0..60)
                .map(|n| Item::Assistant(format!("History {n}")))
                .collect();
            panel.status = "running".into();
            panel.apply(
                &ApiEvent::TextDelta {
                    message_id: None,
                    session_id: panel.session_id.clone(),
                    text: "Let me look.".into(),
                },
                cx,
            );
        });
        for _ in 0..30 {
            frame(vcx);
        }
        let offset =
            |panel: &Panel| -f32::from(panel.transcript_list.scroll_px_offset_for_scrollbar().y);
        let mut previous = panel.read_with(vcx, |panel, _| offset(panel));
        let mut glided = false;
        // Fast agent loop: tool calls, their input, results, and more text,
        // a new structural row every few frames.
        for n in 0..12 {
            let call = format!("call-{n}");
            for step in 0..6 {
                panel.update(vcx, |panel, cx| {
                    let session_id = panel.session_id.clone();
                    let event = match step {
                        0 => ApiEvent::ToolStart {
                            session_id,
                            call_id: call.clone(),
                            name: "bash".into(),
                        },
                        1 => ApiEvent::ToolInputDelta {
                            session_id,
                            call_id: call.clone(),
                            delta: format!(r#"{{"intent":"step {n}","command":"ls"}}"#),
                        },
                        2 => ApiEvent::ToolDone {
                            session_id,
                            call_id: call.clone(),
                            name: "bash".into(),
                            output: "one\ntwo\nthree\nfour".into(),
                            error: None,
                        },
                        _ => ApiEvent::TextDelta {
                            message_id: None,
                            session_id,
                            text: format!("\n\nResult {n}.{step} looks fine, continuing."),
                        },
                    };
                    panel.apply(&event, cx);
                });
                frame(vcx);
                let (now, gap_now) = panel.read_with(vcx, |panel, _| {
                    assert!(panel.stick_to_bottom, "still following");
                    (offset(panel), gap(panel))
                });
                assert!(
                    now + 0.5 >= previous,
                    "never scrolls backwards: {previous} -> {now}"
                );
                glided |= gap_now > 1.0;
                previous = now;
            }
        }
        assert!(glided, "tail growth was eased, not snapped");
        for _ in 0..90 {
            frame(vcx);
        }
        panel.read_with(vcx, |panel, _| {
            assert!(gap(panel).abs() <= 0.5, "caught up: {}", gap(panel));
        });
    }
}

#[cfg(test)]
mod pinned_header_tests {
    use super::*;

    fn frame(vcx: &mut gpui::VisualTestContext) {
        vcx.update(|window, cx| window.simulate_next_frame(cx));
        vcx.run_until_parked();
        std::thread::sleep(Duration::from_millis(8));
    }

    /// A todo call adds or grows the pinned card above the transcript, which
    /// shortens the viewport. That is not new content at the tail: the last
    /// rows must stay exactly where they are instead of dropping by the
    /// card's height and gliding back up.
    #[gpui::test]
    fn todo_calls_do_not_move_a_following_transcript(cx: &mut gpui::TestAppContext) {
        let (workspace, vcx) = cx.add_window_view(|_, cx| {
            let mut workspace =
                crate::workspace::Workspace::for_test(crate::learning::Coach::new(), cx);
            workspace.push_test_panel("todo-follow", cx);
            workspace
        });
        let panel = workspace.update(vcx, |workspace, _| workspace.test_panel(0).unwrap());
        panel.update(vcx, |panel, cx| {
            panel.animate_stream_in_tests = true;
            *panel.items = (0..60)
                .map(|n| Item::Assistant(format!("History {n}")))
                .collect();
            panel.apply(
                &ApiEvent::SessionStatus {
                    session_id: panel.session_id.clone(),
                    status: "processing".into(),
                    pending_soft_interrupts: None,
                },
                cx,
            );
        });
        for _ in 0..40 {
            frame(vcx);
        }
        let tops = |vcx: &mut gpui::VisualTestContext| {
            (
                f32::from(vcx.debug_bounds("transcript-row-59").unwrap().top()),
                vcx.debug_bounds("transcript-activity")
                    .map(|bounds| f32::from(bounds.top())),
            )
        };
        let (row, activity) = tops(vcx);
        let activity = activity.expect("activity row is visible at the tail");
        // A compact card shows only the current task. Expand to exercise
        // the viewport growing again as tasks are added to the plan.
        panel.update(vcx, |panel, _| panel.todos_expanded = true);
        let outputs = [
            r#"[{"content":"Reproduce","status":"in_progress"},{"content":"Fix","status":"pending"}]"#,
            r#"[{"content":"Reproduce","status":"completed"},{"content":"Fix","status":"in_progress"},{"content":"Test","status":"pending"},{"content":"Ship","status":"pending"}]"#,
        ];
        let mut card = 0.0;
        for (call, output) in outputs.into_iter().enumerate() {
            let session_id = panel.read_with(vcx, |panel, _| panel.session_id.clone());
            let call_id = format!("todo-{call}");
            let events = [
                ApiEvent::ToolStart {
                    session_id: session_id.clone(),
                    call_id: call_id.clone(),
                    name: "todo".into(),
                },
                ApiEvent::ToolDone {
                    session_id,
                    call_id,
                    name: "todo".into(),
                    output: output.into(),
                    error: None,
                },
            ];
            for event in events {
                panel.update(vcx, |panel, cx| panel.apply(&event, cx));
                for step in 0..30 {
                    frame(vcx);
                    let (now_row, now_activity) = tops(vcx);
                    assert!(
                        (now_row - row).abs() <= 0.5,
                        "call {call} frame {step}: last row moved from {row} to {now_row}"
                    );
                    let now_activity = now_activity.expect("activity row stays visible");
                    assert!(
                        (now_activity - activity).abs() <= 0.5,
                        "call {call} frame {step}: activity moved from {activity} to {now_activity}"
                    );
                }
            }
            let height = f32::from(vcx.debug_bounds("pinned-todo-card").unwrap().size.height);
            assert!(height > card, "the pinned card grew: {card} -> {height}");
            card = height;
        }
        for expanded in [false, true] {
            let toggle = vcx.debug_bounds("pinned-todo-chevron").unwrap();
            vcx.simulate_click(toggle.center(), gpui::Modifiers::default());
            for _ in 0..12 {
                frame(vcx);
                let (now_row, now_activity) = tops(vcx);
                assert!((now_row - row).abs() <= 0.5);
                assert!((now_activity.unwrap() - activity).abs() <= 0.5);
            }
            assert_eq!(panel.read_with(vcx, |panel, _| panel.todos_expanded), expanded);
        }
    }
}
