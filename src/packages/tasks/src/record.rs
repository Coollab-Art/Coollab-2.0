//! What the registry keeps about a task while it lives and for a while
//! after: identity, policy, scheduling state, progress and timing. Shared
//! (`Arc`) by the registry, the lane queues, the handle and the context.

use crate::sync::{AtomicBool, AtomicU8, Mutex, Ordering, lock, try_update};
use crate::{
    Family, InPerform, Lane, OnQuit, Progress, TaskInfo, TaskKey, TimingInfo, UserCancel,
    Visibility, WhenUnwanted,
};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::sync::{Arc, Weak};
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskState {
    /// In a lane's queue, ready or waiting for its ready time.
    Queued,
    /// Inside a poll right now.
    Running,
    /// Its last poll returned `Pending`: awaiting something, not queued.
    Waiting,
    Done,
    Failed,
    Cancelled,
}

impl TaskState {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            TaskState::Done | TaskState::Failed | TaskState::Cancelled
        )
    }

    // Stored in an `AtomicU8` because a poller and a waker on another thread
    // race to set it (`Record::transition`). Only `as_u8` ever writes it, so
    // `from_u8` sees nothing else.
    fn as_u8(self) -> u8 {
        match self {
            TaskState::Queued => 0,
            TaskState::Running => 1,
            TaskState::Waiting => 2,
            TaskState::Done => 3,
            TaskState::Failed => 4,
            TaskState::Cancelled => 5,
        }
    }

    fn from_u8(value: u8) -> TaskState {
        match value {
            0 => TaskState::Queued,
            1 => TaskState::Running,
            2 => TaskState::Waiting,
            3 => TaskState::Done,
            4 => TaskState::Failed,
            _ => TaskState::Cancelled,
        }
    }
}

/// A task of its own, or a slice one started.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Task,
    Slice,
}

/// When the task may run and when it is due. Both absolute; a coalescing
/// trigger moves them while the task is queued.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Schedule {
    pub ready_at: Instant,
    pub deadline_at: Option<Instant>,
}

/// What the lane queues order by, read in one lock per entry.
#[derive(Clone, Copy, Debug)]
struct Scheduling {
    schedule: Schedule,
    /// The debug monitor's override of the declared family.
    family_override: Option<Family>,
    paused: bool,
}

/// Who wants the task: it runs for as long as one of these is left, and is
/// cancelled when the last is withdrawn. Its effective family is the highest
/// among them (`192-Task System.md`).
#[derive(Debug)]
struct Interests {
    /// Handles to the task, the spawner's and every `Dedup` joiner's.
    handles: usize,
    /// Its parent, until the parent ends or is cancelled.
    parent: bool,
    /// The task itself: a `WhenUnwanted::Continue` task, or one a handle
    /// detached from. Never withdrawn, so only a force cancel ends it.
    own: bool,
    /// Tasks awaiting this one through a handle. For the family only: each
    /// already holds a handle, which is the interest.
    awaiters: Vec<(TaskId, Weak<Record>)>,
}

impl Interests {
    fn is_empty(&self) -> bool {
        self.handles == 0 && !self.parent && !self.own
    }
}

/// One interest in a task, as [`Record::withdraw_interest`] takes it back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Interest {
    Handle,
    Parent,
}

/// How far `effective_family` follows awaiters and parents. A cycle of
/// awaiters is a deadlock already; this keeps it from also being a stack
/// overflow in the scheduler.
const FAMILY_CHAIN_LIMIT: usize = 32;

#[derive(Debug)]
struct Timing {
    created_at: Instant,
    finished_at: Option<Instant>,
    polls: u64,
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

/// Higher runs first: a cancelled entry (so it finishes promptly), then a due
/// one (earliest deadline first), then the family, then the spawn order.
pub(crate) type Priority = (
    bool,
    bool,
    Reverse<Option<Instant>>,
    Family,
    Reverse<TaskId>,
);

#[derive(Debug)]
pub(crate) struct Record {
    pub id: TaskId,
    pub name: String,
    pub details: String,
    pub kind: Kind,
    /// A slice's or a child task's parent, which it reads its family,
    /// deadline and Perform policy through, so a parent boosted after its
    /// slices were queued lifts them too.
    pub parent: Option<Arc<Record>>,
    pub policy: Policy,
    pub progress: Progress,
    state: AtomicU8,
    cancelled: AtomicBool,
    /// Set by its first poll and never cleared: what tells a task that
    /// yielded (queued again, with its resources) from one that never ran.
    started: AtomicBool,
    /// The task's latest waker, so cancelling it can wake it.
    waker: Mutex<Option<Waker>>,
    /// Run once by the registry after it has forgotten the task, on every
    /// terminal path that goes through the registry (not on shutdown).
    on_finish: FinishHookSlot,
    scheduling: Mutex<Scheduling>,
    interests: Mutex<Interests>,
    timing: Mutex<Timing>,
    children: Mutex<Vec<TaskId>>,
    error: Mutex<Option<Error>>,
}

impl Record {
    // Independent facts about the task, not a configuration to bundle.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: TaskId,
        name: String,
        details: String,
        kind: Kind,
        parent: Option<Arc<Record>>,
        policy: Policy,
        schedule: Schedule,
        now: Instant,
    ) -> Self {
        // The spawner's handle is counted here rather than when it is
        // built: a `Dedup` joiner can arrive, and leave, in between.
        let interests = Interests {
            handles: match kind {
                Kind::Task => 1,
                Kind::Slice => 0,
            },
            // Born into a cancelled parent, the task gets no interest from
            // it: the cascade already ran.
            parent: parent.as_ref().is_some_and(|parent| !parent.is_cancelled()),
            own: policy.when_unwanted == WhenUnwanted::Continue,
            awaiters: Vec::new(),
        };
        Self {
            id,
            name,
            details,
            kind,
            parent,
            policy,
            progress: Progress::default(),
            state: AtomicU8::new(TaskState::Queued.as_u8()),
            cancelled: AtomicBool::new(false),
            started: AtomicBool::new(false),
            waker: Mutex::new(None),
            on_finish: FinishHookSlot(Mutex::new(None)),
            scheduling: Mutex::new(Scheduling {
                schedule,
                family_override: None,
                paused: false,
            }),
            interests: Mutex::new(interests),
            timing: Mutex::new(Timing {
                created_at: now,
                finished_at: None,
                polls: 0,
                busy: Duration::ZERO,
                longest_poll: Duration::ZERO,
                waited_for_lane: None,
                missed_deadline_by: None,
            }),
            children: Mutex::new(Vec::new()),
            error: Mutex::new(None),
        }
    }

    pub fn lane(&self) -> Lane {
        self.policy.lane
    }

    /// The declared family, or the monitor's override of it.
    pub fn family(&self) -> Family {
        lock(&self.scheduling)
            .family_override
            .unwrap_or(self.policy.family)
    }

    /// What the scheduler orders by: the highest family among the task's own
    /// and its interests' - its parent's while the parent still wants it,
    /// and every awaiter's for as long as it awaits. Falls again when an
    /// awaiter leaves.
    pub fn effective_family(&self) -> Family {
        self.effective_family_within(FAMILY_CHAIN_LIMIT)
    }

    fn effective_family_within(&self, depth: usize) -> Family {
        let own = self.family();
        if depth == 0 {
            return own;
        }
        // Read in one lock, followed outside it: an awaiter's family is its
        // own chain of locks.
        let (parent_wants, awaiters) = {
            let interests = lock(&self.interests);
            let awaiters: Vec<Arc<Record>> = interests
                .awaiters
                .iter()
                .filter_map(|(_, awaiter)| awaiter.upgrade())
                .collect();
            (interests.parent, awaiters)
        };
        let mut family = own;
        if parent_wants && let Some(parent) = &self.parent {
            family = family.max(parent.effective_family_within(depth - 1));
        }
        for awaiter in awaiters {
            family = family.max(awaiter.effective_family_within(depth - 1));
        }
        family
    }

    /// `awaiter` polls a handle to this task: its importance becomes ours
    /// until [`Self::remove_awaiter`].
    pub fn add_awaiter(&self, awaiter: &Arc<Record>) {
        let mut interests = lock(&self.interests);
        if !interests.awaiters.iter().any(|(id, _)| *id == awaiter.id) {
            interests
                .awaiters
                .push((awaiter.id, Arc::downgrade(awaiter)));
        }
    }

    pub fn remove_awaiter(&self, awaiter: TaskId) {
        lock(&self.interests)
            .awaiters
            .retain(|(id, _)| *id != awaiter);
    }

    /// One more handle to the task: a `Dedup` joiner's.
    pub fn add_handle_interest(&self) {
        lock(&self.interests).handles += 1;
    }

    /// The task becomes its own interest, so no withdrawal cancels it any
    /// more: what `TaskHandle::detach` grants.
    pub fn add_own_interest(&self) {
        lock(&self.interests).own = true;
    }

    /// Takes `interest` back; `true` when it was the last one, in which case
    /// nobody wants the task and the registry cancels it. `false` too when
    /// that interest was already withdrawn, so the parent's can be withdrawn
    /// at its cancel and again at its finish.
    pub fn withdraw_interest(&self, interest: Interest) -> bool {
        let mut interests = lock(&self.interests);
        let was_held = match interest {
            Interest::Handle => {
                let held = interests.handles > 0;
                interests.handles = interests.handles.saturating_sub(1);
                held
            }
            Interest::Parent => std::mem::take(&mut interests.parent),
        };
        was_held && interests.is_empty()
    }

    /// Whether anyone wants the task. Read again under the keyed map's lock
    /// before cancelling, since a `Dedup` joiner becomes an interest under
    /// that lock.
    pub fn has_interest(&self) -> bool {
        !lock(&self.interests).is_empty()
    }

    /// When the task is due, as the scheduler sees it: its own deadline or
    /// its parent's, whichever is earlier. A slice or a child task is part
    /// of its parent's work, so it is due when the parent is
    /// (`192-Task System.md`).
    pub fn effective_deadline_at(&self) -> Option<Instant> {
        let own = lock(&self.scheduling).schedule.deadline_at;
        match self
            .parent
            .as_ref()
            .and_then(|parent| parent.effective_deadline_at())
        {
            Some(parents) => Some(own.map_or(parents, |own| own.min(parents))),
            None => own,
        }
    }

    pub fn set_family_override(&self, family: Option<Family>) {
        lock(&self.scheduling).family_override = family;
    }

    pub fn state(&self) -> TaskState {
        TaskState::from_u8(self.state.load(Ordering::Acquire))
    }

    pub fn is_finished(&self) -> bool {
        self.state().is_terminal()
    }

    /// Only while live: a finished task keeps its final state.
    pub fn set_state_if_live(&self, state: TaskState) {
        let _ = try_update(
            &self.state,
            Ordering::AcqRel,
            Ordering::Acquire,
            |current| (!TaskState::from_u8(current).is_terminal()).then_some(state.as_u8()),
        );
    }

    /// `from` to `to`, if the state is still `from`.
    pub fn transition(&self, from: TaskState, to: TaskState) {
        let _ = self.state.compare_exchange(
            from.as_u8(),
            to.as_u8(),
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }

    pub fn is_paused(&self) -> bool {
        lock(&self.scheduling).paused
    }

    pub fn set_paused(&self, paused: bool) {
        lock(&self.scheduling).paused = paused;
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    /// Whether the task has had a poll: once it has, it may hold resources
    /// between polls, and "queued" only means it was woken.
    pub fn has_started(&self) -> bool {
        self.started.load(Ordering::Acquire)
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

    pub fn schedule(&self) -> Schedule {
        lock(&self.scheduling).schedule
    }

    pub fn set_schedule(&self, schedule: Schedule) {
        lock(&self.scheduling).schedule = schedule;
    }

    /// Whether Perform mode keeps this entry from starting: its own policy,
    /// or its parent's for a slice. Only a task that never ran is held - one
    /// that started is cancelled on entering Perform instead
    /// (`Inner::set_perform`), since holding it would keep whatever it
    /// allocated, which is the one thing Perform forbids. The one that
    /// slips through (popped as Perform was entered) runs to the end,
    /// slices included.
    pub fn holds_in_perform(&self) -> bool {
        (self.policy.in_perform == InPerform::Hold && !self.has_started())
            || self
                .parent
                .as_ref()
                .is_some_and(|parent| parent.holds_in_perform())
    }

    /// Whether the entry may run now, and how it ranks if so, in one read of
    /// its scheduling. A cancelled entry may always run, so it finishes.
    pub fn runnable_priority(&self, now: Instant, perform: bool) -> Option<Priority> {
        let cancelled = self.is_cancelled();
        let (schedule, held) = {
            let scheduling = lock(&self.scheduling);
            (
                scheduling.schedule,
                scheduling.paused || (perform && self.holds_in_perform()),
            )
        };
        if !cancelled && (held || schedule.ready_at > now) {
            return None;
        }
        let deadline_at = self.effective_deadline_at();
        let due = deadline_at.is_some_and(|deadline_at| deadline_at <= now);
        Some((
            cancelled,
            due,
            Reverse(if due { deadline_at } else { None }),
            self.effective_family(),
            Reverse(self.id),
        ))
    }

    pub fn add_child(&self, child: TaskId) {
        lock(&self.children).push(child);
    }

    pub fn remove_child(&self, child: TaskId) {
        lock(&self.children).retain(|id| *id != child);
    }

    pub fn children(&self) -> Vec<TaskId> {
        lock(&self.children).clone()
    }

    /// Called around each poll by the lane that runs it.
    pub fn began_poll(&self, now: Instant) {
        self.started.store(true, Ordering::Release);
        let mut timing = lock(&self.timing);
        if timing.waited_for_lane.is_none() {
            timing.waited_for_lane = Some(now.saturating_duration_since(self.schedule().ready_at));
            timing.missed_deadline_by = self
                .effective_deadline_at()
                .filter(|deadline_at| *deadline_at < now)
                .map(|deadline_at| now.saturating_duration_since(deadline_at));
        }
        timing.polls += 1;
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

    /// The error a failed task ended with.
    pub fn error(&self) -> Option<Error> {
        lock(&self.error).clone()
    }

    /// Whether anyone will read the task's output: a handle is still held,
    /// or a task awaits it. A failure nobody reads is the app's to show.
    pub fn is_awaited(&self) -> bool {
        let interests = lock(&self.interests);
        interests.handles > 0 || !interests.awaiters.is_empty()
    }

    pub fn snapshot(&self, now: Instant) -> TaskInfo {
        let as_ms = |duration: Duration| duration.as_millis() as u64;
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
                polls: timing.polls,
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
            kind: self.kind,
            parent: self.parent.as_ref().map(|parent| parent.id),
            children: self.children(),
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
