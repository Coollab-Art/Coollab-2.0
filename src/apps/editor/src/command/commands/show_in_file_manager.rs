use crate::command::CommandOutput;
use std::path::PathBuf;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::Result;

/// Shows `file` in the system's file manager, started off the UI thread.
#[derive(Debug)]
pub(in crate::command) struct ShowInFileManager {
    pub file: PathBuf,
    /// What the file is, for the task's name: "the log file".
    pub subject: String,
    /// What the user can do when it can't be shown.
    pub fix: String,
}

impl Task for ShowInFileManager {
    type Output = CommandOutput;

    fn name(&self) -> String {
        format!("Show {}", self.subject)
    }

    fn family(&self) -> Family {
        Family::Visible
    }

    fn lane(&self) -> Lane {
        Lane::Blocking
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

    async fn run(self, _task: TaskContext) -> Result<CommandOutput> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            use utils::ResultExt;
            opener::reveal(&self.file)
                .with_context(|| format!("could not show '{}'", self.file.display()))
                .fix(self.fix)?;
            Ok(CommandOutput::Nothing)
        }
        #[cfg(target_arch = "wasm32")]
        {
            Err(utils::desktop_only!("Showing a file in the file manager"))
        }
    }
}
