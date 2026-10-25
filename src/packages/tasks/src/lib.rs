//! Background work: everything that completes later is a [`Task`], spawned on
//! [`Tasks`], which schedules it on a lane (`Main`, `Gpu`, `Cpu`, `Blocking`)
//! by [`Family`] and deadline, and keeps a registry of every task for the
//! monitor and for clients. Inside `run`, a [`TaskContext`] starts slices on
//! a lane and awaits them, so a long export pipelines its GPU renders against
//! its CPU encodes without holding a thread. Domain-agnostic: the app supplies
//! the lanes' resources and the task types. See `192-Task System.md` and
//! `guidelines/tasks.md`.

#![forbid(unsafe_code)]

mod context;
mod family;
mod handle;
mod info;
mod progress;
mod queue;
mod record;
mod scheduler;
mod slice;
mod sync;
mod task;
mod trigger;

pub use context::{Sleep, SliceHandle, TaskContext, YieldNow};
pub use family::Family;
pub use handle::{Cancelled, TaskEnd, TaskHandle, is_cancelled};
pub use info::{ProgressInfo, TaskInfo, TimingInfo};
/// Runs a future to completion on this thread, for a caller outside any
/// lane: the test runner, a tool. What it awaits must make progress on
/// another thread - a Cpu-lane task does, a Main-lane one does not, since
/// nothing polls that lane while this blocks.
#[cfg(not(target_arch = "wasm32"))]
pub use pollster::block_on;
pub use progress::Progress;
pub use record::{TaskId, TaskState};
pub use scheduler::{Budget, Clock, Config, PollOutcome, Tasks, TasksToHandleBeforeQuitting};
pub use slice::{SliceEnd, SliceInfo, SliceState};
pub use task::{
    InPerform, KeyPolicy, Lane, OnQuit, Task, TaskKey, UserCancel, Visibility, WhenUnwanted,
};
pub use trigger::{Coalesce, Trigger};

#[cfg(all(test, loom))]
mod loom_tests;
#[cfg(all(test, not(loom)))]
mod tests;
