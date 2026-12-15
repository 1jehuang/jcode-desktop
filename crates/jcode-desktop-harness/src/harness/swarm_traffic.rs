//! Session-filtered graph history. Store only changed frames and bounded delivery metadata.
use super::swarm_graph::Node;
#[path = "swarm_replay.rs"]
mod reconstruction;
pub use jcode_base::swarm_traffic::{Flight, deliveries, recent};
use std::{
    collections::VecDeque,
    sync::Arc,
    time::{Duration, SystemTime},
};

pub const REPLAY_SECONDS: f32 = 5.;
const TRAVEL: f32 = 0.75;
const WINDOW: Duration = Duration::from_secs(60);

#[derive(Clone, Default)]
pub struct Timeline {
    frames: VecDeque<(SystemTime, Arc<[Node]>)>,
    events: VecDeque<(SystemTime, Flight)>,
    completed: VecDeque<(SystemTime, usize)>,
}

impl Timeline {
    pub fn observe(&mut self, at: SystemTime, nodes: &[Node]) {
        if let Some((_, previous)) = self.frames.back() {
            if previous.as_ref() == nodes {
                return;
            }
            // The coordinator mirrors worker lanes. Counting both doubles progress.
            let completions: usize = nodes
                .iter()
                .filter(|n| n.parent.is_some())
                .filter_map(|node| {
                    let prior = previous
                        .iter()
                        .find(|n| n.session.session_id == node.session.session_id)?;
                    Some(
                        node.session
                            .completed_todos()
                            .saturating_sub(prior.session.completed_todos()),
                    )
                })
                .sum();
            if completions > 0 {
                self.completed.push_back((at, completions));
            }
        }
        self.frames.push_back((at, Arc::from(nodes)));
        if self.frames.len() > 256 {
            self.frames.pop_front();
        }
        self.completed
            .retain(|(time, _)| at.duration_since(*time).unwrap_or_default() <= WINDOW);
    }
    pub fn record(&mut self, at: SystemTime, event: Flight) {
        self.events.push_back((at, event));
        if self.events.len() > 4096 {
            self.events.pop_front();
        }
    }
    pub fn available(&self) -> bool {
        self.frames.len() > 1 || !self.events.is_empty()
    }
    pub fn metrics(&self, now: SystemTime) -> (usize, usize, usize, u64) {
        let Some((start, _)) = self.frames.front() else {
            return (0, 0, 0, 0);
        };
        let in_window =
            |t: SystemTime| t >= *start && now.duration_since(t).is_ok_and(|age| age <= WINDOW);
        let mut messages = 0;
        let mut tokens = 0;
        for (at, event) in &self.events {
            if in_window(*at) && !event.report {
                messages += 1;
                tokens += event.estimated_tokens.unwrap_or_default();
            }
        }
        let done = self
            .completed
            .iter()
            .filter(|(t, _)| in_window(*t))
            .map(|(_, n)| n)
            .sum();
        (
            messages,
            tokens,
            done,
            now.duration_since(*start)
                .unwrap_or_default()
                .min(WINDOW)
                .as_secs(),
        )
    }
    /// Freeze the timeline at click time. Leave room for the final pulse to land.
    pub fn replay(&self) -> Replay {
        let times = self.events.iter().map(|(t, _)| *t).chain(
            self.frames
                .iter()
                .filter(|_| self.frames.len() > 1)
                .map(|(t, _)| *t),
        );
        let first = times.clone().min().unwrap_or(SystemTime::UNIX_EPOCH);
        let last = times.max().unwrap_or(first);
        let span = last.duration_since(first).unwrap_or_default().as_secs_f32();
        let travel = if span == 0. { REPLAY_SECONDS } else { TRAVEL };
        let scale = |time: SystemTime| {
            if span == 0. {
                0.
            } else {
                time.duration_since(first).unwrap_or_default().as_secs_f32() / span
                    * (REPLAY_SECONDS - travel)
            }
        };
        Replay {
            captions: Vec::new(),
            travel,
            frames: self
                .frames
                .iter()
                .map(|(t, n)| (scale(*t), n.clone()))
                .collect(),
            events: self
                .events
                .iter()
                .map(|(t, e)| (scale(*t), e.clone()))
                .collect(),
        }
    }
}

pub struct Replay {
    captions: Vec<(f32, String)>,
    travel: f32,
    frames: Vec<(f32, Arc<[Node]>)>,
    events: Vec<(f32, Flight)>,
}
impl Replay {
    pub fn caption(&self, elapsed: f32) -> Option<&str> {
        self.captions
            .iter()
            .rev()
            .find(|(at, _)| *at <= elapsed)
            .map(|(_, s)| s.as_str())
    }
    pub fn nodes(&self, elapsed: f32) -> Option<&[Node]> {
        self.frames
            .iter()
            .rev()
            .find(|(at, _)| *at <= elapsed)
            .or_else(|| self.frames.first())
            .map(|(_, nodes)| nodes.as_ref())
    }
    pub fn pulses(&self, elapsed: f32) -> impl Iterator<Item = (f32, &Flight)> {
        self.events.iter().filter_map(move |(at, event)| {
            let p = (elapsed - at) / self.travel;
            (0.0..1.).contains(&p).then_some((p, event))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replay_preserves_timing_and_finishes_in_five_seconds() {
        let mut history = Timeline::default();
        let first = SystemTime::now();
        let event = |id: &str| Flight {
            id: id.into(),
            from: "a".into(),
            to: "b".into(),
            report: false,
            estimated_tokens: Some(20),
        };
        history.observe(first, &[]);
        history.record(first, event("first"));
        let single = history.replay();
        assert_eq!(single.pulses(2.5).next().unwrap().0, 0.5);
        assert_eq!(single.pulses(5.).count(), 0);
        history.record(first + Duration::from_secs(30), event("middle"));
        history.record(first + Duration::from_secs(120), event("last"));
        let replay = history.replay();
        assert_eq!(replay.pulses(1.1).next().unwrap().1.id, "middle");
        assert_eq!(replay.pulses(4.99).next().unwrap().1.id, "last");
        assert_eq!(replay.pulses(5.).count(), 0);
        assert_eq!(
            history.metrics(first + Duration::from_secs(121)),
            (1, 20, 0, 60)
        );
    }
}
