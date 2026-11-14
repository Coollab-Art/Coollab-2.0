use crate::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, Tasks, UserCancel,
    Visibility, WhenUnwanted,
};
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;
use utils::{OptionExt, Result};

impl Tasks {
    /// Runs `work` as a task on the Cpu lane and blocks this thread until it
    /// ends, for a caller outside any lane: a test, the test runner. Never
    /// from a lane: a worker blocked here is one fewer to run `work`, and
    /// nothing polls the Main lane while it blocks.
    pub fn run_and_wait<R: Send + 'static, F: Future<Output = Result<R>> + Send + 'static>(
        &self,
        name: impl Into<String>,
        work: impl FnOnce(TaskContext) -> F + Send + 'static,
    ) -> Result<R> {
        let (sender, receiver) = std::sync::mpsc::channel();
        let handle = self.spawn(RunAndWait {
            name: name.into(),
            work: Box::new(move |task| {
                Box::pin(async move {
                    let output = work(task).await?;
                    // The receiver only goes once the task has ended.
                    let _ = sender.send(output);
                    Ok(())
                })
            }),
        })?;
        pollster::block_on(handle)?;
        receiver
            .try_recv()
            .ok()
            .internal_context("a task run and waited for ended without an output")
    }
}

type Work = Box<
    dyn FnOnce(TaskContext) -> Pin<Box<dyn Future<Output = Result<()>> + Send>> + Send + 'static,
>;

/// What [`Tasks::run_and_wait`] runs: its caller's work, whose output it
/// sends back on a channel of its own, since a task's output must be
/// `Clone` to be awaited.
struct RunAndWait {
    name: String,
    work: Work,
}

impl std::fmt::Debug for RunAndWait {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RunAndWait")
            .field("name", &self.name)
            .finish()
    }
}

impl Task for RunAndWait {
    type Output = ();

    fn name(&self) -> String {
        self.name.clone()
    }

    fn kind(&self) -> &'static str {
        utils::short_type_name::<Self>()
    }

    /// Its caller is blocked on it.
    fn family(&self) -> Family {
        Family::Awaited
    }

    fn lane(&self) -> Lane {
        Lane::Cpu
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Cancel
    }

    fn visibility(&self) -> Visibility {
        Visibility::Invisible
    }

    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Allowed
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    fn run(self, task: TaskContext) -> impl Future<Output = Result<()>> + Send {
        (self.work)(task)
    }
}
