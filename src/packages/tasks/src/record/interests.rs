use super::Record;
use crate::sync::lock;
use crate::{Family, TaskId};
use std::sync::{Arc, Weak};

/// Who wants the task: it runs for as long as one of these is left, and is
/// cancelled when the last is withdrawn. Its effective family is the highest
/// among them (`192-Task System.md`).
#[derive(Debug)]
pub(super) struct Interests {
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
    /// A new task's: the spawner's handle is counted here rather than when
    /// it is built, since a `Dedup` joiner can arrive, and leave, in
    /// between.
    pub(super) fn new(parent: bool, own: bool) -> Self {
        Self {
            handles: 1,
            parent,
            own,
            awaiters: Vec::new(),
        }
    }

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

impl Record {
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
            let parent_id = self.parent.as_ref().map(|parent| parent.id);
            let awaiters: Vec<Arc<Record>> = interests
                .awaiters
                .iter()
                // A parent awaiting its child is followed once, as the parent.
                .filter(|(id, _)| !(interests.parent && Some(*id) == parent_id))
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

    /// The handles to the task still held: the spawner's and every `Dedup`
    /// joiner's.
    pub fn handle_count(&self) -> usize {
        lock(&self.interests).handles
    }

    /// Whether anyone wants the task. Read again under the keyed map's lock
    /// before cancelling, since a `Dedup` joiner becomes an interest under
    /// that lock.
    pub fn has_interest(&self) -> bool {
        !lock(&self.interests).is_empty()
    }

    /// Whether anyone will read the task's output: a handle is still held,
    /// or a task awaits it. A failure nobody reads is the app's to show.
    pub fn is_awaited(&self) -> bool {
        let interests = lock(&self.interests);
        interests.handles > 0 || !interests.awaiters.is_empty()
    }
}
