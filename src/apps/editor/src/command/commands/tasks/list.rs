use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Every background task, live or recently finished, the invisible ones
/// included: what it is, its family and lane, its state, progress and where
/// its time went. Read this to see what the editor is doing in the
/// background, or why something is slow. `tasks.get` reads one by id.
#[derive(Deserialize, JsonSchema)]
pub struct List;

impl Command for List {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Ok(CommandOutput::Json(serde_json::to_value(ctx.tasks.snapshot())?).into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "List the background tasks".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for List {
    const RISK: Risk = Risk::ReadOnly;
}
