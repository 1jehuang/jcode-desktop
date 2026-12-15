//! Reconstruct the swarm on demand, including workers absent after a restart.
//! Never scan unrelated sessions. The only retained state is graph metadata.
use super::*;
use crate::harness::{
    LiveSession, session_recency_ms,
    swarm_history::{self, Change, History},
};
use std::collections::{HashMap, HashSet};

struct Event {
    at: SystemTime,
    actor: String,
    change: Change,
}

impl Timeline {
    pub fn full_replay(&self, live: &[Node]) -> Replay {
        self.reconstruct(live, swarm_history::load)
    }

    fn reconstruct(&self, live: &[Node], mut load: impl FnMut(&str) -> Option<History>) -> Replay {
        let Some(root) = live.iter().find(|n| n.parent.is_none()) else {
            return self.replay();
        };
        let lead = &root.session.session_id;
        let mut templates = HashMap::new();
        for node in self
            .frames
            .iter()
            .flat_map(|(_, nodes)| nodes.iter())
            .chain(live)
        {
            templates.insert(node.session.session_id.clone(), node.clone());
        }
        let mut queue = VecDeque::from([lead.clone()]);
        queue.extend(templates.keys().filter(|id| *id != lead).cloned());
        let mut processed = HashSet::new();
        let mut births = HashMap::new();
        let mut events = vec![];
        while let Some(id) = queue.pop_front() {
            if !processed.insert(id.clone()) {
                continue;
            }
            let Some(history) = load(&id) else { continue };
            births.insert(id.clone(), history.created);
            for (at, change) in history.changes {
                if at < history.created {
                    continue;
                }
                if let Change::Spawn { id: child, label } = change {
                    if child == *lead || child == id {
                        continue;
                    }
                    births.entry(child.clone()).or_insert(at);
                    templates.entry(child.clone()).or_insert_with(|| Node {
                        session: LiveSession {
                            session_id: child.clone(),
                            title: if label.is_empty() {
                                short(&child).into()
                            } else {
                                label
                            },
                            working_dir: None,
                            running: false,
                            todos: vec![],
                        },
                        parent: Some(id.clone()),
                        dependencies: vec![],
                        context: None,
                    });
                    queue.push_back(child);
                } else {
                    events.push(Event {
                        at,
                        actor: id.clone(),
                        change,
                    });
                }
            }
        }
        let mut starts = vec![];
        for (id, n) in &templates {
            if n.parent.is_none() {
                continue;
            }
            let at = births
                .get(id)
                .copied()
                .or_else(|| {
                    session_recency_ms(id)
                        .map(|ms| SystemTime::UNIX_EPOCH + Duration::from_millis(ms as u64))
                })
                .or_else(|| {
                    self.frames
                        .iter()
                        .find(|(_, nodes)| nodes.iter().any(|n| n.session.session_id == *id))
                        .map(|(at, _)| *at)
                });
            if let Some(at) = at {
                starts.push(Event {
                    at,
                    actor: n.parent.clone().unwrap(),
                    change: Change::Spawn {
                        id: id.clone(),
                        label: n.session.title.clone(),
                    },
                });
            }
        }
        // The panel can have observed todo or context changes that have not
        // reached a persisted tool result yet. Do not backdate its first poll.
        for ((_, prior), (at, frame)) in self.frames.iter().zip(self.frames.iter().skip(1)) {
            for node in frame.iter() {
                let actor = &node.session.session_id;
                let old = prior.iter().find(|n| n.session.session_id == *actor);
                if old.is_none_or(|n| n.session.todos != node.session.todos) {
                    events.push(Event {
                        at: *at,
                        actor: actor.clone(),
                        change: Change::Todos(node.session.todos.clone()),
                    });
                }
                if old.is_none_or(|n| n.context != node.context)
                    && let Some(value) = node.context
                {
                    events.push(Event {
                        at: *at,
                        actor: actor.clone(),
                        change: Change::Context(value),
                    });
                }
            }
        }
        let Some(first) = starts.iter().chain(&events).map(|e| e.at).min() else {
            return self.replay();
        };
        let initial = empty_node(root);
        starts.extend(events);
        let mut events = starts;
        events.sort_by_key(|e| e.at);
        let mut flights: Vec<_> = self
            .events
            .iter()
            .filter(|(t, _)| *t >= first)
            .cloned()
            .collect();
        // Existing server metadata takes precedence over matching saved receipts.
        let recorded = flights.len();
        let mut matched = HashSet::new();
        for e in &events {
            let (from, to, tokens, report) = match &e.change {
                Change::Message { to, tokens } => (&e.actor, to, *tokens, false),
                Change::Report { from, tokens } => (from, &e.actor, *tokens, true),
                _ => continue,
            };
            let (Some(from), Some(to)) = (resolve(from, &templates), resolve(to, &templates))
            else {
                continue;
            };
            if let Some(index) = flights[..recorded]
                .iter()
                .enumerate()
                .find_map(|(i, (at, f))| {
                    (!matched.contains(&i)
                        && f.from == from
                        && f.to == to
                        && f.report == report
                        && distance(e.at, *at) < 5.)
                        .then_some(i)
                })
            {
                matched.insert(index);
                continue;
            }
            flights.push((
                e.at,
                Flight {
                    id: format!("history-{}", flights.len()),
                    from: from.into(),
                    to: to.into(),
                    report,
                    estimated_tokens: Some(tokens),
                },
            ));
        }
        // Compress idle gaps, not event ordering. Reserve screen time for births
        // and reports, even when sessions run for hours between short bursts.
        let mut clock = vec![(first, 0.)];
        let mut times: Vec<_> = events
            .iter()
            .map(|e| {
                (
                    e.at,
                    match e.change {
                        Change::Spawn { .. } => 12.,
                        Change::Report { .. } => 6.,
                        Change::Todos(_) => 2.,
                        _ => 0.,
                    },
                )
            })
            .collect();
        times.extend(flights.iter().map(|(at, _)| (*at, 2.)));
        times.sort_by_key(|(t, _)| *t);
        let mut weight = 0.0_f32;
        for (at, bonus) in times {
            let gap = distance(at, clock.last().unwrap().0);
            if at > first {
                weight += gap.min(12.).ln_1p() + bonus;
            }
            clock.push((at, weight));
        }
        let scale = |at: SystemTime| {
            let i = clock.partition_point(|(t, _)| *t <= at).saturating_sub(1);
            0.3 + clock[i].1 / weight.max(1.) * (REPLAY_SECONDS - TRAVEL - 0.3)
        };
        let mut nodes = vec![initial];
        let mut replay = Replay {
            travel: TRAVEL,
            frames: vec![(0., Arc::from(nodes.clone()))],
            events: vec![],
            captions: vec![(0., "Coordinator started".into())],
        };
        let mut last_frame = 0.;
        for event in events {
            let t = scale(event.at);
            let mut milestone = false;
            match event.change {
                Change::Spawn { id, label } => {
                    let mut node = empty_node(&templates[&id]);
                    if let Some(parent) = &node.parent {
                        replay.events.push((
                            t,
                            Flight {
                                id: format!("spawn-{id}"),
                                from: parent.clone(),
                                to: id.clone(),
                                report: false,
                                estimated_tokens: None,
                            },
                        ));
                    }
                    node.session.running = true;
                    nodes.push(node);
                    replay.captions.push((t, format!("Spawned {label}")));
                    milestone = true;
                }
                Change::Report { from, .. } => {
                    if let Some(id) = resolve(&from, &templates)
                        && let Some(n) = nodes.iter_mut().find(|n| n.session.session_id == id)
                    {
                        n.session.running = false;
                        replay
                            .captions
                            .push((t, format!("{} reported back", n.session.title)));
                        milestone = true;
                    }
                }
                change => {
                    if let Some(node) = nodes
                        .iter_mut()
                        .find(|n| n.session.session_id == event.actor)
                    {
                        apply(node, &change);
                    }
                }
            }
            // Sample intermediate state once per display frame, never lose a spawn.
            if milestone || t - last_frame >= 1. / 60. {
                replay.frames.push((t, Arc::from(nodes.clone())));
                last_frame = t;
            }
        }
        for (at, flight) in flights {
            replay.events.push((scale(at), flight));
        }
        for node in &mut nodes {
            if let Some(latest) = live
                .iter()
                .find(|n| n.session.session_id == node.session.session_id)
            {
                *node = latest.clone();
            }
        }
        replay
            .frames
            .push((REPLAY_SECONDS - TRAVEL, Arc::from(nodes)));
        replay
    }
}
fn distance(a: SystemTime, b: SystemTime) -> f32 {
    a.duration_since(b)
        .or_else(|_| b.duration_since(a))
        .unwrap_or_default()
        .as_secs_f32()
}
fn short(id: &str) -> &str {
    id.strip_prefix("session_")
        .and_then(|s| s.split('_').next())
        .unwrap_or(id)
}
fn resolve<'a>(name: &str, nodes: &'a HashMap<String, Node>) -> Option<&'a str> {
    if let Some((key, _)) = nodes.get_key_value(name) {
        return Some(key);
    }
    let mut ids = nodes
        .iter()
        .filter(|(id, n)| short(id) == name || n.session.title == name);
    let (id, _) = ids.next()?;
    ids.next().is_none().then_some(id)
}
fn empty_node(n: &Node) -> Node {
    let mut node = n.clone();
    node.session.todos.clear();
    node.context = None;
    node.session.running = true;
    node
}
fn apply(node: &mut Node, change: &Change) {
    match change {
        Change::Todos(todos) => node.session.todos.clone_from(todos),
        Change::Context(value) => node.context = Some(*value),
        Change::Activity => node.session.running = true,
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cold_open_recovers_workers_missing_from_live_swarm_and_pre_open_reports() {
        let lead = Node {
            session: LiveSession {
                session_id: "root".into(),
                title: "Lead".into(),
                working_dir: None,
                running: true,
                todos: vec![],
            },
            parent: None,
            dependencies: vec![],
            context: Some(77.),
        };
        let start = SystemTime::UNIX_EPOCH;
        let at = |secs| start + Duration::from_secs(secs);
        let mut timeline = Timeline::default();
        timeline.observe(at(90000), std::slice::from_ref(&lead));
        let replay = timeline.reconstruct(&[lead], |id| {
            Some(match id {
                "root" => History {
                    created: start,
                    changes: vec![
                        (
                            at(1),
                            Change::Spawn {
                                id: "session_fox_1".into(),
                                label: "Parser".into(),
                            },
                        ),
                        (
                            at(2),
                            Change::Message {
                                to: "session_fox_1".into(),
                                tokens: 20,
                            },
                        ),
                        (
                            at(3100),
                            Change::Report {
                                from: "fox".into(),
                                tokens: 100,
                            },
                        ),
                    ],
                },
                "session_fox_1" => History {
                    created: at(1),
                    changes: vec![
                        (at(2), Change::Context(33.)),
                        (
                            at(3000),
                            Change::Spawn {
                                id: "session_owl_2".into(),
                                label: "Index".into(),
                            },
                        ),
                    ],
                },
                _ => return None,
            })
        });
        assert_eq!(replay.nodes(0.).unwrap().len(), 1);
        assert_eq!(replay.nodes(0.5).unwrap().len(), 2);
        let end = replay.nodes(4.95).unwrap();
        assert_eq!(end.len(), 3);
        assert_eq!(end[1].context, Some(33.));
        assert!(!end[1].session.running);
        assert_eq!(end[2].parent.as_deref(), Some("session_fox_1"));
        assert!(
            replay
                .events
                .iter()
                .any(|(_, e)| e.estimated_tokens == Some(20))
        );
        assert!(replay.pulses(4.8).any(|(_, e)| e.report));
        assert_eq!(replay.pulses(5.).count(), 0);
    }
}
