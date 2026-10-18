use super::no_such_task;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use tasks::TaskId;
use utils::OptionExt;
use utils::{Result, ResultExt};

/// One background task by id, as `tasks.list` describes it: state, progress,
/// timing, and why it failed if it did. Poll it to follow a task's progress.
#[derive(Deserialize, JsonSchema)]
pub struct Get {
    /// A task's id, from `tasks.list` or from the command that started it.
    pub id: u64,
}

impl Command for Get {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let info = ctx
            .tasks
            .info(TaskId(self.id))
            .with_context(|| no_such_task(self.id))?;
        let json =
            serde_json::to_value(info).internal_context("a task's info does not serialize")?;
        Ok(CommandOutput::Json(json).into())
    }

    /// A finished task can still be read, unlike acted on.
    fn availability(&self, ctx: &CommandContext) -> Availability {
        match ctx.tasks.info(TaskId(self.id)) {
            Some(_) => Availability::Available,
            None => Availability::Unavailable {
                reason: no_such_task(self.id),
            },
        }
    }

    fn display_name(&self) -> String {
        format!("Describe task #{}", self.id)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Get {
    const RISK: Risk = Risk::ReadOnly;
}
