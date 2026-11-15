//! What the preview's ops cost, measured every frame, so the views open with
//! history: always on, its cost being within noise (`233-Op Profiler.md`,
//! `237-Node Costs.md`).

use crate::document::{Document, NodeId};
use runtime::operations::AuthoredId;
use runtime::{
    OpOutcome, OpProfiler, OpSample, OpStatistics, PullGpuTime, PullKind, PullProfile, Runtime,
};
use std::collections::{HashMap, VecDeque};
use std::time::Duration;
use utils::{DurationSummary, Result};
use web_time::Instant;

/// The frames a node's timing is taken over.
const KEPT_FRAMES: usize = 120;

#[derive(Default)]
pub struct PreviewProfile {
    profiler: OpProfiler,
    /// Each node's time in each of the last frames counted, the latest last:
    /// zero in a frame it did not run in.
    recent_node_times: HashMap<AuthoredId, VecDeque<Duration>>,
    /// The latest step and render pulls seen, by their index: what tells a
    /// frame's pulls from the earlier ones.
    last_seen: (Option<u64>, Option<u64>),
    /// Each frame not counted yet, oldest first: its render pull's index,
    /// and its step's when it stepped.
    uncounted_frames: VecDeque<(u64, Option<u64>)>,
    last_counted: Option<CountedFrame>,
}

/// The last frame counted.
#[derive(Debug, Clone, Copy)]
struct CountedFrame {
    /// When it was counted: a frame or two after it ran, once its GPU times
    /// came back.
    at: Instant,
    /// Every node's time in it, the plumbing between them left out.
    nodes_time: Duration,
    /// Whether it ran any op, rather than serving everything from the cache.
    executed_any: bool,
}

/// One op of the preview's last frame, with its recent times.
pub struct OpRow<'a> {
    pub pull: PullKind,
    pub sample: &'a OpSample,
    /// The node it serves, and that node's name.
    pub node: Option<(NodeId, String)>,
    pub cpu: Option<OpStatistics>,
    pub gpu: Option<OpStatistics>,
}

impl PreviewProfile {
    pub fn profiler_mut(&mut self) -> &mut OpProfiler {
        &mut self.profiler
    }

    /// After the preview's frame: notes the pulls it ran, takes in the GPU
    /// times that came back, and counts each frame now known, in order. A
    /// node's time is its GPU time on a device with timestamps - a frame
    /// whose times never come is skipped - and its CPU time on one without.
    pub fn after_frame(&mut self, runtime: &Runtime) -> Result<()> {
        self.note_frame();
        runtime.poll_profiles(&mut self.profiler)?;
        let timed = runtime.has_gpu_timestamps();
        while let Some(&(render_index, step_index)) = self.uncounted_frames.front() {
            let find = |kind, index| {
                self.profiler
                    .recent(kind)
                    .find(|pull: &&PullProfile| pull.index == index)
            };
            // Gone from the profiler's history: never counted.
            let Some(render) = find(PullKind::Render, render_index) else {
                self.uncounted_frames.pop_front();
                continue;
            };
            match render.gpu_time {
                // In order: a frame still awaiting its times holds the later ones.
                PullGpuTime::Awaiting => break,
                PullGpuTime::Untimed if timed => {
                    self.uncounted_frames.pop_front();
                    continue;
                }
                PullGpuTime::Timed(_) | PullGpuTime::Untimed => {}
            }
            let step = step_index.and_then(|index| find(PullKind::Step, index));
            let pulls = || std::iter::once(render).chain(step);
            let frame = node_times(pulls(), timed);
            let executed_any = pulls()
                .flat_map(|pull| &pull.samples)
                .any(|sample| sample.outcome == OpOutcome::Executed);
            self.last_counted = Some(CountedFrame {
                at: Instant::now(),
                nodes_time: frame.values().sum(),
                executed_any,
            });
            self.uncounted_frames.pop_front();
            self.count_frame(frame);
        }
        self.profiler.take_gpu_failure().map_or(Ok(()), Err)
    }

    /// Whether the preview changes from frame to frame: its frames keep being
    /// counted, and they run ops rather than serving everything from the
    /// cache.
    pub fn is_animating(&self, now: Instant) -> bool {
        // A frame is counted a frame or two late: a count older than this
        // means the preview stopped.
        const STOPPED_AFTER: Duration = Duration::from_millis(200);
        self.last_counted.is_some_and(|counted| {
            counted.executed_any && now.saturating_duration_since(counted.at) < STOPPED_AFTER
        })
    }

    /// Every node's time in the last frame counted, the plumbing between them
    /// left out.
    pub fn last_frame_time(&self) -> Duration {
        self.last_counted
            .map_or(Duration::ZERO, |counted| counted.nodes_time)
    }

    /// The node of `document` whose typical time is the longest, its name
    /// and its times.
    pub fn costliest_node(&self, document: &Document) -> Option<(NodeId, String, DurationSummary)> {
        let (authored, timing) = self
            .recent_node_times
            .keys()
            .filter_map(|node| Some((*node, self.node_timing(*node)?)))
            .max_by(|(_, a), (_, b)| {
                a.median_in_milliseconds
                    .total_cmp(&b.median_in_milliseconds)
            })?;
        let (id, name) = nodes_by_authored_id(document).remove(&authored)?;
        Some((id, name, timing))
    }

    /// Over the last frames counted.
    pub fn node_timing(&self, node: AuthoredId) -> Option<DurationSummary> {
        DurationSummary::of(self.recent_node_times.get(&node)?.iter().copied().collect())
    }

    /// Each node's times over the last frames counted, and each op of the last
    /// frame with its recent times.
    pub fn costs_json(&self, document: &Document) -> serde_json::Value {
        let node_costs: Vec<serde_json::Value> = document
            .nodes()
            .filter_map(|(id, node)| {
                let timing = self.node_timing(id.authored_id())?;
                let name = node.payload.name(document.callable_scenes());
                Some(serde_json::json!({ "node": id, "name": name, "timing": timing }))
            })
            .collect();
        let ops: Vec<serde_json::Value> = self
            .last_frame_ops(document)
            .into_iter()
            .map(|row| {
                serde_json::json!({
                    "pull": <&str>::from(row.pull),
                    "kind": <&str>::from(row.sample.kind),
                    "outcome": <&str>::from(row.sample.outcome),
                    "node": row.node.as_ref().map(|(id, _)| id),
                    "name": row.node.as_ref().map(|(_, name)| name),
                    "cpu": row.cpu.map(|statistics| statistics.summary()),
                    "gpu": row.gpu.map(|statistics| statistics.summary()),
                })
            })
            .collect();
        serde_json::json!({ "nodes": node_costs, "ops": ops })
    }

    /// The ops of the last frame, its step's then its render's, each with
    /// the node it serves among `document`'s.
    pub fn last_frame_ops<'a>(&'a self, document: &Document) -> Vec<OpRow<'a>> {
        let nodes = nodes_by_authored_id(document);
        [PullKind::Step, PullKind::Render]
            .into_iter()
            .filter_map(|pull| Some((pull, self.profiler.latest(pull)?)))
            .flat_map(|(pull, frame)| frame.samples.iter().map(move |sample| (pull, sample)))
            .map(|(pull, sample)| OpRow {
                pull,
                sample,
                node: sample.placed_by.and_then(|node| nodes.get(&node).cloned()),
                cpu: self.profiler.cpu_statistics(&sample.id),
                gpu: self.profiler.gpu_statistics(&sample.id),
            })
            .collect()
    }

    /// Notes the step and render pulls the frame ran, as a frame to count.
    fn note_frame(&mut self) {
        let (last_step, last_render) = self.last_seen;
        let new_pull = |kind, last_seen: Option<u64>| {
            self.profiler
                .latest(kind)
                .map(|pull| pull.index)
                .filter(|index| last_seen.is_none_or(|seen| *index > seen))
        };
        let step = new_pull(PullKind::Step, last_step);
        let render = new_pull(PullKind::Render, last_render);
        self.last_seen = (step.or(last_step), render.or(last_render));
        if let Some(render) = render {
            self.uncounted_frames.push_back((render, step));
        }
    }

    /// One frame into every node's recent times, zero for a node not in it;
    /// a node whose kept frames are all zeros is forgotten.
    fn count_frame(&mut self, mut frame: HashMap<AuthoredId, Duration>) {
        for (node, times) in &mut self.recent_node_times {
            times.push_back(frame.remove(node).unwrap_or_default());
            if times.len() > KEPT_FRAMES {
                times.pop_front();
            }
        }
        self.recent_node_times
            .retain(|_, times| times.iter().any(|time| !time.is_zero()));
        for (node, time) in frame {
            self.recent_node_times.insert(node, VecDeque::from([time]));
        }
    }
}

/// Each node of `document`, and its name, by the id its ops carry.
fn nodes_by_authored_id(document: &Document) -> HashMap<AuthoredId, (NodeId, String)> {
    document
        .nodes()
        .map(|(id, node)| {
            (
                id.authored_id(),
                (id, node.payload.name(document.callable_scenes())),
            )
        })
        .collect()
}

/// Each node's time in the pulls of one frame: GPU or CPU, as `timed` says.
fn node_times<'a>(
    pulls: impl Iterator<Item = &'a PullProfile>,
    timed: bool,
) -> HashMap<AuthoredId, Duration> {
    let mut times: HashMap<AuthoredId, Duration> = HashMap::new();
    for pull in pulls {
        for (node, cost) in pull.cost_by_node() {
            let time = if timed {
                cost.gpu_time.unwrap_or_default()
            } else {
                cost.cpu_time
            };
            *times.entry(node).or_default() += time;
        }
    }
    times
}
