//! The jobs the runtime hands off - an op's file read or decode, opening
//! the audio input - run as tasks: one per job, on the lane its kind waits on
//! (`228-Async Ops as Jobs.md`, `guidelines/tasks.md`).

use runtime::{Job, JobCompleter, JobHandle, JobLane, JobPriority, OperationKind, Spawn};
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, Tasks, UserCancel,
    Visibility, WhenUnwanted,
};
use utils::Result;

/// The runtime's [`Spawn`]: a job is a [`RunJob`] task, which runs for as
/// long as the runtime holds its handle.
pub struct TaskSpawn {
    pub tasks: Tasks,
}

impl std::fmt::Debug for TaskSpawn {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("TaskSpawn")
    }
}

impl Spawn for TaskSpawn {
    fn spawn(&self, kind: OperationKind, priority: JobPriority, job: Job) -> JobHandle {
        let (handle, completer) = JobHandle::new();
        let run = RunJob {
            job,
            kind,
            priority,
            completer,
        };
        // A spawn refused - the app is quitting - drops the completer, which
        // cancels the job.
        if let Ok(task) = self.tasks.spawn(run) {
            handle.hold_while_wanted(task);
        }
        handle
    }

    fn is_inline(&self) -> bool {
        false
    }
}

/// Runs one job of the runtime, whose result reaches the runtime through
/// its completer: the task itself always ends `Ok`.
pub struct RunJob {
    job: Job,
    /// The kind of the op whose work it is.
    kind: OperationKind,
    priority: JobPriority,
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

    /// The kind of the op whose job it runs, so that each job op has
    /// statistics of its own.
    fn kind(&self) -> &'static str {
        self.kind.into()
    }

    /// An awaited job: the preview shows something stale until it lands, or
    /// an export awaits it. A job ahead, what the preview shows next.
    fn family(&self) -> Family {
        match self.priority {
            JobPriority::Awaited => Family::Awaited,
            JobPriority::Ahead => Family::Visible,
        }
    }

    /// A file read waits on the disk, which a blocking worker may do; a
    /// decode or a parse computes. The body is the job, one sync chunk.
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
        UserCancel::Refused {
            why: "It reads or decodes a file the graph shows, or opens the audio input it reads: cancelled, it would start again at the next frame.".to_owned(),
        }
    }

    /// The runtime already shares one job between whoever asks for its op's
    /// outputs.
    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, _task: TaskContext) -> Result<()> {
        let Self { job, completer, .. } = self;
        completer.complete(job.work.run().await);
        Ok(())
    }
}
