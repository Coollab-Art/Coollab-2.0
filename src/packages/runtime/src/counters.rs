//! What the runtime did, counted, always: a relaxed atomic add each, per op
//! kind too for the events an op does (running, a copy, an upload), so that
//! a test asserting an optimization happened names the op that broke it
//! (`233-Op Profiler.md`).

use crate::operations::prelude::OperationKind;
use std::sync::atomic::{AtomicU64, Ordering};
use strum::{EnumCount, IntoEnumIterator};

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
    serde::Deserialize,
)]
pub enum Counter {
    /// An op ran, or took its job's result.
    OpsExecuted,
    /// A pull needed an op's output and found it at hand: it did not run.
    CacheHits,
    /// A pull decided an op without keeping the key it had in the last step:
    /// what a still part of a graph no longer costs
    /// (`244-Keys Kept Across Pulls.md`).
    OpsDecided,
    /// A call none of whose leaves moved since its last step: its output
    /// came from its memory, none of its ops decided.
    CallsReused,
    Submits,
    /// An image or a buffer read back from the GPU.
    Readbacks,
    /// A buffer or texture written from the CPU.
    Uploads,
    /// An amount, not an event: what the uploads wrote. Never counted per op.
    UploadedBytes,
    /// A texture copied on the GPU, by a copy or a blit: for a write that
    /// keeps the original intact, or in a format a pass binds.
    TextureCopies,
    /// A buffer copied, for a write that keeps the original intact.
    BufferCopies,
    /// An op wrote the image or buffer it held alone, with no copy.
    InPlaceWrites,
    /// A store entry dropped to fit the memory budget.
    Evictions,
    /// A store entry dropped for being unused a while (`Retention::UntilIdle`).
    IdleEvictions,
    /// An image resized, on the CPU or the GPU: by an op, or to fit the
    /// render size at the output.
    Resizes,
    /// An image's mip chain made, for a reader that samples above level 0.
    MipmapGenerations,
    /// Each render pipeline linked.
    PipelinesLinked,
    /// A frame a video decoder gave, shown or not: what seeking instead of
    /// decoding from the start saves.
    VideoFramesDecoded,
}

/// One count per counter, and per counter and op kind: dense, so counting is
/// an index and an atomic add.
type Table<T> = (
    [T; Counter::COUNT],
    [[T; OperationKind::COUNT]; Counter::COUNT],
);

/// The counts so far, shared by every clone of the store they live in.
#[derive(Debug)]
pub struct RuntimeCounters {
    counts: Table<AtomicU64>,
}

impl Default for RuntimeCounters {
    fn default() -> Self {
        let zero = || AtomicU64::new(0);
        Self {
            counts: (
                std::array::from_fn(|_| zero()),
                std::array::from_fn(|_| std::array::from_fn(|_| zero())),
            ),
        }
    }
}

/// The counts at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CounterSnapshot {
    counts: Table<u64>,
}

impl RuntimeCounters {
    pub(crate) fn add(&self, counter: Counter, amount: u64) {
        if let Some(count) = self.counts.0.get(counter as usize) {
            count.fetch_add(amount, Ordering::Relaxed);
        }
    }

    /// One more, which an op of kind `op_kind` did, when one was running.
    pub(crate) fn increment_for_op(&self, counter: Counter, op_kind: Option<OperationKind>) {
        self.add(counter, 1);
        if let Some(count) = op_kind.and_then(|kind| per_kind(&self.counts.1, counter, kind)) {
            count.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn snapshot(&self) -> CounterSnapshot {
        let load = |count: &AtomicU64| count.load(Ordering::Relaxed);
        CounterSnapshot {
            counts: (
                self.counts.0.each_ref().map(load),
                self.counts
                    .1
                    .each_ref()
                    .map(|kinds| kinds.each_ref().map(load)),
            ),
        }
    }
}

/// Each counter by name, as `Counter` deserializes it: its total, and the op
/// kinds that counted it.
impl serde::Serialize for CounterSnapshot {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(Counter::COUNT))?;
        for counter in Counter::iter() {
            let by_op_kind: std::collections::BTreeMap<&'static str, u64> = self
                .by_op_kind(counter)
                .into_iter()
                .map(|(kind, count)| (kind.into(), count))
                .collect();
            map.serialize_entry(
                <&'static str>::from(counter),
                &CounterEntry {
                    total: self.get(counter),
                    by_op_kind,
                },
            )?;
        }
        map.end()
    }
}

#[derive(serde::Serialize)]
struct CounterEntry {
    total: u64,
    by_op_kind: std::collections::BTreeMap<&'static str, u64>,
}

impl CounterSnapshot {
    pub fn get(&self, counter: Counter) -> u64 {
        self.counts.0.get(counter as usize).copied().unwrap_or(0)
    }

    /// The op kinds that did `counter`, and how many times each.
    pub fn by_op_kind(&self, counter: Counter) -> Vec<(OperationKind, u64)> {
        OperationKind::iter()
            .filter_map(|kind| Some((kind, *per_kind(&self.counts.1, counter, kind)?)))
            .filter(|(_, count)| *count > 0)
            .collect()
    }

    /// What was counted since `earlier`.
    pub fn since(&self, earlier: &CounterSnapshot) -> CounterSnapshot {
        let minus = |now: &u64, then: &u64| now.saturating_sub(*then);
        let mut since = self.clone();
        for (count, then) in since.counts.0.iter_mut().zip(&earlier.counts.0) {
            *count = minus(count, then);
        }
        for (kinds, kinds_then) in since.counts.1.iter_mut().zip(&earlier.counts.1) {
            for (count, then) in kinds.iter_mut().zip(kinds_then) {
                *count = minus(count, then);
            }
        }
        since
    }
}

fn per_kind<T>(
    table: &[[T; OperationKind::COUNT]; Counter::COUNT],
    counter: Counter,
    kind: OperationKind,
) -> Option<&T> {
    table.get(counter as usize)?.get(kind as usize)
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
