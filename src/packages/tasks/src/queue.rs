//! One queue per lane. Priority is computed when popping, from the records
//! as they are *now*, so a family raised by inheritance or a ready time moved
//! by a trigger takes effect without re-sorting anything. Linear scans: a
//! lane holds tens of entries, not thousands.

use crate::record::{Priority, Record, Schedule};
use crate::slice::{Slice, SliceRun, SliceScope};
use crate::sync::{Mutex, lock};
use crate::{Lane, TaskState};
use async_task::Runnable;
use std::sync::{Arc, OnceLock};
use web_time::Instant;

#[cfg(not(target_arch = "wasm32"))]
use crate::sync::{Condvar, ignore_poison};

/// A slice's closure, which answers its handle.
pub(crate) type SliceWork = Box<dyn FnOnce(SliceRun<'_>) + Send>;

pub(crate) enum Entry {
    /// A task's future, woken and waiting to be polled.
    Future(Runnable<Arc<Record>>),
    /// A slice's closure waiting for the lane's resource. It runs as its task
    /// says, so the entry holds the task: code looking for a task's own entry
    /// matches `Future` only.
    Slice {
        task: Arc<Record>,
        slice: Arc<Slice>,
        work: SliceWork,
    },
}

impl Entry {
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::Future(runnable) => runnable.metadata().policy.kind,
            Self::Slice { task, .. } => task.policy.kind,
        }
    }

    pub fn lane(&self) -> Lane {
        match self {
            Entry::Future(runnable) => runnable.metadata().lane(),
            Entry::Slice { slice, .. } => slice.lane,
        }
    }

    fn runnable_priority(&self, now: Instant, perform: bool) -> Option<Priority> {
        match self {
            Entry::Future(runnable) => runnable.metadata().runnable_priority(now, perform),
            Entry::Slice { task, slice, .. } => task.slice_priority(slice, now, perform),
        }
    }

    /// When a future that may not run yet becomes ready. A slice never waits
    /// on time.
    fn ready_at(&self) -> Option<Instant> {
        match self {
            Entry::Future(runnable) => Some(runnable.metadata().schedule().ready_at),
            Entry::Slice { .. } => None,
        }
    }

    /// What dropping the entry unrun leaves behind: a future's record turns
    /// `Cancelled`, a slice leaves its task. Dropping a future's `Runnable`
    /// cancels it in `async-task`'s sense; a slice's sender drops with its
    /// closure, which answers its handle with "cancelled".
    pub fn discard(self) {
        match self {
            Entry::Future(runnable) => {
                let record = runnable.metadata();
                record.set_state_if_live(TaskState::Cancelled);
                record.forget_waker();
            }
            Entry::Slice { task, slice, .. } => task.remove_slice(slice.number),
        }
    }
}

/// What `reschedule` found: whether the entry's ready time could still be
/// moved, or the task had left the queue for good.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reschedule {
    /// Still waiting for its first poll: the new schedule is what it runs by.
    Moved,
    /// Already polled, or being popped for it, or flagged cancelled: moving
    /// its schedule would change nothing, since it is past the point where
    /// the ready time is read.
    Started,
    Finished,
}

/// What `pop_ready` found when nothing could run: when to look again, and
/// the queue's generation at that moment, which `wait` compares against so
/// a notification sent between the two is not slept through.
#[cfg_attr(
    target_arch = "wasm32",
    expect(
        dead_code,
        reason = "only `wait` reads it, which a browser has no worker to call"
    )
)]
pub(crate) struct Idle {
    pub next_ready_at: Option<Instant>,
    generation: u64,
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

    /// Shutting down: every worker asleep or about to sleep wakes and stops.
    pub fn close_all(&self) {
        for lane in &self.0 {
            lane.close();
        }
    }

    /// Once shutting down: an entry dropped here can wake another (a
    /// dropped slice wakes its task), which `Inner::enqueue` then discards
    /// instead of queuing.
    pub fn clear_all(&self) {
        for lane in &self.0 {
            lane.clear();
        }
    }
}

#[derive(Default)]
struct Queue {
    entries: Vec<Entry>,
    /// Bumped by every push and every notification, under the same lock as
    /// the entries: the classic lost-wakeup guard. A worker that scanned the
    /// queue, found nothing, and is about to sleep would otherwise miss a
    /// push or a cancel that landed in between, and sleep until the next
    /// one - forever on a quiet lane, which also hangs `shutdown`'s join.
    generation: u64,
    /// Set by the shutdown, under the lock `wait` reads it under, so a worker
    /// never goes to sleep past it. A flag outside the lock, read before the
    /// scan, let a worker read the generation the shutdown had already
    /// bumped and sleep through it, hanging the shutdown's join.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "only `wait` reads it")
    )]
    closed: bool,
}

/// Why [`LaneQueue::wait`] returned.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Waited {
    /// Notified, timed out or woken spuriously: look at the queue again.
    Woken,
    /// The lane is shut down: the worker stops.
    Closed,
}

#[derive(Default)]
pub(crate) struct LaneQueue {
    queue: Mutex<Queue>,
    /// What the lane's owner wraps around each of its slices, if it set one.
    scope: OnceLock<SliceScope>,
    /// Wakes a worker when an entry arrives or becomes runnable.
    #[cfg(not(target_arch = "wasm32"))]
    condvar: Condvar,
}

impl LaneQueue {
    /// Ignored when the lane has one already.
    pub fn set_scope(&self, scope: SliceScope) {
        let _ = self.scope.set(scope);
    }

    pub fn scope(&self) -> Option<&SliceScope> {
        self.scope.get()
    }

    pub fn push(&self, entry: Entry) {
        {
            let mut queue = lock(&self.queue);
            queue.entries.push(entry);
            queue.generation += 1;
        }
        // One entry needs one worker; waking every sleeper on the lane for
        // each slice an export starts would have them all scan and go back
        // to sleep. A worker between its scan and its sleep sees the
        // generation move instead (`192-Task System.md`).
        #[cfg(not(target_arch = "wasm32"))]
        self.condvar.notify_one();
    }

    /// Moves a queued entry's ready time and deadline, under the lock a pop
    /// takes it out from under, so the caller learns for sure whether the
    /// move landed before the entry's first poll or the task is past it
    /// (`192-Task System.md`).
    pub fn reschedule(&self, record: &Record, schedule: Schedule) -> Reschedule {
        let mut queue = lock(&self.queue);
        let queued = queue.entries.iter().any(
            |entry| matches!(entry, Entry::Future(runnable) if runnable.metadata().id == record.id),
        );
        if record.is_finished() {
            return Reschedule::Finished;
        }
        // Queued again after a yield is still started; cancelled, it runs
        // only to finish.
        if !queued || record.has_started() || record.is_cancelled() {
            return Reschedule::Started;
        }
        record.set_schedule(schedule);
        queue.generation += 1;
        #[cfg(not(target_arch = "wasm32"))]
        self.condvar.notify_all();
        Reschedule::Moved
    }

    /// The most urgent entry that may run now, or else when the earliest
    /// entry waiting on time becomes ready (`None` if nothing does). One scan.
    pub fn pop_ready(&self, now: Instant, perform: bool) -> Result<Entry, Idle> {
        let mut queue = lock(&self.queue);
        let mut best: Option<(usize, Priority)> = None;
        let mut next_ready_at: Option<Instant> = None;
        for (index, entry) in queue.entries.iter().enumerate() {
            match entry.runnable_priority(now, perform) {
                Some(priority) => {
                    if best.is_none_or(|(_, best)| priority > best) {
                        best = Some((index, priority));
                    }
                }
                None => {
                    if let Some(ready_at) = entry.ready_at()
                        && ready_at > now
                        && next_ready_at.is_none_or(|next| ready_at < next)
                    {
                        next_ready_at = Some(ready_at);
                    }
                }
            }
        }
        match best {
            Some((index, _)) => Ok(queue.entries.swap_remove(index)),
            None => Err(Idle {
                next_ready_at,
                generation: queue.generation,
            }),
        }
    }

    pub fn len(&self) -> usize {
        lock(&self.queue).entries.len()
    }

    /// Blocks until notified, or until `idle.next_ready_at` if given. Returns
    /// at once if the queue changed since `idle` was taken. Spurious returns
    /// are fine: the caller just looks again.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn wait(&self, idle: Idle, now: Instant) -> Waited {
        let queue = lock(&self.queue);
        if queue.closed {
            return Waited::Closed;
        }
        if queue.generation != idle.generation {
            return Waited::Woken;
        }
        // The guard the wait hands back is dropped right away: the caller
        // looks at the queue again through `pop_ready`.
        match idle.next_ready_at {
            Some(until) => drop(ignore_poison(
                self.condvar
                    .wait_timeout(queue, until.saturating_duration_since(now)),
            )),
            None => drop(ignore_poison(self.condvar.wait(queue))),
        }
        Waited::Woken
    }

    /// Something that may make a queued entry runnable changed: a cancel, a
    /// resume, a moved ready time, Perform mode.
    pub fn notify(&self) {
        lock(&self.queue).generation += 1;
        #[cfg(not(target_arch = "wasm32"))]
        self.condvar.notify_all();
    }

    /// For good: every later [`Self::wait`] returns [`Waited::Closed`] at once.
    pub fn close(&self) {
        lock(&self.queue).closed = true;
        #[cfg(not(target_arch = "wasm32"))]
        self.condvar.notify_all();
    }

    /// Drops every entry, outside the lock: dropping one can queue another.
    pub fn clear(&self) {
        let entries = std::mem::take(&mut lock(&self.queue).entries);
        for entry in entries {
            entry.discard();
        }
    }
}
