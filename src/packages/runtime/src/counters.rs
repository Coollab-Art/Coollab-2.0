//! What the runtime did, counted, always: a relaxed atomic add each, and for
//! the events an op does (a copy, an upload) a lock and a map entry more, to
//! count them per op kind, so that a test asserting an optimization happened
//! names the op that broke it (`233-Op Profiler.md`).

use crate::operations::prelude::OperationKind;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use strum::{EnumCount, IntoEnumIterator};
use utils::lock;

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    strum::EnumCount,
    strum::EnumIter,
    strum::IntoStaticStr,
)]
pub enum Counter {
    /// An op ran, or took its job's result.
    OpsExecuted,
    /// A pull needed an op's output and found it at hand: it did not run.
    CacheHits,
    Submits,
    /// An image read back from the GPU.
    Readbacks,
    /// A buffer or texture written from the CPU.
    Uploads,
    /// An amount, not an event: what the uploads wrote. Never counted per op.
    UploadedBytes,
    /// A texture copied on the GPU, by a copy or a blit: for a write that
    /// keeps the original intact, or in a format a pass binds.
    TextureCopies,
    /// A storage buffer copied, for a write that keeps the original intact.
    BufferCopies,
    /// An op wrote the image or storage buffer it held alone, with no copy.
    InPlaceWrites,
    /// A store entry dropped to fit the memory budget.
    Evictions,
}

/// The counts so far, shared by every clone of the store they live in.
#[derive(Debug, Default)]
pub struct RuntimeCounters {
    counts: [AtomicU64; Counter::COUNT],
    by_op_kind: Mutex<HashMap<(Counter, OperationKind), u64>>,
}

/// The counts at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CounterSnapshot {
    counts: HashMap<Counter, u64>,
    by_op_kind: HashMap<(Counter, OperationKind), u64>,
}

impl RuntimeCounters {
    pub(crate) fn add(&self, counter: Counter, amount: u64) {
        if let Some(count) = self.counts.get(counter as usize) {
            count.fetch_add(amount, Ordering::Relaxed);
        }
    }

    /// One more, which an op of kind `op_kind` did, when one was running.
    pub(crate) fn increment_for_op(&self, counter: Counter, op_kind: Option<OperationKind>) {
        self.add(counter, 1);
        if let Some(op_kind) = op_kind {
            *lock(&self.by_op_kind)
                .entry((counter, op_kind))
                .or_default() += 1;
        }
    }

    pub fn snapshot(&self) -> CounterSnapshot {
        CounterSnapshot {
            counts: Counter::iter()
                .map(|counter| {
                    (
                        counter,
                        self.counts
                            .get(counter as usize)
                            .map_or(0, |count| count.load(Ordering::Relaxed)),
                    )
                })
                .collect(),
            by_op_kind: lock(&self.by_op_kind).clone(),
        }
    }
}

impl CounterSnapshot {
    pub fn get(&self, counter: Counter) -> u64 {
        self.counts.get(&counter).copied().unwrap_or(0)
    }

    /// The op kinds that did `counter`, and how many times each.
    pub fn by_op_kind(&self, counter: Counter) -> Vec<(OperationKind, u64)> {
        let mut kinds: Vec<_> = self
            .by_op_kind
            .iter()
            .filter(|((of, _), _)| *of == counter)
            .map(|((_, kind), count)| (*kind, *count))
            .collect();
        kinds.sort();
        kinds
    }

    /// What was counted since `earlier`.
    pub fn since(&self, earlier: &CounterSnapshot) -> CounterSnapshot {
        CounterSnapshot {
            counts: self
                .counts
                .iter()
                .map(|(counter, count)| (*counter, count.saturating_sub(earlier.get(*counter))))
                .collect(),
            by_op_kind: self
                .by_op_kind
                .iter()
                .map(|(key, count)| {
                    let before = earlier.by_op_kind.get(key).copied().unwrap_or(0);
                    (*key, count.saturating_sub(before))
                })
                .filter(|(_, count)| *count > 0)
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A kind counted only since keeps all its counts; one counted the same
    /// before and since drops out.
    #[test]
    fn what_was_counted_since_an_earlier_snapshot() {
        let counters = RuntimeCounters::default();
        counters.increment_for_op(Counter::TextureCopies, Some(OperationKind::RenderPass));
        let earlier = counters.snapshot();
        counters.increment_for_op(Counter::TextureCopies, Some(OperationKind::ComputePass));
        counters.increment_for_op(Counter::TextureCopies, None);
        let since = counters.snapshot().since(&earlier);
        assert_eq!(since.get(Counter::TextureCopies), 2);
        assert_eq!(
            since.by_op_kind(Counter::TextureCopies),
            [(OperationKind::ComputePass, 1)]
        );
    }
}
