use super::*;

// Desktop's tall preview, default screenshot demo, and wide transcript example.
const TALL: &str = include_str!("../../../../assets/previews/mermaid-tall.mmd");
const DEMO: &str = "flowchart LR
    A[Idea] --> B[Build]
    B --> C[Test]
    C -->|Pass| D[Ship]
    C -->|Needs work| B";
const WIDE: &str = "flowchart LR
A[Start with an idea] --> B[Make a plan] --> C[Build it] --> D[Verify the result] --> E[Ship it]";
const PARALLEL: &str = "flowchart LR
A((Input)) -->|Go| B[Select]
A -->|Again| B
B -->|Retry| B
B -->|Back| A";
const LONG: &str = r#"graph TD
A["Run the full  integration test suite"] -->|"x < y & z, release when ready!"| B("It's [OK]!")"#;

fn space(width: f32, height: f32) -> Space {
    Space {
        width,
        height,
        body: 15.,
    }
}

#[test]
fn only_complete_bounded_form_sources_make_graphs() {
    for source in [
        "",
        "sequenceDiagram\nA->>B: hi",
        "graph LR; A --> B; B -->",
        "graph TD; A[日]",
        "<svg></svg>",
    ] {
        assert!(Graph::layout(source).is_none(), "{source}");
    }
    let header = "graph TD; A\n%%";
    let mut full = format!("{header}{}", " ".repeat(MAX_INPUT - header.len()));
    assert!(Graph::layout(&full).is_some());
    full.push(' ');
    assert!(Graph::layout(&full).is_none());
}

#[test]
fn reflow_transposes_only_when_helpful_and_is_reversible() {
    let graph = Graph::layout(WIDE).unwrap();
    let roomy = space(1600., 520.);
    let horizontal = graph.fit(roomy);
    assert_eq!(horizontal.wrap, usize::MAX);
    assert!(
        horizontal
            .scene
            .nodes
            .windows(2)
            .all(|p| p[0].center.x < p[1].center.x)
    );
    let vertical = graph.fit(space(180., 700.));
    assert!(
        vertical
            .scene
            .nodes
            .windows(2)
            .all(|p| p[0].center.y < p[1].center.y)
    );
    assert!((vertical.width / vertical.scene.width * BODY - roomy.body).abs() < 0.01);
    assert_eq!(graph.fit(roomy), horizontal);

    let small = Graph::layout("flowchart TD\nA[Hi]").unwrap();
    let natural = small.fit(space(f32::INFINITY, f32::INFINITY));
    assert_eq!(small.fit(roomy), natural);
    assert!(natural.width < 200. && natural.height < 100.);
}

#[test]
fn twenty_step_transcript_uses_the_height_budget_without_clipping() {
    use std::fmt::Write;
    let mut source = String::from("flowchart TD\n");
    for i in 0..20 {
        let next = i + 1;
        writeln!(source, "N{i}[Step {i}] --> N{next}[Step {next}]").unwrap();
    }
    let graph = Graph::layout(&source).unwrap();
    let fit = graph.fit(space(320., 520.));
    assert_eq!((fit.scene.nodes.len(), fit.scene.edges.len()), (21, 20));
    assert!((fit.height - 520.).abs() < 0.01 && fit.width <= 320.);
    assert_eq!(Target::Edge(19).text(&fit.scene), "Step 19 → Step 20");
    for target in Target::all(&fit.scene) {
        assert_label_fits(target, &fit);
    }
}

#[test]
fn wrapping_preserves_decoded_copy_and_inspector_text() {
    let fit = Graph::layout(LONG).unwrap().fit(space(175., 600.));
    let scene = &fit.scene;
    let node = Target::Node(0);
    let edge = Target::Edge(0);
    for target in [node, edge] {
        let label = target.label(scene).unwrap();
        assert!(lines(&label.text, fit.wrap).count() > 1);
        assert_eq!(target.anchor(scene), label.center);
    }
    assert_eq!(node.text(scene), "Run the full  integration test suite");
    assert_eq!(edge.text(scene), "x < y & z, release when ready!");
    assert_eq!(
        edge.describe(scene),
        "x < y & z, release when ready!: Run the full  integration test suite → It's [OK]!"
    );
    assert_eq!(
        lines("integration test", 7).collect::<Vec<_>>(),
        ["integration", "test"]
    );
    let identifier = "a".repeat(101);
    let fit = Graph::layout(&format!("graph LR; A[{identifier}]"))
        .unwrap()
        .fit(space(125., 840.));
    let chunks: Vec<_> = lines(&fit.scene.nodes[0].text, fit.wrap).collect();
    assert!(chunks.iter().all(|s| s.len() <= 16));
    assert_eq!(chunks.concat(), identifier);
    assert_eq!(node.text(&fit.scene), identifier);
    assert_label_fits(node, &fit);
    let unicode = "界".repeat(13);
    assert_eq!(lines(&unicode, 0).collect::<String>(), unicode);
}

#[test]
fn selection_distinguishes_parallel_links_loops_and_equal_names() {
    use Target::{Edge, Node};
    let fit = Graph::layout(PARALLEL).unwrap().fit(space(520., 240.));
    let scene = &fit.scene;
    assert_eq!(
        Target::all(scene).collect::<Vec<_>>(),
        [Edge(0), Edge(1), Edge(2), Edge(3), Node(0), Node(1)]
    );
    assert!(Node(0).touches(&scene.edges[1], 1));
    assert!(Node(1).touches(&scene.edges[1], 1));
    assert!(Edge(1).touches(&scene.edges[1], 1));
    assert!(!Edge(0).touches(&scene.edges[1], 1));
    assert_ne!(Edge(0).anchor(scene), Edge(1).anchor(scene));
    assert_eq!(Edge(1).text(scene), "Again");
    assert!(!Node(0).touches(&scene.edges[2], 2));
    assert!(Node(1).touches(&scene.edges[2], 2));
    assert_eq!(Edge(2).describe(scene), "Retry: Select → Select");

    let twins = Graph::layout("graph LR; A[Same] <--> B[Same] --- C")
        .unwrap()
        .fit(space(480., 320.));
    let scene = &twins.scene;
    assert_ne!(Node(0).anchor(scene), Node(1).anchor(scene));
    assert!(!Node(0).touches(&scene.edges[1], 1));
    assert_eq!(Edge(0).text(scene), "Same ↔ Same");
    assert_eq!(Edge(1).text(scene), "Same ─ C");
    for stale in [Node(42), Edge(42)] {
        assert_eq!(stale.label(scene), None);
        assert_eq!(stale.text(scene), "");
        assert_eq!(stale.anchor(scene), Point { x: 0., y: 0. });
    }
}

fn assert_label_fits(target: Target, fit: &Fit) {
    let Some(label) = target.label(&fit.scene) else {
        return;
    };
    for (center, size, extent) in [
        (label.center.x, label.width, fit.scene.width),
        (label.center.y, label.height, fit.scene.height),
    ] {
        assert!(center >= size * 0.5 && center + size * 0.5 <= extent);
    }
    let em = if matches!(target, Target::Node(_)) {
        BODY
    } else {
        CAPTION
    };
    let mut rows = 0;
    let mut cells = 0;
    for line in lines(&label.text, fit.wrap) {
        rows += 1;
        cells = cells.max(line.len());
    }
    let w = cells as f32 * em * 0.6 / label.width;
    let h = rows as f32 * em * LINE / label.height;
    // The corners of a rectangular text block must be inside the actual shape.
    let occupancy = match label.shape {
        Shape::Circle => {
            assert_eq!(label.width, label.height);
            w.hypot(h)
        }
        Shape::Diamond => w + h,
        Shape::Rect { .. } => w.max(h),
    };
    assert!(occupancy <= 1.001, "clipped {target:?}: {label:?}");
}

fn assert_route(scene: &Scene, id: usize, edge: &Edge) {
    let points = &edge.points;
    assert!(
        points
            .iter()
            .all(|p| { (0.0..=scene.width).contains(&p.x) && (0.0..=scene.height).contains(&p.y) })
    );
    for (node_id, p) in [(edge.from, points[0]), (edge.to, *points.last().unwrap())] {
        let node = &scene.nodes[node_id];
        let x = (p.x - node.center.x).abs() / (node.width * 0.5);
        let y = (p.y - node.center.y).abs() / (node.height * 0.5);
        assert!((x.max(y) - 1.).abs() < 0.001, "{node:?} missed port {p:?}");
        if matches!(node.shape, Shape::Circle | Shape::Diamond) {
            assert!(x.min(y) < 0.001);
        }
    }
    assert!(
        points
            .windows(2)
            .all(|s| (s[0].x == s[1].x) ^ (s[0].y == s[1].y))
    );
    let p = Target::Edge(id).anchor(scene);
    let span = points
        .windows(2)
        .find(|s| {
            let (a, b) = (s[0], s[1]);
            (a.x.min(b.x)..=a.x.max(b.x)).contains(&p.x)
                && (a.y.min(b.y)..=a.y.max(b.y)).contains(&p.y)
        })
        .unwrap_or_else(|| panic!("anchor {p:?} left wire {edge:?}"));
    if edge.label.is_none() {
        let distance = |a: Point, b: Point| (a.x - b.x).hypot(a.y - b.y);
        let radius = distance(p, span[0]);
        assert!((radius - distance(p, span[1])).abs() < 0.001);
        assert!(
            points
                .windows(2)
                .all(|s| distance(s[0], s[1]) <= 2. * radius + 0.001)
        );
    }
}

#[test]
fn reflow_preserves_geometry_and_form_ids_across_reader_sizes() {
    for source in [
        TALL,
        DEMO,
        WIDE,
        LONG,
        PARALLEL,
        "graph RL; A -.-> B ==> C((Sent))",
    ] {
        let original = form_mermaid::layout(source).unwrap();
        let graph = Graph::layout(source).unwrap();
        for (width, height, body) in [
            (360., 450., 13.5),
            (145., 96., 17.),
            (900., 92., 14.),
            (700., 700., 21.),
        ] {
            let fit = graph.fit(Space {
                width,
                height,
                body,
            });
            let scene = &fit.scene;
            let scale = fit.height / scene.height;
            assert!(fit.width > 0. && fit.width <= width);
            assert!(fit.height > 0. && fit.height <= height);
            assert!((fit.width - scene.width * scale).abs() < 0.01);
            assert!(scale * BODY <= body + 0.01);
            assert_eq!(scene.nodes.len(), original.nodes.len());
            assert_eq!(scene.edges.len(), original.edges.len());
            for target in Target::all(scene) {
                assert_eq!(target.describe(scene), target.describe(&original));
                assert_label_fits(target, &fit);
            }
            for (i, edge) in scene.edges.iter().enumerate() {
                let route = |e: &Edge| {
                    (
                        e.from,
                        e.to,
                        e.start_arrow,
                        e.end_arrow,
                        e.dashed,
                        e.thick,
                        e.points.len(),
                    )
                };
                assert_eq!(route(edge), route(&original.edges[i]));
                assert_route(scene, i, edge);
            }
        }
    }
}

#[test]
fn collapsed_bounds_have_zero_pixel_size_but_finite_coordinates() {
    let graph = Graph::layout(PARALLEL).unwrap();
    for bounds in [space(0., 400.), space(500., -1.), space(f32::NAN, 300.)] {
        let fit = graph.fit(bounds);
        assert_eq!((fit.width, fit.height), (0., 0.));
        for target in Target::all(&fit.scene) {
            let anchor = target.anchor(&fit.scene);
            assert!(anchor.x.is_finite() && anchor.y.is_finite());
        }
    }
}
