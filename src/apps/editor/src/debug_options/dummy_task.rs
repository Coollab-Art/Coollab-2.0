use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::Result;

/// Does no work: takes time in steps and reports progress, to exercise the
/// task monitor and the `tasks.*` commands. Each step sleeps on the Blocking lane, so it
/// also shows a task awaiting its slices.
#[derive(Debug)]
pub struct DummyTask {
    pub seconds: f32,
    pub fail: bool,
}

impl Task for DummyTask {
    type Output = ();

    fn name(&self) -> String {
        format!("Dummy task ({}s)", self.seconds)
    }

    fn kind(&self) -> &'static str {
        utils::short_type_name::<Self>()
    }

    fn family(&self) -> Family {
        Family::Background
    }

    fn lane(&self) -> Lane {
        Lane::Cpu
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Continue
    }

    fn visibility(&self) -> Visibility {
        Visibility::ProgressBar
    }

    fn in_perform(&self) -> InPerform {
        InPerform::Hold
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

    async fn run(self, task: TaskContext) -> Result<()> {
        const STEP: Duration = Duration::from_millis(100);
        let steps = ((self.seconds / STEP.as_secs_f32()).ceil() as u64).max(1);
        task.progress().set_total(steps);
        for step in 1..=steps {
            task.blocking(|| std::thread::sleep(STEP)).await?;
            task.progress().advance(1);
            task.progress().set_status(format!("step {step}/{steps}"));
        }
        if self.fail {
            return Err(utils::internal_error!("the dummy task was asked to fail"));
        }
        Ok(())
    }
}
