use super::Record;
use crate::slice::Slice;
use crate::sync::lock;
use crate::{Family, InPerform, TaskId};
use std::cmp::Reverse;
use web_time::Instant;

/// When the task may run and when it is due. Both absolute; a coalescing
/// trigger moves them while the task is queued.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Schedule {
    pub ready_at: Instant,
    pub deadline_at: Option<Instant>,
}

/// What the lane queues order by, read in one lock per entry.
#[derive(Clone, Copy, Debug)]
pub(super) struct Scheduling {
    schedule: Schedule,
    /// The debug monitor's override of the declared family.
    pub(super) family_override: Option<Family>,
    paused: bool,
}

impl Scheduling {
    pub(super) fn new(schedule: Schedule) -> Self {
        Self {
            schedule,
            family_override: None,
            paused: false,
        }
    }
}

/// Higher runs first: a cancelled entry (so it finishes promptly), then a due
/// one (earliest deadline first), then the family, then the spawn order -
/// its task's, then a slice's among its task's (0 for the task itself).
pub(crate) type Priority = (
    bool,
    bool,
    Reverse<Option<Instant>>,
    Family,
    Reverse<(TaskId, u64)>,
);

impl Record {
    /// When the task is due, as the scheduler sees it: its own deadline or
    /// its parent's, whichever is earlier. A child task is part of its
    /// parent's work, so it is due when the parent is (`192-Task System.md`).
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

    pub fn is_paused(&self) -> bool {
        lock(&self.scheduling).paused
    }

    pub fn set_paused(&self, paused: bool) {
        lock(&self.scheduling).paused = paused;
    }

    pub fn schedule(&self) -> Schedule {
        lock(&self.scheduling).schedule
    }

    pub fn set_schedule(&self, schedule: Schedule) {
        lock(&self.scheduling).schedule = schedule;
    }

    /// Whether Perform mode keeps this task, or a slice of it, from starting:
    /// its own policy, or a parent's. Only a task that never ran is held - one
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

    /// Whether the task may run now, and how it ranks if so. A cancelled
    /// task may always run, so it finishes.
    pub fn runnable_priority(&self, now: Instant, perform: bool) -> Option<Priority> {
        let cancelled = self.is_cancelled();
        if !cancelled && (self.is_held(perform) || self.schedule().ready_at > now) {
            return None;
        }
        Some(self.priority(cancelled, 0, now))
    }

    /// The same for one of its slices, which runs as its task says: held
    /// while the task is, skipped once it is cancelled. Never waits on time:
    /// the task's ready time is behind it, since it is running.
    pub fn slice_priority(&self, slice: &Slice, now: Instant, perform: bool) -> Option<Priority> {
        let cancelled = self.is_slice_cancelled(slice);
        if !cancelled && self.is_held(perform) {
            return None;
        }
        Some(self.priority(cancelled, slice.number, now))
    }

    /// By its handle, or with this task: what both its place in the queue
    /// and its run read.
    pub fn is_slice_cancelled(&self, slice: &Slice) -> bool {
        slice.is_cancelled() || self.is_cancelled()
    }

    fn is_held(&self, perform: bool) -> bool {
        self.is_paused() || (perform && self.holds_in_perform())
    }

    fn priority(&self, cancelled: bool, slice_number: u64, now: Instant) -> Priority {
        let deadline_at = self.effective_deadline_at();
        let due = deadline_at.is_some_and(|deadline_at| deadline_at <= now);
        (
            cancelled,
            due,
            Reverse(if due { deadline_at } else { None }),
            self.effective_family(),
            Reverse((self.id, slice_number)),
        )
    }
}
