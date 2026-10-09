use super::require_live;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use tasks::TaskId;
use utils::Result;

/// Keep a background task queued without running it, whatever its priority,
/// until `tasks.resume`. A debugging aid: whatever the task holds (memory,
/// textures) stays held.
#[derive(Deserialize, JsonSchema)]
pub struct Pause {
    pub id: u64,
}

impl Command for Pause {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.tasks.pause(TaskId(self.id));
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_live(ctx, self.id)
    }

    fn display_name(&self) -> String {
        format!("Pause task #{}", self.id)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Pause {
    const RISK: Risk = Risk::NonDestructive;
}
