//! Retain Form's routed graph, but give labels and whitespace different jobs.
//! A column of short steps should not inherit the aspect of the SVG page.
//! Build the tracks on the Form worker. A mounted occurrence only chooses a
//! fit when its reader, column or text size changes, never on scroll or zoom.
use super::{Label, Point, Scene, Shape, Target};
use std::sync::Arc;

/// Node font size in scene units. Monospace text advances 0.6em per cell.
pub const BODY: f32 = 4.5;
/// Edge caption font size in scene units.
pub const CAPTION: f32 = 4.;
/// Line height as a multiple of the font size.
pub const LINE: f32 = 1.18;

/// Available plot bounds and preferred node font size, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Space {
    pub width: f32,
    pub height: f32,
    pub body: f32,
}

/// A normalized scene and its fitted dimensions in logical pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Fit {
    pub scene: Arc<Scene>,
    /// Pass to [`lines`] when painting each label. `usize::MAX` means no wrap.
    pub wrap: usize,
    pub width: f32,
    pub height: f32,
}

/// An immutable, checked Form scene with reusable responsive layout plans.
pub struct Graph {
    source: Scene,
    plans: Vec<Plan>,
}

/// Wrap a printable ASCII Form label for display only, never for copying.
/// The byte limit is soft for ordinary words. Even with other UTF-8 text or
/// a zero limit the iterator always advances by at least one character.
pub fn lines(mut text: &str, limit: usize) -> impl Iterator<Item = &str> {
    let limit = limit.max(1);
    std::iter::from_fn(move || {
        if text.is_empty() {
            return None;
        }
        if text.len() <= limit {
            return Some(std::mem::take(&mut text));
        }
        // Prefer the last space that fits, or let one ordinary word (up to
        // 16 cells) overflow. Very long identifiers still have a finite width.
        let end = text[..text.floor_char_boundary(limit + 1)]
            .rfind(' ')
            .or_else(|| text[..text.floor_char_boundary(17)].find(' '))
            .filter(|&i| i > 0)
            .unwrap_or_else(|| {
                if text.len() <= 16 {
                    text.len()
                } else {
                    text.ceil_char_boundary(limit)
                }
            });
        let line = &text[..end];
        text = text[end..].trim_start_matches(' ');
        Some(line)
    })
}

// Each band is affine through *every* overlapping label. That keeps centers,
// cardinal diamond ports and edge captions exactly on their original wires.
// Only between bands can we independently take space out of a long channel.
struct Band {
    lo: f32,
    hi: f32,
    tight: f32,
    roomy: f32,
}

// Indices in the original Form axes, even for a transposed plan.
struct Slot<'a> {
    label: &'a Label,
    caption: bool,
    column: usize,
    row: usize,
}

struct Track {
    bands: Vec<Band>,
    stop_count: usize,
}

struct Axis {
    // (Form coordinate, compact position, comfortable position)
    stops: Vec<(f32, f32, f32)>,
}

impl Track {
    // Wrapping changes the requested size, never which Form marks overlap.
    // Merge once and remember the band occupied by each label.
    fn new(scene: &Scene, labels: &mut [Slot], horizontal: bool) -> Self {
        let points = scene.edges.iter().map(|e| e.points.len()).sum::<usize>();
        let mut marks = Vec::with_capacity(labels.len() + points);
        for slot in labels {
            let label = slot.label;
            let (center, span, index) = if horizontal {
                (label.center.x, label.width, &mut slot.column)
            } else {
                (label.center.y, label.height, &mut slot.row)
            };
            marks.push((center - span * 0.5, center + span * 0.5, Some(index)));
        }
        for p in scene.edges.iter().flat_map(|e| &e.points) {
            let at = if horizontal { p.x } else { p.y };
            marks.push((at, at, None));
        }
        marks.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let mut bands: Vec<Band> = vec![];
        for (lo, hi, slot) in marks {
            if let Some(last) = bands.last_mut()
                && lo <= last.hi
            {
                last.hi = last.hi.max(hi);
            } else {
                bands.push(Band {
                    lo,
                    hi,
                    tight: 0.,
                    roomy: 0.,
                });
            }
            if let Some(index) = slot {
                *index = bands.len() - 1;
            }
        }
        let stop_count = bands.len() + bands.iter().filter(|b| b.hi > b.lo).count();
        Self { bands, stop_count }
    }

    fn reserve(&mut self, index: usize, span: f32, tight: f32, roomy: f32) {
        let band = &mut self.bands[index];
        // Each label contributes its own scale, not the merged band's.
        band.tight = band.tight.max(tight / span);
        band.roomy = band.roomy.max(roomy.max(tight) / span);
    }

    fn pack(&mut self, horizontal: bool) -> Axis {
        let mut stops: Vec<(f32, f32, f32)> = Vec::with_capacity(self.stop_count);
        // Trim the writer's page to the actual marks, including outside loops.
        let (mut tight, mut roomy) = (3., 4.5);
        for band in &mut self.bands {
            if let Some(&(last, _, _)) = stops.last() {
                let gap = band.lo - last;
                // The vertex stops keep both legs of a bend nonempty. On a
                // short reader surrender long straight runs before text size.
                tight += (gap * 0.56).min(3.5);
                roomy += if horizontal {
                    gap.min(16.)
                } else {
                    (gap * 0.9).min(9.)
                };
            }
            stops.push((band.lo, tight, roomy));
            let span = band.hi - band.lo;
            if span > 0. {
                tight += span * band.tight;
                roomy += span * band.roomy;
                stops.push((band.hi, tight, roomy));
            }
            // Only the Form coordinates carry over to the next plan.
            band.tight = 0.;
            band.roomy = 0.;
        }
        Axis { stops }
    }
}

impl Axis {
    fn lengths(&self) -> (f32, f32) {
        let &(_, tight, roomy) = self.stops.last().expect("Form scene contains a node");
        (tight + 3., roomy + 4.5)
    }

    fn fit(&self, available: f32) -> (f32, impl Fn(f32) -> f32 + '_) {
        let (min, max) = self.lengths();
        let length = available.clamp(min, max);
        let fill = (length - min) / (max - min);
        let at = move |x: f32| {
            let i = self.stops.partition_point(|&(p, _, _)| p < x);
            let (b, lo, hi) = self.stops[i];
            let end = lo + (hi - lo) * fill;
            if x == b || i == 0 {
                return end;
            }
            let (a, lo, hi) = self.stops[i - 1];
            let start = lo + (hi - lo) * fill;
            start + (end - start) * ((x - a) / (b - a))
        };
        (length, at)
    }
}

struct Plan {
    x: Axis,
    y: Axis,
    wrap: usize,
    across: bool,
}

impl Plan {
    fn new(labels: &[Slot], wrap: usize, across: bool, x: &mut Track, y: &mut Track) -> Self {
        for slot in labels {
            let label = slot.label;
            let mut rows = 0;
            let mut cells = 0;
            for line in lines(&label.text, wrap) {
                rows += 1;
                cells = cells.max(line.len());
            }
            let em = if slot.caption { CAPTION } else { BODY };
            let w = em * 0.6 * cells as f32;
            let h = em * LINE * rows as f32;
            // Fit a real line box inside each shape, not its enclosing rect.
            let (min_w, max_w, min_h, max_h) = match label.shape {
                Shape::Diamond => (w * 1.65 + 1., w * 2. + 6., h * 2.55, h * 3.5),
                Shape::Circle => {
                    let d = w.hypot(h) + 3.;
                    (d, d.max(18.), d, d.max(18.))
                }
                _ if slot.caption => (w + 2.5, w + 4.5, h + 0.75, h + 2.5),
                _ => ((w + 3.5).max(13.), (w + 10.).max(30.), h + 1.25, h + 7.),
            };
            if across {
                x.reserve(slot.row, label.height, min_w, max_w);
                y.reserve(slot.column, label.width, min_h, max_h);
            } else {
                x.reserve(slot.column, label.width, min_w, max_w);
                y.reserve(slot.row, label.height, min_h, max_h);
            }
        }
        let x = x.pack(true);
        let y = y.pack(false);
        Self { x, y, wrap, across }
    }

    fn scale(&self, space: Space) -> f32 {
        (space.body / BODY)
            .min(space.width / self.x.lengths().0)
            .min(space.height / self.y.lengths().0)
    }

    fn place(&self, source: &Scene, space: Space) -> Fit {
        let scale = self.scale(space);
        // A collapsed pane still needs finite scene coordinates, not 0/0.
        let available = |extent: f32| if scale > 0. { extent / scale } else { 0. };
        let (width, x) = self.x.fit(available(space.width));
        let (height, y) = self.y.fit(available(space.height));
        let point = |p| {
            let p = if self.across { swap(p) } else { p };
            Point {
                x: x(p.x),
                y: y(p.y),
            }
        };
        let place = |l: &mut Label| {
            let a = point(Point {
                x: l.center.x - l.width * 0.5,
                y: l.center.y - l.height * 0.5,
            });
            let b = point(Point {
                x: l.center.x + l.width * 0.5,
                y: l.center.y + l.height * 0.5,
            });
            l.center = point(l.center);
            l.width = b.x - a.x;
            l.height = b.y - a.y;
            if l.shape == Shape::Circle {
                // Keep a true circle even when the two tracks expand unequally.
                l.width = l.width.min(l.height);
                l.height = l.width;
            }
        };
        let mut scene = source.clone();
        scene.width = width;
        scene.height = height;
        for node in &mut scene.nodes {
            place(node);
        }
        for edge in &mut scene.edges {
            if let Some(label) = edge.label.as_mut() {
                place(label);
            }
            for p in &mut edge.points {
                *p = point(*p);
            }
            let last = edge.points.len() - 1;
            for (i, id) in [(0, edge.from), (last, edge.to)] {
                let node = &scene.nodes[id];
                if node.shape == Shape::Circle {
                    let p = &mut edge.points[i];
                    let r = node.width * 0.5;
                    p.x = p.x.clamp(node.center.x - r, node.center.x + r);
                    p.y = p.y.clamp(node.center.y - r, node.center.y + r);
                }
            }
        }
        Fit {
            scene: Arc::new(scene),
            wrap: self.wrap,
            width: (width * scale).min(space.width),
            height: (height * scale).min(space.height),
        }
    }
}

fn swap(p: Point) -> Point {
    Point { x: p.y, y: p.x }
}

impl Graph {
    /// Run the bounded Form evaluator and prepare fitting plans on a worker.
    /// Keep the original source on rejection, including input over [`super::MAX_INPUT`] bytes.
    pub fn layout(source: &str) -> Option<Self> {
        let source = form_mermaid::layout(source)?;
        let mut labels: Vec<_> = Target::all(&source)
            .filter_map(|t| {
                Some(Slot {
                    label: t.label(&source)?,
                    caption: matches!(t, Target::Edge(_)),
                    column: 0,
                    row: 0,
                })
            })
            .collect();
        let longest = labels.iter().map(|s| s.label.text.len()).max()?;
        let mut plans = vec![];
        let mut columns = Track::new(&source, &mut labels, true);
        let mut rows = Track::new(&source, &mut labels, false);
        for across in [false, true] {
            let (x, y) = if across {
                (&mut rows, &mut columns)
            } else {
                (&mut columns, &mut rows)
            };
            for wrap in [usize::MAX, 32, 24, 18, 14, 11, 9, 7] {
                if wrap == usize::MAX || wrap < longest {
                    plans.push(Plan::new(&labels, wrap, across, x, y));
                }
            }
        }
        Some(Self { source, plans })
    }

    /// Reflow to the available space without re-running Form. Positive infinity
    /// requests an unconstrained extent. Invalid or collapsed bounds fit to zero.
    pub fn fit(&self, space: Space) -> Fit {
        let extent = |n: f32| {
            if n.is_nan() {
                0.
            } else {
                n.clamp(0., f32::MAX)
            }
        };
        let space = Space {
            width: extent(space.width),
            height: extent(space.height),
            body: extent(space.body),
        };
        // Prefer the authored orientation and fewer line breaks on a tie.
        // On a very short or narrow reader only, allow a substantially more
        // legible transpose. The same docks, arrow directions, IDs and routes
        // travel together, and text always stays upright.
        let mut best = &self.plans[0];
        for plan in &self.plans[1..] {
            let current = best.scale(space);
            if current >= space.body / BODY {
                break;
            }
            let gain = if plan.across != best.across {
                1.25
            } else {
                1.01
            };
            if plan.scale(space) > current * gain {
                best = plan;
            }
        }
        best.place(&self.source, space)
    }
}

#[test]
fn reused_tracks_start_fresh_for_every_wrap_and_orientation() {
    let graph = Graph::layout("graph TD; A[Run the full integration test suite]").unwrap();
    // One rectangular label with no gaps has the same physical text needs
    // either way round. Its original width and height differ significantly.
    assert_eq!(graph.plans.len(), 16);
    let (normal, transposed) = graph.plans.split_at(8);
    for (a, b) in normal.iter().zip(transposed) {
        assert_eq!(a.wrap, b.wrap);
        assert!(!a.across && b.across);
        for (x, y) in [(&a.x, &b.x), (&a.y, &b.y)] {
            let (tight, roomy) = x.lengths();
            let (other_tight, other_roomy) = y.lengths();
            assert!((tight - other_tight).abs() < 0.001);
            assert!((roomy - other_roomy).abs() < 0.001);
        }
    }
    assert!(normal[7].x.lengths().0 < normal[0].x.lengths().0);
    assert!(normal[7].y.lengths().0 > normal[0].y.lengths().0);
}
