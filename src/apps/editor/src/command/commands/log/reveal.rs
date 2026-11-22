use super::{log_session, require_log};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use std::path::PathBuf;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::Result;

/// Shows the session's log file in the system's file manager.
#[derive(Default, Deserialize, JsonSchema)]
pub struct Reveal;

impl Command for Reveal {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let log = log_session(ctx)?;
        let handle = ctx.tasks.spawn(RevealFile {
            file: log.file.clone(),
            what: "the log file".to_owned(),
        })?;
        Ok(CommandCompletion::Pending(handle))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_log(ctx)
    }

    fn display_name(&self) -> String {
        "Show the log file".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Reveal {
    const RISK: Risk = Risk::NonDestructive;
}

/// Shows `file` in the system's file manager, started off the UI thread.
#[derive(Debug)]
pub(in crate::command) struct RevealFile {
    pub file: PathBuf,
    /// What the file is, for the task's name: "the log file".
    pub what: String,
}

impl Task for RevealFile {
    type Output = CommandOutput;

    fn name(&self) -> String {
        format!("Show {}", self.what)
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
                .fix("open the folder yourself; `process.status` names it")?;
            Ok(CommandOutput::Nothing)
        }
        #[cfg(target_arch = "wasm32")]
        {
            Err(utils::desktop_only!("Showing a file in the file manager"))
        }
    }
}
