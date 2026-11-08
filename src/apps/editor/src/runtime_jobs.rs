//! The jobs the runtime's ops hand off - a file read, a decode - run as
//! tasks: one per job, on the lane its kind waits on (`228-Async Ops as
//! Jobs.md`, `guidelines/tasks.md`).

use runtime::{Job, JobCompleter, JobHandle, JobLane, Spawn};
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, Tasks, UserCancel,
    Visibility, WhenUnwanted,
};
use utils::Result;

/// The runtime's [`Spawn`]: a job is a [`RunJob`] task, which runs for as
/// long as the runtime holds its handle.
pub struct TaskSpawn(pub Tasks);

impl std::fmt::Debug for TaskSpawn {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("TaskSpawn")
    }
}

impl Spawn for TaskSpawn {
    fn spawn(&self, job: Job) -> JobHandle {
        let (handle, completer) = JobHandle::new();
        // A spawn refused - the app is quitting - drops the completer, which
        // fails the job.
        if let Ok(task) = self.0.spawn(RunJob { job, completer }) {
            handle.keep_running(task);
        }
        handle
    }
}

/// Runs one job of the runtime, whose result reaches the runtime through
/// its completer: the task itself always ends `Ok`.
pub struct RunJob {
    job: Job,
    completer: JobCompleter,
}

impl std::fmt::Debug for RunJob {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.job.fmt(formatter)
    }
}

impl Task for RunJob {
    type Output = ();

    fn name(&self) -> String {
        self.job.name.clone()
    }

    /// The preview shows something stale until it lands, or an export
    /// awaits it.
    fn family(&self) -> Family {
        Family::Awaited
    }

    /// The body is the job, one sync chunk.
    fn lane(&self) -> Lane {
        match self.job.lane {
            JobLane::Io => Lane::Blocking,
            JobLane::Cpu => Lane::Cpu,
        }
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    /// A job nobody waits on any more - the file changed again, the graph
    /// was recompiled - is not worth finishing.
    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Cancel
    }

    fn visibility(&self) -> Visibility {
        Visibility::Invisible
    }

    /// The live show needs its files.
    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Allowed
    }

    /// The runtime already shares one job between whoever asks for its op's
    /// outputs.
    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, _task: TaskContext) -> Result<()> {
        let Self { job, completer } = self;
        completer.complete((job.run)());
        Ok(())
    }
}
