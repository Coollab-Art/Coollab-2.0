//! What each op of a simulation cost, pull after pull: whether it ran or its
//! output was at hand, and how long it took. The caller passes an
//! [`OpProfiler`] to `Runtime::step` and `Runtime::render` to have them
//! measured; without one, a pull does no extra work (`guidelines/profiling.md`).

use crate::graph::{CallPath, PullKind};
use crate::operations::FunctionId;
use crate::prelude::OpIndex;
use std::collections::{HashMap, VecDeque};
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
}

#[derive(Debug, Default)]
struct OpHistory {
    recent_cpu_times: VecDeque<Duration>,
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

    /// `None` for an op that did not run in its recent pulls.
    pub fn statistics(&self, id: &SampleId) -> Option<OpStatistics> {
        let history = self.history.get(id)?;
        let mut sorted: Vec<Duration> = history.recent_cpu_times.iter().copied().collect();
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

    pub(crate) fn record(&mut self, phase: PullKind, samples: Vec<OpSample>, total_cpu_time: Duration) {
        let pull_index = self.pull_count;
        self.pull_count += 1;
        for sample in &samples {
            let history = self.history.entry(sample.id.clone()).or_default();
            history.last_pulled = pull_index;
            if sample.outcome == OpOutcome::Executed {
                if history.recent_cpu_times.len() == RECENT_RUNS {
                    history.recent_cpu_times.pop_front();
                }
                history.recent_cpu_times.push_back(sample.cpu_time);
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
            },
        );
    }
}
