use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput,
    RecompileRequest, Risk, StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Compile the preview again, although nothing it depends on changed,
/// keeping its state. If a stale preview comes right after this, what it
/// depends on is missing from the key that decides when to recompile.
#[derive(Deserialize, JsonSchema)]
pub struct Recompile;

impl Command for Recompile {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        // A restart asked for in the same frame stays one.
        ctx.recompile_requested
            .get_or_insert(RecompileRequest::KeepingState);
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Recompile the preview".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Recompile {
    const RISK: Risk = Risk::NonDestructive;
}
