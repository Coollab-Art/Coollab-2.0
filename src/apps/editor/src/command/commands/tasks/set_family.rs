use super::require_live;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use tasks::{Family, TaskId};
use utils::Result;

/// Override the family a background task declared - `Background`, `Visible`,
/// `Requested` or `Awaited`, in rising importance - or restore it by giving
/// none. A debugging aid: the task's own declaration stays the truth.
#[derive(Deserialize, JsonSchema)]
pub struct SetFamily {
    pub id: u64,
    /// Leave out to restore the declared one.
    #[serde(default)]
    pub family: Option<Family>,
}

impl Command for SetFamily {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.tasks.set_family_override(TaskId(self.id), self.family);
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_live(ctx, self.id)
    }

    fn display_name(&self) -> String {
        match &self.family {
            Some(family) => format!("Move task #{} to the {family:?} family", self.id),
            None => format!("Restore the family task #{} declared", self.id),
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for SetFamily {
    const RISK: Risk = Risk::NonDestructive;
}
