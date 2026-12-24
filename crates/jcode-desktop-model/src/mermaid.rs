//! Responsive, presentation-independent layout for Form Mermaid flowcharts.
//!
//! Tracks and targets adapted from `src/markdown/mermaid/flow.rs` and
//! `src/markdown/mermaid.rs` in `1jehuang/jcode-mobile` at
//! `0953c8d6f6d1d64b19b2109c563a83320add9c2e`. The bounded Form evaluator
//! and checked scene decoder live in Jcode's `vendor/form-mermaid`.
//!
//! Run [`Graph::layout`] on a worker, then reuse the graph across column sizes.
//! A [`Target`] keeps the same identity across every fit of that graph.

mod flow;
#[cfg(test)]
mod tests;

pub use flow::{BODY, CAPTION, Fit, Graph, LINE, Space, lines};
pub use form_mermaid::{Edge, Label, MAX_INPUT, Point, Scene, Shape};

/// Form IDs, not text: equal names, parallel links and loops are distinct.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Target {
    Node(usize),
    Edge(usize),
}

impl Target {
    /// Paint order, with nodes above routes.
    pub fn all(scene: &Scene) -> impl Iterator<Item = Self> {
        (0..scene.edges.len())
            .map(Self::Edge)
            .chain((0..scene.nodes.len()).map(Self::Node))
    }

    /// Whether this selection highlights the given route.
    pub fn touches(self, edge: &Edge, id: usize) -> bool {
        match self {
            Self::Node(i) => edge.from == i || edge.to == i,
            Self::Edge(i) => id == i,
        }
    }

    pub fn label(self, scene: &Scene) -> Option<&Label> {
        match self {
            Self::Node(i) => scene.nodes.get(i),
            Self::Edge(i) => scene.edges.get(i)?.label.as_ref(),
        }
    }

    /// Inspector text, including the endpoints and direction of a link.
    pub fn describe(self, scene: &Scene) -> String {
        match self {
            Self::Node(i) => scene
                .nodes
                .get(i)
                .map_or_else(String::new, |l| l.text.clone()),
            Self::Edge(i) => {
                let Some(edge) = scene.edges.get(i) else {
                    return String::new();
                };
                let (Some(from), Some(to)) = (scene.nodes.get(edge.from), scene.nodes.get(edge.to))
                else {
                    return String::new();
                };
                let link = match (edge.start_arrow, edge.end_arrow) {
                    (true, true) => "↔",
                    (true, false) => "←",
                    (false, true) => "→",
                    (false, false) => "─",
                };
                let path = format!("{} {link} {}", from.text, to.text);
                match &edge.label {
                    Some(label) => format!("{}: {path}", label.text),
                    None => path,
                }
            }
        }
    }

    /// Copy the unwrapped, decoded label, or the path for an unlabeled link.
    pub fn text(self, scene: &Scene) -> String {
        self.label(scene)
            .map(|l| l.text.clone())
            .unwrap_or_else(|| self.describe(scene))
    }

    /// Center of the label or the longest straight run of an unlabeled link.
    /// Stale IDs have no text and fall back to the scene origin.
    pub fn anchor(self, scene: &Scene) -> Point {
        if let Some(label) = self.label(scene) {
            return label.center;
        }
        let length = |p: &[Point]| (p[1].x - p[0].x).abs() + (p[1].y - p[0].y).abs();
        if let Self::Edge(i) = self
            && let Some(edge) = scene.edges.get(i)
            && let Some(span) = edge
                .points
                .windows(2)
                .max_by(|a, b| length(a).total_cmp(&length(b)))
        {
            Point {
                x: (span[0].x + span[1].x) / 2.,
                y: (span[0].y + span[1].y) / 2.,
            }
        } else {
            Point { x: 0., y: 0. }
        }
    }
}
