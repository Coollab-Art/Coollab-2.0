//! What the runtime did, counted: always on, a relaxed atomic add each, for a
//! test to assert an optimization happened ("exactly one copy") and for the
//! resources window. The events worth naming an op for (a copy) also count
//! per op kind, so a failure says which op did it (`guidelines/profiling.md`).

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
    /// An op's `execute` ran.
    OpsExecuted,
    /// A pull needed an op's output and found it at hand: it did not run.
    CacheHits,
    Submits,
    /// An image read back from the GPU.
    Readbacks,
    /// A buffer or texture written from the CPU.
    Uploads,
    UploadedBytes,
    /// A texture copied on the GPU, by a copy or a blit, for an op to write
    /// the copy while the original stays intact.
    GpuTextureCopies,
    /// A storage buffer copied, for the same reason.
    BufferCopies,
    /// An op wrote the image it held alone, with no copy.
    InPlaceWrites,
    /// A store entry dropped to fit the memory budget.
    Evictions,
}

/// The counts so far, shared by every clone of the store they live in.
#[derive(Debug)]
pub struct RuntimeCounters {
    counts: [AtomicU64; Counter::COUNT],
    by_op_kind: Mutex<HashMap<(Counter, &'static str), u64>>,
}

impl Default for RuntimeCounters {
    fn default() -> Self {
        Self {
            counts: std::array::from_fn(|_| AtomicU64::new(0)),
            by_op_kind: Mutex::default(),
        }
    }
}

/// The counts at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CounterSnapshot {
    counts: HashMap<Counter, u64>,
    by_op_kind: HashMap<(Counter, &'static str), u64>,
}

impl RuntimeCounters {
    pub(crate) fn add(&self, counter: Counter, amount: u64) {
        if let Some(count) = self.counts.get(counter as usize) {
            count.fetch_add(amount, Ordering::Relaxed);
        }
    }

    /// One more, which the op of kind `op_kind` did, when one was running.
    pub(crate) fn add_for_op(&self, counter: Counter, op_kind: Option<&'static str>) {
        self.add(counter, 1);
        if let Some(op_kind) = op_kind {
            *lock(&self.by_op_kind).entry((counter, op_kind)).or_default() += 1;
        }
    }

    pub fn snapshot(&self) -> CounterSnapshot {
        CounterSnapshot {
            counts: Counter::iter()
                .map(|counter| (counter, self.counts.get(counter as usize).map_or(0, |count| count.load(Ordering::Relaxed))))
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
    pub fn by_op_kind(&self, counter: Counter) -> Vec<(&'static str, u64)> {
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
