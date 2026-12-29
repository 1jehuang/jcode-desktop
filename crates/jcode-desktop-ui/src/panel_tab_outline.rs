//! Retained Mobile-style activity marks. The clock belongs to this tiny view,
//! not to the workspace: an idle or clipped tab schedules no redraws.
use std::time::{Duration, Instant};

use gpui::{
    Bounds, ContentMask, Context, Pixels, Render, Rgba, Task, Window, canvas, div, point,
    prelude::*, px, size,
};

use crate::theme::Theme;

use super::MinimapSessionState;

/// 30 Hz on the shared animation grid, so every animated tab wakes in the
/// same frame instead of each re-rendering the header on its own.
const TICK: Duration = Duration::from_nanos(33_333_333);
/// Seconds for a downward pulse of ink.
const SWEEP_SECONDS: f32 = 1.8;
/// Seconds for one breath of the done glow.
const BREATH_SECONDS: f32 = 2.6;
/// Time constant for progress changes. A completed todo grows the fill
/// instead of snapping it to its new width.
const PROGRESS_EASE: f32 = 0.18;

/// Seconds since a process-wide epoch. Every tab animates in lockstep, and
/// phase never depends on how many ticks were delivered.
fn clock() -> f32 {
    static EPOCH: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_secs_f32()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TabMode {
    Working,
    /// Finished while out of view. Cleared once the session is seen.
    Done,
    Error,
    /// An interrupted plan, shown quietly.
    Paused,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TabRing {
    /// Completed fraction of the latest todo list, if there is one.
    pub(crate) progress: Option<f32>,
    pub(crate) mode: TabMode,
}

impl TabRing {
    pub(crate) fn resolve(
        state: MinimapSessionState,
        todos: Option<(usize, usize)>,
    ) -> Option<Self> {
        let progress = todos
            .filter(|(_, total)| *total > 0)
            .map(|(done, total)| (done as f32 / total as f32).clamp(0.0, 1.0));
        let mode = match state {
            MinimapSessionState::Working | MinimapSessionState::Streaming => TabMode::Working,
            MinimapSessionState::Complete => TabMode::Done,
            MinimapSessionState::Error => TabMode::Error,
            MinimapSessionState::Idle if progress.is_some_and(|p| p < 1.0) => TabMode::Paused,
            MinimapSessionState::Idle => return None,
        };
        Some(Self {
            progress: match mode {
                TabMode::Working | TabMode::Paused => progress,
                TabMode::Done | TabMode::Error => None,
            },
            mode,
        })
    }

    pub(crate) fn working(&self) -> bool {
        self.mode == TabMode::Working
    }

    fn animated(&self) -> bool {
        matches!(self.mode, TabMode::Working | TabMode::Done)
    }

    pub(crate) fn description(self) -> &'static str {
        match self.mode {
            TabMode::Working => "working",
            TabMode::Done => "finished",
            TabMode::Error => "error",
            TabMode::Paused => "paused",
        }
    }
}

/// Keep the Mobile palette even on deliberately monochrome themes. A plan
/// takes precedence over transcript length, including after it finishes.
fn ink(
    light: bool,
    neutral: Rgba,
    messages: bool,
    tools: bool,
    progress: Option<f32>,
    mode: Option<TabMode>,
) -> Rgba {
    let [blue, red, amber, green] = if light {
        [0x12628b, 0xb42332, 0x805518, 0x306844]
    } else {
        [0x80caff, 0xf28b8b, 0xe3b96f, 0x8ccf9e]
    }
    .map(gpui::rgb);
    if mode == Some(TabMode::Error) {
        return red;
    }
    if let Some(fraction) = progress {
        if fraction <= 0.5 {
            return red.blend(amber.opacity(2. * fraction));
        }
        return amber.blend(green.opacity(2. * fraction - 1.));
    }
    if tools {
        red
    } else if messages {
        blue
    } else {
        neutral
    }
}

pub(super) struct TabOutline {
    panel: gpui::WeakEntity<super::Panel>,
    tick: Option<Task<()>>,
    /// Even a long message-only transcript is inspected just once per edit.
    tool_cache: (u64, bool),
    /// Displayed fill, eased toward the todo progress target.
    shown_progress: Option<f32>,
    eased_at: Option<Instant>,
}

impl TabOutline {
    pub(super) fn new(panel: gpui::Entity<super::Panel>, _: &mut Context<Self>) -> Self {
        // render() reads the panel, which already invalidates this retained
        // view on changes. Notifying it again schedules a second workspace
        // frame after the sidebar and camera have finished their layout.
        Self {
            panel: panel.downgrade(),
            tick: None,
            tool_cache: (0, false),
            shown_progress: None,
            eased_at: None,
        }
    }

    /// Advance the displayed fill toward `target`. Returns whether it is
    /// still moving and therefore needs another frame.
    fn ease_progress(&mut self, target: Option<f32>, reduce_motion: bool) -> bool {
        let now = Instant::now();
        let dt = self
            .eased_at
            .replace(now)
            .map_or(0.0, |at| now.saturating_duration_since(at).as_secs_f32())
            .min(0.1);
        match (target, self.shown_progress) {
            (Some(target), Some(shown)) if !reduce_motion => {
                let k = 1.0 - (-dt / PROGRESS_EASE).exp();
                let next = shown + (target - shown) * k;
                let settled = (target - next).abs() < 0.002;
                self.shown_progress = Some(if settled { target } else { next });
                !settled
            }
            // A fresh list grows in from empty rather than appearing full.
            (Some(target), None) if !reduce_motion && target > 0.0 => {
                self.shown_progress = Some(0.0);
                true
            }
            (target, _) => {
                self.shown_progress = target;
                false
            }
        }
    }

    fn arm(&mut self, animate: bool, cx: &mut Context<Self>) {
        if !animate {
            self.tick = None;
            return;
        }
        if self.tick.is_some() {
            return;
        }
        self.tick = Some(cx.spawn(async move |this, cx| {
            crate::animation_clock::next_tick(cx.background_executor(), TICK).await;
            let _ = this.update(cx, |outline, cx| {
                outline.tick = None;
                cx.notify();
            });
        }));
    }
}

fn clipped(window: &mut Window, clip: Bounds<Pixels>, f: impl FnOnce(&mut Window)) {
    let clip = clip.intersect(&window.content_mask().bounds);
    if clip.size.width <= px(0.) || clip.size.height <= px(0.) {
        return;
    }
    window.with_content_mask(Some(ContentMask { bounds: clip }), f);
}

/// Paint the entire rounded stroke, then clip a second pass at the task
/// boundary. The moving pressure never moves the tips or the progress line.
fn paint(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    color: Rgba,
    progress: f32,
    mode: Option<TabMode>,
    phase: f32,
) {
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    let radius = px(width.min(height) / 2.);
    let track = match mode {
        Some(TabMode::Done) => 0.69 + 0.18 * (phase * std::f32::consts::TAU / BREATH_SECONDS).cos(),
        Some(TabMode::Error) => 1.,
        _ => 0.44,
    };
    window.paint_quad(gpui::fill(bounds, color.opacity(track)).corner_radii(radius));
    if progress > 0. {
        let fill = Bounds::new(
            bounds.origin,
            size(bounds.size.width, px(height * progress)),
        );
        clipped(window, fill, |window| {
            window.paint_quad(gpui::fill(bounds, color).corner_radii(radius));
        });
    }
    if mode == Some(TabMode::Working) {
        // Like Mobile's inkflow, broaden the stroke locally as the press
        // travels from top to bottom. Keep both ends and the hit box fixed.
        let t = (phase / SWEEP_SECONDS).fract();
        let crest = 0.5 + 1.6 * ((t + 0.5).fract() - 0.5);
        let pressure = (4. * crest * (1. - crest)).max(0.);
        if pressure > 0. {
            let diameter = width * (1. + 0.46 * pressure);
            let y = (crest * height).clamp(diameter / 2., height - diameter / 2.);
            let press = Bounds::centered_at(
                point(bounds.center().x, bounds.top() + px(y)),
                size(px(diameter), px(diameter)),
            );
            window.paint_quad(
                gpui::fill(press, color.opacity(pressure)).corner_radii(px(diameter / 2.)),
            );
        }
    }
}

impl Render for TabOutline {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _render_scope = crate::render_stats::scope("TabOutline");
        let Some(panel) = self.panel.upgrade() else {
            return div();
        };
        let panel = panel.read(cx);
        let revision = panel.items.revision();
        if self.tool_cache.0 != revision {
            self.tool_cache = (
                revision,
                panel.items.iter().any(|item| {
                    matches!(
                        item,
                        super::Item::Tool { .. } | super::Item::BackgroundTask { .. }
                    )
                }),
            );
        }
        let ring = panel.tab_ring();
        let mode = ring.map(|r| r.mode);
        let progress = panel
            .latest_todo_progress()
            .filter(|&(_, total)| total > 0)
            .map(|(done, total)| (done as f32 / total as f32).clamp(0., 1.));
        let theme = Theme::global();
        let light = gpui::Hsla::from(theme.BG).l > 0.5;
        let messages = !panel.items.is_empty() || !panel.streaming_text.is_empty();
        let color = ink(
            light,
            theme.TEXT_DIM,
            messages,
            self.tool_cache.1,
            progress,
            mode,
        );
        let outline = cx.entity().downgrade();
        let mark = div()
            .size_full()
            .when(mode == Some(TabMode::Working), |el| {
                el.debug_selector(|| "tab-ink-working".into())
            });
        mark.child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, cx| {
                    if bounds.is_empty() || !bounds.intersects(&window.content_mask().bounds) {
                        return;
                    }
                    let still = cx.reduce_motion()
                        || crate::config::get().appearance.reduce_motion
                        || !window.is_window_active();
                    let Some(shown) = outline
                        .update(cx, |outline, cx| {
                            let easing = outline.ease_progress(progress, still);
                            outline
                                .arm((ring.is_some_and(|r| r.animated()) && !still) || easing, cx);
                            outline.shown_progress.unwrap_or(0.)
                        })
                        .ok()
                    else {
                        return;
                    };
                    paint(
                        window,
                        bounds,
                        color,
                        shown,
                        mode,
                        if still { 0. } else { clock() },
                    );
                },
            )
            .size_full(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_color_codes_state_and_tracks_progress() {
        assert!(TabRing::resolve(MinimapSessionState::Idle, None).is_none());
        assert!(TabRing::resolve(MinimapSessionState::Idle, Some((2, 2))).is_none());
        let paused = TabRing::resolve(MinimapSessionState::Idle, Some((1, 4))).unwrap();
        assert_eq!(paused.progress, Some(0.25));
        assert_eq!(paused.mode, TabMode::Paused);
        let working = TabRing::resolve(MinimapSessionState::Working, Some((3, 4))).unwrap();
        assert_eq!(working.progress, Some(0.75));
        assert!(working.working());
        let sweep = TabRing::resolve(MinimapSessionState::Streaming, None).unwrap();
        assert_eq!(sweep.progress, None);
        assert!(sweep.working());
        let done = TabRing::resolve(MinimapSessionState::Complete, Some((4, 4))).unwrap();
        assert_eq!(done.mode, TabMode::Done);
        assert!(done.animated());
        let error = TabRing::resolve(MinimapSessionState::Error, None).unwrap();
        assert_eq!(error.mode, TabMode::Error);
        assert!(!error.animated());
    }

    #[test]
    fn fresh_todo_progress_grows_in_from_empty() {
        let mut outline = TabOutline {
            panel: gpui::WeakEntity::new_invalid(),
            tick: None,
            tool_cache: (0, false),
            shown_progress: None,
            eased_at: None,
        };
        assert!(outline.ease_progress(Some(0.5), false));
        assert_eq!(outline.shown_progress, Some(0.0));
        outline.eased_at = Some(Instant::now() - Duration::from_secs(1));
        outline.ease_progress(Some(0.5), false);
        assert!(outline.shown_progress.unwrap() > 0.0);
        assert!(!outline.ease_progress(Some(0.5), true));
        assert_eq!(outline.shown_progress, Some(0.5));
    }

    #[test]
    fn mobile_ink_distinguishes_conversation_tools_and_completed_plans() {
        for (light, colors) in [
            (false, [0x80caff, 0xf28b8b, 0xe3b96f, 0x8ccf9e]),
            (true, [0x12628b, 0xb42332, 0x805518, 0x306844]),
        ] {
            let [blue, red, amber, green] = colors.map(gpui::rgb);
            let neutral = gpui::rgb(0x888888);
            let color =
                |messages, tools, progress| ink(light, neutral, messages, tools, progress, None);
            assert_eq!(color(false, false, None), neutral);
            assert_eq!(color(true, false, None), blue);
            assert_eq!(color(true, true, None), red);
            assert_eq!(color(true, false, Some(0.)), red);
            assert_eq!(color(true, true, Some(0.5)), amber);
            assert_eq!(color(true, true, Some(1.)), green);
            assert_eq!(
                ink(light, neutral, true, true, Some(1.), Some(TabMode::Error)),
                red
            );
        }
    }
}
