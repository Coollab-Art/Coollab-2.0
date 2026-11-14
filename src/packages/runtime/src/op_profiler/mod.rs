//! What each op of a simulation cost, pull after pull: whether it ran or its
//! output was at hand, and how long it took on the CPU and on the GPU. The
//! caller passes an [`OpProfiler`] to `Runtime::step` and `Runtime::render`
//! to have them measured; without one, a pull does no extra work. GPU times
//! come back a few frames later, through `Runtime::poll_profiles`
//! (`guidelines/profiling.md`).

mod gpu_timing;

pub use gpu_timing::PassTimestamps;
pub(crate) use gpu_timing::FrameTimer;

use crate::graph::{CallPath, PullKind};
use crate::operations::FunctionId;
use crate::prelude::*;
use gpu_timing::{GpuTimes, GpuTiming};
use std::collections::VecDeque;
use std::time::Duration;

/// How many of an op's latest runs its statistics are over: recent enough
/// to follow an edit, enough for a 95th percentile to mean something.
const RECENT_RUNS: usize = 128;

/// An op whose function no pull ran for this many pulls is forgotten: a
/// recompile leaves the old functions' ops behind.
const FORGOTTEN_AFTER_PULLS: u64 = 600;

/// One op of one call: the same op called from two places is two.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SampleId {
    pub function: FunctionId,
    pub op: OpIndex,
    pub call_path: CallPath,
}

/// What became of an op in one pull.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpOutcome {
    /// It ran.
    Executed,
    /// Its output was needed and at hand, from the store or an earlier
    /// pull: it did not run.
    CacheHit,
    /// Its job, or one it depends on, is not done: what the user sees is
    /// still loading, not fast.
    Pending,
    /// It failed, or something it reads did.
    Failed,
    /// Nothing that ran this pull needed it.
    NotPulled,
}

/// One op in one pull.
#[derive(Debug, Clone)]
pub struct OpSample {
    pub id: SampleId,
    /// The op's kind: `Render Pass`.
    pub kind: &'static str,
    pub outcome: OpOutcome,
    /// Its `execute`, the functions it calls included; zero unless it ran.
    pub cpu_time: Duration,
    /// Its passes', the functions it calls included: `None` until they come
    /// back, and on a GPU without timestamps.
    pub gpu_time: Option<Duration>,
}

/// Every op of one pull.
#[derive(Debug, Clone)]
pub struct EvaluationProfile {
    /// How many pulls the profiler had seen before this one.
    pub pull_index: u64,
    pub phase: PullKind,
    pub samples: Vec<OpSample>,
    /// The whole pull, what runs between the ops included.
    pub total_cpu_time: Duration,
    /// Every pass of the pull, an op's or not: `None` until they come back.
    pub total_gpu_time: Option<Duration>,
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

/// Collects what each pull it is passed to measured, and keeps each op's
/// recent runs.
#[derive(Debug, Default)]
pub struct OpProfiler {
    pull_count: u64,
    latest: HashMap<PullKind, EvaluationProfile>,
    history: HashMap<SampleId, OpHistory>,
    gpu: GpuTimingState,
}

#[derive(Debug, Default)]
enum GpuTimingState {
    /// Not asked for yet: made by the first profiled pull.
    #[default]
    Unknown,
    /// The device has no timestamp queries.
    Unsupported,
    Ready(GpuTiming),
}

#[derive(Debug, Default)]
struct OpHistory {
    recent_cpu_times: VecDeque<Duration>,
    recent_gpu_times: VecDeque<Duration>,
    last_pulled: u64,
}

impl OpProfiler {
    pub fn new() -> Self {
        Self::default()
    }

    /// The last pull of `phase` it measured.
    pub fn latest(&self, phase: PullKind) -> Option<&EvaluationProfile> {
        self.latest.get(&phase)
    }

    /// Its recent runs' CPU times; `None` for an op that did not run lately.
    pub fn cpu_statistics(&self, id: &SampleId) -> Option<OpStatistics> {
        statistics_of(&self.history.get(id)?.recent_cpu_times)
    }

    /// Its recent runs' GPU times; `None` for an op that opened no pass
    /// lately, or before they came back.
    pub fn gpu_statistics(&self, id: &SampleId) -> Option<OpStatistics> {
        statistics_of(&self.history.get(id)?.recent_gpu_times)
    }

    /// What a pull's passes are timed with: `None` on a device without
    /// timestamps, and while the timestamps of earlier pulls fill every slot.
    pub(crate) fn start_gpu_timing(
        &mut self,
        gpu: &GpuDevice,
        store: &CacheStore,
    ) -> Result<Option<FrameTimer>> {
        let stale = match &self.gpu {
            GpuTimingState::Unknown => true,
            GpuTimingState::Unsupported => false,
            GpuTimingState::Ready(timing) => !timing.is_for(gpu),
        };
        if stale {
            self.gpu = match GpuTiming::new(gpu, store)? {
                Some(timing) => GpuTimingState::Ready(timing),
                None => GpuTimingState::Unsupported,
            };
        }
        Ok(match &mut self.gpu {
            GpuTimingState::Ready(timing) => timing.start(),
            GpuTimingState::Unknown | GpuTimingState::Unsupported => None,
        })
    }

    /// Asks for the timestamps of the pull `record` numbered `pull_index`,
    /// once its frame was submitted.
    pub(crate) fn gpu_submitted(&mut self, timer: FrameTimer, pull_index: u64, phase: PullKind) {
        if let GpuTimingState::Ready(timing) = &mut self.gpu {
            timing.submitted(timer, pull_index, phase);
        }
    }

    /// Takes in the GPU times that came back. Never waits.
    pub(crate) fn collect_gpu_times(&mut self) -> Result<()> {
        let GpuTimingState::Ready(timing) = &mut self.gpu else {
            return Ok(());
        };
        for times in timing.take_finished()? {
            self.apply_gpu_times(times);
        }
        Ok(())
    }

    fn apply_gpu_times(&mut self, times: GpuTimes) {
        for (id, took) in &times.by_op {
            if let Some(history) = self.history.get_mut(id) {
                push_recent(&mut history.recent_gpu_times, *took);
            }
        }
        if let Some(profile) = self.latest.get_mut(&times.phase)
            && profile.pull_index == times.pull_index
        {
            profile.total_gpu_time = Some(times.total);
            for sample in &mut profile.samples {
                sample.gpu_time = times.by_op.get(&sample.id).copied();
            }
        }
    }

    /// Its pull's number.
    pub(crate) fn record(&mut self, phase: PullKind, samples: Vec<OpSample>, total_cpu_time: Duration) -> u64 {
        let pull_index = self.pull_count;
        self.pull_count += 1;
        for sample in &samples {
            let history = self.history.entry(sample.id.clone()).or_default();
            history.last_pulled = pull_index;
            if sample.outcome == OpOutcome::Executed {
                push_recent(&mut history.recent_cpu_times, sample.cpu_time);
            }
        }
        self.history
            .retain(|_, history| pull_index - history.last_pulled < FORGOTTEN_AFTER_PULLS);
        self.latest.insert(
            phase,
            EvaluationProfile {
                pull_index,
                phase,
                samples,
                total_cpu_time,
                total_gpu_time: None,
            },
        );
        pull_index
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
    let max = sorted.last().copied()?;
    let at = |fraction: f64| {
        let index = ((sorted.len() - 1) as f64 * fraction).round() as usize;
        sorted.get(index).copied().unwrap_or_default()
    };
    Some(OpStatistics {
        runs: sorted.len(),
        median: at(0.5),
        p95: at(0.95),
        max,
    })
}
