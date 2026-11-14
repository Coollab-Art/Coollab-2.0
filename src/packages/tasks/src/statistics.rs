//! What tells a slow kind of task from a saturated lane once its tasks are
//! gone: what the tasks of each kind took, recorded as each ends
//! (`guidelines/profiling.md`).

use crate::TaskState;
use serde::Serialize;
use std::collections::BTreeMap;
use std::time::Duration;
use utils::{DurationHistogram, DurationSummary};

/// What one task took, as it ended.
pub(crate) struct EndedTask {
    pub kind: &'static str,
    pub state: TaskState,
    /// From ready to its first run; `None` for a task cancelled before it.
    pub waited_for_lane: Option<Duration>,
    pub spawn_to_end: Duration,
    pub busy: Duration,
    pub longest_poll: Duration,
    pub slices_started: u64,
}

/// Every kind's numbers so far.
#[derive(Debug, Default)]
pub(crate) struct TaskStatistics {
    by_kind: BTreeMap<&'static str, KindHistograms>,
}

#[derive(Debug, Default)]
struct KindHistograms {
    count: u64,
    cancelled: u64,
    failed: u64,
    slices_started: u64,
    waited_for_lane: DurationHistogram,
    /// Of the tasks that were done: a cancelled one's half-run would drag
    /// the median down for the kinds cancelled most.
    spawn_to_end: DurationHistogram,
    busy: DurationHistogram,
    longest_poll: DurationHistogram,
}

/// The tasks of one kind that ended, in plain numbers.
#[derive(Clone, Debug, Serialize)]
pub struct KindStatistics {
    pub kind: &'static str,
    /// Every one, cancelled and failed included.
    pub count: u64,
    pub cancelled: u64,
    pub failed: u64,
    /// Over every task of the kind.
    pub slices_started: u64,
    /// From ready to the first run: high, and the lane is saturated. `None`
    /// when none ran.
    pub waited_for_lane: Option<DurationSummary>,
    /// The durations of the tasks that were done; `None` when none was.
    pub spawn_to_end: Option<DurationSummary>,
    /// The time inside its polls.
    pub busy: Option<DurationSummary>,
    /// The longest single poll: high, and it held its thread.
    pub longest_poll: Option<DurationSummary>,
}

impl TaskStatistics {
    pub(crate) fn record(&mut self, task: EndedTask) {
        let histograms = self.by_kind.entry(task.kind).or_default();
        histograms.count += 1;
        histograms.slices_started += task.slices_started;
        if let Some(waited) = task.waited_for_lane {
            histograms.waited_for_lane.record(waited);
        }
        match task.state {
            TaskState::Done => {
                histograms.spawn_to_end.record(task.spawn_to_end);
                histograms.busy.record(task.busy);
                histograms.longest_poll.record(task.longest_poll);
            }
            TaskState::Cancelled => histograms.cancelled += 1,
            TaskState::Failed => histograms.failed += 1,
            TaskState::Queued | TaskState::Running | TaskState::Waiting => {}
        }
    }

    /// The kinds with the most busy time first.
    pub(crate) fn by_kind(&self) -> Vec<KindStatistics> {
        let mut by_kind: Vec<_> = self.by_kind.iter().collect();
        by_kind.sort_by_key(|(_, histograms)| std::cmp::Reverse(histograms.busy.total()));
        by_kind
            .into_iter()
            .map(|(kind, histograms)| KindStatistics {
                kind,
                count: histograms.count,
                cancelled: histograms.cancelled,
                failed: histograms.failed,
                slices_started: histograms.slices_started,
                waited_for_lane: histograms.waited_for_lane.summary(),
                spawn_to_end: histograms.spawn_to_end.summary(),
                busy: histograms.busy.summary(),
                longest_poll: histograms.longest_poll.summary(),
            })
            .collect()
    }
}
