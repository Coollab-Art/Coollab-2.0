use super::require_live;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use tasks::{TaskId, UserCancel};
use utils::Result;

/// Stop a background task, and everything it started. Cooperative: it stops
/// at its next step, so `tasks.get` may still show it running for a moment.
/// Whatever it was producing - an export, a thumbnail - is lost.
#[derive(Deserialize, JsonSchema)]
pub struct Cancel {
    pub id: u64,
}

impl Command for Cancel {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.tasks.cancel(TaskId(self.id));
        Ok(CommandOutput::Nothing.into())
    }

    /// Not a task declaring `UserCancel::Refused`, whose reason it passes on.
    fn availability(&self, ctx: &CommandContext) -> Availability {
        if let Some(info) = ctx.tasks.info(TaskId(self.id))
            && let UserCancel::Refused { why } = info.user_cancel
        {
            return Availability::Unavailable {
                reason: format!(
                    "task #{} ({}) cannot be cancelled. {why}. It stops when the editor quits.",
                    self.id, info.name
                ),
            };
        }
        require_live(ctx, self.id)
    }

    fn display_name(&self) -> String {
        format!("Cancel task #{}", self.id)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Cancel {
    const RISK: Risk = Risk::Destructive;
}
