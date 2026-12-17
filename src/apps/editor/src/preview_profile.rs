//! What the preview's ops cost, measured every frame, so the views open with
//! history: always on, its cost being within noise (`233-Op Profiler.md`,
//! `237-Node Costs.md`).

use crate::document::{Document, NodeId};
use runtime::{
    FramesInFlight, OpProfiler, OpSample, OpStatistics, PullGpuTime, PullKind, PullOutcome,
    PullProfile, Runtime,
};
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::time::Duration;
use utils::{DurationSummary, Result};
use web_time::Instant;

/// The frames a UiNode's timing is taken over.
const KEPT_FRAMES: usize = 120;
/// How long a counted frame is kept: past a freeze's frame and the `PREVIEW_TIMES_WAITED_FOR` its
/// judgment may wait, as `frame_times`' own `KEPT_FOR` is.
const COUNTED_FRAMES_KEPT_FOR: Duration = Duration::from_secs(30);

/// What the preview's counted frames say of the slowest that ran over a span of time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlowestPreviewFrame {
    /// Its slowest frame's UiNodes' time, zero when none ran.
    Known(Duration),
    /// A frame that ran over it is not counted yet: its GPU times are still on their way.
    NotYet,
}

#[derive(Default)]
pub struct PreviewProfile {
    profiler: OpProfiler,
    /// Each UiNode's time in each of the last frames counted, the latest last:
    /// `None` in a frame it did not run in. A UiNode can run in no time at all
    /// - its code composed into another's pass - and still runs.
    recent_node_times: HashMap<NodeId, VecDeque<Option<Duration>>>,
    /// The latest step and render pulls seen, by their index: what tells a
    /// frame's pulls from the earlier ones.
    last_seen: (Option<u64>, Option<u64>),
    /// Each frame not counted yet, oldest first.
    uncounted_frames: VecDeque<UncountedFrame>,
    last_counted: Option<CountedFrame>,
    /// The frames counted over the last [`COUNTED_FRAMES_KEPT_FOR`], oldest first: when each ran,
    /// and its UiNodes' time - what a freeze is weighed against.
    counted_frames: VecDeque<(Instant, Duration)>,
    /// The step and render pulls of the latest frame that ran any, by their
    /// index: a frame that failed its step renders nothing.
    latest_frame_pulls: (Option<u64>, Option<u64>),
}

/// A frame whose pulls are not counted yet.
#[derive(Debug, Clone, Copy)]
struct UncountedFrame {
    ran_at: Instant,
    render_index: u64,
    /// `None` when it did not step.
    step_index: Option<u64>,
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
        while let Some(&UncountedFrame {
            ran_at,
            render_index,
            step_index,
        }) = self.uncounted_frames.front()
        {
            // Gone from the profiler's history: never counted.
            let Some(render) = self.profiler.pull(PullKind::Render, render_index) else {
                self.uncounted_frames.pop_front();
                continue;
            };
            let step = step_index.and_then(|index| self.profiler.pull(PullKind::Step, index));
            let pulls = || std::iter::once(render).chain(step);
            // Its step's times too: a render with no pass is timed at once,
            // while the step's work is still on its way back.
            let gpu_times = || pulls().map(|pull| pull.gpu_time);
            // In order: a frame still awaiting its times holds the later ones.
            if gpu_times().any(|time| time == PullGpuTime::Awaiting) {
                break;
            }
            if timed && gpu_times().any(|time| time == PullGpuTime::Untimed) {
                self.uncounted_frames.pop_front();
                continue;
            }
            let frame = node_times(pulls(), timed);
            let executed_any = pulls().any(PullProfile::has_executed_any);
            let nodes_time = frame.values().sum();
            let now = Instant::now();
            self.last_counted = Some(CountedFrame {
                at: now,
                nodes_time,
                executed_any,
            });
            self.counted_frames.push_back((ran_at, nodes_time));
            while (self.counted_frames.front()).is_some_and(|(ran, _)| {
                now.saturating_duration_since(*ran) > COUNTED_FRAMES_KEPT_FOR
            }) {
                self.counted_frames.pop_front();
            }
            self.uncounted_frames.pop_front();
            self.count_frame(frame);
        }
        self.profiler.take_gpu_failure().map_or(Ok(()), Err)
    }

    /// Whether the preview changes from frame to frame: its frames keep being
    /// counted, and they run ops rather than serving everything from the
    /// cache.
    pub fn is_animating(&self, now: Instant) -> bool {
        // A frame is counted a frame or two late: a count older than this,
        // past the time the frames the GPU may have queued take - estimated
        // from the last counted frame's UiNodes -, means the preview stopped.
        // A preview slower than the UI is counted as seldom as it renders,
        // and a UI frame waiting behind it begins long after the last count.
        const STOPPED_AFTER: Duration = Duration::from_millis(200);
        self.last_counted.is_some_and(|counted| {
            counted.executed_any
                && now.saturating_duration_since(counted.at)
                    < queued_gpu_time(counted.nodes_time).saturating_add(STOPPED_AFTER)
        })
    }

    /// The slowest of the frames whose GPU work may have run from `started` to `ended`: those
    /// that ran by `ended`, and not so long before `started` that the frames the GPU may have
    /// queued with them were done by then. Measured once their times come back, so it also sees
    /// the first frames of a simulation that just landed, which [`Self::is_animating`] cannot.
    pub fn slowest_frame_over(&self, started: Instant, ended: Instant) -> SlowestPreviewFrame {
        if (self.uncounted_frames.front()).is_some_and(|frame| frame.ran_at <= ended) {
            return SlowestPreviewFrame::NotYet;
        }
        let slowest = (self.counted_frames.iter())
            .filter(|(ran_at, nodes_time)| {
                *ran_at <= ended
                    && started.saturating_duration_since(*ran_at) <= queued_gpu_time(*nodes_time)
            })
            .map(|(_, nodes_time)| *nodes_time)
            .max();
        SlowestPreviewFrame::Known(slowest.unwrap_or(Duration::ZERO))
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
        let timings: Vec<(NodeId, DurationSummary)> = self
            .recent_node_times
            .keys()
            .filter_map(|node| Some((*node, self.node_timing(*node)?)))
            .collect();
        let mut names = node_names(document);
        costliest(&timings)
            .into_iter()
            .filter_map(|(node, timing)| Some((node, names.remove(&node)?, timing)))
            .collect()
    }

    /// Over the last frames counted, zero in those it did not run in.
    pub fn node_timing(&self, node: NodeId) -> Option<DurationSummary> {
        DurationSummary::of(
            self.recent_node_times
                .get(&node)?
                .iter()
                .map(|time| time.unwrap_or_default())
                .collect(),
        )
    }

    /// Each UiNode's times over the last frames counted, and each op of the
    /// latest frame with its recent times - or, in `last_frame`, why it lists
    /// none.
    pub fn costs_json(&self, document: &Document) -> serde_json::Value {
        let node_costs: Vec<serde_json::Value> = document
            .nodes()
            .filter_map(|(id, node)| {
                let timing = self.node_timing(id)?;
                let name = node.payload.name(document.entries());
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
        let mut names = node_names(document);
        let rows = pulls
            .iter()
            .flat_map(|pull_profile| {
                pull_profile.samples.iter().map(|sample| OpRow {
                    pull: pull_profile.kind,
                    sample,
                    node: sample
                        .call_site
                        .map(NodeId::from_authored)
                        .and_then(|node| Some((node, names.get(&node)?.clone()))),
                    cpu: self.profiler.cpu_statistics(&sample.id),
                    gpu: self.profiler.gpu_statistics(&sample.id),
                })
            })
            .collect();
        let reused: BTreeSet<NodeId> = pulls
            .iter()
            .flat_map(|pull_profile| pull_profile.reused_calls.iter().flatten().copied())
            .map(NodeId::from_authored)
            .collect();
        let reused_nodes = reused
            .into_iter()
            .filter_map(|node| Some((node, names.remove(&node)?)))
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
        if let Some(render_index) = render {
            self.uncounted_frames.push_back(UncountedFrame {
                ran_at: Instant::now(),
                render_index,
                step_index: step,
            });
        }
    }

    /// One frame into every UiNode's recent times; a UiNode that ran in none
    /// of the kept frames is forgotten. Never on its times being zero: a
    /// UiNode composed into another's pass takes none of its own, and would
    /// be forgotten and found again every frame, its badge flashing.
    fn count_frame(&mut self, mut frame: HashMap<NodeId, Duration>) {
        for (node, times) in &mut self.recent_node_times {
            times.push_back(frame.remove(node));
            if times.len() > KEPT_FRAMES {
                times.pop_front();
            }
        }
        self.recent_node_times
            .retain(|_, times| times.iter().any(Option::is_some));
        for (node, time) in frame {
            self.recent_node_times
                .insert(node, VecDeque::from([Some(time)]));
        }
    }
}

/// What the frames the GPU may have queued with one whose UiNodes take `nodes_time` take, up to
/// [`FramesInFlight::MAX`] of them.
fn queued_gpu_time(nodes_time: Duration) -> Duration {
    nodes_time.saturating_mul(FramesInFlight::MAX as u32)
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

/// The name of each UiNode of `document`.
fn node_names(document: &Document) -> HashMap<NodeId, String> {
    document
        .nodes()
        .map(|(id, node)| (id, node.payload.name(document.entries())))
        .collect()
}

/// Each UiNode's time in the pulls of one frame: GPU or CPU, as `timed` says.
fn node_times<'a>(
    pulls: impl Iterator<Item = &'a PullProfile>,
    timed: bool,
) -> HashMap<NodeId, Duration> {
    let mut times: HashMap<NodeId, Duration> = HashMap::new();
    for pull in pulls {
        for (node, cost) in pull.cost_by_node() {
            let time = if timed {
                cost.gpu_time.unwrap_or_default()
            } else {
                cost.cpu_time
            };
            *times.entry(NodeId::from_authored(node)).or_default() += time;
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

    /// The preview's last frame took 1.5 s and was counted 1 s ago: it still
    /// animates, up to two such frames may still be queued (reports
    /// 2026-12-14-009b12a9 and others, wrongly blamed on the UI).
    #[test]
    fn a_slow_preview_animates_until_its_next_frames_are_overdue() {
        let (profile, now) =
            profile_counted_ago(Duration::from_secs(1), Duration::from_millis(1500));
        assert!(profile.is_animating(now));
        let (profile, now) =
            profile_counted_ago(Duration::from_secs(4), Duration::from_millis(1500));
        assert!(!profile.is_animating(now));
    }

    #[test]
    fn a_fast_preview_not_counted_for_a_while_has_stopped() {
        let (profile, now) = profile_counted_ago(Duration::from_secs(1), Duration::from_millis(5));
        assert!(!profile.is_animating(now));
    }

    /// A profile whose last frame, of UiNodes taking `nodes_time`, was counted `ago`.
    fn profile_counted_ago(ago: Duration, nodes_time: Duration) -> (PreviewProfile, Instant) {
        let now = Instant::now();
        let profile = PreviewProfile {
            last_counted: Some(CountedFrame {
                at: now - ago,
                nodes_time,
                executed_any: true,
            }),
            ..PreviewProfile::default()
        };
        (profile, now)
    }

    /// A freeze is weighed against the frames whose GPU work may have run while it did: those
    /// that ran during it, and an earlier one slow enough to still be on the GPU - not one done
    /// long before, nor one that ran after.
    #[test]
    fn the_slowest_frame_over_a_freeze_counts_the_frames_still_on_the_gpu() {
        let start = Instant::now();
        let at = |milliseconds: u64| start + Duration::from_millis(milliseconds);
        let took = Duration::from_millis;
        let profile = PreviewProfile {
            counted_frames: VecDeque::from([
                (at(0), took(900)),
                (at(1_500), took(400)),
                (at(1_900), took(5)),
                (at(3_000), took(800)),
            ]),
            ..PreviewProfile::default()
        };
        // From 2000 to 2500: the 400 ms frame of 1500 may still run, the 900 ms one of 0 cannot.
        assert_eq!(
            profile.slowest_frame_over(at(2_000), at(2_500)),
            SlowestPreviewFrame::Known(took(400))
        );
        assert_eq!(
            profile.slowest_frame_over(at(10_000), at(10_500)),
            SlowestPreviewFrame::Known(Duration::ZERO)
        );
        let awaiting = PreviewProfile {
            uncounted_frames: VecDeque::from([UncountedFrame {
                ran_at: at(2_200),
                render_index: 1,
                step_index: None,
            }]),
            ..profile
        };
        assert_eq!(
            awaiting.slowest_frame_over(at(2_000), at(2_500)),
            SlowestPreviewFrame::NotYet
        );
        // One that ran after the freeze does not hold its verdict.
        assert_eq!(
            awaiting.slowest_frame_over(at(1_000), at(1_500)),
            SlowestPreviewFrame::Known(took(900))
        );
    }

    #[test]
    fn a_node_running_in_no_time_keeps_its_timing_every_frame() {
        let node = NodeId::new(1, 0);
        let mut profile = PreviewProfile::default();
        for _ in 0..3 {
            profile.count_frame(HashMap::from([(node, Duration::ZERO)]));
            assert!(profile.node_timing(node).is_some());
        }
    }

    #[test]
    fn a_node_is_forgotten_once_it_ran_in_none_of_the_kept_frames() {
        let node = NodeId::new(1, 0);
        let mut profile = PreviewProfile::default();
        profile.count_frame(HashMap::from([(node, Duration::from_millis(1))]));
        for _ in 0..KEPT_FRAMES - 1 {
            profile.count_frame(HashMap::new());
        }
        assert!(profile.node_timing(node).is_some());
        profile.count_frame(HashMap::new());
        assert!(profile.node_timing(node).is_none());
    }
}
