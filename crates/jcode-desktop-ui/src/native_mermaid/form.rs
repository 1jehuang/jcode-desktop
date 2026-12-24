//! Native Form flowcharts. InlineImage owns gestures, scrolling and zoom. Its
//! full content rect (never the visible clip) projects every mark and target.
//! Adapted from `jcode-mobile/src/markdown/mermaid/{paint,view}.rs`.
use super::{Fit as Projection, fit_viewport};
use crate::theme::Theme;
use gpui::{
    AccessibleAction, AnyElement, App, AvailableSpace, Bounds, ClickEvent, FontWeight, Hsla,
    PathBuilder, Pixels, Point, Role, Window, canvas, div, point, prelude::*, px, quad, rgb, size,
};
use jcode_desktop_model::mermaid::{
    BODY, CAPTION, Edge, Fit, LINE, Label, Point as GridPoint, Scene, Shape, Target, lines,
};
use std::rc::Rc;

type Activate = Rc<dyn Fn(Target, &mut Window, &mut App)>;

impl Projection {
    fn for_scene(scene: &Scene, content: Bounds<Pixels>) -> Self {
        fit_viewport(scene.width, scene.height, content)
    }

    fn at(&self, p: GridPoint) -> Point<Pixels> {
        self.point(point(px(p.x), px(p.y)))
    }

    fn bounds(&self, label: &Label) -> Bounds<Pixels> {
        Bounds::centered_at(
            self.at(label.center),
            size(px(label.width * self.scale), px(label.height * self.scale)),
        )
    }

    fn stroke(&self, edge: &Edge) -> Pixels {
        let units = if edge.thick { 0.8 } else { 0.42 };
        px((units * self.scale).max(0.85))
    }
}

pub(crate) fn anchor(fit: &Fit, content: Bounds<Pixels>, target: Target) -> Point<Pixels> {
    Projection::for_scene(&fit.scene, content).at(target.anchor(&fit.scene))
}

pub(crate) fn hit(fit: &Fit, content: Bounds<Pixels>, position: Point<Pixels>) -> Option<Target> {
    if content.is_empty() || !content.contains(&position) {
        return None;
    }
    let scene = &fit.scene;
    let view = Projection::for_scene(scene, content);
    // Match paint order: nodes over captions, captions over every wire. A
    // plain link's small semantic button never masks anything underneath it.
    for (id, node) in scene.nodes.iter().enumerate().rev() {
        if view.bounds(node).contains(&position) {
            return Some(Target::Node(id));
        }
    }
    let mut closest = f32::INFINITY;
    let mut hit = None;
    for (id, edge) in scene.edges.iter().enumerate().rev() {
        if edge
            .label
            .as_ref()
            .is_some_and(|l| view.bounds(l).contains(&position))
        {
            return Some(Target::Edge(id));
        }
        // Form segments are orthogonal. Clamp to each individual run, not
        // the bounding box of a return route or a loop. Keep magnified thick
        // strokes interactive even when wider than the usual pointer slop.
        let reach = f32::from(view.stroke(edge) * 0.5).max(8.);
        for pair in edge.points.windows(2) {
            let (a, b) = (view.at(pair[0]), view.at(pair[1]));
            let nearest = point(
                position.x.clamp(a.x.min(b.x), a.x.max(b.x)),
                position.y.clamp(a.y.min(b.y), a.y.max(b.y)),
            );
            let distance = (position - nearest).magnitude() as f32;
            if distance <= reach && distance < closest {
                closest = distance;
                hit = Some(Target::Edge(id));
            }
        }
    }
    hit
}

pub(crate) fn viewport_element(
    fit: &Fit,
    selected: Option<Target>,
    activate: Activate,
) -> AnyElement {
    let fit = fit.clone();
    let theme = Theme::global();
    let ink = Ink {
        dark: Hsla::from(theme.PANEL_BG).l < 0.5,
    };
    let plot = canvas(
        move |content, window, cx| {
            let visible = content.intersect(&window.content_mask().bounds);
            if visible.is_empty() {
                return None;
            }
            let view = Projection::for_scene(&fit.scene, content);
            let plot = Plot {
                fit,
                view,
                ink,
                selected,
            };
            // Only at prepaint do we know the actual zoomed and scrolled
            // bounds. Lay out labels there without resizing the transcript.
            let mut controls = plot.controls(content, visible, activate);
            controls.prepaint_as_root(
                content.origin,
                content.size.map(AvailableSpace::Definite),
                window,
                cx,
            );
            Some((plot, controls))
        },
        |_, prepared, window, cx| {
            if let Some((plot, mut controls)) = prepared {
                plot.paint(window);
                controls.paint(window, cx);
            }
        },
    )
    .size_full();
    div()
        .id("md-mermaid-native")
        .debug_selector(|| "md-mermaid-native".into())
        .role(Role::Group)
        .aria_label("Mermaid flowchart")
        .tab_group()
        .absolute()
        .size_full()
        .font_family(theme.FONT_MONO)
        .child(plot)
        .into_any_element()
}

struct Plot {
    fit: Fit,
    view: Projection,
    ink: Ink,
    selected: Option<Target>,
}

impl Plot {
    fn controls(
        &self,
        content: Bounds<Pixels>,
        visible: Bounds<Pixels>,
        activate: Activate,
    ) -> AnyElement {
        let scene = &self.fit.scene;
        let mut layer = div().relative().size_full();
        for target in Target::all(scene) {
            let label = target.label(scene);
            let bounds = match label {
                Some(label) => self.view.bounds(label),
                None => {
                    Bounds::centered_at(self.view.at(target.anchor(scene)), size(px(14.), px(14.)))
                }
            };
            if !bounds.intersects(&visible) {
                continue;
            }
            let (kind, id, em, weight) = match target {
                Target::Node(i) => ("node", i, BODY, FontWeight::BOLD),
                Target::Edge(i) => ("edge", i, CAPTION, FontWeight::MEDIUM),
            };
            let origin = bounds.origin - content.origin;
            let keyboard = activate.clone();
            let semantic = activate.clone();
            let control = div()
                .id((kind, id))
                .debug_selector(move || format!("md-mermaid-{kind}-{id}"))
                .role(Role::Button)
                .aria_label(target.describe(scene))
                .aria_selected(Some(target) == self.selected)
                .tab_index(0)
                // Mouse inspection must not steal typing from the composer.
                // Tab and accessibility focus still reach each object.
                .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                    window.prevent_default()
                })
                .focus_visible(|s| s.border_2().border_color(self.ink.accent()))
                .absolute()
                .left(origin.x)
                .top(origin.y)
                .w(bounds.size.width)
                .h(bounds.size.height)
                .flex()
                .items_center()
                .justify_center()
                .when_some(label, |d, label| {
                    // Use the model's reserved line boxes and breaks even at
                    // high zoom. Accessibility gets the full unwrapped text.
                    let font = px((self.view.scale * em).clamp(1., 96.));
                    d.text_size(font)
                        .line_height(font * LINE)
                        .font_weight(weight)
                        .text_color(self.ink.text(target))
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .flex_col()
                                .items_center()
                                .whitespace_nowrap()
                                .children(
                                    lines(&label.text, self.fit.wrap)
                                        .map(|line| div().flex_none().child(line.to_owned())),
                                ),
                        )
                })
                // Mouse events belong to InlineImage, including drags that
                // begin on a label. Keyboard and AccessKit address exact IDs.
                .on_click(move |event, window, cx| {
                    if matches!(event, ClickEvent::Keyboard(_)) {
                        cx.stop_propagation();
                        keyboard(target, window, cx);
                    }
                })
                .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
                    cx.stop_propagation();
                    semantic(target, window, cx);
                });
            layer = layer.child(control);
        }
        layer.into_any_element()
    }

    fn paint(&self, window: &mut Window) {
        let scene = &self.fit.scene;
        for (id, edge) in scene.edges.iter().enumerate() {
            let active = self.selected.map(|target| target.touches(edge, id));
            route(edge, &self.view, self.ink, active, window);
        }
        for target in Target::all(scene) {
            let Some(label) = target.label(scene) else {
                continue;
            };
            let bounds = self.view.bounds(label);
            if !bounds.intersects(&window.content_mask().bounds) {
                continue;
            }
            let (fill, line, weight) = self.ink.shape(scene, target, label, self.selected);
            let stroke = px((weight * self.view.scale).max(0.75));
            let radius = match label.shape {
                Shape::Rect { radius: 6. } => bounds.size.height.min(bounds.size.width) * 0.5,
                Shape::Rect { radius } => px(radius * self.view.scale),
                Shape::Circle => bounds.size.width * 0.5,
                Shape::Diamond => {
                    let center = bounds.center();
                    let vertices = [
                        point(center.x, bounds.top()),
                        point(bounds.right(), center.y),
                        point(center.x, bounds.bottom()),
                        point(bounds.left(), center.y),
                    ];
                    polygon(&vertices, PathBuilder::fill(), fill, window);
                    polygon(&vertices, PathBuilder::stroke(stroke), line, window);
                    continue;
                }
            };
            // Form strokes straddle the border, GPUI's quad border is inset.
            window.paint_quad(quad(
                bounds.dilate(stroke * 0.5),
                radius,
                fill,
                stroke,
                line,
                Default::default(),
            ));
        }
    }
}

#[derive(Clone, Copy)]
struct Ink {
    dark: bool,
}

impl Ink {
    fn color(self, light: u32, dark: u32) -> Hsla {
        rgb(if self.dark { dark } else { light }).into()
    }

    fn accent(self) -> Hsla {
        self.color(0x0766cb, 0x65caff)
    }

    fn text(self, target: Target) -> Hsla {
        match target {
            Target::Node(_) => self.color(0x18324e, 0xedf2f9),
            Target::Edge(_) => self.color(0x405978, 0xedf2f9),
        }
    }

    fn shape(
        self,
        scene: &Scene,
        target: Target,
        label: &Label,
        selected: Option<Target>,
    ) -> (Hsla, Hsla, f32) {
        if Some(target) == selected {
            return (self.color(0xd4ebff, 0x193e58), self.accent(), 0.85);
        }
        if matches!(target, Target::Edge(_)) {
            return (
                self.color(0xffffff, 0x101216),
                self.color(0xdae4ee, 0x425168),
                0.2,
            );
        }
        let (fill, mut line) = match label.shape {
            Shape::Diamond => (
                self.color(0xfff2ca, 0x3a2c16),
                self.color(0xca8a31, 0xe3b96f),
            ),
            Shape::Rect { radius: 0. } => (
                self.color(0xedf5ff, 0x17283d),
                self.color(0x5a89c4, 0x81aee0),
            ),
            _ => (
                self.color(0xdcf7f0, 0x112f2c),
                self.color(0x259483, 0x5dc7b7),
            ),
        };
        if let Some(Target::Edge(id)) = selected
            && scene
                .edges
                .get(id)
                .is_some_and(|edge| target.touches(edge, id))
        {
            line = self.accent();
        }
        (fill, line, 0.42)
    }
}

fn polygon(points: &[Point<Pixels>], mut builder: PathBuilder, color: Hsla, window: &mut Window) {
    builder.add_polygon(points, true);
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

// Form's notched marker is 2.8 x 2.4 units. Cap it at the length of the
// adjacent segment so compressed tracks cannot push it past the elbow.
fn arrow(tip: Point<Pixels>, next: Point<Pixels>, scale: f32, color: Hsla, window: &mut Window) {
    let delta = next - tip;
    let length = f32::from(delta.x.abs() + delta.y.abs());
    if length == 0. {
        return;
    }
    let axis = delta * (scale / length).min(1. / 2.8);
    let side = point(-axis.y, axis.x) * 1.2;
    let base = tip + axis * 2.8;
    polygon(
        &[tip, base + side, tip + axis * 2.32, base - side],
        PathBuilder::fill(),
        color,
        window,
    );
}

fn route(edge: &Edge, view: &Projection, ink: Ink, active: Option<bool>, window: &mut Window) {
    let color = match active {
        Some(true) => ink.accent(),
        Some(false) => ink.color(0xa6b6c7, 0x515f70),
        None => ink.color(0x344966, 0xacbdd1),
    };
    let emphasis = if active == Some(true) { 1.65 } else { 1. };
    let mut path = PathBuilder::stroke(view.stroke(edge) * emphasis);
    let mut scale = view.scale;
    if edge.dashed {
        path = path.dash_array(&[px(1.7 * scale), px(1.1 * scale)]);
    }
    let points = &edge.points;
    let last = points.len() - 1;
    path.move_to(view.at(points[0]));
    for &p in &points[1..] {
        path.line_to(view.at(p));
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
    if last == 1 && edge.start_arrow && edge.end_arrow {
        // Leave some shaft between opposing heads on a short straight link.
        let (a, b) = (points[0], points[1]);
        scale *= (((a.x - b.x).abs() + (a.y - b.y).abs()) / 6.).min(1.);
    }
    if edge.start_arrow {
        arrow(view.at(points[0]), view.at(points[1]), scale, color, window);
    }
    if edge.end_arrow {
        arrow(
            view.at(points[last]),
            view.at(points[last - 1]),
            scale,
            color,
            window,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{KeyUpEvent, Keystroke, Modifiers, TestAppContext};
    use jcode_desktop_model::mermaid::{Graph, Space};
    use std::cell::Cell;

    fn flow() -> Fit {
        Graph::layout("flowchart LR\nA[Start] -->|Go| B{Ready}\nB --> C((Done))")
            .unwrap()
            .fit(Space {
                width: 760.,
                height: 360.,
                body: 15.,
            })
    }

    #[test]
    fn anchors_and_hits_follow_pan_zoom_and_letterboxing() {
        let fit = flow();
        let scene = &fit.scene;
        assert!(scene.edges[1].label.is_none());
        let pan = point(px(-112.5), px(-47.25));
        for (scale, dx, dy) in [(2., 40., 0.), (12., 0., 50.)] {
            let content = Bounds::new(
                pan,
                size(
                    px(scene.width * scale + dx * 2.),
                    px(scene.height * scale + dy * 2.),
                ),
            );
            for target in Target::all(scene) {
                let grid = target.anchor(scene);
                let expected = pan + point(px(dx + grid.x * scale), px(dy + grid.y * scale));
                assert!((anchor(&fit, content, target) - expected).magnitude() < 0.01);
                assert_eq!(hit(&fit, content, expected), Some(target));
            }
            assert_eq!(hit(&fit, content, pan), None);
            if scale == 12. {
                // Inside the caption but well outside the wire's hit slop.
                let caption = anchor(&fit, content, Target::Edge(0));
                assert_eq!(
                    hit(&fit, content, caption + point(px(0.), px(13.))),
                    Some(Target::Edge(0))
                );
            }
        }
        assert_eq!(hit(&fit, Bounds::default(), Point::default()), None);
    }

    #[test]
    fn closest_run_wins_not_the_first_link_or_its_bounding_box() {
        // Two nested return routes with overlapping pointer slop.
        let node = |x| Label {
            center: GridPoint { x, y: 60. },
            width: 20.,
            height: 16.,
            shape: Shape::Rect { radius: 0. },
            text: "step".into(),
        };
        let rail = |y| Edge {
            from: 0,
            to: 1,
            start_arrow: false,
            end_arrow: true,
            dashed: false,
            thick: true,
            label: None,
            points: vec![
                GridPoint { x: 10., y: 52. },
                GridPoint { x: 10., y },
                GridPoint { x: 90., y },
                GridPoint { x: 90., y: 52. },
            ],
        };
        let scene = Scene {
            width: 100.,
            height: 80.,
            nodes: vec![node(10.), node(90.)],
            edges: vec![rail(10.), rail(20.)],
        };
        let fit = Fit {
            scene: scene.into(),
            width: 100.,
            height: 80.,
            wrap: usize::MAX,
        };
        let pick = |scale: f32, x: f32, y: f32| {
            hit(
                &fit,
                Bounds::new(Point::default(), size(px(100. * scale), px(80. * scale))),
                point(px(x * scale), px(y * scale)),
            )
        };
        assert_eq!(pick(1., 50., 14.), Some(Target::Edge(0)));
        assert_eq!(pick(1., 50., 16.), Some(Target::Edge(1)));
        assert_eq!(pick(1., 50., 40.), None);
        assert_eq!(pick(1., 10., 53.), Some(Target::Node(0)));
        assert_eq!(pick(40., 50., 10.35), Some(Target::Edge(0)));
        assert_eq!(pick(40., 50., 10.45), None);
    }

    #[test]
    fn selected_caption_accents_only_its_endpoints_in_both_palettes() {
        let fit = flow();
        let scene = &fit.scene;
        for dark in [false, true] {
            let ink = Ink { dark };
            let style = |target: Target, selected| {
                ink.shape(scene, target, target.label(scene).unwrap(), selected)
            };
            let selected = Some(Target::Edge(0));
            let caption = style(Target::Edge(0), selected);
            assert_eq!(caption.1, ink.accent());
            assert!(caption.2 > style(Target::Edge(0), None).2);
            for node in [Target::Node(0), Target::Node(1)] {
                assert_eq!(style(node, selected).1, ink.accent());
                assert_eq!(style(node, selected).0, style(node, None).0);
            }
            assert_eq!(
                style(Target::Node(2), selected),
                style(Target::Node(2), None)
            );
            assert_ne!(
                style(Target::Node(0), None).0,
                style(Target::Node(1), None).0
            );
        }
    }

    #[gpui::test]
    fn mouse_clicks_bubble_but_keyboard_activates_the_focused_target(cx: &mut TestAppContext) {
        struct Surface {
            fit: Fit,
            mouse: Rc<Cell<usize>>,
            activated: Rc<Cell<Option<Target>>>,
        }
        impl Render for Surface {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let mouse = self.mouse.clone();
                let activated = self.activated.clone();
                div()
                    .id("parent")
                    .relative()
                    .w(px(600.))
                    .h(px(260.))
                    .on_click(move |_, _, _| mouse.set(mouse.get() + 1))
                    .child(viewport_element(
                        &self.fit,
                        None,
                        Rc::new(move |target, _, _| activated.set(Some(target))),
                    ))
            }
        }
        let mouse = Rc::new(Cell::new(0));
        let activated = Rc::new(Cell::new(None));
        let (_view, cx) = cx.add_window_view(|_, _| Surface {
            fit: flow(),
            mouse: mouse.clone(),
            activated: activated.clone(),
        });
        cx.run_until_parked();
        for selector in ["md-mermaid-node-0", "md-mermaid-edge-1"] {
            let center = cx.debug_bounds(selector).unwrap().center();
            cx.simulate_click(center, Modifiers::default());
            cx.run_until_parked();
            assert_eq!(activated.get(), None);
        }
        assert!(cx.update(|window, cx| window.focused(cx).is_none()));
        for target in [Target::Edge(0), Target::Edge(1), Target::Node(0)] {
            cx.update(|window, cx| window.focus_next(cx));
            cx.run_until_parked();
            cx.simulate_keystrokes("enter");
            cx.simulate_event(KeyUpEvent {
                keystroke: Keystroke::parse("enter").unwrap(),
            });
            assert_eq!(activated.take(), Some(target));
        }
        assert_eq!(mouse.get(), 2);
    }
}
