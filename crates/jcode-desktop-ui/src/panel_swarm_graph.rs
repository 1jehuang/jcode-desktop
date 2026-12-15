//! Session-scoped swarm view. Only delivery metadata drives travelling pulses.
use super::*;
use crate::harness::{
    swarm_graph::{Node, diagnostics, snapshot},
    swarm_traffic::{Flight, REPLAY_SECONDS, Replay, Timeline, deliveries},
};
use crate::panel::usage::MeterTooltip;
use gpui::{AnyElement, FocusHandle, PathBuilder, Rgba, canvas, point};
use jcode_desktop_motion::Track;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    f32::consts::{PI, TAU},
    time::{Instant, SystemTime},
};

const FLIGHT: f32 = 1.45;

/// Square-root scaling makes the dot's area convey message size. Keep tiny
/// messages visible, cap large handoffs and preserve the old fallback size.
fn pulse_radius(tokens: Option<usize>) -> f32 {
    tokens.map_or(4., |n| (2.5 + 0.24 * (n as f32).sqrt()).min(13.))
}

// Keep presentation state separate from the historical snapshots. Replay can
// change several times during a single glide, including changing node order.
#[derive(Default)]
struct Motion {
    plane: Option<Track<3>>,
    workers: HashMap<String, WorkerMotion>,
    bends: HashMap<(String, String), Track<1>>,
}

struct WorkerMotion {
    node: Node,
    center: (f32, f32),
    pose: Track<4>, // center, fill percentage, visibility
    orbits: Vec<Track<3>>,
}

const GLIDE: Duration = Duration::from_millis(320);

#[derive(Default)]
pub(super) struct Graph {
    motion: RefCell<Motion>,
    nodes: Vec<Node>,
    seen: Option<HashMap<String, Instant>>,
    flights: Vec<(Instant, Flight)>,
    fixture: bool,
    preparing: bool,
    timeline: Timeline,
    playback: Option<(Instant, Replay)>,
    hints: Vec<String>,
}

impl State {
    pub(in crate::panel) fn screenshot(graph: bool) -> Self {
        let mut state = Self::fixture();
        if graph {
            let mut nodes = Vec::new();
            for (i, (title, context)) in [
                ("Coordinator", 42.),
                ("Session adapter", 73.),
                ("Graph layout", 31.),
                ("Integration", 12.),
            ]
            .into_iter()
            .enumerate()
            {
                let mut session = state.sessions[i % 2].clone();
                session.session_id = i.to_string();
                session.title = title.into();
                session.running = i != 3;
                if i == 3 {
                    for todo in &mut session.todos {
                        todo.status = "pending".into();
                    }
                }
                nodes.push(Node {
                    session,
                    parent: (i > 0).then(|| "0".into()),
                    dependencies: if i == 3 {
                        vec!["1".into(), "2".into()]
                    } else {
                        vec![]
                    },
                    context: Some(context),
                });
            }
            state.graph = Some(Graph {
                nodes,
                fixture: true,
                flights: vec![
                    (
                        Instant::now(),
                        Flight {
                            id: "report".into(),
                            from: "1".into(),
                            to: "0".into(),
                            report: true,
                            estimated_tokens: Some(2048),
                        },
                    ),
                    (
                        Instant::now(),
                        Flight {
                            id: "dm".into(),
                            from: "0".into(),
                            to: "2".into(),
                            report: false,
                            estimated_tokens: Some(16),
                        },
                    ),
                ],
                ..Default::default()
            });
            let g = state.graph.as_mut().unwrap();
            let now = SystemTime::now();
            for count in 1..=g.nodes.len() {
                g.timeline.observe(
                    now - Duration::from_secs((5 - count as u64) * 6),
                    &g.nodes[..count],
                );
            }
            for (i, (_, flight)) in g.flights.iter().enumerate() {
                g.timeline
                    .record(now - Duration::from_secs(10 * i as u64), flight.clone());
            }
            g.hints = diagnostics(&g.nodes, 14, 4500, 1, 60);
        }
        state
    }
}

impl Panel {
    pub(crate) fn new_graph(
        id: String,
        bridge: crate::harness::Bridge,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut panel = Self::new(
            format!("{GRAPH_PREFIX}{id}"),
            Some("Swarm graph".into()),
            None,
            bridge,
            cx,
        );
        panel.items.clear();
        let fixture = crate::harness::screenshot_mode();
        let mut state = if fixture {
            State::screenshot(true)
        } else {
            State {
                sessions: vec![],
                loaded: false,
                graph: Some(Graph::default()),
                scroll: ScrollHandle::new(),
                opener: None,
                _poll: None,
            }
        };
        if !fixture && !cfg!(test) {
            state._poll = Some(cx.spawn(async move |this, cx| {
                let mut initial = true;
                loop {
                    let session = id.clone();
                    let (nodes, events) = cx
                        .background_executor()
                        .spawn(async move { (snapshot(&session), deliveries(initial)) })
                        .await;
                    initial = false;
                    if this
                        .update(cx, |panel, cx| {
                            let Some(state) = panel.orchestration.as_mut() else {
                                return;
                            };
                            let Some(graph) = state.graph.as_mut() else {
                                return;
                            };
                            if graph.refresh(nodes, events) || !state.loaded {
                                state.loaded = true;
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                    cx.background_executor().timer(POLL).await;
                }
            }));
        }
        panel.orchestration = Some(state);
        panel
    }
}

impl Graph {
    fn refresh(&mut self, nodes: Vec<Node>, events: Vec<(SystemTime, Flight)>) -> bool {
        let changed = self.nodes != nodes;
        self.nodes = nodes;
        let now = Instant::now();
        let wall = SystemTime::now();
        self.timeline.observe(wall, &self.nodes);
        self.flights
            .retain(|(start, _)| now.duration_since(*start).as_secs_f32() < FLIGHT);
        let ids: HashSet<_> = self
            .nodes
            .iter()
            .map(|n| n.session.session_id.as_str())
            .collect();
        // Establish a watermark without replaying historical traffic on open.
        let initial = self.seen.is_none();
        let seen = self.seen.get_or_insert_with(HashMap::new);
        // A busy writer can cause an empty poll. Keep IDs beyond the feed's 5s TTL.
        seen.retain(|_, at| now.duration_since(*at) < Duration::from_secs(6));
        for (at, event) in events {
            if seen.insert(event.id.clone(), now).is_none()
                && ids.contains(event.from.as_str())
                && ids.contains(event.to.as_str())
            {
                self.timeline.record(at, event.clone());
                if !initial {
                    self.flights.push((now, event));
                }
            }
        }
        let (messages, tokens, done, seconds) = self.timeline.metrics(wall);
        let hints = diagnostics(&self.nodes, messages, tokens, done, seconds);
        let updated = hints != self.hints;
        self.hints = hints;
        changed || updated || !self.flights.is_empty()
    }

    fn playing(&self) -> Option<(f32, &Replay)> {
        let (start, replay) = self.playback.as_ref()?;
        let elapsed = start.elapsed().as_secs_f32();
        (elapsed < REPLAY_SECONDS).then_some((elapsed, replay))
    }

    fn request_replay(&mut self, cx: &mut Context<Panel>) {
        if self.preparing {
            return;
        }
        if self.fixture || self.playing().is_some() {
            self.toggle_replay();
            cx.notify();
            return;
        }
        let timeline = self.timeline.clone();
        let nodes = self.nodes.clone();
        self.preparing = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let replay = cx
                .background_executor()
                .spawn(async move { timeline.full_replay(&nodes) })
                .await;
            let _ = this.update(cx, |panel, cx| {
                if let Some(graph) = panel.orchestration.as_mut().and_then(|s| s.graph.as_mut()) {
                    graph.preparing = false;
                    graph.playback = Some((Instant::now(), replay));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn toggle_replay(&mut self) {
        self.playback = if self.playing().is_some() {
            None
        } else {
            Some((Instant::now(), self.timeline.replay()))
        };
    }

    pub(super) fn render(
        &self,
        state: &State,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Panel>,
    ) -> AnyElement {
        let t = Theme::global();
        let playing = self.playing();
        if playing.is_some() {
            window.request_animation_frame();
        }
        let nodes = playing
            .and_then(|(elapsed, replay)| replay.nodes(elapsed))
            .unwrap_or(&self.nodes);
        let ready = !self.preparing && !nodes.is_empty();
        let mut view = div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .track_focus(focus)
            .text_size(px(11.))
            .text_color(t.TEXT_DIM)
            .child(
                div()
                    .px_4()
                    .pt_4()
                    .pb_2()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.TEXT)
                            .child("Swarm graph"),
                    )
                    .child(format!(
                        "{} sessions · {} running",
                        nodes.len(),
                        nodes.iter().filter(|n| n.session.running).count()
                    ))
                    .child(
                        div()
                            .id("graph-replay")
                            .debug_selector(|| "graph-replay".into())
                            .rounded_full()
                            .px_3()
                            .py_1()
                            .bg(t.ACCENT_DIM)
                            .text_color(if ready { t.TEXT } else { t.TEXT_DIM })
                            .child(if self.preparing {
                                "Loading history…".to_string()
                            } else if let Some((elapsed, _)) = playing {
                                format!("Stop · {:.1}s left", REPLAY_SECONDS - elapsed)
                            } else {
                                "Replay 5s".to_string()
                            })
                            .when(ready, |button| {
                                button
                                    .cursor_pointer()
                                    .hover(|el| el.bg(t.HEADER_BG))
                                    .on_click(cx.listener(|panel, _, _, cx| {
                                        if let Some(g) = panel
                                            .orchestration
                                            .as_mut()
                                            .and_then(|state| state.graph.as_mut())
                                        {
                                            g.request_replay(cx);
                                        }
                                    }))
                            })
                            .when(!ready, |button| {
                                button.tooltip(|_, cx| {
                                    cx.new(|_| MeterTooltip("Waiting for swarm activity".into()))
                                        .into()
                                })
                            }),
                    ),
            )
            .child(
                div()
                    .px_4()
                    .pb_2()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child("Context used   ·   Todos:")
                    .child(div().text_color(gpui::rgb(0x40c899)).child("Done"))
                    .child(div().text_color(gold()).child("In progress"))
                    .child("Pending"),
            );
        if let Some((elapsed, replay)) = playing {
            let caption = replay.caption(elapsed).unwrap_or("Swarm activity");
            view = view.child(
                div()
                    .mx_4()
                    .mb_2()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .truncate()
                            .text_color(t.TEXT)
                            .child(format!("Replay · {caption}")),
                    )
                    .child(
                        div().h(px(3.)).rounded_full().bg(t.ACCENT_DIM).child(
                            div()
                                .h_full()
                                .rounded_full()
                                .bg(t.ACCENT)
                                .w(gpui::relative(elapsed / REPLAY_SECONDS)),
                        ),
                    ),
            );
        } else {
            for hint in &self.hints {
                view = view.child(div().px_4().pb_1().text_color(gold()).child(hint.clone()));
            }
        }
        if nodes.is_empty() {
            return view
                .child(div().p_4().child(if state.loaded {
                    "Session unavailable"
                } else {
                    "Loading swarm…"
                }))
                .into_any_element();
        }
        let ids: HashMap<_, _> = nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.session.session_id.as_str(), i))
            .collect();
        let mut edges = Vec::new();
        let mut inputs = vec![vec![]; nodes.len()];
        for (i, n) in nodes.iter().enumerate() {
            for (key, dependency) in n
                .dependencies
                .iter()
                .map(|id| (id, true))
                .chain(n.parent.iter().map(|id| (id, false)))
            {
                if let Some(&j) = ids.get(key.as_str())
                    && i != j
                    && !inputs[i].contains(&j)
                {
                    inputs[i].push(j);
                    edges.push((j, i, dependency));
                }
            }
        }
        let rows = jcode_desktop_model::swarm_layout::tiers(&inputs);
        let rings = nodes
            .iter()
            .map(|n| n.session.todos.len().div_ceil(18))
            .max()
            .unwrap_or(1)
            .max(1);
        let extra = (rings - 1) as f32 * 14.;
        let cell = 200. + 2. * extra;
        let pitch = 228. + 2. * extra;
        let width = rows.iter().map(Vec::len).max().unwrap_or(1) as f32 * cell;
        let height = (rows.len() - 1) as f32 * pitch + 178. + 2. * extra;
        let mut positions = vec![(0., 0.); nodes.len()];
        for (row, indices) in rows.iter().enumerate() {
            for (col, &i) in indices.iter().enumerate() {
                positions[i] = (
                    width / 2. + (col as f32 - (indices.len() - 1) as f32 / 2.) * cell,
                    row as f32 * pitch + 68. + extra,
                );
            }
        }
        let mut pulses = vec![];
        let active: Vec<_> = if let Some((elapsed, replay)) = playing {
            replay.pulses(elapsed).collect()
        } else {
            self.flights
                .iter()
                .filter_map(|(start, event)| {
                    let progress = if self.fixture {
                        0.47
                    } else {
                        start.elapsed().as_secs_f32() / FLIGHT
                    };
                    (progress < 1.).then_some((progress, event))
                })
                .collect()
        };
        for (progress, event) in active {
            let (Some(&a), Some(&b)) = (ids.get(event.from.as_str()), ids.get(event.to.as_str()))
            else {
                continue;
            };
            if playing.is_none() && !self.fixture && pulses.is_empty() {
                window.request_animation_frame();
            }
            let reverse = edges.iter().any(|&(x, y, _)| x == b && y == a);
            if !reverse && !edges.iter().any(|&(x, y, _)| x == a && y == b) {
                edges.push((a, b, false));
            }
            pulses.push(if reverse {
                (b, a, 1. - progress, (event.report, event.estimated_tokens))
            } else {
                (a, b, progress, (event.report, event.estimated_tokens))
            });
        }
        let now = Instant::now();
        let mut motion = self.motion.borrow_mut();
        if cx.reduce_motion() || crate::config::get().appearance.reduce_motion {
            *motion = Motion::default();
        }
        let initial = motion.plane.is_none();
        let mut moving = false;
        let size = [width, height, extra];
        let [width, height, label_extra] = motion
            .plane
            .get_or_insert_with(|| Track::new(size, GLIDE))
            .advance(size, now, &mut moving);
        let mut plane = div().relative().flex_none().w(px(width)).h(px(height));
        let mut centers = Vec::with_capacity(nodes.len());
        let mut workers = Vec::new();
        let mut visibility = Vec::new();
        for (i, n) in nodes.iter().enumerate() {
            let (x, y) = positions[i];
            let fill = n
                .context
                .filter(|v| v.is_finite())
                .unwrap_or(0.)
                .clamp(0., 100.);
            let origin = n
                .parent
                .as_ref()
                .and_then(|id| motion.workers.get(id))
                .map(|w| w.center)
                .unwrap_or((x, y));
            let worker_motion = motion
                .workers
                .entry(n.session.session_id.clone())
                .or_insert_with(|| WorkerMotion {
                    node: n.clone(),
                    pose: Track::new(
                        if initial {
                            [x, y, fill, 1.]
                        } else {
                            [origin.0, origin.1, 0., 0.]
                        },
                        GLIDE,
                    ),
                    orbits: Vec::new(),
                    center: (origin.0, origin.1),
                });
            if worker_motion.node != *n {
                worker_motion.node = n.clone();
            }
            let pose = worker_motion
                .pose
                .advance([x, y, fill, 1.], now, &mut moving);
            worker_motion.center = (pose[0], pose[1]);
            centers.push(worker_motion.center);
            visibility.push(pose[3]);
            workers.push(worker(
                i,
                worker_motion,
                pose,
                label_extra,
                initial,
                now,
                &mut moving,
            ));
        }
        // Fade retired workers out on rewind and when returning to live data.
        let mut retired = Vec::new();
        motion.workers.retain(|id, w| {
            if ids.contains_key(id.as_str()) {
                return true;
            }
            let (x, y) = w.center;
            let pose = w.pose.advance([x, y, 0., 0.], now, &mut moving);
            if pose[3] <= 0. {
                return false;
            }
            retired.push(worker(
                nodes.len() + retired.len(),
                w,
                pose,
                label_extra,
                false,
                now,
                &mut moving,
            ));
            true
        });
        let mut previous = std::mem::take(&mut motion.bends);
        let edges: Vec<_> = edges
            .into_iter()
            .map(|(i, j, dependency)| {
                let (x, y) = positions[i];
                let (u, v) = positions[j];
                // Bend long links around intervening tiers, not through their centers.
                let obstructed = positions.iter().any(|&(cx, cy)| {
                    let p = (cy - y) / (v - y);
                    p > 0. && p < 1. && (cx - x - (u - x) * p).abs() < 60. + extra
                });
                let bend = if obstructed {
                    if x <= u { -cell * 0.42 } else { cell * 0.42 }
                } else if v != y && (u - x).abs() > 1. {
                    // Dependency links must converge without crossing before the target.
                    let offset = if dependency {
                        (u - x).abs() * 0.15
                    } else {
                        44.
                    };
                    (u - x).signum() * offset.min(44.)
                } else {
                    0.
                };
                let key = (
                    nodes[i].session.session_id.clone(),
                    nodes[j].session.session_id.clone(),
                );
                let mut track = previous
                    .remove(&key)
                    .unwrap_or_else(|| Track::new([bend], GLIDE));
                let [bend] = track.advance([bend], now, &mut moving);
                motion.bends.insert(key, track);
                (i, j, dependency, bend)
            })
            .collect();
        if moving {
            window.request_animation_frame();
        }
        plane = plane.child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    for (i, j, dependency, bend) in edges {
                        let (x, y) = centers[i];
                        let (u, v) = centers[j];
                        let alpha = visibility[i].min(visibility[j]);
                        let at = |p: f32| {
                            bounds.origin
                                + point(
                                    px(x + (u - x) * p + bend * 4. * p * (1. - p)),
                                    px(y + (v - y) * p),
                                )
                        };
                        let mut line = PathBuilder::stroke(px(if dependency { 1.7 } else { 1.2 }));
                        for k in 0..=48 {
                            let p = at(k as f32 / 48.);
                            if k == 0 || (!dependency && k % 3 == 0) {
                                line.move_to(p)
                            } else {
                                line.line_to(p)
                            }
                        }
                        if dependency {
                            let angle = (v - y).atan2(u - x - 0.8 * bend);
                            for side in [-0.52, 0.52] {
                                line.move_to(at(0.6));
                                line.line_to(
                                    at(0.6)
                                        - point(
                                            px((angle + side).cos() * 9.),
                                            px((angle + side).sin() * 9.),
                                        ),
                                );
                            }
                        }
                        if let Ok(path) = line.build() {
                            window.paint_path(
                                path,
                                if dependency {
                                    t.ACCENT.opacity(0.85 * alpha)
                                } else {
                                    t.TEXT_DIM.opacity(0.55 * alpha)
                                },
                            );
                        }
                        for &(_, _, p, (report, tokens)) in
                            pulses.iter().filter(|&&(a, b, _, _)| a == i && b == j)
                        {
                            let color = if report { gold() } else { cyan() };
                            let r = pulse_radius(tokens);
                            for (radius, alpha) in [(r + 8., 0.12), (r + 3., 0.32), (r, 1.)] {
                                let d = point(px(radius), px(radius));
                                window.paint_quad(
                                    gpui::fill(
                                        gpui::Bounds::from_corners(at(p) - d, at(p) + d),
                                        color.opacity(alpha),
                                    )
                                    .corner_radii(px(radius)),
                                );
                            }
                        }
                    }
                },
            )
            .absolute()
            .size_full(),
        );
        plane = plane.children(retired).children(workers);
        view = view.child(
            div()
                .id("swarm-graph")
                .debug_selector(|| "swarm-graph".into())
                .flex_1()
                .min_h_0()
                .overflow_scroll()
                .track_scroll(&state.scroll)
                .child(
                    div()
                        .min_w_full()
                        .w(px(width))
                        .min_h_full()
                        .h(px(height))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(plane),
                ),
        );
        view.child(
            div()
                .flex()
                .flex_wrap()
                .px_4()
                .py_3()
                .gap_3()
                .child("Arrow: dependency · Dashed: reports to")
                .child(div().text_color(cyan()).child("Message"))
                .child(div().text_color(gold()).child("Report"))
                .child("Larger dots carry more tokens · Hover for details"),
        )
        .into_any_element()
    }
}
fn cyan() -> Rgba {
    gpui::rgb(0x36c7e6)
}
fn gold() -> Rgba {
    gpui::rgb(0xe9a846)
}
fn worker(
    i: usize,
    motion: &mut WorkerMotion,
    [x, y, fill, opacity]: [f32; 4],
    extra: f32,
    initial: bool,
    now: Instant,
    moving: &mut bool,
) -> gpui::Div {
    let n = &motion.node;
    motion.orbits.truncate(n.session.todos.len());
    let t = Theme::global();
    let accent = if n.parent.is_none() {
        gpui::rgb(0x9983f5)
    } else if n.session.running {
        cyan()
    } else {
        t.TEXT_DIM
    };
    let context = n.context.filter(|v| v.is_finite()).map(|_| fill);
    let label = context
        .map(|v| format!("{v:.0}%"))
        .unwrap_or_else(|| "?".into());
    let hint = format!(
        "{} · {}",
        n.session.title,
        context
            .map(|_| format!("{label} context used"))
            .unwrap_or_else(|| "Context unavailable".into())
    );
    let mut node = div()
        .opacity(opacity)
        .absolute()
        .left(px(x))
        .top(px(y))
        .size(px(0.));
    node = node.child(
        div()
            .id(("worker", i))
            .absolute()
            .left(px(-37.))
            .top(px(-37.))
            .size(px(74.))
            .rounded_full()
            .border_2()
            .border_color(accent)
            .bg(t.PANEL_BG)
            .flex()
            .items_center()
            .justify_center()
            .hover(|el| el.border_color(t.TEXT))
            .tooltip(move |_, cx| cx.new(|_| MeterTooltip(hint.clone())).into())
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        if let Some(percent) = context
                            && percent > 0.
                        {
                            let half = (1. - percent / 50.).acos();
                            let mut fill = PathBuilder::fill();
                            for k in 0..=72 {
                                let angle = PI / 2. - half + 2. * half * k as f32 / 72.;
                                let p = bounds.center()
                                    + point(px(34. * angle.cos()), px(34. * angle.sin()));
                                if k == 0 {
                                    fill.move_to(p)
                                } else {
                                    fill.line_to(p)
                                }
                            }
                            fill.close();
                            if let Ok(path) = fill.build() {
                                window.paint_path(path, accent.opacity(0.46));
                            }
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.TEXT)
                    .child(label),
            ),
    );
    for (k, todo) in n.session.todos.iter().enumerate() {
        let ring = k / 18;
        let count = (n.session.todos.len() - 18 * ring).min(18);
        let angle = -PI / 2. + TAU * (k % 18) as f32 / count as f32;
        let radius = 49. + ring as f32 * 14.;
        let target = [angle, radius, 1.];
        if k == motion.orbits.len() {
            motion.orbits.push(Track::new(
                if initial { target } else { [angle, 34., 0.] },
                GLIDE,
            ));
        }
        let [angle, radius, alpha] = motion.orbits[k].advance(target, now, moving);
        let color = match todo.status.as_str() {
            "completed" => gpui::rgb(0x40c899),
            "in_progress" => gold(),
            _ => t.TEXT_FAINT,
        };
        let hint = format!("{} · {}", todo.status.replace('_', " "), todo.content);
        node = node.child(
            div()
                .id(gpui::SharedString::from(format!("todo-{i}-{k}")))
                .absolute()
                .opacity(alpha)
                .left(px(radius * angle.cos() - 6.))
                .top(px(radius * angle.sin() - 6.))
                .size(px(12.))
                .rounded_full()
                .border_1()
                .border_color(t.PANEL_BG)
                .bg(color)
                .hover(|el| el.border_color(t.TEXT))
                .tooltip(move |_, cx| cx.new(|_| MeterTooltip(hint.clone())).into()),
        );
    }
    let status = if n.session.running { "Running" } else { "Idle" };
    node.child(
        div()
            .absolute()
            .left(px(-82.))
            .top(px(58. + extra))
            .w(px(164.))
            .flex()
            .flex_col()
            .items_center()
            .child(
                div()
                    .max_w_full()
                    .truncate()
                    .bg(t.PANEL_BG)
                    .px_1()
                    .text_color(t.TEXT)
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(n.session.title.clone()),
            )
            .child(div().bg(t.PANEL_BG).px_1().child(format!(
                "{status} · {}/{} done",
                n.session.completed_todos(),
                n.session.todos.len()
            ))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replay_freezes_state_and_returns_to_live() {
        let mut graph = State::screenshot(true).graph.unwrap();
        graph.toggle_replay();
        graph.nodes.clear();
        assert_eq!(graph.playing().unwrap().1.nodes(0.).unwrap().len(), 1);
        assert_eq!(graph.playing().unwrap().1.nodes(4.9).unwrap().len(), 4);
        graph.playback.as_mut().unwrap().0 -= Duration::from_secs(5);
        assert!(graph.playing().is_none());
        graph.toggle_replay();
        graph.toggle_replay();
        assert!(graph.playing().is_none());
    }
    #[test]
    fn message_size_scales_and_stays_readable() {
        assert_eq!(pulse_radius(None), 4.);
        let radii = [1, 16, 128, 512, 2048].map(|n| pulse_radius(Some(n)));
        assert!(radii.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(pulse_radius(Some(usize::MAX)), 13.);
    }

    #[test]
    fn only_new_local_deliveries_animate_once() {
        let nodes = State::screenshot(true).graph.unwrap().nodes;
        let mut graph = Graph::default();
        let event = |id: &str, to: &str| {
            (
                SystemTime::now(),
                Flight {
                    id: id.into(),
                    from: "1".into(),
                    to: to.into(),
                    report: to == "0",
                    estimated_tokens: Some(32),
                },
            )
        };
        graph.refresh(nodes.clone(), vec![event("old", "0")]);
        assert!(graph.flights.is_empty());
        let events = vec![
            event("old", "0"),
            event("report", "0"),
            event("message", "2"),
            event("other", "7"),
        ];
        graph.refresh(nodes.clone(), events.clone());
        graph.refresh(nodes.clone(), vec![]);
        graph.refresh(nodes, events);
        assert_eq!(graph.flights.len(), 2);
        assert!(graph.flights[0].1.report);
        assert!(!graph.flights[1].1.report);
    }
}
