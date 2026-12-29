//! Mobile's fitted ink strip. A slot is a pointer target, not the stroke it
//! paints. Only a change of workspace moves the targets within a stable list.
use super::*;

const OPEN: f32 = 28.;
const COMPACT: f32 = 14.;
const EDGE: f32 = 22.;
const GAP: f32 = 6.;
const REGROUP: Duration = Duration::from_millis(240);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Slot {
    pub left: f32,
    pub center: f32,
    pub right: f32,
    pub number: f32,
    pub expansion: f32,
    pub focus: f32,
}

impl Slot {
    pub fn mark_width(self) -> f32 {
        (self.right - self.left).min(10.) * (0.3 + 0.3 * self.expansion)
    }

    /// Round shared edges only once, including on fractional-scale displays.
    pub fn bounds(self, scale: f32) -> (f32, f32) {
        let snap = |x: f32| (x * scale).round() / scale;
        (snap(self.left), snap(self.right))
    }

    fn mix(self, to: Self, amount: f32) -> Self {
        let lerp = |a: f32, b: f32| a + (b - a) * amount;
        Self {
            left: lerp(self.left, to.left),
            center: lerp(self.center, to.center),
            right: lerp(self.right, to.right),
            number: lerp(self.number, to.number),
            expansion: lerp(self.expansion, to.expansion),
            focus: lerp(self.focus, to.focus),
        }
    }
}

/// Entries are already in navigation order. Reserve the outside half-target
/// for a workspace shortcut on Desktop. No space is taken from interior hits.
fn layout(
    width: f32,
    entries: &[(u64, usize)],
    active: Option<usize>,
    numbered: bool,
) -> Vec<Slot> {
    let mut slots = Vec::with_capacity(entries.len());
    if entries.is_empty() {
        return slots;
    }
    // Workspace numbers can repeat across displays. Expand only the run
    // containing the selection, not every matching number in the inventory.
    let groups = || {
        entries.chunk_by(|a, b| a.1 == b.1).scan(0, |start, group| {
            let end = *start + group.len();
            let expanded = active.is_some_and(|i| (*start..end).contains(&i));
            *start = end;
            Some((group.len(), expanded))
        })
    };
    let mut natural = 0.;
    let mut breaks = -1_f32;
    for (count, expanded) in groups() {
        let pitch = if expanded { OPEN } else { COMPACT };
        natural += EDGE * 2. + pitch * (count - 1) as f32;
        breaks += 1.;
    }
    let label = if numbered && active.is_some() {
        8_f32.min(width * 0.25)
    } else {
        0.
    };
    let available = width - label;
    let gap = ((available - EDGE * entries.len() as f32) / breaks.max(1.)).clamp(0., GAP);
    let scale = ((available - gap * breaks) / natural).clamp(0., 1.);
    let mut x = ((available - natural * scale - gap * breaks) / 2.).max(0.);
    for (count, expanded) in groups() {
        let half = if expanded { OPEN } else { COMPACT } * 0.5;
        if !slots.is_empty() {
            x += gap;
        }
        let extra = if expanded { label } else { 0. };
        x += extra;
        for i in 0..count {
            let number = if numbered && i == 0 {
                extra + 12. * scale
            } else {
                0.
            };
            let left = x + if i == 0 { number - extra } else { 0. };
            x += scale * if i == 0 { EDGE } else { half };
            let center = x;
            x += scale * if i + 1 == count { EDGE } else { half };
            // Hundreds of fractional steps can accumulate a fraction of a
            // pixel past the clip. Never expose it to the last hit target.
            slots.push(Slot {
                left,
                center,
                right: x.min(width),
                number,
                expansion: f32::from(expanded),
                focus: f32::from(active == Some(slots.len())),
            });
        }
    }
    slots
}

/// Retarget a rapid sequence of selections from the last *painted* frame.
/// Reordering, closing, resizing and resuming from pause snap to fresh slots.
#[derive(Default)]
pub(super) struct Motion {
    pub keys: Vec<(u64, usize)>,
    width: f32,
    selected: Option<usize>,
    from: Vec<Slot>,
    target: Vec<Slot>,
    pub slots: Vec<Slot>,
    transition: Option<(Instant, Duration)>,
}

impl Motion {
    pub fn update(
        &mut self,
        width: f32,
        keys: &[(u64, usize)],
        selected: Option<usize>,
        numbered: bool,
        now: Instant,
        duration: Duration,
    ) {
        let changed = self.keys != keys || self.width != width;
        if changed || self.selected != selected {
            self.target = layout(width, keys, selected, numbered);
            self.transition = None;
            if !changed && let (Some(old), Some(new)) = (self.selected, selected) {
                self.from.clone_from(&self.slots);
                let regroup = keys[old].1 != keys[new].1;
                self.transition = Some((now, if regroup { REGROUP } else { duration }));
            }
            self.width = width;
            self.selected = selected;
            if changed {
                self.keys.clear();
                self.keys.extend_from_slice(keys);
            }
        }
        if let Some((start, interval)) = self.transition {
            let elapsed = now.saturating_duration_since(start);
            if !duration.is_zero() && elapsed < interval {
                let t = transition::ease_out_cubic(elapsed.as_secs_f32() / interval.as_secs_f32());
                for ((slot, from), to) in self.slots.iter_mut().zip(&self.from).zip(&self.target) {
                    *slot = from.mix(*to, t);
                }
                return;
            }
            self.transition = None;
        }
        self.slots.clone_from(&self.target);
    }

    pub fn is_animating(&self) -> bool {
        self.transition.is_some()
    }

    pub fn right_edge(&self) -> f32 {
        self.slots
            .last()
            .into_iter()
            .chain(self.target.last())
            .map(|s| s.right)
            .fold(0., f32::max)
    }

    #[cfg(test)]
    pub fn settle(&mut self) {
        self.transition = None;
        self.slots.clone_from(&self.target);
    }

    pub fn underline(&self) -> Option<gpui::Div> {
        self.selected?;
        let (x, width) = focus_line(&self.slots, self.width);
        Some(
            div()
                .debug_selector(|| "tab-focus".into())
                .absolute()
                .left(px(x))
                .bottom(px(2.))
                .w(px(width))
                .h(px(2.))
                .rounded_full()
                .bg(Theme::global().TEXT),
        )
    }
}

/// Transfer the underline between fixed centers. It grows mid-flight before
/// returning to a short horizontal stroke, independent of the task color.
fn focus_line(slots: &[Slot], width: f32) -> (f32, f32) {
    let x: f32 = slots.iter().map(|s| s.focus * s.center).sum();
    let stroke = slots
        .iter()
        .map(|s| s.focus * ((s.right - s.left).clamp(8., 14.) + 16. * (1. - s.focus)))
        .sum::<f32>()
        .min(22.)
        .min(width);
    ((x - stroke / 2.).clamp(0., width - stroke), stroke)
}

/// One retained panel view per mark. A placeholder has no transcript and
/// never arms an animation. The full hit target remains separate from paint.
pub(super) fn mark(slot: Slot, panel: Option<&Panel>, top: f32) -> gpui::Div {
    let width = slot.mark_width();
    div()
        .absolute()
        .left(px(slot.center - width / 2.))
        .top(px(top))
        .w(px(width))
        .h(px(24.))
        .opacity(0.82 + 0.18 * slot.focus)
        .map(|mark| match panel {
            Some(panel) => mark.child(panel.tab_outline()),
            None => mark
                .rounded_full()
                .bg(Theme::global().TEXT_DIM.opacity(0.44)),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mobile_pitch_is_stable_within_a_workspace() {
        let entries = [(10, 0), (11, 0), (12, 0), (13, 1), (14, 1)];
        let mut a = layout(900., &entries, Some(0), true);
        let mut b = layout(900., &entries, Some(2), true);
        assert_eq!(a[1].center - a[0].center, 28.);
        assert_eq!(a[4].center - a[3].center, 14.);
        assert_eq!((a[1].mark_width(), a[3].mark_width()), (6., 3.));
        assert_eq!(a[0].left - a[0].number, 900. - a[4].right);
        assert_eq!(a[3].left - a[3].number - a[2].right, 6.);
        for s in a.iter_mut().chain(&mut b) {
            s.focus = 0.;
        }
        assert_eq!(a, b);
    }

    #[test]
    fn repeated_workspace_numbers_expand_only_the_selected_run() {
        let entries = [(1, 1), (2, 2), (3, 1), (4, 1)];
        let slots = layout(122., &entries, Some(3), true);
        assert_eq!(
            slots.iter().map(|s| s.expansion).collect::<Vec<_>>(),
            [0., 0., 1., 1.]
        );
        assert!(slots.last().unwrap().right <= 122.);
        let paused = layout(122., &entries, None, true);
        assert!(paused.iter().all(|s| s.expansion == 0. && s.focus == 0.));
    }

    #[test]
    fn tiny_and_dense_strips_keep_order_and_fit() {
        for count in [1, 2, 12, 35, 300] {
            let entries: Vec<_> = (0..count).map(|i| (i as u64, i * 4 / count)).collect();
            for width in [0., 1., 62.5, 128., 800., 1920.] {
                for active in [0, count / 2, count - 1] {
                    let slots = layout(width, &entries, Some(active), true);
                    let mut end = 0.;
                    for s in &slots {
                        assert!(s.left - s.number >= end - 0.01);
                        assert!(
                            s.left <= s.center && s.center <= s.right && s.right <= width + 0.01
                        );
                        if width > 0. {
                            assert!(s.mark_width() > 0.);
                        }
                        end = s.right;
                    }
                    let (x, w) = focus_line(&slots, width);
                    assert!(x >= 0. && x + w <= width + 0.01);
                }
            }
        }
    }

    #[test]
    fn slide_stretches_retargets_and_snaps_on_resize_or_reduced_motion() {
        let now = Instant::now();
        let duration = Duration::from_millis(150);
        let mut motion = Motion::default();
        let rows = [(4, 0), (5, 0), (6, 1)];
        motion.update(500., &rows, Some(0), true, now, duration);
        let (x, w) = focus_line(&motion.slots, 500.);
        motion.update(500., &rows, Some(1), true, now, duration);
        let middle = now + Duration::from_millis(40);
        motion.update(500., &rows, Some(1), true, middle, duration);
        let (m, n) = focus_line(&motion.slots, 500.);
        assert!(m > x && m < x + OPEN && n > w);
        let shown = motion.slots.clone();
        motion.update(500., &rows, Some(2), true, middle, duration);
        assert_eq!(motion.slots, shown);
        assert!(motion.is_animating());
        motion.update(95., &rows, Some(2), true, middle, duration);
        assert!(!motion.is_animating());
        assert_eq!(motion.slots, layout(95., &rows, Some(2), true));
        motion.update(95., &rows, Some(0), true, middle, Duration::ZERO);
        assert!(!motion.is_animating());
        assert_eq!(motion.slots, layout(95., &rows, Some(0), true));
        motion.update(95., &rows, None, true, middle, duration);
        assert!(motion.underline().is_none());
        motion.update(95., &rows[..2], Some(1), true, middle, duration);
        assert!(!motion.is_animating());
    }
}
