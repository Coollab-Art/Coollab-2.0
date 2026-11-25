//! What each op of a simulation cost, pull after pull: whether it ran or its
//! output was at hand, and how long it took on the CPU and on the GPU. The
//! caller passes an [`OpProfiler`] to `Runtime::step` or `render` to have
//! the pull measured; without one, a pull does no extra work. GPU times come
//! back a frame or two later, through `Runtime::poll_profiles` or the next
//! profiled pull
//! (`guidelines/profiling.md`, `233-Op Profiler.md`).

mod gpu_timing;

pub(crate) use gpu_timing::FrameTimer;
// A unit test timing a routine's passes outside any pull drives it by hand
// (`Benchmarking.md`).
#[cfg(test)]
pub(crate) use gpu_timing::GpuTiming;
pub use gpu_timing::PassTimestamps;

use crate::NodeId;
use crate::gpu::wgpu_context::DeviceGeneration;
use crate::graph::{CallPath, PullKind};
use crate::operations::FunctionId;
use crate::operations::prelude::OperationKind;
use crate::prelude::*;
use gpu_timing::GpuTimes;
#[cfg(not(test))]
use gpu_timing::GpuTiming;
use std::collections::{BTreeMap, VecDeque};
use std::time::Duration;
use utils::{DurationSummary, quantile_of_sorted};

/// How many of an op's latest runs its statistics are over: recent enough
/// to follow an edit, enough for a 95th percentile to mean something.
const RECENT_RUNS: usize = 128;

/// An op no profiled pull saw for this many pulls is forgotten: a recompile
/// leaves the old functions' ops behind.
const FORGOTTEN_AFTER_PULLS: u64 = 600;

/// The profiles kept per kind of pull: enough for the GPU times of one to
/// come back while the next ones run.
const KEPT_PROFILES: usize = 8;

/// One op of one call, the same pull after pull: the same op called from two
/// places is two.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct OpCallId {
    pub function: FunctionId,
    pub op: OpIndex,
    pub call_path: CallPath,
}

/// What became of an op in one pull.
#[derive(Debug, Clone, Copy, PartialEq, Eq, strum::IntoStaticStr)]
#[strum(serialize_all = "lowercase")]
pub enum OpOutcome {
    /// It ran, or took its job's result.
    Executed,
    /// Its output was needed and at hand, from the store or an earlier
    /// pull: it did not run.
    #[strum(serialize = "cache hit")]
    CacheHit,
    /// Its job, or one it depends on, is not done: what the user sees is
    /// still loading, not fast.
    #[strum(serialize = "loading")]
    Pending,
    /// It failed, or something it reads did.
    Failed,
    /// Nothing that ran this pull needed it.
    NotPulled,
}

/// One op in one pull. Its times are its own, without those of the functions
/// it calls, so that summing samples never counts anything twice.
#[derive(Debug, Clone)]
pub struct OpSample {
    pub id: OpCallId,
    pub kind: OperationKind,
    pub outcome: OpOutcome,
    /// The UiNode it serves: the UiNode that placed the outermost placed call
    /// on its path, or that placed it, for a call op no call holds. `None`
    /// for the plumbing between the UiNodes.
    pub call_site: Option<NodeId>,
    /// The time in its `execute`, the calls it makes left out; zero unless it
    /// ran.
    pub self_cpu_time: Duration,
    /// The time its own passes took, zero for an op that opened none: `None`
    /// until they come back, and in a pull that is not timed.
    pub gpu_time: Option<Duration>,
}

/// Every op of one pull.
#[derive(Debug, Clone)]
pub struct PullProfile {
    /// How many pulls this profiler measured before this one.
    pub index: u64,
    pub kind: PullKind,
    pub outcome: PullOutcome,
    pub samples: Vec<OpSample>,
    /// The UiNode each call below the entry it reused serves, as
    /// [`OpSample::call_site`]: a reused call's output came from its memory,
    /// nothing in it decided, so its ops have no sample
    /// (`244-Keys Kept Across Pulls.md`).
    pub reused_calls: Vec<Option<NodeId>>,
    /// The whole pull, what runs between the ops included.
    pub total_cpu_time: Duration,
    /// Every pass of the pull, an op's or not.
    pub gpu_time: PullGpuTime,
}

/// What became of a pull.
#[derive(Debug, Clone, Copy, PartialEq, Eq, strum::IntoStaticStr)]
#[strum(serialize_all = "snake_case")]
pub enum PullOutcome {
    Ran,
    /// Its entry call was reused: nothing decided, no sample.
    Reused,
    /// What ran before it failed is in its samples.
    Failed,
}

/// A pull's GPU time, which comes back a frame or two after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PullGpuTime {
    /// On its way back.
    Awaiting,
    Timed(Duration),
    /// It never comes: a device without timestamps, no free slot to time
    /// the pull with, a failed pull or a lost device.
    Untimed,
}

impl PullGpuTime {
    pub fn timed(self) -> Option<Duration> {
        match self {
            Self::Timed(time) => Some(time),
            Self::Awaiting | Self::Untimed => None,
        }
    }
}

/// What one UiNode cost in one pull: its call, and every op of the functions
/// it calls.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct NodeCost {
    pub cpu_time: Duration,
    /// `None` until the pull's GPU times come back, and in a pull not timed.
    pub gpu_time: Option<Duration>,
}

impl PullProfile {
    /// Whether any op ran, rather than every output being at hand.
    pub fn has_executed_any(&self) -> bool {
        self.samples
            .iter()
            .any(|sample| sample.outcome == OpOutcome::Executed)
    }

    /// What each UiNode cost this pull (`OpSample::call_site`); the plumbing
    /// between the UiNodes is left out.
    pub fn cost_by_node(&self) -> BTreeMap<NodeId, NodeCost> {
        let mut costs: BTreeMap<NodeId, NodeCost> = BTreeMap::new();
        for sample in &self.samples {
            let Some(node) = sample.call_site else {
                continue;
            };
            let cost = costs.entry(node).or_default();
            cost.cpu_time += sample.self_cpu_time;
            if let Some(gpu_time) = sample.gpu_time {
                *cost.gpu_time.get_or_insert(Duration::ZERO) += gpu_time;
            }
        }
        costs
    }
}

/// A profiled pull's samples, as its calls add theirs.
#[derive(Debug, Default)]
pub(crate) struct OpSamples {
    pub samples: Vec<OpSample>,
    pub reused_calls: Vec<Option<NodeId>>,
    /// The pull's outcome when it did not fail ([`PullOutcome::Reused`]).
    pub entry_reused: bool,
    /// The time the ops the running one called spent in their `execute`:
    /// what its own time leaves out.
    calls_cpu_time: Duration,
}

impl OpSamples {
    /// An op starts: returns what the op running before it had counted of
    /// its calls, for [`Self::finish_op`].
    pub(crate) fn start_op(&mut self) -> Duration {
        std::mem::take(&mut self.calls_cpu_time)
    }

    /// An op that started with `calls_before` ran for `elapsed`, its calls
    /// included: returns its own time, and counts all of it as a call of
    /// the op running before it.
    pub(crate) fn finish_op(&mut self, calls_before: Duration, elapsed: Duration) -> Duration {
        let in_calls = std::mem::replace(&mut self.calls_cpu_time, calls_before + elapsed);
        elapsed.saturating_sub(in_calls)
    }
}

/// An op's recent runs, in plain numbers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OpStatistics {
    /// How many runs these are over, at most [`RECENT_RUNS`].
    pub runs: usize,
    pub median: Duration,
    pub p95: Duration,
    pub max: Duration,
}

impl OpStatistics {
    pub fn summary(&self) -> DurationSummary {
        DurationSummary::new(self.median, self.p95, self.max)
    }
}

/// Collects what each pull it is passed to measured, and keeps each op's
/// recent runs.
#[derive(Debug, Default)]
pub struct OpProfiler {
    profiled_pulls: u64,
    /// The latest last, per kind of pull.
    step_profiles: VecDeque<PullProfile>,
    render_profiles: VecDeque<PullProfile>,
    history: HashMap<OpCallId, OpHistory>,
    gpu: GpuTimingState,
    /// Why GPU timing failed, since the caller last took it: a profiling
    /// failure is no failure of the pull it measured.
    gpu_failure: Option<Error>,
}

#[derive(Debug, Default)]
enum GpuTimingState {
    /// Made by the first profiled pull.
    #[default]
    NotStarted,
    /// That device has no timestamp queries.
    Unsupported(DeviceGeneration),
    Ready(GpuTiming),
}

#[derive(Debug, Default)]
struct OpHistory {
    recent_cpu_times: VecDeque<Duration>,
    recent_gpu_times: VecDeque<Duration>,
    /// The index of the last profiled pull that had a sample of it.
    last_seen: u64,
}

impl OpProfiler {
    pub fn new() -> Self {
        Self::default()
    }

    /// The last pull of `kind` it measured, whose GPU times may not be back
    /// yet: see [`Self::latest_timed`].
    pub fn latest(&self, kind: PullKind) -> Option<&PullProfile> {
        self.profiles(kind).back()
    }

    /// The kept profile of `kind` numbered `index`.
    pub fn pull(&self, kind: PullKind, index: u64) -> Option<&PullProfile> {
        self.recent(kind).find(|profile| profile.index == index)
    }

    /// The kept profiles of `kind`, the oldest first.
    pub fn recent(&self, kind: PullKind) -> impl Iterator<Item = &PullProfile> {
        self.profiles(kind).iter()
    }

    /// The last pull of `kind` whose GPU times came back.
    pub fn latest_timed(&self, kind: PullKind) -> Option<&PullProfile> {
        self.profiles(kind)
            .iter()
            .rev()
            .find(|profile| profile.gpu_time.timed().is_some())
    }

    /// Why GPU timing last failed, since this was last called: the pulls
    /// went on, untimed.
    pub fn take_gpu_failure(&mut self) -> Option<Error> {
        self.gpu_failure.take()
    }

    /// The CPU times of the op's recent runs; `None` for an op that did not
    /// run lately.
    pub fn cpu_statistics(&self, id: &OpCallId) -> Option<OpStatistics> {
        statistics_of(&self.history.get(id)?.recent_cpu_times)
    }

    /// The GPU times of the op's recent runs; `None` for an op that opened
    /// no pass lately, or before they came back.
    pub fn gpu_statistics(&self, id: &OpCallId) -> Option<OpStatistics> {
        statistics_of(&self.history.get(id)?.recent_gpu_times)
    }

    fn profiles(&self, kind: PullKind) -> &VecDeque<PullProfile> {
        match kind {
            PullKind::Step => &self.step_profiles,
            PullKind::Render => &self.render_profiles,
        }
    }

    fn profiles_mut(&mut self, kind: PullKind) -> &mut VecDeque<PullProfile> {
        match kind {
            PullKind::Step => &mut self.step_profiles,
            PullKind::Render => &mut self.render_profiles,
        }
    }

    /// What a pull's passes are timed with: `None` on a device without
    /// timestamps, while the timestamps of earlier pulls fill every slot, and
    /// when timing failed (`take_gpu_failure`). Takes in what came back
    /// first, so a caller that never polls keeps its timing.
    pub(crate) fn start_gpu_timing(
        &mut self,
        gpu: &GpuDevice,
        store: &CacheStore,
    ) -> Option<FrameTimer> {
        let is_stale = match &self.gpu {
            GpuTimingState::NotStarted => true,
            GpuTimingState::Unsupported(generation) => *generation != gpu.generation,
            GpuTimingState::Ready(timing) => !timing.is_for(gpu),
        };
        if is_stale {
            // What the replaced timing had on its way back never comes.
            for profile in self
                .step_profiles
                .iter_mut()
                .chain(&mut self.render_profiles)
            {
                if profile.gpu_time == PullGpuTime::Awaiting {
                    profile.gpu_time = PullGpuTime::Untimed;
                }
            }
            self.gpu = match GpuTiming::new(gpu, store) {
                Ok(Some(timing)) => GpuTimingState::Ready(timing),
                Ok(None) => GpuTimingState::Unsupported(gpu.generation),
                Err(error) => {
                    self.gpu_failure =
                        Some(error.context("starting the GPU timing of a profiled pull"));
                    return None;
                }
            };
        }
        if let Err(error) = self.collect_gpu_times() {
            self.gpu_failure = Some(error);
        }
        match &mut self.gpu {
            GpuTimingState::Ready(timing) => timing.start(),
            GpuTimingState::NotStarted | GpuTimingState::Unsupported(_) => None,
        }
    }

    /// Starts reading back the timestamps of the pull [`Self::record`]
    /// numbered `index`: call once its frame is submitted. A pull that could
    /// not time one of its passes is `Untimed`, never under-reported.
    pub(crate) fn read_back_timestamps(
        &mut self,
        mut timer: FrameTimer,
        index: u64,
        kind: PullKind,
    ) {
        if let Some(error) = timer.take_failure() {
            self.gpu_failure = Some(error);
            if let Some(profile) = self
                .profiles_mut(kind)
                .iter_mut()
                .find(|profile| profile.index == index)
            {
                profile.gpu_time = PullGpuTime::Untimed;
            }
            return;
        }
        if let GpuTimingState::Ready(timing) = &mut self.gpu {
            timing.read_back(timer, index, kind);
        }
    }

    /// Takes in the GPU times that came back. Never waits.
    pub(crate) fn collect_gpu_times(&mut self) -> Result<()> {
        let GpuTimingState::Ready(timing) = &mut self.gpu else {
            return Ok(());
        };
        let (finished, failure) = timing.take_finished();
        for times in finished {
            self.apply_gpu_times(times);
        }
        failure.map_or(Ok(()), Err)
    }

    fn apply_gpu_times(&mut self, times: GpuTimes) {
        for (id, took) in &times.by_op {
            if let Some(history) = self.history.get_mut(id) {
                push_recent(&mut history.recent_gpu_times, *took);
            }
        }
        if let Some(profile) = self
            .profiles_mut(times.kind)
            .iter_mut()
            .find(|profile| profile.index == times.pull_index)
        {
            profile.gpu_time = PullGpuTime::Timed(times.total);
            for sample in &mut profile.samples {
                sample.gpu_time = Some(times.by_op.get(&sample.id).copied().unwrap_or_default());
            }
        }
    }

    /// Keeps a pull's samples, and returns the index it numbered the pull.
    /// `gpu_time` is `Awaiting` when its timestamps will be read back.
    pub(crate) fn record(
        &mut self,
        kind: PullKind,
        failed: Option<&Error>,
        op_samples: OpSamples,
        total_cpu_time: Duration,
        gpu_time: PullGpuTime,
    ) -> u64 {
        let OpSamples {
            samples,
            reused_calls,
            entry_reused,
            ..
        } = op_samples;
        let outcome = match failed {
            Some(_) => PullOutcome::Failed,
            None if entry_reused => PullOutcome::Reused,
            None => PullOutcome::Ran,
        };
        let index = self.profiled_pulls;
        self.profiled_pulls += 1;
        for sample in &samples {
            let history = match self.history.get_mut(&sample.id) {
                Some(history) => history,
                None => self.history.entry(sample.id.clone()).or_default(),
            };
            history.last_seen = index;
            if sample.outcome == OpOutcome::Executed {
                push_recent(&mut history.recent_cpu_times, sample.self_cpu_time);
            }
        }
        // Swept now and then: a walk of every op ever seen is not worth
        // doing every pull.
        if index.is_multiple_of(64) {
            self.history
                .retain(|_, history| index - history.last_seen < FORGOTTEN_AFTER_PULLS);
        }
        let profiles = self.profiles_mut(kind);
        if profiles.len() == KEPT_PROFILES {
            profiles.pop_front();
        }
        profiles.push_back(PullProfile {
            index,
            kind,
            outcome,
            samples,
            reused_calls,
            total_cpu_time,
            gpu_time,
        });
        index
    }
}

fn push_recent(recent: &mut VecDeque<Duration>, took: Duration) {
    if recent.len() == RECENT_RUNS {
        recent.pop_front();
    }
    recent.push_back(took);
}

fn statistics_of(recent: &VecDeque<Duration>) -> Option<OpStatistics> {
    let mut sorted: Vec<Duration> = recent.iter().copied().collect();
    sorted.sort();
    Some(OpStatistics {
        runs: sorted.len(),
        median: quantile_of_sorted(&sorted, 0.5)?,
        p95: quantile_of_sorted(&sorted, 0.95)?,
        max: *sorted.last()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn milliseconds(values: impl IntoIterator<Item = u64>) -> VecDeque<Duration> {
        values.into_iter().map(Duration::from_millis).collect()
    }

    #[test]
    fn the_statistics_of_one_run_are_that_run() {
        let statistics = statistics_of(&milliseconds([7])).unwrap();
        let seven = Duration::from_millis(7);
        assert_eq!(
            (statistics.median, statistics.p95, statistics.max),
            (seven, seven, seven)
        );
    }

    #[test]
    fn a_p95_over_a_hundred_runs_leaves_out_the_five_slowest() {
        let statistics = statistics_of(&milliseconds(1..=100)).unwrap();
        assert_eq!(statistics.median, Duration::from_millis(50));
        assert_eq!(statistics.p95, Duration::from_millis(95));
        assert_eq!(statistics.max, Duration::from_millis(100));
    }

    #[test]
    fn no_run_has_no_statistics() {
        assert!(statistics_of(&VecDeque::new()).is_none());
    }
}
