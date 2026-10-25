use super::Record;
use crate::sync::{AtomicU64, Ordering, lock, try_update};
use serde::{Deserialize, Serialize};
use web_time::Instant;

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

    // Stored atomically, packed with the poll epoch (`PackedState`), because
    // a poller and a waker on another thread race to set it. Only `as_u8`
    // ever writes it, so `from_u8` sees nothing else.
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

/// A task's state and how many polls it has started, in one atomic value:
/// a worker ending a poll can tell whether another poll began since, which
/// a wake during the poll makes possible (`Record::poll_returned_pending`,
/// `192-Task System.md`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PackedState {
    state: TaskState,
    poll_epoch: u64,
}

impl PackedState {
    fn to_bits(self) -> u64 {
        (self.poll_epoch << 8) | u64::from(self.state.as_u8())
    }

    fn from_bits(bits: u64) -> Self {
        Self {
            state: TaskState::from_u8((bits & 0xff) as u8),
            poll_epoch: bits >> 8,
        }
    }
}

/// A new task's state: queued, never polled.
pub(super) fn new_state() -> AtomicU64 {
    AtomicU64::new(
        PackedState {
            state: TaskState::Queued,
            poll_epoch: 0,
        }
        .to_bits(),
    )
}

impl Record {
    pub fn state(&self) -> TaskState {
        PackedState::from_bits(self.state.load(Ordering::Acquire)).state
    }

    pub fn is_finished(&self) -> bool {
        self.state().is_terminal()
    }

    /// Only while live: a finished task keeps its final state.
    pub fn set_state_if_live(&self, state: TaskState) {
        self.update_state_if_live(|packed| PackedState { state, ..packed });
    }

    /// `Running`, and a new poll epoch, which [`Self::poll_returned_pending`]
    /// is handed back.
    pub fn start_poll(&self, now: Instant) -> u64 {
        let epoch = self
            .update_state_if_live(|packed| PackedState {
                state: TaskState::Running,
                poll_epoch: packed.poll_epoch + 1,
            })
            .poll_epoch;
        let mut timing = lock(&self.timing);
        if timing.waited_for_lane.is_none() {
            timing.waited_for_lane = Some(now.saturating_duration_since(self.schedule().ready_at));
            timing.missed_deadline_by = self
                .effective_deadline_at()
                .filter(|deadline_at| *deadline_at < now)
                .map(|deadline_at| now.saturating_duration_since(deadline_at));
        }
        epoch
    }

    /// The poll of `epoch` ended without the task being woken: it awaits
    /// something. Not when a wake during the poll had another worker start
    /// the next one already - that poll's `Running` stands.
    pub fn poll_returned_pending(&self, epoch: u64) {
        let running = PackedState {
            state: TaskState::Running,
            poll_epoch: epoch,
        };
        let waiting = PackedState {
            state: TaskState::Waiting,
            poll_epoch: epoch,
        };
        let _ = self.state.compare_exchange(
            running.to_bits(),
            waiting.to_bits(),
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }

    /// Applies `update` unless the task is finished; returns the state as
    /// it is after.
    fn update_state_if_live(&self, update: impl Fn(PackedState) -> PackedState) -> PackedState {
        let result = try_update(&self.state, Ordering::AcqRel, Ordering::Acquire, |bits| {
            let packed = PackedState::from_bits(bits);
            (!packed.state.is_terminal()).then(|| update(packed).to_bits())
        });
        match result {
            Ok(previous) => update(PackedState::from_bits(previous)),
            Err(current) => PackedState::from_bits(current),
        }
    }

    /// Whether the task has had a poll: once it has, it may hold resources
    /// between polls, and "queued" only means it was woken.
    pub fn has_started(&self) -> bool {
        self.polls() > 0
    }

    pub(super) fn polls(&self) -> u64 {
        PackedState::from_bits(self.state.load(Ordering::Acquire)).poll_epoch
    }
}
