//! What the preview's ops cost, measured every frame, so the views open with
//! history: always on, its cost being within noise (`233-Op Profiler.md`,
//! `237-Node Costs.md`).

use crate::document::{Document, NodeId};
use runtime::operations::AuthoredId;
use runtime::{
    OpProfiler, OpSample, OpStatistics, PullGpuTime, PullKind, PullOutcome, PullProfile, Runtime,
};
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::time::Duration;
use utils::{DurationSummary, Result};
use web_time::Instant;

/// The frames a UiNode's timing is taken over.
const KEPT_FRAMES: usize = 120;

#[derive(Default)]
pub struct PreviewProfile {
    profiler: OpProfiler,
    /// Each UiNode's time in each of the last frames counted, the latest last:
    /// zero in a frame it did not run in.
    recent_node_times: HashMap<AuthoredId, VecDeque<Duration>>,
    /// The latest step and render pulls seen, by their index: what tells a
    /// frame's pulls from the earlier ones.
    last_seen: (Option<u64>, Option<u64>),
    /// Each frame not counted yet, oldest first: its render pull's index,
    /// and its step's when it stepped.
    uncounted_frames: VecDeque<(u64, Option<u64>)>,
    last_counted: Option<CountedFrame>,
    /// The step and render pulls of the latest frame that ran any, by their
    /// index: a frame that failed its step renders nothing.
    latest_frame_pulls: (Option<u64>, Option<u64>),
}

/// The last frame counted.
#[derive(Debug, Clone, Copy)]
struct CountedFrame {
    /// When it was counted: a frame or two after it ran, once its GPU times
    /// came back.
    at: Instant,
    /// Every UiNode's time in it, the plumbing between them left out.
    nodes_time: Duration,
    /// Whether it ran any op, rather than serving everything from the cache.
    executed_any: bool,
}

/// The preview's latest frame, as profiled.
pub struct LastFrame<'a> {
    /// `Reused` when each of its pulls reused its entry call, nothing
    /// decided (`244-Keys Kept Across Pulls.md`); `Failed` when one of them
    /// failed, its error saying why.
    pub outcome: PullOutcome,
    /// Its step's ops, then its render's.
    pub rows: Vec<OpRow<'a>>,
    /// The UiNodes whose calls it reused, which decided nothing: their ops
    /// have no row.
    pub reused_nodes: Vec<(NodeId, String)>,
}

/// One op of the preview's last frame, with its recent times.
pub struct OpRow<'a> {
    pub pull: PullKind,
    pub sample: &'a OpSample,
    /// The UiNode it serves, and that UiNode's name.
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
    /// UiNode's time is its GPU time on a device with timestamps - a frame
    /// whose times never come is skipped - and its CPU time on one without.
    pub fn after_frame(&mut self, runtime: &Runtime) -> Result<()> {
        self.note_frame();
        runtime.poll_profiles(&mut self.profiler)?;
        let timed = runtime.has_gpu_timestamps();
        while let Some(&(render_index, step_index)) = self.uncounted_frames.front() {
            // Gone from the profiler's history: never counted.
            let Some(render) = self.profiler.pull(PullKind::Render, render_index) else {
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
            let step = step_index.and_then(|index| self.profiler.pull(PullKind::Step, index));
            let pulls = || std::iter::once(render).chain(step);
            let frame = node_times(pulls(), timed);
            let executed_any = pulls().any(PullProfile::has_executed_any);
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

    /// Every UiNode's time in the last frame counted, the plumbing between them
    /// left out.
    pub fn last_counted_frame_time(&self) -> Duration {
        self.last_counted
            .map_or(Duration::ZERO, |counted| counted.nodes_time)
    }

    /// The few UiNodes of `document` that cost the preview the most
    /// (`costliest`), the costliest first, with their names and times.
    pub fn costliest_nodes(&self, document: &Document) -> Vec<(NodeId, String, DurationSummary)> {
        let timings: Vec<(AuthoredId, DurationSummary)> = self
            .recent_node_times
            .keys()
            .filter_map(|node| Some((*node, self.node_timing(*node)?)))
            .collect();
        let mut nodes = nodes_by_authored_id(document);
        costliest(&timings)
            .into_iter()
            .filter_map(|(authored, timing)| {
                let (id, name) = nodes.remove(&authored)?;
                Some((id, name, timing))
            })
            .collect()
    }

    /// Over the last frames counted.
    pub fn node_timing(&self, node: AuthoredId) -> Option<DurationSummary> {
        DurationSummary::of(self.recent_node_times.get(&node)?.iter().copied().collect())
    }

    /// Each UiNode's times over the last frames counted, and each op of the
    /// latest frame with its recent times - or, in `last_frame`, why it lists
    /// none.
    pub fn costs_json(&self, document: &Document) -> serde_json::Value {
        let node_costs: Vec<serde_json::Value> = document
            .nodes()
            .filter_map(|(id, node)| {
                let timing = self.node_timing(id.authored_id())?;
                let name = node.payload.name(document.callable_scenes());
                Some(serde_json::json!({ "node": id, "name": name, "timing": timing }))
            })
            .collect();
        let last_frame = self.last_frame(document);
        let status = last_frame
            .as_ref()
            .map_or("not_profiled", |frame| frame.outcome.into());
        let (rows, reused_nodes) = last_frame
            .map(|frame| (frame.rows, frame.reused_nodes))
            .unwrap_or_default();
        let reused_nodes: Vec<serde_json::Value> = reused_nodes
            .into_iter()
            .map(|(node, name)| serde_json::json!({ "node": node, "name": name }))
            .collect();
        let ops: Vec<serde_json::Value> = rows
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
        serde_json::json!({
            "nodes": node_costs,
            "last_frame": status,
            "ops": ops,
            "reused_nodes": reused_nodes,
        })
    }

    /// The latest frame, each op with the UiNode it serves among `document`'s.
    pub fn last_frame<'a>(&'a self, document: &Document) -> Option<LastFrame<'a>> {
        let pulls = self.latest_frame_pulls();
        if pulls.is_empty() {
            return None;
        }
        let outcome = if pulls
            .iter()
            .any(|pull_profile| pull_profile.outcome == PullOutcome::Failed)
        {
            PullOutcome::Failed
        } else if pulls
            .iter()
            .all(|pull_profile| pull_profile.outcome == PullOutcome::Reused)
        {
            PullOutcome::Reused
        } else {
            PullOutcome::Ran
        };
        let mut nodes = nodes_by_authored_id(document);
        let rows = pulls
            .iter()
            .flat_map(|pull_profile| {
                pull_profile.samples.iter().map(|sample| OpRow {
                    pull: pull_profile.kind,
                    sample,
                    node: sample.placed_by.and_then(|node| nodes.get(&node).cloned()),
                    cpu: self.profiler.cpu_statistics(&sample.id),
                    gpu: self.profiler.gpu_statistics(&sample.id),
                })
            })
            .collect();
        let reused: BTreeSet<AuthoredId> = pulls
            .iter()
            .flat_map(|pull_profile| pull_profile.reused_calls.iter().flatten().copied())
            .collect();
        let reused_nodes = reused
            .into_iter()
            .filter_map(|node| nodes.remove(&node))
            .collect();
        Some(LastFrame {
            outcome,
            rows,
            reused_nodes,
        })
    }

    /// The step and render pulls of the latest frame that ran any, while the
    /// profiler keeps them.
    pub fn latest_frame_pulls(&self) -> Vec<&PullProfile> {
        let (step, render) = self.latest_frame_pulls;
        [(PullKind::Step, step), (PullKind::Render, render)]
            .into_iter()
            .filter_map(|(kind, index)| self.profiler.pull(kind, index?))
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
        if step.is_some() || render.is_some() {
            self.latest_frame_pulls = (step, render);
        }
        if let Some(render) = render {
            self.uncounted_frames.push_back((render, step));
        }
    }

    /// One frame into every UiNode's recent times, zero for a UiNode not in it;
    /// a UiNode whose kept frames are all zeros is forgotten.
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

/// The UiNodes that make up most of the preview's time, the costliest first:
/// each takes a tenth of it at least, they stop once they make up four
/// fifths of it, and there are three at most - the few worth looking at.
fn costliest<T: Copy>(timings: &[(T, DurationSummary)]) -> Vec<(T, DurationSummary)> {
    const LEAST_SHARE: f64 = 0.1;
    const ENOUGH_SHARE: f64 = 0.8;
    const MOST: usize = 3;
    let total: f64 = timings
        .iter()
        .map(|(_, timing)| timing.median_in_milliseconds)
        .sum();
    let mut sorted = timings.to_vec();
    sorted.sort_by(|(_, a), (_, b)| {
        b.median_in_milliseconds
            .total_cmp(&a.median_in_milliseconds)
    });
    let mut kept = Vec::new();
    let mut share = 0.0;
    for (node, timing) in sorted {
        let own = timing.median_in_milliseconds / total.max(f64::EPSILON);
        if kept.len() == MOST || share >= ENOUGH_SHARE || own < LEAST_SHARE {
            break;
        }
        share += own;
        kept.push((node, timing));
    }
    kept
}

/// Each UiNode of `document`, and its name, by the id its ops carry.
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

/// Each UiNode's time in the pulls of one frame: GPU or CPU, as `timed` says.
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

#[cfg(test)]
mod tests {
    use super::*;

    fn timing(median_in_milliseconds: f64) -> DurationSummary {
        DurationSummary {
            median_in_milliseconds,
            p95_in_milliseconds: median_in_milliseconds,
            max_in_milliseconds: median_in_milliseconds,
        }
    }

    fn costliest_of(medians: &[f64]) -> Vec<usize> {
        let timings: Vec<(usize, DurationSummary)> = medians
            .iter()
            .enumerate()
            .map(|(index, median)| (index, timing(*median)))
            .collect();
        costliest(&timings)
            .into_iter()
            .map(|(index, _)| index)
            .collect()
    }

    #[test]
    fn one_node_that_takes_it_all_is_the_only_one() {
        assert_eq!(costliest_of(&[1.0, 40.0, 1.0, 0.5]), [1]);
    }

    #[test]
    fn a_few_nodes_that_share_it_are_all_named() {
        assert_eq!(costliest_of(&[20.0, 1.0, 18.0, 15.0]), [0, 2, 3]);
    }

    #[test]
    fn small_nodes_are_left_out_however_many_there_are() {
        assert_eq!(costliest_of(&[30.0, 5.0, 5.0, 5.0, 5.0, 5.0]), [0]);
    }

    #[test]
    fn no_time_names_no_node() {
        assert!(costliest_of(&[]).is_empty());
    }
}
