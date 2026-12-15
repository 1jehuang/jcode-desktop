//! Shared motion primitives and the transition coverage registry.
//!
//! Every user-visible state change belongs to a `Transition` below. Keeping the
//! registry exhaustive makes animation coverage reviewable and testable instead
//! of relying on scattered durations in render code.

#![deny(unsafe_code)]

use std::time::{Duration, Instant};

pub const STANDARD_DURATION: Duration = Duration::from_millis(150);
pub const MODAL_DURATION: Duration = Duration::from_millis(180);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Transition {
    Focus,
    Row,
    PanelOrder,
    PanelOpen,
    PanelClose,
    PanelWidth,
    Overview,
    Hints,
    /// The learning coach's just-in-time hint toast.
    Coach,
    /// The automatic-update chip's activity pulse.
    Update,
    /// The panel footer's live session-status pulse.
    SessionStatus,
    Connection,
    Transcript,
    PromptDelivery,
    ToolArrival,
    /// Floating drawers fade and slide without changing the workspace layout.
    Overlay,
    /// Command menus enter gently, but dismiss immediately to avoid stale targets.
    Menu,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Motion {
    Animate,
    Continuous,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Policy {
    pub transition: Transition,
    pub motion: Motion,
    pub duration: Duration,
}

pub const POLICIES: [Policy; 17] = [
    Policy {
        transition: Transition::Overlay,
        motion: Motion::Animate,
        duration: MODAL_DURATION,
    },
    Policy {
        transition: Transition::Menu,
        motion: Motion::Animate,
        duration: STANDARD_DURATION,
    },
    Policy {
        transition: Transition::Focus,
        motion: Motion::Animate,
        duration: STANDARD_DURATION,
    },
    Policy {
        transition: Transition::Row,
        motion: Motion::Animate,
        duration: STANDARD_DURATION,
    },
    Policy {
        transition: Transition::PanelOrder,
        motion: Motion::Animate,
        duration: STANDARD_DURATION,
    },
    Policy {
        transition: Transition::PanelOpen,
        motion: Motion::Animate,
        duration: STANDARD_DURATION,
    },
    Policy {
        transition: Transition::PanelClose,
        motion: Motion::Animate,
        duration: STANDARD_DURATION,
    },
    Policy {
        transition: Transition::PanelWidth,
        motion: Motion::Animate,
        duration: STANDARD_DURATION,
    },
    Policy {
        transition: Transition::Overview,
        motion: Motion::Animate,
        duration: MODAL_DURATION,
    },
    Policy {
        transition: Transition::Hints,
        motion: Motion::Animate,
        duration: MODAL_DURATION,
    },
    Policy {
        transition: Transition::Coach,
        motion: Motion::Animate,
        duration: MODAL_DURATION,
    },
    // The update chip pulses for as long as the updater is working, so its
    // policy is a repeating breath rather than a one-shot transition.
    Policy {
        transition: Transition::Update,
        motion: Motion::Animate,
        duration: Duration::from_millis(1400),
    },
    Policy {
        transition: Transition::SessionStatus,
        motion: Motion::Animate,
        duration: Duration::from_millis(1200),
    },
    // These states update incrementally from the runtime. Interpolating them
    // would add latency, so their deliberate policy is continuous rendering.
    Policy {
        transition: Transition::Connection,
        motion: Motion::Continuous,
        duration: Duration::ZERO,
    },
    Policy {
        transition: Transition::Transcript,
        motion: Motion::Continuous,
        duration: Duration::ZERO,
    },
    Policy {
        transition: Transition::PromptDelivery,
        motion: Motion::Animate,
        duration: Duration::from_millis(420),
    },
    Policy {
        transition: Transition::ToolArrival,
        motion: Motion::Animate,
        duration: MODAL_DURATION,
    },
];

pub fn policy(transition: Transition, reduce_motion: bool) -> Policy {
    let mut policy = *POLICIES
        .iter()
        .find(|policy| policy.transition == transition)
        .expect("transition missing from animation registry");
    if reduce_motion && policy.motion == Motion::Animate {
        policy.duration = Duration::ZERO;
    }
    policy
}

/// A retargetable scalar. Retargeting samples the in-flight value first, so
/// quickly reversing an overlay or resize never jumps.
#[derive(Clone, Copy, Debug)]
pub struct AnimatedValue {
    from: f32,
    value: f32,
    target: f32,
    started: Option<Instant>,
    duration: Duration,
}

impl AnimatedValue {
    pub fn new(value: f32, duration: Duration) -> Self {
        Self {
            from: value,
            value,
            target: value,
            started: None,
            duration,
        }
    }

    pub fn set(&mut self, target: f32, now: Instant) {
        self.sample(now);
        if (target - self.value).abs() < f32::EPSILON {
            self.target = target;
            self.started = None;
            return;
        }
        self.from = self.value;
        self.target = target;
        self.started = Some(now);
    }

    pub fn sample(&mut self, now: Instant) -> f32 {
        let Some(started) = self.started else {
            return self.value;
        };
        let elapsed = now.saturating_duration_since(started);
        if elapsed >= self.duration || self.duration.is_zero() {
            self.value = self.target;
            self.started = None;
        } else {
            let t = elapsed.as_secs_f32() / self.duration.as_secs_f32();
            self.value = self.from + (self.target - self.from) * ease_out_cubic(t);
        }
        self.value
    }

    pub fn is_animating(&self) -> bool {
        self.started.is_some()
    }
}

/// A smooth ease-out curve for spatial movement.
///
/// Exponential easing completed more than half of the movement in the first
/// 16 ms at 60 Hz, leaving only a faint tail for the rest of the transition.
/// Cubic easing distributes that same 150 ms transition across more visible
/// frames while preserving a responsive start and a gentle stop.
pub fn ease_out_cubic(t: f32) -> f32 {
    if t >= 1.0 {
        1.0
    } else if t <= 0.0 {
        0.0
    } else {
        1.0 - (1.0 - t).powi(3)
    }
}

/// A restrained entrance for transcript cards that arrive from the runtime.
/// The row participates in layout immediately, then settles horizontally so
/// the transcript never changes height merely to produce motion.
pub fn arrival_motion(started_at: Instant, now: Instant, duration: Duration) -> (f32, f32, bool) {
    let elapsed = now.saturating_duration_since(started_at);
    if elapsed >= duration || duration.is_zero() {
        return (0.0, 1.0, false);
    }
    let progress = elapsed.as_secs_f32() / duration.as_secs_f32();
    let eased = ease_out_cubic(progress);
    (6.0 * (1.0 - eased), 0.55 + 0.45 * eased, true)
}

/// Entrance-only motion for live menus. Filtering and selection do not restart
/// the animation. Closing removes obsolete click targets immediately, and a
/// subsequent opening starts a fresh entrance. No timer is needed while idle.
#[derive(Clone, Copy, Debug, Default)]
pub struct MenuEntrance {
    visible: bool,
    started: Option<Instant>,
}

impl MenuEntrance {
    pub fn update(&mut self, visible: bool, now: Instant, duration: Duration) -> f32 {
        if !visible {
            self.visible = false;
            self.started = None;
            return 0.0;
        }
        if !self.visible {
            self.started = Some(now);
        }
        self.visible = true;
        let Some(started) = self.started else {
            return 1.0;
        };
        let elapsed = now.saturating_duration_since(started);
        if duration.is_zero() || elapsed >= duration {
            self.started = None;
            return 1.0;
        }
        ease_out_cubic(elapsed.as_secs_f32() / duration.as_secs_f32())
    }

    pub fn is_animating(&self) -> bool {
        self.started.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_visible_transition_has_exactly_one_policy() {
        let all = [
            Transition::Focus,
            Transition::Row,
            Transition::PanelOrder,
            Transition::PanelOpen,
            Transition::PanelClose,
            Transition::PanelWidth,
            Transition::Overview,
            Transition::Hints,
            Transition::Coach,
            Transition::Update,
            Transition::SessionStatus,
            Transition::Connection,
            Transition::Transcript,
            Transition::PromptDelivery,
            Transition::ToolArrival,
            Transition::Overlay,
            Transition::Menu,
        ];
        for transition in all {
            assert_eq!(
                POLICIES
                    .iter()
                    .filter(|p| p.transition == transition)
                    .count(),
                1,
                "{transition:?}"
            );
        }
    }

    #[test]
    fn retargeting_preserves_the_in_flight_value() {
        let start = Instant::now();
        let mut value = AnimatedValue::new(0.0, Duration::from_millis(100));
        value.set(1.0, start);
        let midway = value.sample(start + Duration::from_millis(50));
        value.set(0.0, start + Duration::from_millis(50));
        assert!((value.sample(start + Duration::from_millis(50)) - midway).abs() < 0.001);
        assert_eq!(value.sample(start + Duration::from_millis(150)), 0.0);
    }

    #[test]
    fn arrival_motion_settles_at_full_opacity() {
        let start = Instant::now();
        let duration = policy(Transition::ToolArrival, false).duration;
        assert_eq!(arrival_motion(start, start, duration), (6.0, 0.55, true));
        assert_eq!(
            arrival_motion(start, start + duration, duration),
            (0.0, 1.0, false)
        );
    }

    #[test]
    fn reduced_motion_preserves_policy_but_removes_animation_time() {
        let normal = policy(Transition::Focus, false);
        let reduced = policy(Transition::Focus, true);
        assert_eq!(normal.transition, reduced.transition);
        assert_eq!(normal.motion, reduced.motion);
        assert_eq!(reduced.duration, Duration::ZERO);
        assert_eq!(
            policy(Transition::Transcript, true).duration,
            Duration::ZERO
        );
    }

    #[test]
    fn menu_entrance_filters_without_restart_and_closes_immediately() {
        let start = Instant::now();
        let duration = policy(Transition::Menu, false).duration;
        let mut menu = MenuEntrance::default();
        assert_eq!(menu.update(false, start, duration), 0.0);
        assert!(!menu.is_animating());
        assert_eq!(menu.update(true, start, duration), 0.0);
        let middle = menu.update(true, start + duration / 2, duration);
        assert!(middle > 0.0 && middle < 1.0);
        assert_eq!(menu.update(true, start + duration, duration), 1.0);
        assert!(!menu.is_animating());
        assert_eq!(menu.update(true, start + duration * 2, duration), 1.0);
        assert_eq!(menu.update(false, start + duration * 2, duration), 0.0);
        assert!(!menu.is_animating());
        assert_eq!(menu.update(true, start + duration * 3, duration), 0.0);
        assert!(menu.is_animating());
    }

    #[test]
    fn menu_entrance_reduced_motion_settles_even_mid_flight() {
        let start = Instant::now();
        let mut menu = MenuEntrance::default();
        menu.update(true, start, STANDARD_DURATION);
        assert_eq!(menu.update(true, start, Duration::ZERO), 1.0);
        assert!(!menu.is_animating());
        assert_eq!(menu.update(true, start, STANDARD_DURATION), 1.0);
        menu.update(false, start, Duration::ZERO);
        assert_eq!(menu.update(true, start, Duration::ZERO), 1.0);
        assert!(!menu.is_animating());
    }
}

/// Independent channels for a continuously rendered layout. Only retarget the
/// channels whose goals changed, so frequent data updates don't restart motion.
pub struct Track<const N: usize> {
    values: [AnimatedValue; N],
    goals: [f32; N],
}

impl<const N: usize> Track<N> {
    pub fn new(initial: [f32; N], duration: Duration) -> Self {
        Self {
            values: initial.map(|v| AnimatedValue::new(v, duration)),
            goals: initial,
        }
    }

    pub fn advance(&mut self, target: [f32; N], now: Instant, moving: &mut bool) -> [f32; N] {
        std::array::from_fn(|i| {
            let value = &mut self.values[i];
            if self.goals[i] != target[i] {
                self.goals[i] = target[i];
                value.set(target[i], now);
            }
            let result = value.sample(now);
            *moving |= value.is_animating();
            result
        })
    }
}

#[test]
fn layout_retargets_without_jumping_or_delaying_other_axes() {
    let mut track = Track::new([0., 0.], Duration::from_millis(300));
    let start = Instant::now();
    let mut sample = |ms, goal| {
        let mut active = false;
        let pos = track.advance(goal, start + Duration::from_millis(ms), &mut active);
        (pos, active)
    };
    assert_eq!(sample(0, [100., 80.]), ([0., 0.], true));
    let mid = sample(120, [100., 80.]);
    assert!(mid.0[0] > 0. && mid.0[0] < 100.);
    assert_eq!(sample(120, [-40., 80.]), mid);
    assert_eq!(sample(300, [-40., 80.]).0[1], 80.);
    assert_eq!(sample(420, [-40., 80.]), ([-40., 80.], false));
}
