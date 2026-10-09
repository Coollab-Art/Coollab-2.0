//! One queue per lane. Priority is computed when popping, from the records
//! as they are *now*, so a family raised by inheritance or a ready time moved
//! by a trigger takes effect without re-sorting anything. Linear scans: a
//! lane holds tens of entries, not thousands.

use crate::record::{Priority, Record};
use crate::{Lane, TaskState};
use async_task::Runnable;
use std::any::Any;
use std::sync::{Arc, Mutex};
use utils::lock;
use web_time::Instant;

#[cfg(not(target_arch = "wasm32"))]
use std::sync::Condvar;

/// A slice, ready to be handed its lane's resource.
pub(crate) type SliceWork = Box<dyn FnOnce(&mut dyn Any) + Send>;

/// A task's future, woken and waiting to be polled, or a slice's closure
/// waiting for the lane's resource.
pub(crate) enum Work {
    Future(Runnable<Arc<Record>>),
    Slice(SliceWork),
}

pub(crate) struct Entry {
    pub record: Arc<Record>,
    pub work: Work,
}

/// The four lanes' queues. Shared by the registry and the workers, so a
/// worker asleep on a lane holds the lanes, not the registry.
#[derive(Default)]
pub(crate) struct Lanes([LaneQueue; 4]);

impl Lanes {
    pub fn get(&self, lane: Lane) -> &LaneQueue {
        &self.0[lane.index()]
    }

    pub fn notify_all(&self) {
        for lane in &self.0 {
            lane.notify();
        }
    }

    pub fn clear_all(&self) {
        for lane in &self.0 {
            lane.clear();
        }
    }
}

#[derive(Default)]
pub(crate) struct LaneQueue {
    entries: Mutex<Vec<Entry>>,
    /// Wakes a worker when an entry arrives or becomes runnable.
    #[cfg(not(target_arch = "wasm32"))]
    condvar: Condvar,
}

impl LaneQueue {
    pub fn push(&self, entry: Entry) {
        lock(&self.entries).push(entry);
        self.notify();
    }

    /// The most urgent entry that may run now, or else when the earliest
    /// entry waiting on time becomes ready (`None` if nothing does). One scan.
    pub fn pop_ready(&self, now: Instant, perform: bool) -> Result<Entry, Option<Instant>> {
        let mut entries = lock(&self.entries);
        let mut best: Option<(usize, Priority)> = None;
        let mut next_ready_at: Option<Instant> = None;
        for (index, entry) in entries.iter().enumerate() {
            match entry.record.runnable_priority(now, perform) {
                Some(priority) => {
                    if best.is_none_or(|(_, best)| priority > best) {
                        best = Some((index, priority));
                    }
                }
                None => {
                    let ready_at = entry.record.schedule().ready_at;
                    if ready_at > now && next_ready_at.is_none_or(|next| ready_at < next) {
                        next_ready_at = Some(ready_at);
                    }
                }
            }
        }
        match best {
            Some((index, _)) => Ok(entries.swap_remove(index)),
            None => Err(next_ready_at),
        }
    }

    pub fn len(&self) -> usize {
        lock(&self.entries).len()
    }

    /// Blocks until notified, or until `until` if given. Spurious returns are
    /// fine: the caller just looks again.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn wait(&self, until: Option<Instant>, now: Instant) {
        let entries = lock(&self.entries);
        // The guard the wait hands back is dropped right away: the caller
        // looks at the queue again through `pop_ready`.
        match until {
            Some(until) => drop(utils::ignore_poison(
                self.condvar
                    .wait_timeout(entries, until.saturating_duration_since(now)),
            )),
            None => drop(utils::ignore_poison(self.condvar.wait(entries))),
        }
    }

    pub fn notify(&self) {
        #[cfg(not(target_arch = "wasm32"))]
        self.condvar.notify_all();
    }

    /// Drops every entry. Dropping a future's `Runnable` cancels it in
    /// `async-task`'s sense; a slice's sender drops with its closure, which
    /// answers its handle with "cancelled".
    pub fn clear(&self) {
        let entries = std::mem::take(&mut *lock(&self.entries));
        for entry in &entries {
            entry.record.set_state_if_live(TaskState::Cancelled);
        }
    }
}
