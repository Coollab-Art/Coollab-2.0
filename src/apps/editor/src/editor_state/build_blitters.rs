use runtime::RuntimeHandle;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::Result;

/// Builds the runtime's blitters (`RuntimeHandle::build_blitter`) at
/// startup, so a frame converting an image into a format first never
/// compiles its pipeline on the UI thread.
// TODO(Runtime) spawned again when the device is recreated: `forget_device` drops them, and the
// first frame converting into each format compiles its own again.
#[derive(Debug)]
pub(super) struct BuildBlitters {
    pub(super) runtime: RuntimeHandle,
}

impl Task for BuildBlitters {
    type Output = ();

    fn name(&self) -> String {
        "Prepare the image conversions".to_owned()
    }

    /// A frame needing one before it is done builds its own.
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

    /// One format at a time, each a sync chunk blocking its Cpu worker.
    async fn run(self, task: TaskContext) -> Result<()> {
        for format in self.runtime.blitter_formats() {
            task.checkpoint()?;
            self.runtime.build_blitter(format)?;
        }
        Ok(())
    }
}
