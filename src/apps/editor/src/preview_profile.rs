//! What the preview's ops cost, measured every frame: the `runtime.module`
//! window lists them, the graph's performance badges sum them per node, and
//! `profiler.read_op_profile` answers with both. Always on, for the views to
//! open with history: the cost was measured within noise
//! (`233-Op Profiler.md`, `237-Node Costs.md`).

use runtime::operations::AuthoredId;
use runtime::operations::prelude::Module;
use runtime::{OpProfiler, PullKind, PullProfile, Runtime};
use std::collections::{HashMap, VecDeque};
use std::time::Duration;
use utils::Result;

/// The frames a node's typical time is taken over: two seconds at 60 fps.
const KEPT_FRAMES: usize = 120;

#[derive(Default)]
pub struct PreviewProfile {
    profiler: OpProfiler,
    /// Each node's time per frame, the latest last.
    node_frames: HashMap<AuthoredId, VecDeque<Duration>>,
    /// The last render pull whose costs went into `node_frames`.
    last_counted: Option<u64>,
}

/// A node's recent frames, in plain numbers.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct NodeTiming {
    /// The typical frame: the median.
    pub typical_in_milliseconds: f64,
    /// A slow frame: the 95th percentile.
    pub slow_in_milliseconds: f64,
}

impl PreviewProfile {
    pub fn profiler(&mut self) -> &mut OpProfiler {
        &mut self.profiler
    }

    pub fn ops(&self) -> &OpProfiler {
        &self.profiler
    }

    /// After the preview's frame: takes in the GPU times that came back, and
    /// the cost of each node of every frame they reached since the last
    /// call. A node's time is its GPU time where the device has timestamps,
    /// else its CPU time.
    pub fn after_frame(&mut self, runtime: &Runtime, module: &Module) -> Result<()> {
        runtime.poll_profiles(&mut self.profiler)?;
        // On a device without timestamps, GPU times never come: every frame
        // counts at once.
        let is_timed = |profile: &PullProfile| {
            !runtime.has_gpu_timestamps() || profile.total_gpu_time.is_some()
        };
        let mut frames: Vec<HashMap<AuthoredId, Duration>> = Vec::new();
        let counted_before = self.last_counted;
        for render in self
            .profiler
            .recent(PullKind::Render)
            .filter(|render| counted_before.is_none_or(|counted| render.index > counted))
            .take_while(|render| is_timed(render))
        {
            self.last_counted = Some(render.index);
            // The step of the same frame, profiled just before its render.
            let step = self
                .profiler
                .recent(PullKind::Step)
                .find(|step| step.index + 1 == render.index);
            let mut frame = HashMap::new();
            for profile in std::iter::once(render).chain(step) {
                add_costs(&mut frame, profile, module);
            }
            frames.push(frame);
        }
        for (node, time) in frames.into_iter().flatten() {
            let kept = self.node_frames.entry(node).or_default();
            if kept.len() == KEPT_FRAMES {
                kept.pop_front();
            }
            kept.push_back(time);
        }
        Ok(())
    }

    pub fn node_timing(&self, node: AuthoredId) -> Option<NodeTiming> {
        let frames = self.node_frames.get(&node)?;
        let milliseconds: Vec<f64> = frames
            .iter()
            .map(|time| time.as_secs_f64() * 1000.0)
            .collect();
        Some(NodeTiming {
            typical_in_milliseconds: quantile(&milliseconds, 0.5)?,
            slow_in_milliseconds: quantile(&milliseconds, 0.95)?,
        })
    }
}

fn add_costs(frame: &mut HashMap<AuthoredId, Duration>, profile: &PullProfile, module: &Module) {
    for (node, cost) in profile.cost_by_node(module) {
        *frame.entry(node).or_default() += cost.gpu_time.unwrap_or(cost.cpu_time);
    }
}

/// The `fraction`-quantile, by `utils::quantile_rank`'s rule.
fn quantile(values: &[f64], fraction: f64) -> Option<f64> {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let rank = usize::try_from(utils::quantile_rank(fraction, sorted.len() as u64)).ok()?;
    sorted.get(rank.checked_sub(1)?).copied()
}
