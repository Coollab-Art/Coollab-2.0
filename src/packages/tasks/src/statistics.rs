//! What the tasks of each kind took, folded in as each ends: how long they
//! waited for a lane, how long from spawn to end, how busy, and how many were
//! cancelled or failed. What tells "compiles take 40 ms, sometimes 300" and
//! "the Cpu lane is saturated" apart, which a live task's numbers can't say
//! (`guidelines/profiling.md`).

use crate::TaskState;
use serde::Serialize;
use std::collections::BTreeMap;
use std::time::Duration;
use utils::DurationHistogram;

/// What one task took, as it ended.
pub(crate) struct EndedTask {
    pub kind: &'static str,
    pub state: TaskState,
    /// From ready to its first run; `None` for a task cancelled before it.
    pub waited_for_lane: Option<Duration>,
    /// From spawn to end.
    pub latency: Duration,
    pub busy: Duration,
    pub longest_poll: Duration,
    pub slices: u64,
}

/// Every kind's numbers so far.
#[derive(Debug, Default)]
pub(crate) struct TaskStatistics {
    by_kind: BTreeMap<&'static str, KindTotals>,
}

#[derive(Debug, Default)]
struct KindTotals {
    ended: u64,
    cancelled: u64,
    failed: u64,
    slices: u64,
    waited_for_lane: DurationHistogram,
    latency: DurationHistogram,
    busy: DurationHistogram,
    longest_poll: DurationHistogram,
}

/// The tasks of one kind that ended, in plain numbers.
#[derive(Clone, Debug, Serialize)]
pub struct KindStatistics {
    pub kind: String,
    pub ended: u64,
    pub cancelled: u64,
    pub failed: u64,
    pub slices: u64,
    /// From ready to the first run: high, and the lane is saturated.
    pub waited_for_lane: DurationSummary,
    /// From spawn to end.
    pub latency: DurationSummary,
    /// The time inside its polls.
    pub busy: DurationSummary,
    /// The longest single poll: high, and it held a worker.
    pub longest_poll: DurationSummary,
}

#[derive(Clone, Debug, Serialize)]
pub struct DurationSummary {
    pub median_in_milliseconds: f64,
    pub p95_in_milliseconds: f64,
    pub max_in_milliseconds: f64,
}

impl TaskStatistics {
    pub(crate) fn fold(&mut self, task: EndedTask) {
        let totals = self.by_kind.entry(task.kind).or_default();
        totals.ended += 1;
        match task.state {
            TaskState::Cancelled => totals.cancelled += 1,
            TaskState::Failed => totals.failed += 1,
            TaskState::Done | TaskState::Queued | TaskState::Running | TaskState::Waiting => {}
        }
        totals.slices += task.slices;
        if let Some(waited) = task.waited_for_lane {
            totals.waited_for_lane.record(waited);
        }
        totals.latency.record(task.latency);
        totals.busy.record(task.busy);
        totals.longest_poll.record(task.longest_poll);
    }

    /// The kinds that kept the workers busiest first.
    pub(crate) fn summary(&self) -> Vec<KindStatistics> {
        let mut by_kind: Vec<_> = self.by_kind.iter().collect();
        by_kind.sort_by_key(|(_, totals)| std::cmp::Reverse(totals.busy.total()));
        by_kind
            .into_iter()
            .map(|(kind, totals)| KindStatistics {
                kind: (*kind).to_owned(),
                ended: totals.ended,
                cancelled: totals.cancelled,
                failed: totals.failed,
                slices: totals.slices,
                waited_for_lane: summary_of(&totals.waited_for_lane),
                latency: summary_of(&totals.latency),
                busy: summary_of(&totals.busy),
                longest_poll: summary_of(&totals.longest_poll),
            })
            .collect()
    }
}

fn summary_of(histogram: &DurationHistogram) -> DurationSummary {
    let milliseconds = |duration: Duration| duration.as_secs_f64() * 1000.0;
    DurationSummary {
        median_in_milliseconds: histogram.median().map_or(0.0, milliseconds),
        p95_in_milliseconds: histogram.quantile(0.95).map_or(0.0, milliseconds),
        max_in_milliseconds: milliseconds(histogram.max()),
    }
}
