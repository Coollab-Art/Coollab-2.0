//! What the registry keeps about a task while it lives and for a while
//! after: identity, policy, scheduling state, progress and timing. Shared
//! (`Arc`) by the registry, the lane queues, the handle and the context.
//! One `Record`, its methods grouped by what they read: its state and poll
//! epoch, who wants it, how it is scheduled.

mod interests;
mod scheduling;
mod state;

pub(crate) use interests::Interest;
pub(crate) use scheduling::{Priority, Schedule};
pub use state::TaskState;

use crate::info::as_ms;
use crate::slice::Slice;
use crate::statistics::EndedTask;
use crate::sync::{AtomicBool, AtomicU64, Mutex, Ordering, lock};
use crate::{
    Family, InPerform, Lane, OnQuit, Progress, TaskInfo, TaskKey, TimingInfo, UserCancel,
    Visibility, WhenUnwanted,
};
use interests::Interests;
use scheduling::Scheduling;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::task::Waker;
use std::time::Duration;
use utils::Error;
use web_time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TaskId(pub u64);

impl std::fmt::Display for TaskId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "#{}", self.0)
    }
}

#[derive(Debug)]
struct Timing {
    created_at: Instant,
    finished_at: Option<Instant>,
    busy: Duration,
    longest_poll: Duration,
    /// Set at the first run, from `ready_at` and `deadline_at`.
    waited_for_lane: Option<Duration>,
    missed_deadline_by: Option<Duration>,
}

/// The policy a task declared, read once at spawn.
#[derive(Clone, Debug)]
pub(crate) struct Policy {
    pub family: Family,
    pub lane: Lane,
    pub when_unwanted: WhenUnwanted,
    pub visibility: Visibility,
    pub in_perform: InPerform,
    pub on_quit: OnQuit,
    pub user_cancel: UserCancel,
    pub key: Option<TaskKey>,
    /// Its task's type, without module path or generics: what statistics and
    /// timing scopes group tasks by. Never holds what the user named.
    pub kind: &'static str,
}

#[cfg(test)]
impl Policy {
    /// A visible Cpu task that continues through everything: the tests that
    /// build a `Record` by hand care about none of it.
    pub fn for_test() -> Self {
        Self {
            family: Family::Visible,
            lane: Lane::Cpu,
            when_unwanted: WhenUnwanted::Continue,
            visibility: Visibility::Invisible,
            in_perform: InPerform::Continue,
            on_quit: OnQuit::Cancel,
            user_cancel: UserCancel::Allowed,
            key: None,
            kind: "Test",
        }
    }
}

pub(crate) type FinishHook = Box<dyn FnOnce(&Record) + Send>;

/// `Mutex<Option<FinishHook>>` whose `Debug` says only whether a hook is
/// set, since a closure has none.
struct FinishHookSlot(Mutex<Option<FinishHook>>);

impl std::fmt::Debug for FinishHookSlot {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FinishHookSlot")
            .field("is_set", &lock(&self.0).is_some())
            .finish()
    }
}

#[derive(Debug)]
pub(crate) struct Record {
    pub id: TaskId,
    pub name: String,
    pub details: String,
    /// A child task's parent, which it reads its family, deadline and
    /// Perform policy through, so a parent boosted after its child was
    /// queued lifts it too.
    pub parent: Option<Arc<Record>>,
    pub policy: Policy,
    pub progress: Progress,
    state: AtomicU64,
    cancelled: AtomicBool,
    /// The task's latest waker, so cancelling it can wake it.
    waker: Mutex<Option<Waker>>,
    /// Run once by the registry after it has forgotten the task, on every
    /// terminal path that goes through the registry (not on shutdown).
    on_finish: FinishHookSlot,
    scheduling: Mutex<Scheduling>,
    interests: Mutex<Interests>,
    timing: Mutex<Timing>,
    children: Mutex<Vec<TaskId>>,
    /// The slices it started that are queued or running.
    slices: Mutex<Vec<Arc<Slice>>>,
    slices_started: AtomicU64,
    error: Mutex<Option<Error>>,
}

impl Record {
    pub fn new(
        id: TaskId,
        name: String,
        details: String,
        parent: Option<Arc<Record>>,
        policy: Policy,
        schedule: Schedule,
        now: Instant,
    ) -> Self {
        let interests = Interests::new(
            // Born into a cancelled parent, the task gets no interest from
            // it: the cascade already ran.
            parent.as_ref().is_some_and(|parent| !parent.is_cancelled()),
            policy.when_unwanted == WhenUnwanted::Continue,
        );
        Self {
            id,
            name,
            details,
            parent,
            policy,
            progress: Progress::default(),
            state: state::new_state(),
            cancelled: AtomicBool::new(false),
            waker: Mutex::new(None),
            on_finish: FinishHookSlot(Mutex::new(None)),
            scheduling: Mutex::new(Scheduling::new(schedule)),
            interests: Mutex::new(interests),
            timing: Mutex::new(Timing {
                created_at: now,
                finished_at: None,
                busy: Duration::ZERO,
                longest_poll: Duration::ZERO,
                waited_for_lane: None,
                missed_deadline_by: None,
            }),
            children: Mutex::new(Vec::new()),
            slices: Mutex::new(Vec::new()),
            slices_started: AtomicU64::new(0),
            error: Mutex::new(None),
        }
    }

    pub fn lane(&self) -> Lane {
        self.policy.lane
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    pub fn set_on_finish(&self, hook: FinishHook) {
        *lock(&self.on_finish.0) = Some(hook);
    }

    pub fn take_on_finish(&self) -> Option<FinishHook> {
        lock(&self.on_finish.0).take()
    }

    /// Flags the task cancelled and wakes it, so it stops at its next poll.
    /// Its children are the scheduler's to cancel, since it has the registry.
    ///
    /// The flag is set under the waker's lock, the same lock
    /// [`Self::store_waker_unless_cancelled`] reads it under, so a poll on
    /// another thread either sees the flag or has left a waker here for us
    /// to wake. Checked and stored separately, a cancel landing between the
    /// poll's check and its store would wake nobody, and a task awaiting
    /// something that never fires would stay `Waiting` forever.
    pub fn cancel(&self) {
        let waker = {
            let mut slot = lock(&self.waker);
            self.cancelled.store(true, Ordering::Release);
            slot.take()
        };
        // Outside the lock: waking runs the scheduler's `schedule` closure,
        // and the app's wake hook with it.
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// The poll's side of [`Self::cancel`]: `true` if cancelled, in which
    /// case nothing is stored and the poll is over; else `waker` is kept so a
    /// later cancel reaches it.
    pub fn store_waker_unless_cancelled(&self, waker: &Waker) -> bool {
        let mut slot = lock(&self.waker);
        if self.cancelled.load(Ordering::Acquire) {
            return true;
        }
        if !slot.as_ref().is_some_and(|stored| stored.will_wake(waker)) {
            *slot = Some(waker.clone());
        }
        false
    }

    /// The waker keeps `async-task`'s allocation alive, and that allocation
    /// holds this record as its metadata: a cycle, unless the waker goes
    /// once the task can never be polled again.
    pub fn forget_waker(&self) {
        *lock(&self.waker) = None;
    }

    pub fn add_child(&self, child: TaskId) {
        lock(&self.children).push(child);
    }

    pub fn children(&self) -> Vec<TaskId> {
        lock(&self.children).clone()
    }

    pub fn add_slice(&self, lane: Lane, now: Instant) -> Arc<Slice> {
        let number = self.slices_started.fetch_add(1, Ordering::Relaxed) + 1;
        let slice = Arc::new(Slice::new(number, lane, now));
        lock(&self.slices).push(slice.clone());
        slice
    }

    /// Once it ran, or was dropped unrun: a slice that is over is not kept,
    /// or a task with thousands of them would list them all.
    pub fn remove_slice(&self, number: u64) {
        lock(&self.slices).retain(|slice| slice.number != number);
    }

    /// Its own lane and the lanes its slices wait on, once each: what a
    /// cancel or a resume has to wake.
    pub fn lanes(&self) -> Vec<Lane> {
        let mut lanes = vec![self.lane()];
        for slice in lock(&self.slices).iter() {
            if !lanes.contains(&slice.lane) {
                lanes.push(slice.lane);
            }
        }
        lanes
    }

    pub fn ended_poll(&self, took: Duration) {
        let mut timing = lock(&self.timing);
        timing.busy += took;
        timing.longest_poll = timing.longest_poll.max(took);
    }

    pub fn created_at(&self) -> Instant {
        lock(&self.timing).created_at
    }

    pub fn finish(&self, state: TaskState, error: Option<Error>, now: Instant) {
        debug_assert!(state.is_terminal());
        // The state is what `is_finished` reads, so it turns terminal last:
        // whoever sees it finds the error and the timing already there.
        *lock(&self.error) = error;
        lock(&self.timing).finished_at = Some(now);
        self.set_state_if_live(state);
        self.forget_waker();
    }

    /// What it took, for the statistics of its kind: once it ended.
    pub(crate) fn ended(&self) -> EndedTask {
        let timing = lock(&self.timing);
        EndedTask {
            kind: self.policy.kind,
            state: self.state(),
            waited_for_lane: timing.waited_for_lane,
            latency: timing
                .finished_at
                .unwrap_or(timing.created_at)
                .saturating_duration_since(timing.created_at),
            busy: timing.busy,
            longest_poll: timing.longest_poll,
            slices: self.slices_started.load(Ordering::Relaxed),
        }
    }

    /// The error a failed task ended with.
    pub fn error(&self) -> Option<Error> {
        lock(&self.error).clone()
    }

    pub fn snapshot(&self, now: Instant) -> TaskInfo {
        let timing = {
            let timing = lock(&self.timing);
            TimingInfo {
                age_ms: as_ms(
                    timing
                        .finished_at
                        .unwrap_or(now)
                        .saturating_duration_since(timing.created_at),
                ),
                waited_for_lane_ms: timing.waited_for_lane.map(as_ms),
                polls: self.polls(),
                busy_ms: as_ms(timing.busy),
                longest_poll_ms: as_ms(timing.longest_poll),
                missed_deadline_by_ms: timing.missed_deadline_by.map(as_ms),
            }
        };
        TaskInfo {
            id: self.id,
            name: self.name.clone(),
            details: self.details.clone(),
            lane: self.policy.lane,
            family: self.family(),
            effective_family: self.effective_family(),
            state: self.state(),
            ready_in_ms: (self.state() == TaskState::Queued)
                .then(|| self.schedule().ready_at)
                .filter(|ready_at| *ready_at > now)
                .map(|ready_at| as_ms(ready_at.saturating_duration_since(now))),
            paused: self.is_paused(),
            parent: self.parent.as_ref().map(|parent| parent.id),
            children: self.children(),
            slices: lock(&self.slices)
                .iter()
                .map(|slice| slice.snapshot(now))
                .collect(),
            key: self.policy.key.clone(),
            visibility: self.policy.visibility,
            in_perform: self.policy.in_perform,
            on_quit: self.policy.on_quit.clone(),
            user_cancel: self.policy.user_cancel.clone(),
            progress: self.progress.snapshot(),
            timing,
            error: lock(&self.error).clone(),
            awaited: self.is_awaited(),
        }
    }
}
