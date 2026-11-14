//! Background work: everything that completes later is a [`Task`], spawned on
//! [`Tasks`], which schedules it on a lane (`Main`, `Gpu`, `Cpu`, `Blocking`)
//! by [`Family`] and deadline, and keeps a registry of every task for the
//! monitor and for clients. Inside `run`, a [`TaskContext`] starts slices on
//! a lane and awaits them, so a long export pipelines its GPU renders against
//! its CPU encodes without holding a thread. Domain-agnostic: the app supplies
//! the lanes' resources and the task types. A task or a slice that panics
//! fails with an internal error rather than taking its worker down, so
//! whoever awaits it hears of it instead of hanging; an app that holds a
//! panic fatal ends the process from its panic hook, which runs first. See
//! `192-Task System.md` and `guidelines/tasks.md`.

#![forbid(unsafe_code)]

mod context;
mod family;
mod handle;
mod info;
mod progress;
mod queue;
mod record;
#[cfg(not(target_arch = "wasm32"))]
mod run_and_wait;
mod scheduler;
mod slice;
mod statistics;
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
pub use scheduler::{Budget, Clock, Config, PollOutcome, Tasks, TasksToHandleBeforeQuitting, Wake};
pub use slice::{SliceInfo, SliceState};
pub use statistics::{DurationSummary, KindStatistics};
pub use task::{
    InPerform, KeyPolicy, Lane, OnQuit, Task, TaskKey, UserCancel, Visibility, WhenUnwanted,
};
pub use trigger::{Coalesce, Trigger};

// `#[cfg(test)]` stands alone: clippy's `allow-*-in-tests` doesn't see it inside `all(..)`.
#[cfg(test)]
#[cfg(loom)]
mod loom_tests;
#[cfg(test)]
#[cfg(not(loom))]
mod tests;
