use super::quit::already_quitting;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// `process.quit` without asking: work that quitting would lose, like an
/// export still being written, is cancelled with the rest.
#[derive(Default, Deserialize, JsonSchema)]
pub struct QuitAnyway;

impl Command for QuitAnyway {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let plan = ctx.tasks.tasks_to_handle_before_quitting();
        let stopped = plan
            .cancel
            .into_iter()
            .chain(plan.ask.into_iter().map(|(id, _)| id));
        ctx.quit.finish(ctx.tasks, stopped);
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        already_quitting(ctx)
    }

    fn display_name(&self) -> String {
        "Quit Coollab, losing what is still running".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for QuitAnyway {
    const RISK: Risk = Risk::Destructive;
}
