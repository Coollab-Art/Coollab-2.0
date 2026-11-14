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
use utils::{OptionExt, Result};

/// Leaves the last crash unreported: the crash prompt is not shown again,
/// and the crashed session's log is pruned like any other.
#[derive(Default, Deserialize, JsonSchema)]
pub struct DismissCrash;

impl Command for DismissCrash {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let log = ctx
            .log
            .and_then(|log| log.unanswered_crash.as_ref())
            .internal_context("a crash was dismissed without one, which availability refuses")?;
        let directory = log
            .parent()
            .internal_context("a crashed session's log is in no folder")?
            .to_owned();
        let handle = ctx.tasks.spawn(ForgetCrash { directory })?;
        Ok(CommandCompletion::Pending(handle))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match ctx.log.and_then(|log| log.unanswered_crash.as_ref()) {
            Some(_) => Availability::Available,
            None => Availability::Unavailable {
                reason: "no crash is waiting to be reported".to_owned(),
            },
        }
    }

    fn display_name(&self) -> String {
        "Don't report the last crash".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// The log stays; only the pointer to it goes, so it is pruned in turn.
impl StaticRisk for DismissCrash {
    const RISK: Risk = Risk::NonDestructive;
}

/// Deletes the pointer off the UI thread.
#[derive(Debug)]
struct ForgetCrash {
    directory: PathBuf,
}

impl Task for ForgetCrash {
    type Output = CommandOutput;

    fn name(&self) -> String {
        "Forget the last crash".to_owned()
    }

    fn kind(&self) -> &'static str {
        utils::short_type_name::<Self>()
    }

    fn family(&self) -> Family {
        Family::Background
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
        OnQuit::Finish
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Allowed
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, _task: TaskContext) -> Result<CommandOutput> {
        crate::logging::answer_crash(&self.directory);
        Ok(CommandOutput::Nothing)
    }
}
