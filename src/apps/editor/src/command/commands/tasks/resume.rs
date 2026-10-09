use super::require_live;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use tasks::TaskId;
use utils::Result;

/// Let a task paused with `tasks.pause` run again.
#[derive(Deserialize, JsonSchema)]
pub struct Resume {
    pub id: u64,
}

impl Command for Resume {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.tasks.resume(TaskId(self.id));
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_live(ctx, self.id)
    }

    fn display_name(&self) -> String {
        format!("Resume task #{}", self.id)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Resume {
    const RISK: Risk = Risk::NonDestructive;
}
