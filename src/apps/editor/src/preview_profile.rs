//! What the preview's ops cost, measured every frame, so the views open with
//! history: always on, its cost being within noise (`233-Op Profiler.md`,
//! `237-Node Costs.md`).

use runtime::operations::AuthoredId;
use runtime::{OpProfiler, PullGpuTime, PullKind, PullProfile, Runtime};
use std::collections::HashMap;
use std::time::Duration;
use utils::{Result, quantile_of_sorted};

/// The frames a node's timing is taken over.
const KEPT_FRAMES: usize = 120;

#[derive(Default)]
pub struct PreviewProfile {
    profiler: OpProfiler,
    /// Each node's time in each of the last frames counted, the latest last:
    /// zero in a frame it did not run in.
    recent_node_times: HashMap<AuthoredId, Vec<Duration>>,
    /// Each node's timing, worked out once per counted frame.
    node_timings: HashMap<AuthoredId, NodeTiming>,
    last_counted_render_index: Option<u64>,
}

/// Over the last frames counted.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct NodeTiming {
    /// The median frame.
    pub typical_in_milliseconds: f64,
    /// The 95th percentile.
    pub slow_in_milliseconds: f64,
}

impl PreviewProfile {
    pub fn profiler_mut(&mut self) -> &mut OpProfiler {
        &mut self.profiler
    }

    pub fn profiler(&self) -> &OpProfiler {
        &self.profiler
    }

    /// After the preview's frame: takes in the GPU times that came back, and
    /// counts each frame now known, in order. A node's time is its GPU time
    /// on a device with timestamps - a frame whose times never come is
    /// skipped - and its CPU time on one without.
    pub fn after_frame(&mut self, runtime: &Runtime) -> Result<()> {
        runtime.poll_profiles(&mut self.profiler)?;
        let timed = runtime.has_gpu_timestamps();
        let counted_before = self.last_counted_render_index;
        let mut frames: Vec<HashMap<AuthoredId, Duration>> = Vec::new();
        for render in self
            .profiler
            .recent(PullKind::Render)
            .filter(|render| counted_before.is_none_or(|counted| render.index > counted))
        {
            // In order: a frame still awaiting its times holds the later ones.
            if timed && render.gpu_time == PullGpuTime::Awaiting {
                break;
            }
            self.last_counted_render_index = Some(render.index);
            if timed && render.gpu_time == PullGpuTime::Untimed {
                continue;
            }
            // The step of the same frame: the preview profiles nothing between
            // a frame's step and its render.
            let step = self
                .profiler
                .recent(PullKind::Step)
                .find(|step| step.index + 1 == render.index);
            frames.push(node_times(std::iter::once(render).chain(step), timed));
        }
        if !frames.is_empty() {
            for frame in frames {
                self.count_frame(frame);
            }
            self.node_timings = self
                .recent_node_times
                .iter()
                .filter_map(|(node, times)| Some((*node, timing_of(times)?)))
                .collect();
        }
        self.profiler.take_gpu_failure().map_or(Ok(()), Err)
    }

    pub fn node_timing(&self, node: AuthoredId) -> Option<NodeTiming> {
        self.node_timings.get(&node).copied()
    }

    /// One frame into every node's recent times, zero for a node not in it;
    /// a node whose kept frames are all zeros is forgotten.
    fn count_frame(&mut self, mut frame: HashMap<AuthoredId, Duration>) {
        for (node, times) in &mut self.recent_node_times {
            times.push(frame.remove(node).unwrap_or_default());
            if times.len() > KEPT_FRAMES {
                times.remove(0);
            }
        }
        self.recent_node_times
            .retain(|_, times| times.iter().any(|time| !time.is_zero()));
        for (node, time) in frame {
            self.recent_node_times.insert(node, vec![time]);
        }
    }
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

fn timing_of(times: &[Duration]) -> Option<NodeTiming> {
    let mut milliseconds: Vec<f64> = times
        .iter()
        .map(|time| time.as_secs_f64() * 1000.0)
        .collect();
    milliseconds.sort_by(f64::total_cmp);
    Some(NodeTiming {
        typical_in_milliseconds: quantile_of_sorted(&milliseconds, 0.5)?,
        slow_in_milliseconds: quantile_of_sorted(&milliseconds, 0.95)?,
    })
}
