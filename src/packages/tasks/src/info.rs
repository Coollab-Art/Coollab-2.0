use crate::{
    Family, InPerform, Kind, Lane, OnQuit, TaskId, TaskKey, TaskState, UserCancel, Visibility,
};
use serde::Serialize;
use utils::Error;

/// Everything the registry knows about one task, for the monitor and for
/// clients. A snapshot: taken under the registry's locks, read without them.
#[derive(Clone, Debug, Serialize)]
pub struct TaskInfo {
    pub id: TaskId,
    pub name: String,
    /// The task value's `Debug`: which file, which node.
    pub details: String,
    pub lane: Lane,
    /// What the task declared (or the debug override).
    pub family: Family,
    /// After inheritance from its awaiters: what the scheduler actually
    /// orders by.
    pub effective_family: Family,
    pub state: TaskState,
    /// While queued with a ready time still ahead - a periodic task between
    /// two runs: how long until it may run.
    pub ready_in_ms: Option<u64>,
    pub paused: bool,
    pub kind: Kind,
    pub parent: Option<TaskId>,
    pub children: Vec<TaskId>,
    pub key: Option<TaskKey>,
    pub visibility: Visibility,
    pub in_perform: InPerform,
    pub on_quit: OnQuit,
    pub user_cancel: UserCancel,
    pub progress: ProgressInfo,
    pub timing: TimingInfo,
    /// Why it failed, as the error itself: the kind and the fixes survive
    /// for whoever shows it. Serialized as its message.
    pub error: Option<Error>,
    /// Whether anyone will read its output - a handle held, a task awaiting
    /// it. A failure nobody reads is the app's to show.
    pub awaited: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct ProgressInfo {
    pub done: u64,
    /// `None` while indeterminate.
    pub total: Option<u64>,
    pub status: String,
}

/// Where the time went, in milliseconds. What tells a slow task from a
/// starved one, and flags a coroutine that blocked its worker.
#[derive(Clone, Debug, Serialize)]
pub struct TimingInfo {
    /// Since the task was created, until it finished if it has.
    pub age_ms: u64,
    /// From ready to its first run: how long it waited for a lane.
    pub waited_for_lane_ms: Option<u64>,
    pub polls: u64,
    /// Time spent inside its polls.
    pub busy_ms: u64,
    /// The longest single poll: a sync chunk that held a worker.
    pub longest_poll_ms: u64,
    /// By how much it missed its deadline, if it had one and did.
    pub missed_deadline_by_ms: Option<u64>,
}
